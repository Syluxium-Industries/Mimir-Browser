// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use russh::ChannelMsg;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::remote::{self, Ask, Asker, Flow, Parity, Profile, Protocol, Question};
use crate::ssh;
use crate::telnet::Telnet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}

pub enum Input {
    Bytes(Vec<u8>),
    Resize(Size),
}

pub enum Output {
    Status(String),
    Connected,
    Data(Vec<u8>),
    Ask(Question),
    Closed(Option<String>),
}

#[derive(Clone)]
struct Out(mpsc::Sender<Output>);

impl Out {
    fn send(&self, output: Output) {
        let _ = self.0.send(output);
        remote::wake();
    }

    fn asker(&self) -> Asker {
        let out = self.clone();
        Arc::new(move |ask: Ask| {
            let (reply, answer) = oneshot::channel();
            out.send(Output::Ask(Question::new(ask, reply)));
            answer
        })
    }
}

pub struct Link {
    pub input: UnboundedSender<Input>,
    pub output: mpsc::Receiver<Output>,
    stop: Arc<AtomicBool>,
    killer: Option<Box<dyn portable_pty::ChildKiller + Send + Sync>>,
    pub ssh: Option<Arc<SshState>>,
}

impl Link {
    pub fn send(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.input.send(Input::Bytes(bytes));
        }
    }

    pub fn resize(&self, size: Size) {
        let _ = self.input.send(Input::Resize(size));
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(mut killer) = self.killer.take() {
            let _ = killer.kill();
        }
    }
}

pub fn start(profile: &Profile, password: Option<String>, size: Size) -> Link {
    let (input, input_rx) = unbounded_channel();
    let (output_tx, output) = mpsc::channel();
    let out = Out(output_tx);
    let stop = Arc::new(AtomicBool::new(false));
    let profile = profile.clone();
    let mut killer = None;
    let mut ssh_state = None;
    match profile.protocol {
        Protocol::Ssh | Protocol::Sftp => {
            let state = Arc::new(SshState::new());
            ssh_state = Some(state.clone());
            remote::runtime().spawn(run_ssh(profile, password, size, input_rx, out, state));
        },
        Protocol::Telnet | Protocol::Raw => {
            remote::runtime().spawn(run_tcp(profile, size, input_rx, out));
        },
        Protocol::Serial => run_serial(profile, input_rx, out, stop.clone()),
        Protocol::Local => killer = run_local(size, input_rx, out),
        Protocol::Ftp | Protocol::Ftps => out.send(Output::Closed(Some("FTP is a file transfer protocol. Open it in a File Transfer tab.".into()))),
    }
    Link { input, output, stop, killer, ssh: ssh_state }
}

pub struct SshState {
    pub conn: Mutex<Option<Arc<ssh::Conn>>>,
    pub tunnels: crate::tunnels::Tunnels,
    pub notes: Mutex<Vec<String>>,
    pub reconnects: AtomicUsize,
}

impl SshState {
    fn new() -> Self {
        Self { conn: Mutex::new(None), tunnels: crate::tunnels::Tunnels::default(), notes: Mutex::new(Vec::new()), reconnects: AtomicUsize::new(0) }
    }

    pub fn conn(&self) -> Option<Arc<ssh::Conn>> {
        self.conn.lock().ok().and_then(|conn| conn.clone())
    }

    fn note(&self, text: String) {
        if let Ok(mut notes) = self.notes.lock() {
            notes.retain(|note| *note != text);
            notes.push(text);
        }
        remote::wake();
    }
}

enum Ended {
    User,
    Exited,
    Failed(String),
    Lost(String),
}

async fn wait_or_quit(seconds: u64, input: &mut UnboundedReceiver<Input>, size: &mut Size) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => return true,
            message = input.recv() => match message {
                Some(Input::Resize(new_size)) => *size = new_size,
                Some(_) => {},
                None => return false,
            },
        }
    }
}

