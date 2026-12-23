// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::time::Duration;

use des::cipher::{BlockCipherEncrypt, KeyInit};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;

use crate::desktop::{Command, Input, Note, Sink, Start};
use crate::remote::Ask;

const RAW: i32 = 0;
const COPY_RECT: i32 = 1;
const TIGHT: i32 = 7;
const ZRLE: i32 = 16;
const DESKTOP_SIZE: i32 = -223;
const LAST_RECT: i32 = -224;
const EXTENDED_DESKTOP_SIZE: i32 = -308;

enum Failure {
    Auth(String),
    Other(String),
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Failure::Other(match error.kind() {
            std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe => "The remote computer closed the connection.".into(),
            std::io::ErrorKind::TimedOut => "The remote computer stopped answering.".into(),
            _ => format!("The connection failed: {error}"),
        })
    }
}

impl From<String> for Failure {
    fn from(text: String) -> Self {
        Failure::Other(text)
    }
}

pub async fn run(start: Start) {
    let Start { profile, password, sink, mut commands, screen } = start;
    let host = crate::sitecfg::clean_host(&profile.host);
    let port = profile.port;
    let mut typed = password.filter(|password| !password.is_empty());
    let mut from_keyring = false;
    if typed.is_none() {
        typed = crate::desktop::saved_password(&profile);
        from_keyring = typed.is_some();
    }
    let mut attempts = 0;
    let result = loop {
        sink.status(format!("Connecting to {host}..."));
        let stream = match crate::desktop::open_tcp(&host, port).await {
            Ok(stream) => stream,
            Err(error) => break Err(error),
        };
        match handshake(stream, &host, &sink, &mut typed).await {
            Ok(session) => {
                if let Some(password) = typed.as_deref() {
                    if !from_keyring {
                        crate::desktop::keep_password(&profile, password);
                    }
                    sink.send(Note::Accepted(None, password.to_string()));
                }
                break session.run(&sink, &mut commands, &screen).await;
            },
            Err(Failure::Auth(reason)) => {
                attempts += 1;
                from_keyring = false;
                if attempts >= 3 {
                    break Err(format!("The password was not accepted. {reason}"));
                }
                match sink.ask(Ask::Secret { title: "Wrong password".into(), prompt: format!("{host} did not accept the password ({reason}). Type it again."), echo: false }).await {
                    Some(password) => typed = Some(password),
                    None => break Err("Sign-in was cancelled.".into()),
                }
            },
            Err(Failure::Other(error)) => break Err(error),
        }
    };
    sink.send(Note::Closed(result.err()));
}

struct Session {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    width: usize,
    height: usize,
    name: String,
}

