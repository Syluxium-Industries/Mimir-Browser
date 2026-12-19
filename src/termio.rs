// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use russh::{ChannelMsg, Disconnect};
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
    match profile.protocol {
        Protocol::Ssh | Protocol::Sftp => {
            remote::runtime().spawn(run_ssh(profile, password, size, input_rx, out));
        },
        Protocol::Telnet | Protocol::Raw | Protocol::Serial => return start_comm(&profile, size, crate::commlink::Setup::default()),
        Protocol::Local => killer = run_local(size, input_rx, out),
        Protocol::Ftp | Protocol::Ftps => out.send(Output::Closed(Some("FTP is a file transfer protocol. Open it in a File Transfer tab.".into()))),
    }
    Link { input, output, stop, killer, control: None }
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
    Link { input, output, stop, killer: None, control: Some(control) }
}

async fn run_ssh(profile: Profile, password: Option<String>, size: Size, mut input: UnboundedReceiver<Input>, out: Out) {
    let status_out = out.clone();
    let status = move |text: String| status_out.send(Output::Status(text));
    let handle = match ssh::connect(&profile, password, out.asker(), &status).await {
        Ok(handle) => handle,
        Err(error) => {
            out.send(Output::Closed(Some(error)));
            return;
        },
    };
    let result = ssh_shell(&handle, size, &mut input, &out).await;
    let _ = tokio::time::timeout(Duration::from_millis(500), handle.disconnect(Disconnect::ByApplication, "", "en")).await;
    out.send(Output::Closed(result.err()));
}

async fn ssh_shell(handle: &russh::client::Handle<ssh::Client>, size: Size, input: &mut UnboundedReceiver<Input>, out: &Out) -> Result<(), String> {
    let describe = |error: russh::Error| ssh::describe(&error);
    let mut channel = handle.channel_open_session().await.map_err(describe)?;
    channel
        .request_pty(false, "xterm-256color", size.cols as u32, size.rows as u32, size.width as u32, size.height as u32, &[])
        .await
        .map_err(describe)?;
    channel.set_env(false, "COLORTERM", "truecolor").await.map_err(describe)?;
    channel.request_shell(true).await.map_err(describe)?;
    out.send(Output::Connected);
    loop {
        tokio::select! {
            message = channel.wait() => match message {
                Some(ChannelMsg::Data { data }) => out.send(Output::Data(data.to_vec())),
                Some(ChannelMsg::ExtendedData { data, .. }) => out.send(Output::Data(data.to_vec())),
                Some(ChannelMsg::Close) | None => return Ok(()),
                _ => {},
            },
            message = input.recv() => match message {
                Some(Input::Bytes(bytes)) => channel.data(&bytes[..]).await.map_err(describe)?,
                Some(Input::Resize(size)) => {
                    channel.window_change(size.cols as u32, size.rows as u32, size.width as u32, size.height as u32).await.map_err(describe)?;
                },
                None => {
                    let _ = channel.close().await;
                    return Ok(());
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
