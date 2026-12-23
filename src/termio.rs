// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use russh::ChannelMsg;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::remote::{self, Ask, Asker, Profile, Protocol, Question};
use crate::ssh;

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
    Comm(crate::commlink::Event),
}

#[derive(Clone)]
pub struct Out(mpsc::Sender<Output>);

impl Out {
    pub fn send(&self, output: Output) {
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
    control: Option<UnboundedSender<crate::commlink::Control>>,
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

    pub fn control(&self, command: crate::commlink::Control) {
        if let Some(control) = self.control.as_ref() {
            let _ = control.send(command);
            let _ = self.input.send(Input::Bytes(Vec::new()));
        }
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
        Protocol::Telnet | Protocol::Raw | Protocol::Serial => return start_comm(&profile, size, crate::commlink::Setup::default()),
        Protocol::Local => killer = run_local(size, input_rx, out),
        Protocol::Ftp | Protocol::Ftps => out.send(Output::Closed(Some("FTP is a file transfer protocol. Open it in a File Transfer tab.".into()))),
        Protocol::Vnc | Protocol::Rdp => out.send(Output::Closed(Some("This is a remote desktop. Open it with Tools > Remote Desktop.".into()))),
    }
    Link { input, output, stop, killer, control: None, ssh: ssh_state }
}

pub fn start_comm(profile: &Profile, size: Size, setup: crate::commlink::Setup) -> Link {
    let (input, input_rx) = unbounded_channel();
    let (control, control_rx) = unbounded_channel();
    let (output_tx, output) = mpsc::channel();
    let out = Out(output_tx);
    let stop = Arc::new(AtomicBool::new(false));
    let profile = profile.clone();
    if profile.protocol == Protocol::Serial {
        crate::commlink::run_serial(profile, setup, input_rx, control_rx, out, stop.clone());
    } else {
        remote::runtime().spawn(crate::commlink::run_tcp(profile, size, setup, input_rx, control_rx, out));
    }
    Link { input, output, stop, killer: None, control: Some(control), ssh: None }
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
