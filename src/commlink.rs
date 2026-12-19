// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::remote::{Flow, Parity, Profile, Protocol};
use crate::telnet::{self, IAC, NOP, OptionState, Telnet};
use crate::termio::{Input, Out, Output, Size};

pub const MAX_PORTS: usize = 32;

pub enum Control {
    Rts(bool),
    Dtr(bool),
    Break(bool),
    PacketTimeout(u64),
    TelnetCommand(u8),
    TelnetOption { local: bool, option: u8, enable: bool },
    KeepAlive(u64),
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Pins {
    pub cts: Option<bool>,
    pub dsr: Option<bool>,
    pub ri: Option<bool>,
    pub cd: Option<bool>,
}

pub enum Event {
    Rx(Vec<u8>, Instant),
    Tx(Vec<u8>, Instant),
    Pins(Pins),
    Slot(usize),
    Note(String),
    Telnet { options: Vec<(u8, OptionState)>, notes: Vec<String>, remote_echo: bool },
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Setup {
    pub telnet: telnet::Config,
    pub packet_timeout: u64,
    pub keepalive: u64,
}

static SLOTS: Mutex<[bool; MAX_PORTS]> = Mutex::new([false; MAX_PORTS]);

struct Slot(usize);

impl Slot {
    fn take() -> Option<Slot> {
        let mut slots = SLOTS.lock().ok()?;
        let index = slots.iter().position(|used| !used)?;
        slots[index] = true;
        Some(Slot(index))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut slots) = SLOTS.lock() {
            slots[self.0] = false;
        }
    }
}

pub fn open_ports() -> usize {
    SLOTS.lock().map(|slots| slots.iter().filter(|used| **used).count()).unwrap_or(0)
}

fn comm(out: &Out, event: Event) {
    out.send(Output::Comm(event));
}

fn report(telnet: &mut Telnet, out: &Out) {
    let notes = std::mem::take(&mut telnet.notes);
    comm(out, Event::Telnet { options: telnet.options(), notes, remote_echo: telnet.remote_echoes() });
}

pub async fn run_tcp(profile: Profile, size: Size, setup: Setup, mut input: UnboundedReceiver<Input>, mut control: UnboundedReceiver<Control>, out: Out) {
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
    let mut telnet = Telnet::with_config(size.cols, size.rows, &setup.telnet);
    if telnet_mode {
        let hello = telnet.start();
        if writer.write_all(&hello).await.is_err() {
            out.send(Output::Closed(Some("The connection closed right away.".into())));
            return;
        }
        report(&mut telnet, &out);
    }
    out.send(Output::Connected);
    let mut keepalive = setup.keepalive;
    let mut next_keepalive = (keepalive > 0).then(|| tokio::time::Instant::now() + Duration::from_secs(keepalive));
    let mut buffer = vec![0u8; 16384];
    let result: Result<(), String> = loop {
        let wake = next_keepalive.unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_secs(3600));
        tokio::select! {
            read = reader.read(&mut buffer) => match read {
                Ok(0) => break Ok(()),
                Ok(count) => {
                    let now = Instant::now();
                    if telnet_mode {
                        let mut data = Vec::new();
                        let mut reply = Vec::new();
                        telnet.receive(&buffer[..count], &mut data, &mut reply);
                        if !reply.is_empty() && writer.write_all(&reply).await.is_err() {
                            break Ok(());
                        }
                        if !telnet.notes.is_empty() {
                            report(&mut telnet, &out);
                        }
                        if !data.is_empty() {
                            comm(&out, Event::Rx(data, now));
                        }
                    } else {
                        comm(&out, Event::Rx(buffer[..count].to_vec(), now));
                    }
                },
                Err(error) => break Err(error.to_string()),
            },
            message = input.recv() => match message {
                Some(Input::Bytes(bytes)) => {
                    if bytes.is_empty() {
                        continue;
                    }
                    let wire = if telnet_mode { telnet.encode(&bytes) } else { bytes.clone() };
                    if let Err(error) = writer.write_all(&wire).await {
                        break Err(error.to_string());
                    }
                    comm(&out, Event::Tx(bytes, Instant::now()));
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
            Some(message) = control.recv() => {
                let wire = match message {
                    Control::TelnetCommand(command) if telnet_mode => telnet.command(command),
                    Control::TelnetOption { local, option, enable } if telnet_mode => telnet.request(local, option, enable),
                    Control::KeepAlive(seconds) => {
                        keepalive = seconds;
                        next_keepalive = (keepalive > 0).then(|| tokio::time::Instant::now() + Duration::from_secs(keepalive));
                        Vec::new()
                    },
                    _ => Vec::new(),
                };
                if !wire.is_empty() {
                    if let Err(error) = writer.write_all(&wire).await {
                        break Err(error.to_string());
                    }
                }
                if telnet_mode {
                    report(&mut telnet, &out);
                }
            },
            _ = tokio::time::sleep_until(wake), if next_keepalive.is_some() => {
                next_keepalive = Some(tokio::time::Instant::now() + Duration::from_secs(keepalive.max(1)));
                if telnet_mode {
                    if writer.write_all(&[IAC, NOP]).await.is_err() {
                        break Ok(());
                    }
                    telnet.notes.push("Sent keep-alive (IAC NOP)".into());
                    report(&mut telnet, &out);
                }
            },
        }
    };
    out.send(Output::Closed(result.err()));
}

fn read_pins(port: &mut Box<dyn serialport::SerialPort>) -> Pins {
    Pins { cts: port.read_clear_to_send().ok(), dsr: port.read_data_set_ready().ok(), ri: port.read_ring_indicator().ok(), cd: port.read_carrier_detect().ok() }
}

pub fn run_serial(profile: Profile, setup: Setup, mut input: UnboundedReceiver<Input>, mut control: UnboundedReceiver<Control>, out: Out, stop: Arc<AtomicBool>) {
    let Some(slot) = Slot::take() else {
        out.send(Output::Closed(Some(format!("At most {MAX_PORTS} serial ports can be open at once. Close one first."))));
        return;
    };
    let slot = Arc::new(slot);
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
    comm(&out, Event::Slot(slot.0));
    out.send(Output::Connected);
    let timeout = Arc::new(AtomicU64::new(setup.packet_timeout));
    let reader_out = out.clone();
    let reader_stop = stop.clone();
    let reader_timeout = timeout.clone();
    let reader_slot = slot.clone();
    let _ = std::thread::Builder::new().name("mimir-serial-read".into()).spawn(move || {
        let _slot = reader_slot;
        let mut buffer = vec![0u8; 4096];
        let mut packet: Vec<u8> = Vec::new();
        let mut first = Instant::now();
        let mut last = Instant::now();
        let mut pins = read_pins(&mut port);
        comm(&reader_out, Event::Pins(pins));
        let mut pins_checked = Instant::now();
        let mut current = Duration::from_millis(50);
        loop {
            if reader_stop.load(Ordering::SeqCst) {
                return;
            }
            let gap = reader_timeout.load(Ordering::SeqCst);
            let wanted = if gap == 0 || packet.is_empty() { Duration::from_millis(50) } else { Duration::from_millis(gap.clamp(1, 50)) };
            if wanted != current {
                let _ = port.set_timeout(wanted);
                current = wanted;
            }
            match port.read(&mut buffer) {
                Ok(0) => {},
                Ok(count) => {
                    let now = Instant::now();
                    if gap == 0 {
                        comm(&reader_out, Event::Rx(buffer[..count].to_vec(), now));
                    } else {
                        if packet.is_empty() {
                            first = now;
                        }
                        packet.extend_from_slice(&buffer[..count]);
                        last = now;
                        if packet.len() >= 65536 {
                            comm(&reader_out, Event::Rx(std::mem::take(&mut packet), first));
                        }
                    }
                },
                Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {},
                Err(error) => {
                    if !packet.is_empty() {
                        comm(&reader_out, Event::Rx(std::mem::take(&mut packet), first));
                    }
                    if !reader_stop.swap(true, Ordering::SeqCst) {
                        reader_out.send(Output::Closed(Some(format!("The serial port stopped working: {error}"))));
                    }
                    return;
                },
            }
            if !packet.is_empty() && (gap == 0 || last.elapsed() >= Duration::from_millis(gap)) {
                comm(&reader_out, Event::Rx(std::mem::take(&mut packet), first));
            }
            if pins_checked.elapsed() >= Duration::from_millis(100) {
                pins_checked = Instant::now();
                let now = read_pins(&mut port);
                if now != pins {
                    pins = now;
                    comm(&reader_out, Event::Pins(pins));
                }
            }
        }
    });
    let _ = std::thread::Builder::new().name("mimir-serial-write".into()).spawn(move || {
        let _slot = slot;
        while let Some(message) = input.blocking_recv() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            while let Ok(command) = control.try_recv() {
                let result = match command {
                    Control::Rts(on) => writer.write_request_to_send(on),
                    Control::Dtr(on) => writer.write_data_terminal_ready(on),
                    Control::Break(true) => writer.set_break(),
                    Control::Break(false) => writer.clear_break(),
                    Control::PacketTimeout(millis) => {
                        timeout.store(millis, Ordering::SeqCst);
                        Ok(())
                    },
                    _ => Ok(()),
                };
                if let Err(error) = result {
                    comm(&out, Event::Note(format!("The port refused the change: {error}")));
                }
            }
            if let Input::Bytes(bytes) = message {
                if bytes.is_empty() {
                    continue;
                }
                if let Err(error) = writer.write_all(&bytes) {
                    if !stop.swap(true, Ordering::SeqCst) {
                        out.send(Output::Closed(Some(format!("Could not write to the serial port: {error}"))));
                    }
                    return;
                }
                comm(&out, Event::Tx(bytes, Instant::now()));
            }
        }
        stop.store(true, Ordering::SeqCst);
    });
}
