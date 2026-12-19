// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;

use rand::Rng;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const COOKIE_NAME: &[u8] = b"MIT-MAGIC-COOKIE-1";

#[derive(Clone, Debug)]
pub enum Socket {
    Unix(PathBuf),
    Tcp(String, u16),
}

#[derive(Clone, Debug)]
pub struct Display {
    pub socket: Socket,
    pub screen: u32,
    pub cookie: Option<Vec<u8>>,
    pub fake: Vec<u8>,
}

impl Display {
    pub fn fake_hex(&self) -> String {
        self.fake.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

pub fn local() -> Result<Display, String> {
    let text = std::env::var("DISPLAY").ok().filter(|display| !display.trim().is_empty()).ok_or("X11 forwarding needs an X display, and DISPLAY is not set. On Wayland, XWayland provides one.")?;
    parse(&text)
}

pub fn parse(text: &str) -> Result<Display, String> {
    let text = text.trim();
    let (host, rest) = text.rsplit_once(':').ok_or_else(|| format!("Mimir does not understand DISPLAY={text}."))?;
    let (number, screen) = match rest.split_once('.') {
        Some((number, screen)) => (number, screen.parse().unwrap_or(0)),
        None => (rest, 0),
    };
    let value: u16 = number.parse().map_err(|_| format!("Mimir does not understand DISPLAY={text}."))?;
    let socket = if host.starts_with('/') {
        Socket::Unix(PathBuf::from(host))
    } else if host.is_empty() || host == "unix" {
        Socket::Unix(PathBuf::from(format!("/tmp/.X11-unix/X{value}")))
    } else {
        Socket::Tcp(host.trim_start_matches('[').trim_end_matches(']').to_string(), 6000 + value)
    };
    let mut fake = vec![0u8; 16];
    rand::rng().fill_bytes(&mut fake);
    Ok(Display { socket, screen, cookie: cookie(&value.to_string()), fake })
}

fn authority() -> Option<PathBuf> {
    std::env::var_os("XAUTHORITY").filter(|path| !path.is_empty()).map(PathBuf::from).or_else(|| Some(crate::remote::home().join(".Xauthority")))
}

fn cookie(number: &str) -> Option<Vec<u8>> {
    let data = std::fs::read(authority()?).ok()?;
    let mut position = 0usize;
    let take = |position: &mut usize| -> Option<Vec<u8>> {
        let length = u16::from_be_bytes([*data.get(*position)?, *data.get(*position + 1)?]) as usize;
        let start = *position + 2;
        let value = data.get(start..start + length)?.to_vec();
        *position = start + length;
        Some(value)
    };
    let mut fallback = None;
    while position + 2 <= data.len() {
        let family = u16::from_be_bytes([data[position], data[position + 1]]);
        position += 2;
        let _address = take(&mut position)?;
        let found_number = take(&mut position)?;
        let name = take(&mut position)?;
        let value = take(&mut position)?;
        if name != COOKIE_NAME {
            continue;
        }
        if found_number == number.as_bytes() {
            if family == 256 || family == 65535 {
                return Some(value);
            }
            fallback = Some(value);
        } else if found_number.is_empty() && fallback.is_none() {
            fallback = Some(value);
        }
    }
    fallback
}

fn pad(length: usize) -> usize {
    (4 - length % 4) % 4
}

async fn setup<C: AsyncRead + Unpin>(channel: &mut C, display: &Display) -> Option<Vec<u8>> {
    let mut head = [0u8; 12];
    channel.read_exact(&mut head).await.ok()?;
    let big = match head[0] {
        b'B' => true,
        b'l' => false,
        _ => return None,
    };
    let read16 = |bytes: [u8; 2]| if big { u16::from_be_bytes(bytes) } else { u16::from_le_bytes(bytes) };
    let name_length = read16([head[6], head[7]]) as usize;
    let data_length = read16([head[8], head[9]]) as usize;
    let mut name = vec![0u8; name_length + pad(name_length)];
    channel.read_exact(&mut name).await.ok()?;
    let mut data = vec![0u8; data_length + pad(data_length)];
    channel.read_exact(&mut data).await.ok()?;
    if &name[..name_length] != COOKIE_NAME || data[..data_length] != display.fake[..] {
        return None;
    }
    let write16 = |value: u16| if big { value.to_be_bytes() } else { value.to_le_bytes() };
    let mut out = head[..6].to_vec();
    match &display.cookie {
        Some(cookie) => {
            out.extend_from_slice(&write16(COOKIE_NAME.len() as u16));
            out.extend_from_slice(&write16(cookie.len() as u16));
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(COOKIE_NAME);
            out.extend(std::iter::repeat_n(0u8, pad(COOKIE_NAME.len())));
            out.extend_from_slice(cookie);
            out.extend(std::iter::repeat_n(0u8, pad(cookie.len())));
        },
        None => {
            out.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        },
    }
    Some(out)
}

async fn pipe<A, B>(mut first: A, mut second: B)
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let _ = tokio::io::copy_bidirectional(&mut first, &mut second).await;
}

pub async fn relay<C>(display: Display, mut channel: C)
where
    C: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Some(hello) = setup(&mut channel, &display).await else {
        let _ = channel.shutdown().await;
        return;
    };
    match &display.socket {
        #[cfg(unix)]
        Socket::Unix(path) => {
            if let Ok(mut local) = tokio::net::UnixStream::connect(path).await {
                if local.write_all(&hello).await.is_ok() {
                    pipe(local, channel).await;
                }
            }
        },
        #[cfg(not(unix))]
        Socket::Unix(_) => {},
        Socket::Tcp(host, port) => {
            if let Ok(mut local) = tokio::net::TcpStream::connect((host.as_str(), *port)).await {
                if local.write_all(&hello).await.is_ok() {
                    pipe(local, channel).await;
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_displays() {
        let display = parse(":1.0").unwrap();
        assert!(matches!(display.socket, Socket::Unix(ref path) if path == &PathBuf::from("/tmp/.X11-unix/X1")));
        assert_eq!(display.fake.len(), 16);
        let display = parse("localhost:10.2").unwrap();
        assert!(matches!(display.socket, Socket::Tcp(ref host, 6010) if host == "localhost"));
        assert_eq!(display.screen, 2);
        assert!(parse("nonsense").is_err());
    }
}
