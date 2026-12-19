// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use base64::Engine;

use crate::sitecfg::{Extra, ProxyKind, clean_host};

#[derive(Clone, Debug)]
pub struct Proxy {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
}

impl Proxy {
    pub fn from_extra(extra: &Extra, password: String) -> Option<Proxy> {
        match extra.proxy {
            ProxyKind::Socks5 | ProxyKind::Http => Some(Proxy {
                kind: extra.proxy,
                host: clean_host(&extra.proxy_host),
                port: extra.proxy_port,
                user: extra.proxy_user.trim().to_string(),
                password,
            }),
            _ => None,
        }
    }

    pub fn label(&self) -> String {
        if self.host.contains(':') { format!("[{}]:{}", self.host, self.port) } else { format!("{}:{}", self.host, self.port) }
    }
}

pub fn direct(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let host = clean_host(host);
    let addresses: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|error| format!("Could not find {host}: {error}"))?.collect();
    if addresses.is_empty() {
        return Err(format!("Could not find {host}"));
    }
    let mut last = String::new();
    for address in addresses {
        match TcpStream::connect_timeout(&address, timeout) {
            Ok(stream) => return Ok(stream),
            Err(error) => {
                last = match error.kind() {
                    std::io::ErrorKind::ConnectionRefused => format!("{host} refused the connection on port {port}."),
                    std::io::ErrorKind::TimedOut => format!("{host} did not answer in time."),
                    _ => format!("Could not connect to {host}:{port}: {error}"),
                }
            },
        }
    }
    Err(last)
}

pub fn connect(proxy: Option<&Proxy>, host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let Some(proxy) = proxy else {
        return direct(host, port, timeout);
    };
    let host = clean_host(host);
    let mut stream = direct(&proxy.host, proxy.port, timeout).map_err(|error| format!("Proxy {}: {error}", proxy.label()))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let result = match proxy.kind {
        ProxyKind::Socks5 => socks5(&mut stream, proxy, &host, port),
        ProxyKind::Http => http_connect(&mut stream, proxy, &host, port),
        _ => Ok(()),
    };
    result.map_err(|error| format!("Proxy {}: {error}", proxy.label()))?;
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(None);
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

fn io(error: std::io::Error) -> String {
    error.to_string()
}

fn socks5(stream: &mut TcpStream, proxy: &Proxy, host: &str, port: u16) -> Result<(), String> {
    let methods: &[u8] = if proxy.user.is_empty() { &[0] } else { &[0, 2] };
    let mut hello = vec![5u8, methods.len() as u8];
    hello.extend_from_slice(methods);
    stream.write_all(&hello).map_err(io)?;
    let mut answer = [0u8; 2];
    stream.read_exact(&mut answer).map_err(io)?;
    if answer[0] != 5 {
        return Err("it is not a SOCKS5 proxy.".into());
    }
    match answer[1] {
        0 => {},
        2 => {
            if proxy.user.len() > 255 || proxy.password.len() > 255 {
                return Err("the proxy user name or password is too long.".into());
            }
            let mut auth = vec![1u8, proxy.user.len() as u8];
            auth.extend_from_slice(proxy.user.as_bytes());
            auth.push(proxy.password.len() as u8);
            auth.extend_from_slice(proxy.password.as_bytes());
            stream.write_all(&auth).map_err(io)?;
            let mut reply = [0u8; 2];
            stream.read_exact(&mut reply).map_err(io)?;
            if reply[1] != 0 {
                return Err("the proxy did not accept the user name or password.".into());
            }
        },
        0xff => return Err("the proxy wants a sign-in method Mimir does not offer (set a proxy user).".into()),
        other => return Err(format!("the proxy chose an unknown sign-in method ({other}).")),
    }
    let mut request = vec![5u8, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(address)) => {
            request.push(1);
            request.extend_from_slice(&address.octets());
        },
        Ok(IpAddr::V6(address)) => {
            request.push(4);
            request.extend_from_slice(&address.octets());
        },
        Err(_) => {
            if host.len() > 255 {
                return Err("the host name is too long.".into());
            }
            request.push(3);
            request.push(host.len() as u8);
            request.extend_from_slice(host.as_bytes());
        },
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request).map_err(io)?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).map_err(io)?;
    if head[1] != 0 {
        let reason = match head[1] {
            1 => "general failure",
            2 => "the connection is not allowed by its rules",
            3 => "the network is unreachable",
            4 => "the host is unreachable",
            5 => "the connection was refused",
            6 => "the time to live expired",
            7 => "the command is not supported",
            8 => "the address type is not supported",
            _ => "unknown error",
        };
        return Err(format!("could not reach {host}:{port} ({reason})."));
    }
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut length = [0u8; 1];
            stream.read_exact(&mut length).map_err(io)?;
            length[0] as usize
        },
        _ => return Err("the proxy sent a reply Mimir does not understand.".into()),
    };
    let mut rest = vec![0u8; skip + 2];
    stream.read_exact(&mut rest).map_err(io)?;
    Ok(())
}

fn http_connect(stream: &mut TcpStream, proxy: &Proxy, host: &str, port: u16) -> Result<(), String> {
    let target = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nUser-Agent: Mimir\r\n");
    if !proxy.user.is_empty() {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", proxy.user, proxy.password));
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).map_err(io)?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err("the proxy sent a reply that is too long.".into());
        }
        let count = stream.read(&mut byte).map_err(io)?;
        if count == 0 {
            return Err("the proxy closed the connection.".into());
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head);
    let status = text.lines().next().unwrap_or("").to_string();
    let code = status.split_whitespace().nth(1).unwrap_or("");
    if code == "200" {
        Ok(())
    } else if code == "407" {
        Err("the proxy wants a user name and password.".into())
    } else {
        Err(format!("the proxy refused the tunnel ({}).", status.trim()))
    }
}

pub async fn connect_async(proxy: Option<Proxy>, host: String, port: u16, timeout: Duration) -> Result<tokio::net::TcpStream, String> {
    let stream = tokio::task::spawn_blocking(move || connect(proxy.as_ref(), &host, port, timeout)).await.map_err(|error| error.to_string())??;
    stream.set_nonblocking(true).map_err(io)?;
    tokio::net::TcpStream::from_std(stream).map_err(io)
}
