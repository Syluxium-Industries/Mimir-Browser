// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashSet;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, RichText};
use tokio::sync::{mpsc as tmpsc, oneshot};

use crate::remote::{Ask, Form, FormAction, Kind, Profile, Protocol, Question};

pub struct Screen {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    pub dirty: Vec<[usize; 4]>,
    pub resized: bool,
}

impl Screen {
    fn new() -> Self {
        Self { width: 0, height: 0, pixels: Vec::new(), dirty: Vec::new(), resized: false }
    }

    pub fn reset(&mut self, width: usize, height: usize, pixels: &[u8]) {
        self.width = width;
        self.height = height;
        self.pixels.clear();
        self.pixels.extend_from_slice(&pixels[..(width * height * 4).min(pixels.len())]);
        self.pixels.resize(width * height * 4, 255);
        self.dirty.clear();
        self.resized = true;
    }

    pub fn copy_rect(&mut self, source: &[u8], stride: usize, x: usize, y: usize, w: usize, h: usize) {
        if x >= self.width || y >= self.height {
            return;
        }
        let w = w.min(self.width - x);
        let h = h.min(self.height - y);
        if w == 0 || h == 0 {
            return;
        }
        for row in y..y + h {
            let from = row * stride + x * 4;
            let to = (row * self.width + x) * 4;
            if from + w * 4 <= source.len() {
                self.pixels[to..to + w * 4].copy_from_slice(&source[from..from + w * 4]);
            }
        }
        if !self.resized {
            if self.dirty.len() > 96 {
                self.dirty.clear();
                self.dirty.push([0, 0, self.width, self.height]);
            } else {
                self.dirty.push([x, y, w, h]);
            }
        }
    }
}

pub type Shared = Arc<Mutex<Screen>>;

#[derive(Clone, Debug)]
pub enum Input {
    Move(u16, u16),
    Button(u8, bool),
    Wheel(i32, i32),
    Key { scancode: u16, keysym: u32, down: bool },
    Text(char),
}

pub enum Command {
    Input(Vec<Input>),
    Clipboard(String),
    Resize(u32, u32),
    Close,
}

pub enum Note {
    Status(String),
    Connected { name: String },
    Resizable(bool),
    Clipboard(String),
    Accepted(Option<String>, String),
    Ask(Question),
    Closed(Option<String>),
}

#[derive(Clone)]
pub struct Sink(mpsc::Sender<Note>);

impl Sink {
    pub fn send(&self, note: Note) {
        let _ = self.0.send(note);
        crate::remote::wake();
    }

    pub fn status(&self, text: impl Into<String>) {
        self.send(Note::Status(text.into()));
    }

    pub fn ask(&self, ask: Ask) -> impl std::future::Future<Output = Option<String>> + Send + 'static {
        let (reply, answer) = oneshot::channel();
        self.send(Note::Ask(Question::new(ask, reply)));
        async move { answer.await.ok().flatten() }
    }
}

pub struct Link {
    notes: mpsc::Receiver<Note>,
    commands: tmpsc::UnboundedSender<Command>,
    screen: Shared,
}

impl Link {
    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

pub struct Start {
    pub profile: Profile,
    pub password: Option<String>,
    pub sink: Sink,
    pub commands: tmpsc::UnboundedReceiver<Command>,
    pub screen: Shared,
}

fn start(profile: &Profile, password: Option<String>) -> Link {
    let (note_tx, notes) = mpsc::channel();
    let (commands, command_rx) = tmpsc::unbounded_channel();
    let screen: Shared = Arc::new(Mutex::new(Screen::new()));
    let start = Start { profile: profile.clone(), password, sink: Sink(note_tx), commands: command_rx, screen: screen.clone() };
    match profile.protocol {
        Protocol::Rdp => {
            let spawned = std::thread::Builder::new().name("mimir-rdp".into()).spawn(move || match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime.block_on(crate::rdp::run(start)),
                Err(error) => start.sink.send(Note::Closed(Some(format!("Could not start the remote desktop: {error}")))),
            });
            if let Err(error) = spawned {
                eprintln!("mimir: could not start the remote desktop thread: {error}");
            }
        },
        _ => {
            crate::remote::runtime().spawn(crate::vnc::run(start));
        },
    }
    Link { notes, commands, screen }
}

pub fn connect_error(error: &std::io::Error, host: &str, port: u16) -> String {
    match error.kind() {
        std::io::ErrorKind::ConnectionRefused => format!("{host} refused the connection on port {port}. Check that remote desktop sharing is turned on there and that the port is right."),
        std::io::ErrorKind::TimedOut => format!("{host} did not answer on port {port} in time."),
        std::io::ErrorKind::HostUnreachable | std::io::ErrorKind::NetworkUnreachable => format!("{host} can't be reached from this network."),
        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::BrokenPipe => format!("{host} closed the connection."),
        _ => format!("Could not connect to {host}: {error}"),
    }
}