async fn read_string(reader: &mut (impl AsyncReadExt + Unpin)) -> Result<String, Failure> {
    let length = reader.read_u32().await? as usize;
    if length > 1 << 20 {
        return Err(Failure::Other("The server sent a damaged message.".into()));
    }
    let mut text = vec![0; length];
    reader.read_exact(&mut text).await?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

fn vnc_response(password: &str, challenge: &[u8; 16]) -> [u8; 16] {
    let mut key = [0u8; 8];
    for (slot, byte) in key.iter_mut().zip(password.bytes()) {
        *slot = byte.reverse_bits();
    }
    let cipher = des::Des::new_from_slice(&key).expect("an eight byte key");
    let mut out = [0u8; 16];
    for half in 0..2 {
        let mut block: des::cipher::Block<des::Des> = Default::default();
        block.copy_from_slice(&challenge[half * 8..half * 8 + 8]);
        cipher.encrypt_block(&mut block);
        out[half * 8..half * 8 + 8].copy_from_slice(&block);
    }
    out
}

async fn handshake(stream: tokio::net::TcpStream, host: &str, sink: &Sink, password: &mut Option<String>) -> Result<Session, Failure> {
    let (read, mut writer) = stream.into_split();
    let mut reader = BufReader::with_capacity(1 << 16, read);
    let mut version = [0u8; 12];
    match tokio::time::timeout(Duration::from_secs(15), reader.read_exact(&mut version)).await {
        Ok(result) => {
            result.map_err(|_| Failure::Other(format!("{host} closed the connection before it said hello. It may not be a VNC server.")))?;
        },
        Err(_) => return Err(Failure::Other(format!("{host} did not answer like a VNC server."))),
    }
    if &version[..4] != b"RFB " {
        return Err(Failure::Other(format!("{host} is not a VNC server (it answered with something else).")));
    }
    let major: u32 = std::str::from_utf8(&version[4..7]).ok().and_then(|text| text.parse().ok()).unwrap_or(3);
    let minor: u32 = std::str::from_utf8(&version[8..11]).ok().and_then(|text| text.parse().ok()).unwrap_or(3);
    let minor = if major > 3 { 8 } else if minor >= 8 { 8 } else if minor >= 7 { 7 } else { 3 };
    writer.write_all(format!("RFB 003.{minor:03}\n").as_bytes()).await?;
    let chosen = if minor == 3 {
        let kind = reader.read_u32().await?;
        if kind == 0 {
            let reason = read_string(&mut reader).await?;
            return Err(Failure::Other(format!("{host} refused the connection: {reason}")));
        }
        kind as u8
    } else {
        let count = reader.read_u8().await?;
        if count == 0 {
            let reason = read_string(&mut reader).await?;
            return Err(Failure::Other(format!("{host} refused the connection: {reason}")));
        }
        let mut kinds = vec![0u8; count as usize];
        reader.read_exact(&mut kinds).await?;
        let chosen = if kinds.contains(&1) {
            1
        } else if kinds.contains(&2) {
            2
        } else {
            return Err(Failure::Other(format!(
                "{host} asks for a sign-in method Mimir does not support (security types {}). Turn on plain VNC password sign-in on the server.",
                kinds.iter().map(|kind| kind.to_string()).collect::<Vec<_>>().join(", ")
            )));
        };
        writer.write_u8(chosen).await?;
        chosen
    };
    if chosen == 2 {
        let mut challenge = [0u8; 16];
        reader.read_exact(&mut challenge).await?;
        if password.is_none() {
            sink.status("Waiting for the password...");
            match sink.ask(Ask::Secret { title: "VNC password".into(), prompt: format!("{host} needs a password."), echo: false }).await {
                Some(typed) => *password = Some(typed),
                None => return Err(Failure::Other("Sign-in was cancelled.".into())),
            }
        }
        sink.status("Signing in...");
        let response = vnc_response(password.as_deref().unwrap_or_default(), &challenge);
        writer.write_all(&response).await?;
    } else if chosen != 1 {
        return Err(Failure::Other(format!("{host} asks for a sign-in method Mimir does not support.")));
    }
    if chosen == 2 || minor == 8 {
        let result = reader.read_u32().await.map_err(|_| Failure::Auth("the server closed the connection".into()))?;
        if result != 0 {
            let reason = if minor == 8 { read_string(&mut reader).await.unwrap_or_default() } else { String::new() };
            let reason = if reason.trim().is_empty() { "the server said no".to_string() } else { reason.trim().to_string() };
            if chosen == 2 {
                return Err(Failure::Auth(reason));
            }
            return Err(Failure::Other(format!("{host} refused the connection: {reason}")));
        }
    }
    writer.write_u8(1).await?;
    let width = reader.read_u16().await? as usize;
    let height = reader.read_u16().await? as usize;
    let mut format = [0u8; 16];
    reader.read_exact(&mut format).await?;
    let name = read_string(&mut reader).await?;
    let mut pixel_format = vec![0u8, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0];
    writer.write_all(&pixel_format).await?;
    pixel_format.clear();
    let encodings = [TIGHT, ZRLE, COPY_RECT, RAW, DESKTOP_SIZE, EXTENDED_DESKTOP_SIZE, LAST_RECT, -26, -254];
    let mut message = vec![2u8, 0];
    message.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
    for encoding in encodings {
        message.extend_from_slice(&encoding.to_be_bytes());
    }
    writer.write_all(&message).await?;
    Ok(Session { reader, writer, width, height, name })
}

fn update_request(incremental: bool, width: usize, height: usize) -> Vec<u8> {
    let mut message = vec![3u8, u8::from(incremental), 0, 0, 0, 0];
    message.extend_from_slice(&(width as u16).to_be_bytes());
    message.extend_from_slice(&(height as u16).to_be_bytes());
    message
}

enum Internal {
    Request(bool, usize, usize),
}

fn encode_input(input: &[Input], buttons: &mut u8, position: &mut (u16, u16), out: &mut Vec<u8>) {
    let pointer = |out: &mut Vec<u8>, mask: u8, (x, y): (u16, u16)| {
        out.push(5);
        out.push(mask);
        out.extend_from_slice(&x.to_be_bytes());
        out.extend_from_slice(&y.to_be_bytes());
    };
    let key = |out: &mut Vec<u8>, keysym: u32, down: bool| {
        out.extend_from_slice(&[4, u8::from(down), 0, 0]);
        out.extend_from_slice(&keysym.to_be_bytes());
    };
    for event in input {
        match *event {
            Input::Move(x, y) => {
                *position = (x, y);
                pointer(out, *buttons, *position);
            },
            Input::Button(index, down) => {
                let bit = match index {
                    0 => 1,
                    1 => 2,
                    _ => 4,
                };
                if down {
                    *buttons |= bit;
                } else {
                    *buttons &= !bit;
                }
                pointer(out, *buttons, *position);
            },
            Input::Wheel(vertical, horizontal) => {
                for (amount, up, down) in [(vertical, 8u8, 16u8), (horizontal, 32u8, 64u8)] {
                    let bit = if amount > 0 { up } else { down };
                    for _ in 0..amount.unsigned_abs().min(20) {
                        pointer(out, *buttons | bit, *position);
                        pointer(out, *buttons, *position);
                    }
                }
            },
            Input::Key { keysym, down, .. } => key(out, keysym, down),
            Input::Text(c) => {
                let keysym = crate::desktop::char_keysym(c);
                key(out, keysym, true);
                key(out, keysym, false);
            },
        }
    }
}

fn cut_text(text: &str) -> Vec<u8> {
    let latin: Vec<u8> = text.replace("\r\n", "\n").chars().map(|c| if (c as u32) < 256 { c as u32 as u8 } else { b'?' }).collect();
    let mut out = vec![6u8, 0, 0, 0];
    out.extend_from_slice(&(latin.len() as u32).to_be_bytes());
    out.extend_from_slice(&latin);
    out
}

impl Session {
    async fn run(self, sink: &Sink, commands: &mut mpsc::UnboundedReceiver<Command>, screen: &crate::desktop::Shared) -> Result<(), String> {
        let Session { mut reader, mut writer, width, height, name } = self;
        let (internal_tx, mut internal) = mpsc::unbounded_channel::<Internal>();
        let shared = screen.clone();
        let decode_sink = sink.clone();
        let mut decoder = tokio::spawn(async move {
            let mut decoder = Decoder::new(width, height);
            if let Ok(mut screen) = shared.lock() {
                screen.reset(width, height, &decoder.pixels);
            }
            let _ = internal_tx.send(Internal::Request(false, width, height));
            loop {
                let kind = reader.read_u8().await?;
                match kind {
                    0 => {
                        let changed = decoder.update(&mut reader).await?;
                        if let Ok(mut screen) = shared.lock() {
                            if changed.resized {
                                screen.reset(decoder.width, decoder.height, &decoder.pixels);
                            } else {
                                for [x, y, w, h] in changed.rects {
                                    screen.copy_rect(&decoder.pixels, decoder.width * 4, x, y, w, h);
                                }
                            }
                        }
                        crate::remote::wake();
                        let _ = internal_tx.send(Internal::Request(!changed.resized, decoder.width, decoder.height));
                    },
                    1 => {
                        let mut head = [0u8; 5];
                        reader.read_exact(&mut head).await?;
                        let count = u16::from_be_bytes([head[3], head[4]]) as usize;
                        let mut skip = vec![0u8; count * 6];
                        reader.read_exact(&mut skip).await?;
                    },
                    2 => {},
                    3 => {
                        let mut pad = [0u8; 3];
                        reader.read_exact(&mut pad).await?;
                        let length = reader.read_i32().await?;
                        let size = length.unsigned_abs() as usize;
                        if size > 16 << 20 {
                            return Err(Failure::Other("The server sent a clipboard too large to take.".into()));
                        }
                        let mut text = vec![0u8; size];
                        reader.read_exact(&mut text).await?;
                        if length >= 0 {
                            let text: String = text.iter().map(|byte| *byte as char).collect();
                            decode_sink.send(Note::Clipboard(text));
                        }
                    },
                    other => return Err(Failure::Other(format!("The server sent a message Mimir does not understand ({other})."))),
                }
            }
            #[allow(unreachable_code)]
            Ok::<(), Failure>(())
        });
        sink.send(Note::Resizable(false));
        sink.send(Note::Connected { name: name.trim().to_string() });
        let mut buttons = 0u8;
        let mut position = (0u16, 0u16);
        let mut out = Vec::new();
        let result = loop {
            tokio::select! {
                finished = &mut decoder => {
                    break match finished {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(Failure::Other(error) | Failure::Auth(error))) => Err(error),
                        Err(_) => Err("The remote desktop stopped unexpectedly.".into()),
                    };
                },
                request = internal.recv() => {
                    if let Some(Internal::Request(incremental, w, h)) = request {
                        if writer.write_all(&update_request(incremental, w, h)).await.is_err() {
                            break Err("The remote computer closed the connection.".into());
                        }
                    }
                },
                command = commands.recv() => {
                    out.clear();
                    match command {
                        None | Some(Command::Close) => {
                            decoder.abort();
                            let _ = writer.shutdown().await;
                            break Ok(());
                        },
                        Some(Command::Input(input)) => encode_input(&input, &mut buttons, &mut position, &mut out),
                        Some(Command::Clipboard(text)) => out = cut_text(&text),
                        Some(Command::Resize(..)) => {},
                    }
                    if !out.is_empty() && writer.write_all(&out).await.is_err() {
                        break Err("The remote computer closed the connection.".into());
                    }
                },
            }
        };
        decoder.abort();
        result
    }
}