async fn run_ssh(profile: Profile, password: Option<String>, size: Size, mut input: UnboundedReceiver<Input>, out: Out, state: Arc<SshState>) {
    let mut password = password;
    let mut size = size;
    let mut attempt = 0u32;
    let mut first = true;
    loop {
        let status_out = out.clone();
        let status = move |text: String| status_out.send(Output::Status(text));
        let conn = match ssh::connect_shared(&profile, password.clone(), out.asker(), &status).await {
            Ok(conn) => conn,
            Err(error) => {
                if !first && profile.extra.reconnect && attempt < 30 {
                    attempt += 1;
                    let wait = (1u64 << attempt.min(5)).min(30);
                    out.send(Output::Status(format!("Reconnecting failed ({error}). Next try in {wait} s...")));
                    if wait_or_quit(wait, &mut input, &mut size).await {
                        continue;
                    }
                    out.send(Output::Closed(None));
                    return;
                }
                out.send(Output::Closed(Some(error)));
                return;
            },
        };
        if conn.password.is_some() {
            password = conn.password.clone();
        }
        if let Ok(mut slot) = state.conn.lock() {
            *slot = Some(conn.clone());
        }
        if first {
            for forward in &profile.extra.forwards {
                state.tunnels.start(&conn, forward.clone());
            }
        } else {
            state.tunnels.restart_all(&conn);
            state.reconnects.fetch_add(1, Ordering::SeqCst);
        }
        let ended = ssh_shell(&conn, &profile, &mut size, &mut input, &out, &state, !first).await;
        drop(conn);
        match ended {
            Ended::User => {
                state.tunnels.close_all(None);
                if let Ok(mut slot) = state.conn.lock() {
                    *slot = None;
                }
                return;
            },
            Ended::Exited | Ended::Failed(_) => {
                state.tunnels.close_all(None);
                if let Ok(mut slot) = state.conn.lock() {
                    *slot = None;
                }
                out.send(Output::Closed(match ended {
                    Ended::Failed(error) => Some(error),
                    _ => None,
                }));
                return;
            },
            Ended::Lost(error) => {
                if let Ok(mut slot) = state.conn.lock() {
                    *slot = None;
                }
                if !profile.extra.reconnect {
                    state.tunnels.close_all(None);
                    out.send(Output::Closed(Some(error)));
                    return;
                }
                first = false;
                attempt = 1;
                out.send(Output::Data(format!("\r\n\x1b[33m[Mimir] The connection was lost ({error}). Reconnecting...\x1b[0m\r\n").into_bytes()));
                out.send(Output::Status("Connection lost. Reconnecting in 2 s...".into()));
                if !wait_or_quit(2, &mut input, &mut size).await {
                    out.send(Output::Closed(None));
                    return;
                }
            },
        }
    }
}