pub async fn open_tcp(host: &str, port: u16) -> Result<tokio::net::TcpStream, String> {
    let lookup = tokio::time::timeout(Duration::from_secs(10), tokio::net::lookup_host((host, port))).await;
    let addresses: Vec<std::net::SocketAddr> = match lookup {
        Ok(Ok(found)) => found.collect(),
        Ok(Err(_)) => return Err(format!("Mimir could not find the computer \u{201c}{host}\u{201d}. Check the name.")),
        Err(_) => return Err(format!("Looking up {host} took too long.")),
    };
    let mut last = None;
    for address in addresses {
        match tokio::time::timeout(Duration::from_secs(12), tokio::net::TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            },
            Ok(Err(error)) => last = Some(connect_error(&error, host, port)),
            Err(_) => last = Some(format!("{host} did not answer on port {port} in time.")),
        }
    }
    Err(last.unwrap_or_else(|| format!("Mimir could not find the computer \u{201c}{host}\u{201d}.")))
}

pub fn saved_password(profile: &Profile) -> Option<String> {
    if crate::instance::private() || !profile.extra.remember {
        return None;
    }
    crate::secrets::load(&crate::secrets::account(profile))
}

pub fn keep_password(profile: &Profile, password: &str) {
    if crate::instance::private() || !profile.extra.remember || password.is_empty() {
        return;
    }
    let _ = crate::secrets::save(&crate::secrets::account(profile), password);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scale {
    Fit,
    Actual,
}

enum Status {
    Setup,
    Connecting(String),
    Connected,
    Closed(Option<String>),
}

const SHIFT: (u16, u32) = (0x2A, 0xFFE1);
const CTRL: (u16, u32) = (0x1D, 0xFFE3);
const ALT: (u16, u32) = (0x38, 0xFFE9);

fn key_codes(key: Key) -> Option<(u16, u32, bool)> {
    let letter = |code: u16, c: char| Some((code, c as u32, true));
    Some(match key {
        Key::Escape => (0x01, 0xFF1B, false),
        Key::Num1 => return letter(0x02, '1'),
        Key::Num2 => return letter(0x03, '2'),
        Key::Num3 => return letter(0x04, '3'),
        Key::Num4 => return letter(0x05, '4'),
        Key::Num5 => return letter(0x06, '5'),
        Key::Num6 => return letter(0x07, '6'),
        Key::Num7 => return letter(0x08, '7'),
        Key::Num8 => return letter(0x09, '8'),
        Key::Num9 => return letter(0x0A, '9'),
        Key::Num0 => return letter(0x0B, '0'),
        Key::Minus => return letter(0x0C, '-'),
        Key::Equals | Key::Plus => return letter(0x0D, '='),
        Key::Backspace => (0x0E, 0xFF08, false),
        Key::Tab => (0x0F, 0xFF09, false),
        Key::Q => return letter(0x10, 'q'),
        Key::W => return letter(0x11, 'w'),
        Key::E => return letter(0x12, 'e'),
        Key::R => return letter(0x13, 'r'),
        Key::T => return letter(0x14, 't'),
        Key::Y => return letter(0x15, 'y'),
        Key::U => return letter(0x16, 'u'),
        Key::I => return letter(0x17, 'i'),
        Key::O => return letter(0x18, 'o'),
        Key::P => return letter(0x19, 'p'),
        Key::OpenBracket | Key::OpenCurlyBracket => return letter(0x1A, '['),
        Key::CloseBracket | Key::CloseCurlyBracket => return letter(0x1B, ']'),
        Key::Enter => (0x1C, 0xFF0D, false),
        Key::A => return letter(0x1E, 'a'),
        Key::S => return letter(0x1F, 's'),
        Key::D => return letter(0x20, 'd'),
        Key::F => return letter(0x21, 'f'),
        Key::G => return letter(0x22, 'g'),
        Key::H => return letter(0x23, 'h'),
        Key::J => return letter(0x24, 'j'),
        Key::K => return letter(0x25, 'k'),
        Key::L => return letter(0x26, 'l'),
        Key::Semicolon | Key::Colon => return letter(0x27, ';'),
        Key::Quote => return letter(0x28, '\''),
        Key::Backtick => return letter(0x29, '`'),
        Key::Backslash | Key::Pipe => return letter(0x2B, '\\'),
        Key::Z => return letter(0x2C, 'z'),
        Key::X => return letter(0x2D, 'x'),
        Key::C => return letter(0x2E, 'c'),
        Key::V => return letter(0x2F, 'v'),
        Key::B => return letter(0x30, 'b'),
        Key::N => return letter(0x31, 'n'),
        Key::M => return letter(0x32, 'm'),
        Key::Comma => return letter(0x33, ','),
        Key::Period => return letter(0x34, '.'),
        Key::Slash | Key::Questionmark => return letter(0x35, '/'),
        Key::Space => (0x39, 0x20, true),
        Key::F1 => (0x3B, 0xFFBE, false),
        Key::F2 => (0x3C, 0xFFBF, false),
        Key::F3 => (0x3D, 0xFFC0, false),
        Key::F4 => (0x3E, 0xFFC1, false),
        Key::F5 => (0x3F, 0xFFC2, false),
        Key::F6 => (0x40, 0xFFC3, false),
        Key::F7 => (0x41, 0xFFC4, false),
        Key::F8 => (0x42, 0xFFC5, false),
        Key::F9 => (0x43, 0xFFC6, false),
        Key::F10 => (0x44, 0xFFC7, false),
        Key::F11 => (0x57, 0xFFC8, false),
        Key::F12 => (0x58, 0xFFC9, false),
        Key::Home => (0xE047, 0xFF50, false),
        Key::ArrowUp => (0xE048, 0xFF52, false),
        Key::PageUp => (0xE049, 0xFF55, false),
        Key::ArrowLeft => (0xE04B, 0xFF51, false),
        Key::ArrowRight => (0xE04D, 0xFF53, false),
        Key::End => (0xE04F, 0xFF57, false),
        Key::ArrowDown => (0xE050, 0xFF54, false),
        Key::PageDown => (0xE051, 0xFF56, false),
        Key::Insert => (0xE052, 0xFF63, false),
        Key::Delete => (0xE053, 0xFFFF, false),
        _ => return None,
    })
}

pub fn char_keysym(c: char) -> u32 {
    let code = c as u32;
    match c {
        '\n' | '\r' => 0xFF0D,
        '\t' => 0xFF09,
        _ if (0x20..0x7F).contains(&code) || (0xA0..0x100).contains(&code) => code,
        _ => 0x0100_0000 | code,
    }
}

fn reserved(key: Key, modifiers: Modifiers) -> bool {
    if key == Key::F11 {
        return true;
    }
    let ctrl = modifiers.ctrl || modifiers.command;
    if !ctrl {
        return false;
    }
    if modifiers.alt {
        return key == Key::T;
    }
    if modifiers.shift {
        return matches!(key, Key::T | Key::N | Key::P | Key::W | Key::X | Key::Tab);
    }
    matches!(key, Key::T | Key::W | Key::N | Key::Q | Key::L | Key::Tab | Key::PageUp | Key::PageDown | Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6 | Key::Num7 | Key::Num8 | Key::Num9)
}

pub struct Desktop {
    pub id: u64,
    form: Form,
    profile: Option<Profile>,
    password: Option<String>,
    link: Option<Link>,
    status: Status,
    question: Option<Question>,
    setup_error: Option<String>,
    texture: Option<egui::TextureHandle>,
    size: [usize; 2],
    name: String,
    scale: Scale,
    resize_remote: bool,
    resizable: bool,
    wanted_size: Option<(u32, u32, Instant)>,
    sent_size: Option<(u32, u32)>,
    grab: bool,
    clipboard: bool,
    pending: Vec<Event>,
    focused: bool,
    focus_request: bool,
    view_id: egui::Id,
    held: HashSet<(u16, u32)>,
    mods: (bool, bool, bool),
    buttons: [bool; 3],
    last_pos: Option<(u16, u16)>,
    wheel: egui::Vec2,
    copy: Option<String>,
    last_clip: Option<String>,
    clip_checked: Option<Instant>,
    view_rect: egui::Rect,
    ever_connected: bool,
}

impl Desktop {
    pub fn new(id: u64, profile: Option<Profile>, password: Option<String>) -> Self {
        let connect_now = profile.is_some();
        let mut desktop = Self {
            id,
            form: Form::of_kind(Kind::Desktop, profile),
            profile: None,
            password: None,
            link: None,
            status: Status::Setup,
            question: None,
            setup_error: None,
            texture: None,
            size: [0, 0],
            name: String::new(),
            scale: Scale::Fit,
            resize_remote: false,
            resizable: false,
            wanted_size: None,
            sent_size: None,
            grab: false,
            clipboard: true,
            pending: Vec::new(),
            focused: false,
            focus_request: true,
            view_id: egui::Id::unique(("mimir-desktop-view", id)),
            held: HashSet::new(),
            mods: (false, false, false),
            buttons: [false; 3],
            last_pos: None,
            wheel: egui::Vec2::ZERO,
            copy: None,
            last_clip: None,
            clip_checked: None,
            view_rect: egui::Rect::NOTHING,
            ever_connected: false,
        };
        if let Some(password) = password {
            desktop.form.password = password;
        }
        if connect_now {
            desktop.connect();
        }
        desktop
    }

    fn connect(&mut self) {
        let profile = self.form.profile.clone();
        let password = Some(std::mem::take(&mut self.form.password)).filter(|password| !password.is_empty()).or_else(|| self.password.clone());
        self.password = password.clone();
        self.question = None;
        self.texture = None;
        self.size = [0, 0];
        self.name.clear();
        self.resizable = false;
        self.sent_size = None;
        self.clipboard = profile.extra.clipboard;
        self.ever_connected = false;
        self.status = Status::Connecting(format!("Connecting to {}...", host_label(&profile)));
        self.link = Some(start(&profile, password));
        self.profile = Some(profile);
        self.focus_request = true;
    }

    fn reconnect(&mut self) {
        if let Some(profile) = self.profile.clone() {
            self.form.profile = profile;
            self.connect();
        }
    }

    fn disconnect(&mut self) {
        self.release_all();
        self.link = None;
        self.question = None;
        self.status = Status::Closed(None);
    }

    pub fn label(&self) -> String {
        match (&self.status, &self.profile) {
            (Status::Setup, _) | (_, None) => "New Remote Desktop".into(),
            (status, Some(profile)) => {
                let base = format!("{} \u{2014} Remote Desktop", host_label(profile));
                match status {
                    Status::Closed(_) => format!("{base} (closed)"),
                    _ => base,
                }
            },
        }
    }

    pub fn address(&self) -> String {
        self.profile.as_ref().map(|profile| {
            let mut copy = profile.clone();
            copy.user.clear();
            copy.address()
        }).unwrap_or_default()
    }

    fn connected(&self) -> bool {
        matches!(self.status, Status::Connected) && self.link.is_some()
    }

    fn send(&self, input: Vec<Input>) {
        if input.is_empty() {
            return;
        }
        if let Some(link) = self.link.as_ref() {
            link.send(Command::Input(input));
        }
    }

    pub fn wants_clipboard(&mut self) -> bool {
        if !self.clipboard || !self.connected() || !self.focused {
            return false;
        }
        if self.clip_checked.is_some_and(|at| at.elapsed() < Duration::from_millis(900)) {
            return false;
        }
        self.clip_checked = Some(Instant::now());
        true
    }

    pub fn local_clipboard(&mut self, text: Option<String>) {
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            return;
        };
        if self.last_clip.as_deref() == Some(text.as_str()) {
            return;
        }
        self.last_clip = Some(text.clone());
        if self.clipboard {
            if let Some(link) = self.link.as_ref() {
                link.send(Command::Clipboard(text));
            }
        }
    }

    pub fn claim_keys(&mut self, ctx: &egui::Context) {
        if !self.connected() || self.question.is_some() || !self.focused || !ctx.memory(|memory| memory.has_focus(self.view_id)) {
            return;
        }
        let grab = self.grab;
        let mut claimed = Vec::new();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let take = match event {
                    Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) => true,
                    Event::Key { key, modifiers, .. } => grab || !reserved(*key, *modifiers),
                    _ => false,
                };
                if take {
                    claimed.push(event.clone());
                }
                !take
            });
        });
        self.pending.extend(claimed);
    }

    fn sync_mods(&mut self, modifiers: Modifiers, out: &mut Vec<Input>) {
        let wanted = (modifiers.shift, modifiers.ctrl || modifiers.command, modifiers.alt);
        for (now, before, (scancode, keysym)) in [(wanted.0, self.mods.0, SHIFT), (wanted.1, self.mods.1, CTRL), (wanted.2, self.mods.2, ALT)] {
            if now != before {
                out.push(Input::Key { scancode, keysym, down: now });
            }
        }
        self.mods = wanted;
    }

    fn release_all(&mut self) {
        let mut out = Vec::new();
        for (scancode, keysym) in std::mem::take(&mut self.held) {
            out.push(Input::Key { scancode, keysym, down: false });
        }
        self.sync_mods(Modifiers::NONE, &mut out);
        for (index, held) in self.buttons.iter_mut().enumerate() {
            if *held {
                out.push(Input::Button(index as u8, false));
                *held = false;
            }
        }
        self.send(out);
    }

    fn rdp(&self) -> bool {
        self.profile.as_ref().is_some_and(|profile| profile.protocol == Protocol::Rdp)
    }

    fn tap(&mut self, key: Key, out: &mut Vec<Input>) {
        if let Some((scancode, keysym, _)) = key_codes(key) {
            out.push(Input::Key { scancode, keysym, down: true });
            out.push(Input::Key { scancode, keysym, down: false });
        }
    }

    fn keyboard(&mut self, events: Vec<Event>, modifiers: Modifiers) -> Vec<Input> {
        let rdp = self.rdp();
        let mut out = Vec::new();
        for event in events {
            match event {
                Event::Key { key, physical_key, pressed, modifiers: at, .. } => {
                    self.sync_mods(at, &mut out);
                    let key = if rdp { physical_key.unwrap_or(key) } else { key };
                    let Some((scancode, keysym, texty)) = key_codes(key) else {
                        continue;
                    };
                    let ctrl = at.ctrl || at.command || at.alt;
                    if !rdp && texty && !ctrl {
                        continue;
                    }
                    if pressed {
                        self.held.insert((scancode, keysym));
                        out.push(Input::Key { scancode, keysym, down: true });
                    } else if self.held.remove(&(scancode, keysym)) {
                        out.push(Input::Key { scancode, keysym, down: false });
                    }
                },
                Event::Text(text) => {
                    if !rdp {
                        for c in text.chars() {
                            out.push(Input::Text(c));
                        }
                    }
                },
                Event::Copy => {
                    self.sync_mods(Modifiers::COMMAND | modifiers, &mut out);
                    self.tap(Key::C, &mut out);
                },
                Event::Cut => {
                    self.sync_mods(Modifiers::COMMAND | modifiers, &mut out);
                    self.tap(Key::X, &mut out);
                },
                Event::Paste(text) => {
                    self.last_clip = None;
                    self.local_clipboard(Some(text));
                    self.sync_mods(Modifiers::COMMAND | modifiers, &mut out);
                    self.tap(Key::V, &mut out);
                },
                _ => {},
            }
        }
        self.sync_mods(modifiers, &mut out);
        out
    }

    fn send_ctrl_alt_del(&mut self) {
        let mut out = Vec::new();
        self.sync_mods(Modifiers::NONE, &mut out);
        for down in [true, false] {
            let order: Vec<(u16, u32)> = if down { vec![CTRL, ALT, (0xE053, 0xFFFF)] } else { vec![(0xE053, 0xFFFF), ALT, CTRL] };
            for (scancode, keysym) in order {
                out.push(Input::Key { scancode, keysym, down });
            }
        }
        self.send(out);
    }

    fn send_super(&mut self) {
        let out = vec![Input::Key { scancode: 0xE05B, keysym: 0xFFEB, down: true }, Input::Key { scancode: 0xE05B, keysym: 0xFFEB, down: false }];
        self.send(out);
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let mut closed = None;
        if let Some(link) = self.link.as_ref() {
            while let Ok(note) = link.notes.try_recv() {
                match note {
                    Note::Status(text) => self.status = Status::Connecting(text),
                    Note::Connected { name } => {
                        self.name = name;
                        self.status = Status::Connected;
                        self.ever_connected = true;
                        self.focus_request = true;
                        self.setup_error = None;
                    },
                    Note::Resizable(yes) => self.resizable = yes,
                    Note::Clipboard(text) => {
                        if self.clipboard && !text.is_empty() {
                            self.last_clip = Some(text.clone());
                            self.copy = Some(text);
                        }
                    },
                    Note::Accepted(user, password) => {
                        if let (Some(user), Some(profile)) = (user, self.profile.as_mut()) {
                            profile.user = user;
                        }
                        self.password = Some(password);
                    },
                    Note::Ask(question) => self.question = Some(question),
                    Note::Closed(error) => closed = Some(error),
                }
            }
        }
        if let Some(error) = closed {
            self.link = None;
            self.question = None;
            self.held.clear();
            self.mods = (false, false, false);
            self.buttons = [false; 3];
            self.status = Status::Closed(error);
        }
        self.upload(ctx);
    }

    fn upload(&mut self, ctx: &egui::Context) {
        let Some(link) = self.link.as_ref() else {
            return;
        };
        let options = egui::TextureOptions { magnification: egui::TextureFilter::Linear, minification: egui::TextureFilter::Linear, ..Default::default() };
        let Ok(mut screen) = link.screen.lock() else {
            return;
        };
        if screen.width == 0 || screen.height == 0 {
            return;
        }
        if screen.resized || self.texture.is_none() || self.size != [screen.width, screen.height] {
            let image = egui::ColorImage::from_rgba_unmultiplied([screen.width, screen.height], &screen.pixels);
            self.size = [screen.width, screen.height];
            match self.texture.as_mut() {
                Some(texture) => texture.set(image, options),
                None => self.texture = Some(ctx.load_texture(format!("mimir-desktop-{}", self.id), image, options)),
            }
            screen.resized = false;
            screen.dirty.clear();
            ctx.request_repaint();
            return;
        }
        if screen.dirty.is_empty() {
            return;
        }
        let dirty = std::mem::take(&mut screen.dirty);
        let width = screen.width;
        let Some(texture) = self.texture.as_mut() else {
            return;
        };
        for [x, y, w, h] in dirty {
            let mut region = Vec::with_capacity(w * h * 4);
            for row in y..y + h {
                let start = (row * width + x) * 4;
                region.extend_from_slice(&screen.pixels[start..start + w * 4]);
            }
            texture.set_partial([x, y], egui::ColorImage::from_rgba_unmultiplied([w, h], &region), options);
        }
        ctx.request_repaint();
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if let Some(text) = self.copy.take() {
            ui.ctx().copy_text(text);
        }
        if matches!(self.status, Status::Setup) {
            let error = self.setup_error.clone();
            if let Some(FormAction::Connect) = self.form.show(ui, error.as_deref()) {
                self.setup_error = None;
                self.connect();
            }
            return;
        }
        let pal = crate::toolstyle::pal(ui);
        self.toolbar(ui, &pal);
        if let Some(question) = self.question.as_mut() {
            let mut done = false;
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                done = question.show(ui);
            });
            if done {
                self.question = None;
                self.focus_request = true;
            }
            return;
        }
        match &self.status {
            Status::Closed(error) => {
                let error = error.clone();
                self.closed_page(ui, &pal, error);
                return;
            },
            Status::Connecting(text) if self.texture.is_none() => {
                let text = text.clone();
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.35);
                    ui.spinner();
                    ui.add_space(8.0);
                    ui.label(RichText::new(text).size(15.0).color(pal.text));
                    ui.add_space(10.0);
                    if ui.button("Cancel").clicked() {
                        self.link = None;
                        self.status = Status::Closed(Some("Connection cancelled.".into()));
                    }
                });
                return;
            },
            _ => {},
        }
        self.view(ui);
        if self.connected() {
            ui.ctx().request_repaint_after(Duration::from_millis(1000));
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, pal: &crate::toolstyle::Pal) {
        let connected = self.connected();
        let mut action = None;
        egui::Panel::top(egui::Id::unique(("mimir-desktop-bar", self.id))).frame(crate::toolstyle::bar_frame(pal)).show(ui, |ui| {
            crate::toolstyle::apply(ui, pal);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let host = self.profile.as_ref().map(host_label).unwrap_or_default();
                let (dot, text) = match &self.status {
                    Status::Connected => (egui::Color32::from_rgb(0x3D, 0xA8, 0x5A), if self.name.is_empty() { host } else { format!("{host}  \u{00b7}  {}", self.name) }),
                    Status::Connecting(_) => (pal.muted, format!("{host}  \u{00b7}  connecting")),
                    _ => (pal.danger, format!("{host}  \u{00b7}  disconnected")),
                };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, dot);
                ui.add(egui::Label::new(RichText::new(text).color(pal.text)).truncate());
                if self.link.is_none() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::toolstyle::primary(ui, pal, "Reconnect").clicked() {
                            action = Some(4);
                        }
                    });
                    return;
                }
                ui.separator();
                if ui.selectable_label(self.scale == Scale::Fit, "Fit to Tab").on_hover_text("Scale the remote screen to fit this tab").clicked() {
                    self.scale = Scale::Fit;
                }
                if ui.selectable_label(self.scale == Scale::Actual, "1:1").on_hover_text("Show the remote screen at its real size, with scroll bars").clicked() {
                    self.scale = Scale::Actual;
                }
                if self.rdp() {
                    let response = ui.add_enabled(connected && self.resizable, egui::Button::selectable(self.resize_remote, "Resize Remote to Tab"));
                    let response = if self.resizable { response.on_hover_text("Change the remote screen size to match this tab") } else { response.on_disabled_hover_text("The remote computer does not allow resizing") };
                    if response.clicked() {
                        self.resize_remote = !self.resize_remote;
                        self.sent_size = None;
                    }
                }
                ui.separator();
                let grab = ui.add_enabled(connected, egui::Button::selectable(self.grab, "Grab Keyboard")).on_hover_text("Send Mimir's own shortcuts, such as Ctrl+W and Ctrl+T, to the remote computer");
                if grab.clicked() {
                    self.grab = !self.grab;
                    self.focus_request = true;
                }
                let clip = ui.add(egui::Button::selectable(self.clipboard, "Share Clipboard")).on_hover_text("Copy and paste text between this computer and the remote one");
                if clip.clicked() {
                    self.clipboard = !self.clipboard;
                    self.last_clip = None;
                }
                ui.menu_button("Send Keys", |ui| {
                    if ui.add_enabled(connected, egui::Button::new("Ctrl+Alt+Del")).clicked() {
                        action = Some(1);
                        ui.close();
                    }
                    if ui.add_enabled(connected, egui::Button::new(if self.rdp() { "Windows Key" } else { "Super Key" })).clicked() {
                        action = Some(2);
                        ui.close();
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Disconnect").clicked() {
                        action = Some(3);
                    }
                });
            });
        });
        match action {
            Some(1) => self.send_ctrl_alt_del(),
            Some(2) => self.send_super(),
            Some(3) => self.disconnect(),
            Some(4) => self.reconnect(),
            _ => {},
        }
    }

    fn closed_page(&mut self, ui: &mut egui::Ui, pal: &crate::toolstyle::Pal, error: Option<String>) {
        let mut action = None;
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.25);
            crate::toolstyle::card_frame(pal).show(ui, |ui| {
                ui.set_max_width(520.0);
                let (title, text, color) = match &error {
                    Some(error) => (if self.ever_connected { "The connection ended" } else { "Could not connect" }, error.clone(), pal.danger),
                    None => ("Disconnected", "The remote desktop session has ended.".to_string(), pal.text),
                };
                ui.label(crate::settingsui::bold(title, 20.0).color(color));
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(text).size(14.0).color(pal.text)).wrap());
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if crate::toolstyle::primary(ui, pal, "Reconnect").clicked() {
                        action = Some(1);
                    }
                    if ui.button("Change Connection...").clicked() {
                        action = Some(2);
                    }
                });
            });
        });
        match action {
            Some(1) => self.reconnect(),
            Some(2) => {
                if let Some(profile) = self.profile.clone() {
                    self.form = Form::of_kind(Kind::Desktop, Some(profile));
                }
                self.status = Status::Setup;
            },
            _ => {},
        }
    }

    fn view(&mut self, ui: &mut egui::Ui) {
        let Some(texture) = self.texture.as_ref().map(|texture| texture.id()) else {
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let [width, height] = self.size;
        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 0.0, egui::Color32::from_gray(24));
        if self.resize_remote && self.resizable && self.connected() {
            let w = (((area.width() * ppp) as u32) & !1).clamp(200, 8192);
            let h = ((area.height() * ppp) as u32).clamp(200, 8192);
            if self.sent_size != Some((w, h)) {
                match self.wanted_size {
                    Some((ww, wh, since)) if ww == w && wh == h => {
                        if since.elapsed() > Duration::from_millis(350) {
                            if let Some(link) = self.link.as_ref() {
                                link.send(Command::Resize(w, h));
                            }
                            self.sent_size = Some((w, h));
                            self.wanted_size = None;
                        } else {
                            ui.ctx().request_repaint_after(Duration::from_millis(120));
                        }
                    },
                    _ => {
                        self.wanted_size = Some((w, h, Instant::now()));
                        ui.ctx().request_repaint_after(Duration::from_millis(120));
                    },
                }
            }
        }
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let (image_rect, response) = match self.scale {
            Scale::Fit => {
                let scale = (area.width() / width as f32).min(area.height() / height as f32).max(0.01);
                let size = egui::vec2(width as f32 * scale, height as f32 * scale);
                let rect = egui::Rect::from_center_size(area.center(), size);
                let response = ui.interact(area, self.view_id, egui::Sense::click_and_drag());
                ui.painter().image(texture, rect, uv, egui::Color32::WHITE);
                ui.allocate_rect(area, egui::Sense::hover());
                (rect, response)
            },
            Scale::Actual => {
                let size = egui::vec2(width as f32 / ppp, height as f32 / ppp);
                let mut result = (egui::Rect::NOTHING, None);
                egui::ScrollArea::both()
                    .id_salt(("mimir-desktop-scroll", self.id))
                    .auto_shrink([false, false])
                    .scroll_source(egui::scroll_area::ScrollSource { mouse_wheel: false, ..egui::scroll_area::ScrollSource::SCROLL_BAR })
                    .show(ui, |ui| {
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        let response = ui.interact(rect, self.view_id, egui::Sense::click_and_drag());
                        ui.painter().image(texture, rect, uv, egui::Color32::WHITE);
                        result = (rect, Some(response));
                    });
                let Some(response) = result.1 else {
                    return;
                };
                (result.0, response)
            },
        };
        self.view_rect = image_rect;
        if self.focus_request && self.question.is_none() {
            response.request_focus();
            self.focus_request = false;
        }
        if response.clicked() || response.drag_started() || response.secondary_clicked() || response.middle_clicked() {
            response.request_focus();
        }
        let focused = response.has_focus();
        if focused != self.focused {
            self.focused = focused;
            if !focused {
                self.release_all();
            }
        }
        if focused {
            ui.memory_mut(|memory| memory.set_focus_lock_filter(self.view_id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        }
        if !self.connected() {
            self.pending.clear();
            return;
        }
        let hovered = response.hovered() || response.dragged() || response.is_pointer_button_down_on();
        let to_remote = |pos: egui::Pos2| -> (u16, u16) {
            let x = ((pos.x - image_rect.min.x) / image_rect.width() * width as f32).clamp(0.0, width as f32 - 1.0);
            let y = ((pos.y - image_rect.min.y) / image_rect.height() * height as f32).clamp(0.0, height as f32 - 1.0);
            (x as u16, y as u16)
        };
        let (events, modifiers) = ui.input(|input| (input.events.clone(), input.modifiers));
        let mut out = Vec::new();
        if focused {
            let pending = std::mem::take(&mut self.pending);
            out.extend(self.keyboard(pending, modifiers));
        } else {
            self.pending.clear();
        }
        let inside = |pos: egui::Pos2| image_rect.contains(pos);
        for event in events {
            match event {
                Event::PointerMoved(pos) => {
                    if (hovered && inside(pos)) || self.buttons.iter().any(|held| *held) {
                        let at = to_remote(pos);
                        if self.last_pos != Some(at) {
                            self.last_pos = Some(at);
                            out.push(Input::Move(at.0, at.1));
                        }
                    }
                },
                Event::PointerButton { pos, button, pressed, modifiers: at } => {
                    let index = match button {
                        egui::PointerButton::Primary => 0,
                        egui::PointerButton::Middle => 1,
                        egui::PointerButton::Secondary => 2,
                        _ => continue,
                    };
                    if pressed && hovered && inside(pos) {
                        if focused {
                            self.sync_mods(at, &mut out);
                        }
                        let spot = to_remote(pos);
                        if self.last_pos != Some(spot) {
                            self.last_pos = Some(spot);
                            out.push(Input::Move(spot.0, spot.1));
                        }
                        self.buttons[index] = true;
                        out.push(Input::Button(index as u8, true));
                    } else if !pressed && self.buttons[index] {
                        self.buttons[index] = false;
                        let spot = to_remote(pos);
                        if self.last_pos != Some(spot) {
                            self.last_pos = Some(spot);
                            out.push(Input::Move(spot.0, spot.1));
                        }
                        out.push(Input::Button(index as u8, false));
                    }
                },
                Event::MouseWheel { unit, delta, .. } if hovered => {
                    let lines = match unit {
                        egui::MouseWheelUnit::Line => delta,
                        egui::MouseWheelUnit::Page => delta * 3.0,
                        egui::MouseWheelUnit::Point => delta / 40.0,
                    };
                    self.wheel += lines;
                    let y = self.wheel.y.trunc() as i32;
                    let x = self.wheel.x.trunc() as i32;
                    if x != 0 || y != 0 {
                        self.wheel -= egui::vec2(x as f32, y as f32);
                        out.push(Input::Wheel(y, x));
                    }
                },
                _ => {},
            }
        }
        self.send(out);
    }

    pub fn test(&mut self, command: &str) -> String {
        let (name, value) = command.split_once('=').unwrap_or((command, ""));
        match name {
            "session" => {
                if let Some(profile) = crate::remote::load_sessions().into_iter().find(|profile| profile.name == value) {
                    self.form.profile = profile;
                    self.form.password.clear();
                    self.password = None;
                    self.connect();
                }
            },
            "disconnect" => self.disconnect(),
            "reconnect" => self.reconnect(),
            "fit" => self.scale = Scale::Fit,
            "actual" => self.scale = Scale::Actual,
            "resize" => {
                self.resize_remote = value != "0";
                self.sent_size = None;
            },
            "grab" => self.grab = value != "0",
            "clipboard" => {
                self.clipboard = value != "0";
                self.last_clip = None;
            },
            "cad" => self.send_ctrl_alt_del(),
            "focus" => self.focus_request = true,
            "answer" => {
                if let Some(question) = self.question.as_mut() {
                    if let Some(reply) = question.reply.take() {
                        let _ = reply.send((value != "cancel").then(|| value.to_string()));
                    }
                }
                self.question = None;
            },
            "status" => {},
            _ => return format!("unknown desktop command {name}"),
        }
        let status = match &self.status {
            Status::Setup => "setup".to_string(),
            Status::Connecting(text) => format!("connecting: {text}"),
            Status::Connected => format!("connected {}x{} name={} focused={} resizable={} grab={} clipboard={}", self.size[0], self.size[1], self.name, self.focused, self.resizable, self.grab, self.clipboard),
            Status::Closed(error) => format!("closed: {}", error.clone().unwrap_or_default()),
        };
        let asking = match self.question.as_ref().map(|question| &question.ask) {
            Some(Ask::Secret { title, .. }) => format!(" asking={title}"),
            Some(Ask::Certificate { problem, .. }) => format!(" asking=certificate ({problem})"),
            Some(Ask::HostKey { .. }) => " asking=hostkey".to_string(),
            None => String::new(),
        };
        format!("{} | {status}{asking} | view={:?}", self.label(), self.view_rect)
    }
}

fn host_label(profile: &Profile) -> String {
    if !profile.name.trim().is_empty() {
        return profile.name.trim().to_string();
    }
    let host = profile.host.trim();
    if profile.port == profile.protocol.default_port() { host.to_string() } else { format!("{host}:{}", profile.port) }
}