struct Changed {
    resized: bool,
    rects: Vec<[usize; 4]>,
}

struct Decoder {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    zrle: flate2::Decompress,
    tight: [flate2::Decompress; 4],
    buffer: Vec<u8>,
}

fn inflate(stream: &mut flate2::Decompress, input: &[u8], size: usize) -> Result<Vec<u8>, Failure> {
    let mut output = Vec::with_capacity(size.max(64));
    let mut consumed = 0usize;
    loop {
        let before_in = stream.total_in();
        let before_out = output.len();
        stream
            .decompress_vec(&input[consumed..], &mut output, flate2::FlushDecompress::Sync)
            .map_err(|_| Failure::Other("The server sent damaged compressed data.".into()))?;
        consumed += (stream.total_in() - before_in) as usize;
        let progressed = output.len() > before_out || stream.total_in() > before_in;
        if consumed >= input.len() && output.len() < output.capacity() {
            break;
        }
        if !progressed {
            break;
        }
        if output.len() == output.capacity() {
            output.reserve(size.max(4096));
        }
    }
    Ok(output)
}

impl Decoder {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height * 4],
            zrle: flate2::Decompress::new(true),
            tight: [flate2::Decompress::new(true), flate2::Decompress::new(true), flate2::Decompress::new(true), flate2::Decompress::new(true)],
            buffer: Vec::new(),
        }
    }

    fn resize(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.pixels = vec![0; width * height * 4];
    }

    fn put(&mut self, x: usize, y: usize, w: usize, h: usize, rgb: &[u8], bytes: usize) {
        for row in 0..h {
            let ty = y + row;
            if ty >= self.height {
                break;
            }
            for col in 0..w {
                let tx = x + col;
                if tx >= self.width {
                    break;
                }
                let from = (row * w + col) * bytes;
                let to = (ty * self.width + tx) * 4;
                self.pixels[to] = rgb[from];
                self.pixels[to + 1] = rgb[from + 1];
                self.pixels[to + 2] = rgb[from + 2];
                self.pixels[to + 3] = 255;
            }
        }
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, color: [u8; 3]) {
        for ty in y..(y + h).min(self.height) {
            for tx in x..(x + w).min(self.width) {
                let to = (ty * self.width + tx) * 4;
                self.pixels[to..to + 4].copy_from_slice(&[color[0], color[1], color[2], 255]);
            }
        }
    }

    async fn update(&mut self, reader: &mut BufReader<OwnedReadHalf>) -> Result<Changed, Failure> {
        let _padding = reader.read_u8().await?;
        let count = reader.read_u16().await?;
        let mut changed = Changed { resized: false, rects: Vec::new() };
        for _ in 0..count {
            let x = reader.read_u16().await? as usize;
            let y = reader.read_u16().await? as usize;
            let w = reader.read_u16().await? as usize;
            let h = reader.read_u16().await? as usize;
            let encoding = reader.read_i32().await?;
            match encoding {
                RAW => {
                    let mut data = std::mem::take(&mut self.buffer);
                    data.resize(w * h * 4, 0);
                    reader.read_exact(&mut data).await?;
                    self.put(x, y, w, h, &data, 4);
                    self.buffer = data;
                },
                COPY_RECT => {
                    let sx = reader.read_u16().await? as usize;
                    let sy = reader.read_u16().await? as usize;
                    if sx + w <= self.width && sy + h <= self.height && x + w <= self.width && y + h <= self.height {
                        let mut copy = vec![0u8; w * h * 4];
                        for row in 0..h {
                            let from = ((sy + row) * self.width + sx) * 4;
                            copy[row * w * 4..(row + 1) * w * 4].copy_from_slice(&self.pixels[from..from + w * 4]);
                        }
                        for row in 0..h {
                            let to = ((y + row) * self.width + x) * 4;
                            self.pixels[to..to + w * 4].copy_from_slice(&copy[row * w * 4..(row + 1) * w * 4]);
                        }
                    }
                },
                ZRLE => {
                    let length = reader.read_u32().await? as usize;
                    if length > 64 << 20 {
                        return Err(Failure::Other("The server sent a damaged picture.".into()));
                    }
                    let mut data = vec![0u8; length];
                    reader.read_exact(&mut data).await?;
                    let raw = inflate(&mut self.zrle, &data, w * h * 4 + 4096)?;
                    self.zrle_rect(x, y, w, h, &raw)?;
                },
                TIGHT => self.tight_rect(reader, x, y, w, h).await?,
                DESKTOP_SIZE => {
                    self.resize(w, h);
                    changed.resized = true;
                    continue;
                },
                EXTENDED_DESKTOP_SIZE => {
                    let screens = reader.read_u8().await? as usize;
                    let mut skip = vec![0u8; 3 + screens * 16];
                    reader.read_exact(&mut skip).await?;
                    if y == 0 {
                        if w != self.width || h != self.height {
                            self.resize(w, h);
                            changed.resized = true;
                        }
                    }
                    continue;
                },
                LAST_RECT => break,
                other => return Err(Failure::Other(format!("The server used a picture format Mimir did not ask for ({other})."))),
            }
            changed.rects.push([x, y, w, h]);
        }
        Ok(changed)
    }

    fn zrle_rect(&mut self, x: usize, y: usize, w: usize, h: usize, data: &[u8]) -> Result<(), Failure> {
        let damaged = || Failure::Other("The server sent a damaged ZRLE picture.".into());
        let mut at = 0usize;
        let mut next = |count: usize| -> Result<&[u8], Failure> {
            let slice = data.get(at..at + count).ok_or_else(damaged)?;
            at += count;
            Ok(slice)
        };
        let mut tile = vec![0u8; 64 * 64 * 3];
        for ty in (0..h).step_by(64) {
            for tx in (0..w).step_by(64) {
                let tw = (w - tx).min(64);
                let th = (h - ty).min(64);
                let kind = next(1)?[0];
                let pixels = tw * th;
                match kind {
                    0 => tile[..pixels * 3].copy_from_slice(next(pixels * 3)?),
                    1 => {
                        let color: [u8; 3] = next(3)?.try_into().map_err(|_| damaged())?;
                        for pixel in tile[..pixels * 3].chunks_exact_mut(3) {
                            pixel.copy_from_slice(&color);
                        }
                    },
                    2..=16 => {
                        let size = kind as usize;
                        let palette = next(size * 3)?.to_vec();
                        let bits = match size {
                            2 => 1,
                            3..=4 => 2,
                            _ => 4,
                        };
                        let row_bytes = (tw * bits).div_ceil(8);
                        let packed = next(row_bytes * th)?;
                        for row in 0..th {
                            for col in 0..tw {
                                let bit = col * bits;
                                let byte = packed[row * row_bytes + bit / 8];
                                let index = ((byte >> (8 - bits - bit % 8)) & ((1 << bits) - 1)) as usize;
                                let color = palette.get(index * 3..index * 3 + 3).ok_or_else(damaged)?;
                                tile[(row * tw + col) * 3..(row * tw + col) * 3 + 3].copy_from_slice(color);
                            }
                        }
                    },
                    128 | 130..=255 => {
                        let palette = if kind == 128 { Vec::new() } else { next((kind as usize - 128) * 3)?.to_vec() };
                        let mut filled = 0usize;
                        while filled < pixels {
                            let (color, run) = if kind == 128 {
                                let color: [u8; 3] = next(3)?.try_into().map_err(|_| damaged())?;
                                let mut run = 1usize;
                                loop {
                                    let byte = next(1)?[0];
                                    run += byte as usize;
                                    if byte != 255 {
                                        break;
                                    }
                                }
                                (color, run)
                            } else {
                                let index = next(1)?[0];
                                let mut run = 1usize;
                                if index & 128 != 0 {
                                    loop {
                                        let byte = next(1)?[0];
                                        run += byte as usize;
                                        if byte != 255 {
                                            break;
                                        }
                                    }
                                }
                                let index = (index & 127) as usize;
                                let color: [u8; 3] = palette.get(index * 3..index * 3 + 3).ok_or_else(damaged)?.try_into().map_err(|_| damaged())?;
                                (color, run)
                            };
                            for _ in 0..run.min(pixels - filled) {
                                tile[filled * 3..filled * 3 + 3].copy_from_slice(&color);
                                filled += 1;
                            }
                        }
                    },
                    _ => return Err(damaged()),
                }
                let tile_copy = tile[..pixels * 3].to_vec();
                self.put(x + tx, y + ty, tw, th, &tile_copy, 3);
            }
        }
        Ok(())
    }

    async fn compact_length(reader: &mut BufReader<OwnedReadHalf>) -> Result<usize, Failure> {
        let mut length = 0usize;
        for shift in [0, 7, 14] {
            let byte = reader.read_u8().await? as usize;
            if shift == 14 {
                length |= byte << 14;
                break;
            }
            length |= (byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                break;
            }
        }
        Ok(length)
    }

    async fn tight_rect(&mut self, reader: &mut BufReader<OwnedReadHalf>, x: usize, y: usize, w: usize, h: usize) -> Result<(), Failure> {
        let damaged = || Failure::Other("The server sent a damaged Tight picture.".into());
        let control = reader.read_u8().await?;
        for stream in 0..4 {
            if control & (1 << stream) != 0 {
                self.tight[stream] = flate2::Decompress::new(true);
            }
        }
        let kind = control >> 4;
        if kind == 8 {
            let mut color = [0u8; 3];
            reader.read_exact(&mut color).await?;
            self.fill(x, y, w, h, color);
            return Ok(());
        }
        if kind == 9 {
            let length = Self::compact_length(reader).await?;
            let mut data = vec![0u8; length];
            reader.read_exact(&mut data).await?;
            let image = image::load_from_memory_with_format(&data, image::ImageFormat::Jpeg).map_err(|_| damaged())?.to_rgb8();
            let (iw, ih) = (image.width() as usize, image.height() as usize);
            self.put(x, y, iw.min(w), ih.min(h), &crop(image.as_raw(), iw, w.min(iw), h.min(ih)), 3);
            return Ok(());
        }
        if kind > 7 {
            return Err(damaged());
        }
        let stream = (kind & 3) as usize;
        let filter = if kind & 4 != 0 { reader.read_u8().await? } else { 0 };
        let mut palette = Vec::new();
        let bits_per_pixel_bytes;
        match filter {
            0 | 2 => bits_per_pixel_bytes = 3,
            1 => {
                let colors = reader.read_u8().await? as usize + 1;
                palette = vec![0u8; colors * 3];
                reader.read_exact(&mut palette).await?;
                bits_per_pixel_bytes = 0;
            },
            _ => return Err(damaged()),
        }
        let size = if filter == 1 {
            if palette.len() / 3 == 2 { w.div_ceil(8) * h } else { w * h }
        } else {
            w * h * bits_per_pixel_bytes
        };
        let data = if size < 12 {
            let mut data = vec![0u8; size];
            reader.read_exact(&mut data).await?;
            data
        } else {
            let length = Self::compact_length(reader).await?;
            let mut compressed = vec![0u8; length];
            reader.read_exact(&mut compressed).await?;
            inflate(&mut self.tight[stream], &compressed, size)?
        };
        if data.len() < size {
            return Err(damaged());
        }
        match filter {
            0 => self.put(x, y, w, h, &data, 3),
            2 => {
                let mut rgb = vec![0u8; w * h * 3];
                for row in 0..h {
                    for col in 0..w {
                        for channel in 0..3 {
                            let left = if col > 0 { rgb[(row * w + col - 1) * 3 + channel] as i32 } else { 0 };
                            let up = if row > 0 { rgb[((row - 1) * w + col) * 3 + channel] as i32 } else { 0 };
                            let corner = if row > 0 && col > 0 { rgb[((row - 1) * w + col - 1) * 3 + channel] as i32 } else { 0 };
                            let predicted = (left + up - corner).clamp(0, 255);
                            let index = (row * w + col) * 3 + channel;
                            rgb[index] = (predicted as u8).wrapping_add(data[index]);
                        }
                    }
                }
                self.put(x, y, w, h, &rgb, 3);
            },
            _ => {
                let colors = palette.len() / 3;
                let mut rgb = vec![0u8; w * h * 3];
                for row in 0..h {
                    for col in 0..w {
                        let index = if colors == 2 {
                            let byte = data[row * w.div_ceil(8) + col / 8];
                            ((byte >> (7 - col % 8)) & 1) as usize
                        } else {
                            data[row * w + col] as usize
                        };
                        let color = palette.get(index * 3..index * 3 + 3).ok_or_else(damaged)?;
                        rgb[(row * w + col) * 3..(row * w + col) * 3 + 3].copy_from_slice(color);
                    }
                }
                self.put(x, y, w, h, &rgb, 3);
            },
        }
        Ok(())
    }
}

fn crop(rgb: &[u8], stride_pixels: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 3);
    for row in 0..h {
        out.extend_from_slice(&rgb[row * stride_pixels * 3..row * stride_pixels * 3 + w * 3]);
    }
    out
}