async fn ssh_shell(conn: &Arc<ssh::Conn>, profile: &Profile, size: &mut Size, input: &mut UnboundedReceiver<Input>, out: &Out, state: &SshState, again: bool) -> Ended {
    let describe = |error: russh::Error| ssh::describe(&error);
    let handle = conn.handle();
    let lost = |error: String| if conn.closed() { Ended::Lost(error) } else { Ended::Failed(error) };
    let mut channel = match handle.channel_open_session().await {
        Ok(channel) => channel,
        Err(error) => return lost(describe(error)),
    };
    if profile.extra.agent_forward {
        if std::env::var_os("SSH_AUTH_SOCK").is_none() {
            state.note("Agent forwarding is on, but no ssh-agent is running here (SSH_AUTH_SOCK is not set).".into());
        } else if channel.agent_forward(false).await.is_err() {
            state.note("The server did not accept agent forwarding.".into());
        }
    }
    if profile.extra.x11 {
        match crate::x11::local() {
            Ok(display) => {
                let fake = display.fake_hex();
                let screen = display.screen;
                if display.cookie.is_none() {
                    state.note("No X11 cookie was found for this display, so forwarded programs connect without one.".into());
                }
                if let Ok(mut slot) = conn.shared.x11.lock() {
                    *slot = Some(display);
                }
                if channel.request_x11(false, false, "MIT-MAGIC-COOKIE-1", fake, screen).await.is_err() {
                    state.note("The server did not accept X11 forwarding.".into());
                }
            },
            Err(error) => state.note(error),
        }
    }
    if let Err(error) = channel.request_pty(false, "xterm-256color", size.cols as u32, size.rows as u32, size.width as u32, size.height as u32, &[]).await {
        return lost(describe(error));
    }
    let _ = channel.set_env(false, "COLORTERM", "truecolor").await;
    if let Err(error) = channel.request_shell(true).await {
        return lost(describe(error));
    }
    out.send(Output::Connected);
    if again {
        out.send(Output::Data(b"\x1b[33m[Mimir] Reconnected. This is a new shell; programs from the old one did not survive (use tmux or screen on the server to keep them).\x1b[0m\r\n".to_vec()));
    }
    let mut exited = false;
    loop {
        tokio::select! {
            message = channel.wait() => match message {
                Some(ChannelMsg::Data { data }) => out.send(Output::Data(data.to_vec())),
                Some(ChannelMsg::ExtendedData { data, .. }) => out.send(Output::Data(data.to_vec())),
                Some(ChannelMsg::ExitStatus { .. }) | Some(ChannelMsg::ExitSignal { .. }) => exited = true,
                Some(ChannelMsg::Close) | None => {
                    if exited {
                        return Ended::Exited;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    if conn.closed() {
                        return Ended::Lost("the server stopped answering".into());
                    }
                    return Ended::Exited;
                },
                _ => {},
            },
            message = input.recv() => match message {
                Some(Input::Bytes(bytes)) => {
                    if let Err(error) = channel.data(&bytes[..]).await {
                        return lost(describe(error));
                    }
                },
                Some(Input::Resize(new_size)) => {
                    *size = new_size;
                    let _ = channel.window_change(size.cols as u32, size.rows as u32, size.width as u32, size.height as u32).await;
                },
                None => {
                    let _ = channel.close().await;
                    return Ended::User;
                },
            },
        }
    }
}

fn translate_enter(bytes: &[u8], enter: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for &byte in bytes {
        if byte == b'\r' {
            out.extend_from_slice(enter);
        } else {
            out.push(byte);
        }
    }
    out
}

fn echo_of(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for &byte in bytes {
        match byte {
            b'\r' => out.extend_from_slice(b"\r\n"),
            0x7f | 0x08 => out.extend_from_slice(b"\x08 \x08"),
            _ => out.push(byte),
        }
    }
    out
}

async fn run_tcp(profile: Profile, size: Size, mut input: UnboundedReceiver<Input>, out: Out) {
    let host = profile.host.trim().to_string();
    let label = format!("{host}:{}", profile.port);
    out.send(Output::Status(format!("Connecting to {label}...")));
    let stream = match tokio::time::timeout(Duration::from_secs(30), tokio::net::TcpStream::connect((host.as_str(), profile.port))).await {
        Err(_) => {
            out.send(Output::Closed(Some(format!("{label} did not answer in time."))));
            return;
        },
        Ok(Err(error)) => {
            let text = if error.kind() == std::io::ErrorKind::ConnectionRefused {
                format!("{label} refused the connection.")
            } else {
                format!("Could not connect to {label}: {error}")
            };
            out.send(Output::Closed(Some(text)));
            return;
        },
        Ok(Ok(stream)) => stream,
    };
    let _ = stream.set_nodelay(true);
    let (mut reader, mut writer) = stream.into_split();
    let telnet_mode = profile.protocol == Protocol::Telnet;
    let mut telnet = Telnet::new(size.cols, size.rows);
    if telnet_mode {
        let hello = telnet.start();
        if writer.write_all(&hello).await.is_err() {
            out.send(Output::Closed(Some("The connection closed right away.".into())));
            return;
        }
    }
    out.send(Output::Connected);
    let mut buffer = vec![0u8; 16384];
    let result: Result<(), String> = loop {
        tokio::select! {
            read = reader.read(&mut buffer) => match read {
                Ok(0) => break Ok(()),
                Ok(count) => {
                    if telnet_mode {
                        let mut data = Vec::new();
                        let mut reply = Vec::new();
                        telnet.receive(&buffer[..count], &mut data, &mut reply);
                        if !reply.is_empty() && writer.write_all(&reply).await.is_err() {
                            break Ok(());
                        }
                        if !data.is_empty() {
                            out.send(Output::Data(data));
                        }
                    } else {
                        out.send(Output::Data(buffer[..count].to_vec()));
                    }
                },
                Err(error) => break Err(error.to_string()),
            },
            message = input.recv() => match message {
                Some(Input::Bytes(bytes)) => {
                    let (wire, echo) = if telnet_mode {
                        (telnet.encode(&bytes), !telnet.remote_echoes())
                    } else {
                        (translate_enter(&bytes, profile.enter.bytes()), profile.echo)
                    };
                    if echo {
                        out.send(Output::Data(echo_of(&bytes)));
                    }
                    if let Err(error) = writer.write_all(&wire).await {
                        break Err(error.to_string());
                    }
                },
                Some(Input::Resize(size)) => {
                    if telnet_mode {
                        let message = telnet.resize(size.cols, size.rows);
                        if !message.is_empty() && writer.write_all(&message).await.is_err() {
                            break Ok(());
                        }
                    }
                },
                None => {
                    let _ = writer.shutdown().await;
                    return;
                },
            },
        }
    };
    out.send(Output::Closed(result.err()));
}

fn run_serial(profile: Profile, mut input: UnboundedReceiver<Input>, out: Out, stop: Arc<AtomicBool>) {
    let data_bits = match profile.data_bits {
        5 => serialport::DataBits::Five,
        6 => serialport::DataBits::Six,
        7 => serialport::DataBits::Seven,
        _ => serialport::DataBits::Eight,
    };
    let parity = match profile.parity {
        Parity::None => serialport::Parity::None,
        Parity::Even => serialport::Parity::Even,
        Parity::Odd => serialport::Parity::Odd,
    };
    let flow = match profile.flow {
        Flow::None => serialport::FlowControl::None,
        Flow::Software => serialport::FlowControl::Software,
        Flow::Hardware => serialport::FlowControl::Hardware,
    };
    let device = profile.device.trim().to_string();
    let opened = serialport::new(device.clone(), profile.baud)
        .data_bits(data_bits)
        .parity(parity)
        .stop_bits(if profile.stop_bits == 2 { serialport::StopBits::Two } else { serialport::StopBits::One })
        .flow_control(flow)
        .timeout(Duration::from_millis(50))
        .open();
    let mut port = match opened {
        Ok(port) => port,
        Err(error) => {
            let hint = if matches!(error.kind(), serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied)) || error.to_string().contains("ermission") {
                " Your user may need to be in the dialout or uucp group."
            } else {
                ""
            };
            out.send(Output::Closed(Some(format!("Could not open {device}: {error}.{hint}"))));
            return;
        },
    };
    let mut writer = match port.try_clone() {
        Ok(writer) => writer,
        Err(error) => {
            out.send(Output::Closed(Some(format!("Could not use {device}: {error}"))));
            return;
        },
    };
    out.send(Output::Connected);
    let reader_out = out.clone();
    let reader_stop = stop.clone();
    let _ = std::thread::Builder::new().name("mimir-serial-read".into()).spawn(move || {
        let mut buffer = vec![0u8; 4096];
        loop {
            if reader_stop.load(Ordering::SeqCst) {
                return;
            }
            match port.read(&mut buffer) {
                Ok(0) => {},
                Ok(count) => reader_out.send(Output::Data(buffer[..count].to_vec())),
                Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {},
                Err(error) => {
                    if !reader_stop.swap(true, Ordering::SeqCst) {
                        reader_out.send(Output::Closed(Some(format!("The serial port stopped working: {error}"))));
                    }
                    return;
                },
            }
        }
    });
    let enter = profile.enter.bytes().to_vec();
    let echo = profile.echo;
    let _ = std::thread::Builder::new().name("mimir-serial-write".into()).spawn(move || {
        while let Some(message) = input.blocking_recv() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            if let Input::Bytes(bytes) = message {
                if echo {
                    out.send(Output::Data(echo_of(&bytes)));
                }
                if let Err(error) = writer.write_all(&translate_enter(&bytes, &enter)) {
                    if !stop.swap(true, Ordering::SeqCst) {
                        out.send(Output::Closed(Some(format!("Could not write to the serial port: {error}"))));
                    }
                    return;
                }
            }
        }
        stop.store(true, Ordering::SeqCst);
    });
}

