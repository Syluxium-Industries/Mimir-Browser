// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::remote;
use crate::sitecfg::{Forward, ForwardKind};
use crate::ssh::{self, Conn};

pub struct Tunnel {
    pub id: u64,
    pub forward: Forward,
    pub state: String,
    pub failed: bool,
    pub open: Arc<AtomicUsize>,
    pub total: Arc<AtomicUsize>,
    task: Option<tokio::task::AbortHandle>,
    remote_port: Option<u32>,
}

#[derive(Clone)]
pub struct Row {
    pub id: u64,
    pub forward: Forward,
    pub state: String,
    pub failed: bool,
    pub open: usize,
    pub total: usize,
}

#[derive(Default)]
pub struct Tunnels {
    list: Arc<Mutex<Vec<Tunnel>>>,
    next: AtomicU64,
}

fn set_state(list: &Arc<Mutex<Vec<Tunnel>>>, id: u64, state: String, failed: bool) {
    if let Ok(mut list) = list.lock() {
        if let Some(tunnel) = list.iter_mut().find(|tunnel| tunnel.id == id) {
            tunnel.state = state;
            tunnel.failed = failed;
        }
    }
    remote::wake();
}

impl Tunnels {
    pub fn rows(&self) -> Vec<Row> {
        self.list
            .lock()
            .map(|list| {
                list.iter()
                    .map(|tunnel| Row {
                        id: tunnel.id,
                        forward: tunnel.forward.clone(),
                        state: tunnel.state.clone(),
                        failed: tunnel.failed,
                        open: tunnel.open.load(Ordering::SeqCst),
                        total: tunnel.total.load(Ordering::SeqCst),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn start(&self, conn: &Arc<Conn>, forward: Forward) {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let open = Arc::new(AtomicUsize::new(0));
        let total = Arc::new(AtomicUsize::new(0));
        if let Ok(mut list) = self.list.lock() {
            list.push(Tunnel { id, forward: forward.clone(), state: "Starting...".into(), failed: false, open: open.clone(), total: total.clone(), task: None, remote_port: None });
        }
        let list = self.list.clone();
        let weak = Arc::downgrade(conn);
        let task = match forward.kind {
            ForwardKind::Local | ForwardKind::Dynamic => remote::runtime().spawn(listen(weak, forward, id, list.clone(), open, total)),
            ForwardKind::Remote => remote::runtime().spawn(remote_forward(weak, forward, id, list.clone())),
        };
        if let Ok(mut list) = self.list.lock() {
            if let Some(tunnel) = list.iter_mut().find(|tunnel| tunnel.id == id) {
                tunnel.task = Some(task.abort_handle());
            }
        }
    }

    pub fn restart_all(&self, conn: &Arc<Conn>) {
        let forwards: Vec<Forward> = self.list.lock().map(|list| list.iter().map(|tunnel| tunnel.forward.clone()).collect()).unwrap_or_default();
        self.close_all(Some(conn));
        for forward in forwards {
            self.start(conn, forward);
        }
    }

    pub fn close(&self, id: u64, conn: Option<&Arc<Conn>>) {
        let removed = self.list.lock().ok().and_then(|mut list| list.iter().position(|tunnel| tunnel.id == id).map(|index| list.remove(index)));
        if let Some(tunnel) = removed {
            shut(tunnel, conn);
        }
    }

    pub fn close_all(&self, conn: Option<&Arc<Conn>>) {
        let all: Vec<Tunnel> = self.list.lock().map(|mut list| list.drain(..).collect()).unwrap_or_default();
        for tunnel in all {
            shut(tunnel, conn);
        }
    }
}

fn shut(tunnel: Tunnel, conn: Option<&Arc<Conn>>) {
    if let Some(task) = tunnel.task {
        task.abort();
    }
    if let (Some(port), Some(conn)) = (tunnel.remote_port, conn) {
        if let Ok(mut forwards) = conn.shared.remote_forwards.lock() {
            forwards.remove(&port);
        }
        let conn = conn.clone();
        let bind = tunnel.forward.bind.clone();
        remote::runtime().spawn(async move {
            let _ = conn.handle().cancel_tcpip_forward(bind, port).await;
        });
    }
}

impl Drop for Tunnels {
    fn drop(&mut self) {
        self.close_all(None);
    }
}

async fn listen(conn: Weak<Conn>, forward: Forward, id: u64, list: Arc<Mutex<Vec<Tunnel>>>, open: Arc<AtomicUsize>, total: Arc<AtomicUsize>) {
    let listener = match TcpListener::bind((forward.bind.as_str(), forward.port)).await {
        Ok(listener) => listener,
        Err(error) => {
            set_state(&list, id, format!("Could not listen on {}:{}: {error}", forward.bind, forward.port), true);
            return;
        },
    };
    let port = listener.local_addr().map(|address| address.port()).unwrap_or(forward.port);
    set_state(&list, id, format!("Listening on {}:{port}", forward.bind), false);
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            continue;
        };
        let Some(conn) = conn.upgrade() else {
            set_state(&list, id, "The SSH connection has closed.".into(), true);
            return;
        };
        if conn.closed() {
            set_state(&list, id, "The SSH connection has closed.".into(), true);
            return;
        }
        let forward = forward.clone();
        let open = open.clone();
        total.fetch_add(1, Ordering::SeqCst);
        open.fetch_add(1, Ordering::SeqCst);
        remote::wake();
        tokio::spawn(async move {
            let _ = stream.set_nodelay(true);
            let result = match forward.kind {
                ForwardKind::Dynamic => socks(conn, stream, peer).await,
                _ => direct(conn, stream, peer, forward.host.clone(), forward.host_port).await,
            };
            let _ = result;
            open.fetch_sub(1, Ordering::SeqCst);
            remote::wake();
        });
    }
}

async fn direct(conn: Arc<Conn>, mut stream: TcpStream, peer: std::net::SocketAddr, host: String, port: u16) -> Result<(), String> {
    let channel = conn.handle().channel_open_direct_tcpip(host, port as u32, peer.ip().to_string(), peer.port() as u32).await.map_err(|error| ssh::describe(&error))?;
    drop(conn);
    let mut channel = channel.into_stream();
    tokio::io::copy_bidirectional(&mut stream, &mut channel).await.map_err(|error| error.to_string())?;
    Ok(())
}

async fn socks(conn: Arc<Conn>, mut stream: TcpStream, peer: std::net::SocketAddr) -> Result<(), String> {
    let io = |error: std::io::Error| error.to_string();
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await.map_err(io)?;
    let (host, port) = match head[0] {
        5 => {
            let mut methods = vec![0u8; head[1] as usize];
            stream.read_exact(&mut methods).await.map_err(io)?;
            if !methods.contains(&0) {
                stream.write_all(&[5, 0xff]).await.map_err(io)?;
                return Err("no usable method".into());
            }
            stream.write_all(&[5, 0]).await.map_err(io)?;
            let mut request = [0u8; 4];
            stream.read_exact(&mut request).await.map_err(io)?;
            if request[1] != 1 {
                stream.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await.map_err(io)?;
                return Err("only CONNECT is supported".into());
            }
            let host = match request[3] {
                1 => {
                    let mut address = [0u8; 4];
                    stream.read_exact(&mut address).await.map_err(io)?;
                    IpAddr::from(address).to_string()
                },
                4 => {
                    let mut address = [0u8; 16];
                    stream.read_exact(&mut address).await.map_err(io)?;
                    IpAddr::from(address).to_string()
                },
                3 => {
                    let mut length = [0u8; 1];
                    stream.read_exact(&mut length).await.map_err(io)?;
                    let mut name = vec![0u8; length[0] as usize];
                    stream.read_exact(&mut name).await.map_err(io)?;
                    String::from_utf8_lossy(&name).into_owned()
                },
                _ => return Err("unknown address type".into()),
            };
            let mut port = [0u8; 2];
            stream.read_exact(&mut port).await.map_err(io)?;
            (host, u16::from_be_bytes(port))
        },
        4 => {
            let mut rest = [0u8; 6];
            stream.read_exact(&mut rest).await.map_err(io)?;
            let port = u16::from_be_bytes([rest[0], rest[1]]);
            let mut byte = [0u8; 1];
            loop {
                stream.read_exact(&mut byte).await.map_err(io)?;
                if byte[0] == 0 {
                    break;
                }
            }
            let host = if rest[2] == 0 && rest[3] == 0 && rest[4] == 0 && rest[5] != 0 {
                let mut name = Vec::new();
                loop {
                    stream.read_exact(&mut byte).await.map_err(io)?;
                    if byte[0] == 0 {
                        break;
                    }
                    name.push(byte[0]);
                }
                String::from_utf8_lossy(&name).into_owned()
            } else {
                IpAddr::from([rest[2], rest[3], rest[4], rest[5]]).to_string()
            };
            (host, port)
        },
        _ => return Err("not a SOCKS request".into()),
    };
    let socks4 = head[0] == 4;
    let channel = match conn.handle().channel_open_direct_tcpip(host, port as u32, peer.ip().to_string(), peer.port() as u32).await {
        Ok(channel) => channel,
        Err(error) => {
            let reply: &[u8] = if socks4 { &[0, 0x5b, 0, 0, 0, 0, 0, 0] } else { &[5, 5, 0, 1, 0, 0, 0, 0, 0, 0] };
            let _ = stream.write_all(reply).await;
            return Err(ssh::describe(&error));
        },
    };
    drop(conn);
    let reply: &[u8] = if socks4 { &[0, 0x5a, 0, 0, 0, 0, 0, 0] } else { &[5, 0, 0, 1, 0, 0, 0, 0, 0, 0] };
    stream.write_all(reply).await.map_err(io)?;
    let mut channel = channel.into_stream();
    tokio::io::copy_bidirectional(&mut stream, &mut channel).await.map_err(io)?;
    Ok(())
}

async fn remote_forward(conn: Weak<Conn>, forward: Forward, id: u64, list: Arc<Mutex<Vec<Tunnel>>>) {
    let Some(conn) = conn.upgrade() else {
        return;
    };
    match conn.handle().tcpip_forward(forward.bind.clone(), forward.port as u32).await {
        Ok(port) => {
            let port = if port == 0 { forward.port as u32 } else { port };
            if let Ok(mut forwards) = conn.shared.remote_forwards.lock() {
                forwards.insert(port, (forward.host.clone(), forward.host_port));
            }
            if let Ok(mut list) = list.lock() {
                if let Some(tunnel) = list.iter_mut().find(|tunnel| tunnel.id == id) {
                    tunnel.remote_port = Some(port);
                }
            }
            set_state(&list, id, format!("The server listens on {}:{port}", forward.bind), false);
        },
        Err(error) => {
            let reason = match error {
                russh::Error::RequestDenied => "the server refused (is AllowTcpForwarding on, and is the port free?)".to_string(),
                other => ssh::describe(&other),
            };
            set_state(&list, id, format!("Could not open the server port {}: {reason}", forward.port), true);
        },
    }
}