fn run_local(size: Size, mut input: UnboundedReceiver<Input>, out: Out) -> Option<Box<dyn portable_pty::ChildKiller + Send + Sync>> {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    let pty_size = |size: Size| PtySize { rows: size.rows.max(1), cols: size.cols.max(2), pixel_width: size.width, pixel_height: size.height };
    let pair = match native_pty_system().openpty(pty_size(size)) {
        Ok(pair) => pair,
        Err(error) => {
            out.send(Output::Closed(Some(format!("Could not open a terminal device: {error}"))));
            return None;
        },
    };
    let (shell, arguments) = remote::native_shell();
    let mut command = CommandBuilder::new(&shell);
    command.args(&arguments);
    command.env("SHELL", &shell);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("TERM_PROGRAM", "Mimir");
    for name in ["MIMIR_SNAPSHOT", "MIMIR_SNAPSHOT_AFTER", "MIMIR_TEST", "MIMIR_QUIT_AFTER", "MIMIR_POSITION", "MIMIR_UPDATE_URL", "DISABLE_LIQUIDFRAMES"] {
        command.env_remove(name);
    }
    command.cwd(remote::home());
    let mut child = match pair.slave.spawn_command(command) {
        Ok(child) => child,
        Err(error) => {
            out.send(Output::Closed(Some(format!("Could not start {shell}: {error}"))));
            return None;
        },
    };
    drop(pair.slave);
    let killer = child.clone_killer();
    let master = pair.master;
    let (mut reader, mut writer) = match (master.try_clone_reader(), master.take_writer()) {
        (Ok(reader), Ok(writer)) => (reader, writer),
        _ => {
            let _ = child.kill();
            out.send(Output::Closed(Some("Could not connect to the terminal device.".into())));
            return None;
        },
    };
    out.send(Output::Connected);
    let reader_out = out.clone();
    let _ = std::thread::Builder::new().name("mimir-pty-read".into()).spawn(move || {
        let mut buffer = vec![0u8; 16384];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => reader_out.send(Output::Data(buffer[..count].to_vec())),
            }
        }
        let status = child.wait().ok();
        let message = match status {
            Some(status) if !status.success() => Some(format!("The shell exited with code {}.", status.exit_code())),
            _ => None,
        };
        reader_out.send(Output::Closed(message));
    });
    let _ = std::thread::Builder::new().name("mimir-pty-write".into()).spawn(move || {
        while let Some(message) = input.blocking_recv() {
            match message {
                Input::Bytes(bytes) => {
                    if writer.write_all(&bytes).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                },
                Input::Resize(size) => {
                    let _ = master.resize(pty_size(size));
                },
            }
        }
    });
    Some(killer)
}
