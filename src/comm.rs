// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Color32, RichText, Sense};
use serde_json::{Map, Value, json};

use crate::bridge::Bridge;
use crate::checksum::{self, Order};
use crate::codepage::CodePage;
use crate::commlink::{Control, Event, Pins, Setup};
use crate::hexedit::HexEditor;
use crate::modbus::Modbus;
use crate::payload;
use crate::remote::{Enter, Profile, Protocol};
use crate::rules::{self, Engine, LogAction, Rule};
use crate::scope::Scope;
use crate::script::Script;
use crate::telnet::{self, OptionState};
use crate::termio::Link;
use crate::termview::Screen;
use crate::traffic::{Dir, LogMode, Logger, Traffic};
use crate::usbmap::UsbMap;
use crate::vport::{Ports, Splitter};

pub const PORT_COLORS: [Color32; 12] = [
    Color32::from_rgb(66, 135, 245),
    Color32::from_rgb(245, 130, 49),
    Color32::from_rgb(60, 180, 75),
    Color32::from_rgb(230, 25, 75),
    Color32::from_rgb(145, 30, 180),
    Color32::from_rgb(70, 200, 210),
    Color32::from_rgb(240, 50, 230),
    Color32::from_rgb(190, 170, 20),
    Color32::from_rgb(0, 128, 128),
    Color32::from_rgb(170, 110, 40),
    Color32::from_rgb(128, 0, 0),
    Color32::from_rgb(100, 100, 220),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Terminal,
    Hex,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Echo {
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RxNewline {
    AsIs,
    LfToCrLf,
    CrToCrLf,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Send,
    Rules,
    Lines,
    Telnet,
    Scope,
    Modbus,
    Forward,
    Script,
    Log,
    Settings,
}

impl Tool {
    fn label(self) -> &'static str {
        match self {
            Tool::Send => "Send",
            Tool::Rules => "Rules",
            Tool::Lines => "Lines",
            Tool::Telnet => "Telnet",
            Tool::Scope => "Scope",
            Tool::Modbus => "Modbus",
            Tool::Forward => "Forward",
            Tool::Script => "Script",
            Tool::Log => "Log",
            Tool::Settings => "Settings",
        }
    }

    fn from_name(name: &str) -> Option<Tool> {
        [Tool::Send, Tool::Rules, Tool::Lines, Tool::Telnet, Tool::Scope, Tool::Modbus, Tool::Forward, Tool::Script, Tool::Log, Tool::Settings].into_iter().find(|tool| tool.label().eq_ignore_ascii_case(name))
    }
}

fn enter_key(enter: Enter) -> &'static str {
    match enter {
        Enter::Cr => "cr",
        Enter::Lf => "lf",
        Enter::CrLf => "crlf",
    }
}

fn enter_from(key: &str, default: Enter) -> Enter {
    match key {
        "cr" => Enter::Cr,
        "lf" => Enter::Lf,
        "crlf" => Enter::CrLf,
        _ => default,
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct HostSettings {
    pub codepage: CodePage,
    pub echo: Echo,
    pub line_mode: bool,
    pub enter: Enter,
    pub rx_newline: RxNewline,
    pub show_controls: bool,
    pub telnet: telnet::Config,
    pub keepalive: u64,
    pub packet_timeout: u64,
    pub rules: Vec<Rule>,
}

impl HostSettings {
    fn defaults(profile: &Profile) -> HostSettings {
        HostSettings {
            codepage: CodePage::Utf8,
            echo: Echo::Auto,
            line_mode: false,
            enter: if profile.protocol == Protocol::Telnet { Enter::CrLf } else { profile.enter },
            rx_newline: RxNewline::AsIs,
            show_controls: false,
            telnet: telnet::Config::default(),
            keepalive: 0,
            packet_timeout: 0,
            rules: Vec::new(),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "codepage": self.codepage.key(),
            "echo": match self.echo { Echo::Auto => "auto", Echo::On => "on", Echo::Off => "off" },
            "line_mode": self.line_mode,
            "enter": enter_key(self.enter),
            "rx_newline": match self.rx_newline { RxNewline::AsIs => "as-is", RxNewline::LfToCrLf => "lf", RxNewline::CrToCrLf => "cr" },
            "show_controls": self.show_controls,
            "terminal_type": self.telnet.terminal_type,
            "naws": self.telnet.naws,
            "ttype": self.telnet.ttype,
            "binary": self.telnet.binary,
            "sga": self.telnet.sga,
            "server_echo": self.telnet.server_echo,
            "keepalive": self.keepalive,
            "packet_timeout": self.packet_timeout,
            "rules": self.rules.iter().map(Rule::to_json).collect::<Vec<_>>(),
        })
    }

    fn from_json(value: &Value, defaults: HostSettings) -> HostSettings {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        let flag = |key: &str, default: bool| value.get(key).and_then(Value::as_bool).unwrap_or(default);
        let number = |key: &str, default: u64| value.get(key).and_then(Value::as_u64).unwrap_or(default);
        HostSettings {
            codepage: text("codepage").map(|key| CodePage::from_key(&key)).unwrap_or(defaults.codepage),
            echo: match text("echo").as_deref() {
                Some("on") => Echo::On,
                Some("off") => Echo::Off,
                _ => Echo::Auto,
            },
            line_mode: flag("line_mode", defaults.line_mode),
            enter: enter_from(&text("enter").unwrap_or_default(), defaults.enter),
            rx_newline: match text("rx_newline").as_deref() {
                Some("lf") => RxNewline::LfToCrLf,
                Some("cr") => RxNewline::CrToCrLf,
                _ => RxNewline::AsIs,
            },
            show_controls: flag("show_controls", false),
            telnet: telnet::Config {
                terminal_type: text("terminal_type").unwrap_or(defaults.telnet.terminal_type),
                naws: flag("naws", defaults.telnet.naws),
                ttype: flag("ttype", defaults.telnet.ttype),
                binary: flag("binary", defaults.telnet.binary),
                sga: flag("sga", defaults.telnet.sga),
                server_echo: flag("server_echo", defaults.telnet.server_echo),
            },
            keepalive: number("keepalive", 0),
            packet_timeout: number("packet_timeout", 0),
            rules: value.get("rules").and_then(Value::as_array).map(|rules| rules.iter().map(Rule::from_json).collect()).unwrap_or_default(),
        }
    }
}

fn store_path(name: &str) -> Option<PathBuf> {
    crate::settings::config_dir().map(|dir| dir.join(name))
}

fn load_store(name: &str) -> Value {
    store_path(name).and_then(|path| std::fs::read_to_string(path).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null)
}

fn save_store(name: &str, value: &Value) -> Result<(), String> {
    let path = store_path(name).ok_or("no configuration folder")?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    crate::settings::write_atomic(&path, &serde_json::to_string_pretty(value).unwrap_or_default())
}

pub fn host_key(profile: &Profile) -> String {
    match profile.protocol {
        Protocol::Serial => format!("serial:{}", profile.device.trim()),
        _ => profile.address(),
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Buffer {
    pub name: String,
    pub text: String,
    pub hex: bool,
    pub crc: bool,
    pub repeat: bool,
    pub every: u64,
    pub counter: u64,
    last: Option<Instant>,
}

impl Buffer {
    fn new(text: &str, hex: bool) -> Buffer {
        Buffer { name: String::new(), text: text.to_string(), hex, crc: false, repeat: false, every: 1000, counter: 0, last: None }
    }

    fn to_json(&self) -> Value {
        json!({ "name": self.name, "text": self.text, "hex": self.hex, "crc": self.crc, "every": self.every })
    }

    fn from_json(value: &Value) -> Buffer {
        let mut buffer = Buffer::new(value.get("text").and_then(Value::as_str).unwrap_or_default(), value.get("hex").and_then(Value::as_bool).unwrap_or(false));
        buffer.name = value.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        buffer.crc = value.get("crc").and_then(Value::as_bool).unwrap_or(false);
        buffer.every = value.get("every").and_then(Value::as_u64).unwrap_or(1000).max(10);
        buffer
    }
}

fn load_buffers() -> Vec<Buffer> {
    load_store("comm-buffers.json").get("buffers").and_then(Value::as_array).map(|list| list.iter().map(Buffer::from_json).collect()).unwrap_or_default()
}

pub enum Page {
    Hex(Box<HexEditor>),
    Usb(UsbMap),
    Ports(Ports),
}

impl Page {
    pub fn label(&self) -> String {
        match self {
            Page::Hex(editor) => editor.label(),
            Page::Usb(_) => "USB Map".into(),
            Page::Ports(_) => "Virtual Ports".into(),
        }
    }

    pub fn address(&self) -> String {
        match self {
            Page::Hex(editor) => editor.path.display().to_string(),
            Page::Usb(_) => "about:usb".into(),
            Page::Ports(_) => "about:ports".into(),
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        match self {
            Page::Hex(editor) => editor.show(ui),
            Page::Usb(map) => map.show(ui),
            Page::Ports(ports) => ports.show(ui),
        }
    }

    pub fn test(&mut self, command: &str) -> Result<String, String> {
        let (verb, rest) = command.split_once(' ').unwrap_or((command, ""));
        match (self, verb) {
            (Page::Hex(editor), "find") => {
                editor.find_hex = rest.starts_with("hex:");
                editor.find = rest.trim_start_matches("hex:").to_string();
                editor.start_search();
            },
            (Page::Hex(editor), "goto") => editor.go_to(rest.trim().parse().map_err(|_| "bad offset")?),
            (Page::Hex(editor), "save") => editor.save()?,
            (Page::Hex(editor), "status") => return Ok(format!("cursor={} changed={} status={}", editor.cursor, editor.edits.len(), editor.status.clone().unwrap_or_default())),
            (Page::Ports(_), "create") => crate::vport::create_pair()?,
            (Page::Ports(_), "status") => return Ok(crate::vport::describe()),
            (Page::Usb(map), "status") => {
                map.refresh();
                return Ok(map.summary());
            },
            _ => return Err(format!("unknown page command {verb}")),
        }
        Ok(String::new())
    }

    pub fn take_opens(&mut self) -> Vec<String> {
        match self {
            Page::Usb(map) => std::mem::take(&mut map.opens),
            _ => Vec::new(),
        }
    }
}

fn control_name(byte: u8) -> &'static str {
    const NAMES: [&str; 32] = [
        "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "BEL", "BS", "HT", "LF", "VT", "FF", "CR", "SO", "SI", "DLE", "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC", "FS", "GS",
        "RS", "US",
    ];
    if byte == 0x7f { "DEL" } else { NAMES.get(byte as usize).copied().unwrap_or("?") }
}

pub struct Comm {
    pub key: String,
    protocol: Protocol,
    profile_echo: bool,
    pub settings: HostSettings,
    saved: Value,
    changed_at: Option<Instant>,
    pub view: View,
    pub tool: Option<Tool>,
    pub traffic: Traffic,
    slot: Option<usize>,
    pins: Pins,
    rts: bool,
    dtr: bool,
    brk: bool,
    telnet_options: Vec<(u8, OptionState)>,
    telnet_notes: VecDeque<String>,
    remote_echo: bool,
    line: String,
    rx_skip_lf: bool,
    rx_last_cr: bool,
    pub buffers: Vec<Buffer>,
    buffers_saved: Vec<Value>,
    send_text: String,
    send_hex: bool,
    send_enter: bool,
    send_counter: u64,
    crc_on: bool,
    crc_index: usize,
    crc_order: Order,
    engine: Engine,
    alarms: VecDeque<(String, Instant)>,
    pub alarm_count: u64,
    logger: Option<Logger>,
    log_mode: LogMode,
    log_path: String,
    log_message: Option<String>,
    scope: Scope,
    pub modbus: Modbus,
    pub bridge: Bridge,
    pub script: Script,
    splitter: Option<Splitter>,
    split_count: usize,
    split_message: Option<String>,
    password: Option<String>,
    password_wait: Vec<(String, bool)>,
    password_text: String,
    notes: VecDeque<String>,
    outbox: Vec<Vec<u8>>,
    controls: Vec<Control>,
    pub connected: bool,
    id: u64,
    send_error: Option<String>,
    pending_break: Option<Instant>,
}

impl Comm {
    pub fn new(id: u64, profile: &Profile, password: Option<String>) -> Comm {
        let key = host_key(profile);
        let defaults = HostSettings::defaults(profile);
        let hosts = load_store("comm-hosts.json");
        let settings = match hosts.get(&key) {
            Some(value) => HostSettings::from_json(value, defaults),
            None => defaults,
        };
        let buffers = load_buffers();
        let buffers_saved = buffers.iter().map(Buffer::to_json).collect();
        let saved = settings.to_json();
        Comm {
            key,
            protocol: profile.protocol,
            profile_echo: profile.echo,
            settings,
            saved,
            changed_at: None,
            view: if profile.hex { View::Hex } else { View::Terminal },
            tool: None,
            traffic: Traffic::new(),
            slot: None,
            pins: Pins::default(),
            rts: true,
            dtr: true,
            brk: false,
            telnet_options: Vec::new(),
            telnet_notes: VecDeque::new(),
            remote_echo: false,
            line: String::new(),
            rx_skip_lf: false,
            rx_last_cr: false,
            buffers,
            buffers_saved,
            send_text: String::new(),
            send_hex: false,
            send_enter: true,
            send_counter: 0,
            crc_on: false,
            crc_index: checksum::find("CRC-16/MODBUS").unwrap_or(0),
            crc_order: Order::Auto,
            engine: Engine::default(),
            alarms: VecDeque::new(),
            alarm_count: 0,
            logger: None,
            log_mode: LogMode::Packets,
            log_path: String::new(),
            log_message: None,
            scope: Scope::default(),
            modbus: Modbus::default(),
            bridge: Bridge::default(),
            script: Script::default(),
            splitter: None,
            split_count: 2,
            split_message: None,
            password,
            password_wait: Vec::new(),
            password_text: String::new(),
            notes: VecDeque::new(),
            outbox: Vec::new(),
            controls: Vec::new(),
            connected: false,
            id,
            send_error: None,
            pending_break: None,
        }
    }

    pub fn applies(protocol: Protocol) -> bool {
        matches!(protocol, Protocol::Serial | Protocol::Telnet | Protocol::Raw)
    }

    pub fn setup(&self) -> Setup {
        Setup { telnet: self.settings.telnet.clone(), packet_timeout: self.settings.packet_timeout, keepalive: self.settings.keepalive }
    }

    pub fn connecting(&mut self) {
        self.engine.rearm();
        self.telnet_options.clear();
        self.remote_echo = false;
        self.line.clear();
        self.slot = None;
        self.connected = false;
        self.rts = true;
        self.dtr = true;
        self.brk = false;
    }

    pub fn color(&self) -> Option<Color32> {
        self.slot.map(|slot| PORT_COLORS[slot % PORT_COLORS.len()])
    }

    fn serial(&self) -> bool {
        self.protocol == Protocol::Serial
    }

    fn telnet(&self) -> bool {
        self.protocol == Protocol::Telnet
    }

    fn note(&mut self, text: String) {
        self.notes.push_back(text);
        while self.notes.len() > 50 {
            self.notes.pop_front();
        }
    }

    fn echo_on(&self) -> bool {
        match self.settings.echo {
            Echo::On => true,
            Echo::Off => false,
            Echo::Auto => {
                if self.telnet() {
                    !self.remote_echo
                } else {
                    self.profile_echo
                }
            },
        }
    }

    fn encode(&self, text: &str) -> Vec<u8> {
        self.settings.codepage.encode(text)
    }

    fn display(&mut self, bytes: &[u8]) -> Vec<u8> {
        let codepage = self.settings.codepage;
        let controls = self.settings.show_controls;
        let mut out = Vec::with_capacity(bytes.len() + 8);
        let push_char = |out: &mut Vec<u8>, c: char| {
            let mut buffer = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
        };
        for &byte in bytes {
            let (value, is_control) = if codepage == CodePage::Utf8 {
                (None, byte < 0x20 || byte == 0x7f)
            } else {
                let c = codepage.decode_byte(byte);
                let code = c as u32;
                (Some(c), code < 0x20 || code == 0x7f || (0x80..0xa0).contains(&code))
            };
            let ascii_control = match value {
                Some(c) if (c as u32) < 0x20 || c as u32 == 0x7f => Some(c as u8),
                Some(c) if c as u32 == 0x85 => Some(b'\n'),
                Some(_) => None,
                None if is_control => Some(byte),
                None => None,
            };
            if let Some(control) = ascii_control {
                match (control, self.settings.rx_newline) {
                    (b'\n', _) if self.rx_skip_lf => {
                        self.rx_skip_lf = false;
                        self.rx_last_cr = false;
                        continue;
                    },
                    (b'\n', RxNewline::LfToCrLf) if !self.rx_last_cr => {
                        out.extend_from_slice(b"\r\n");
                        self.rx_last_cr = false;
                        continue;
                    },
                    (b'\r', RxNewline::CrToCrLf) => {
                        out.extend_from_slice(b"\r\n");
                        self.rx_skip_lf = true;
                        self.rx_last_cr = true;
                        continue;
                    },
                    _ => {},
                }
                self.rx_skip_lf = false;
                self.rx_last_cr = control == b'\r';
                if value.is_some_and(|c| c as u32 == 0x85) {
                    out.extend_from_slice(b"\r\n");
                    continue;
                }
                if controls && !matches!(control, b'\r' | b'\n' | b'\t' | 0x1b | 0x08) {
                    out.extend_from_slice(b"\x1b[7m");
                    out.extend_from_slice(control_name(control).as_bytes());
                    out.extend_from_slice(b"\x1b[27m");
                } else {
                    out.push(control);
                }
                continue;
            }
            self.rx_skip_lf = false;
            self.rx_last_cr = false;
            match value {
                None => out.push(byte),
                Some(_) if is_control => {
                    if controls {
                        out.extend_from_slice(format!("\x1b[7m{:02X}\x1b[27m", byte).as_bytes());
                    }
                },
                Some(c) => push_char(&mut out, c),
            }
        }
        out
    }

    fn echo_bytes(text: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len());
        for &byte in text {
            match byte {
                b'\r' => out.extend_from_slice(b"\r\n"),
                0x7f | 0x08 => out.extend_from_slice(b"\x08 \x08"),
                _ => out.push(byte),
            }
        }
        out
    }

    pub fn typed(&mut self, bytes: &[u8], screen: &mut Screen) -> Vec<u8> {
        if bytes.is_empty() {
            return Vec::new();
        }
        let enter = self.settings.enter.bytes();
        let mut wire = Vec::new();
        if self.settings.line_mode {
            let text = String::from_utf8_lossy(bytes).into_owned();
            let mut chars = text.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '\r' | '\n' => {
                        let line = std::mem::take(&mut self.line);
                        wire.extend(self.encode(&line));
                        wire.extend_from_slice(enter);
                        screen.feed(b"\r\n");
                    },
                    '\u{7f}' | '\u{8}' => {
                        if self.line.pop().is_some() {
                            screen.feed(b"\x08 \x08");
                        }
                    },
                    '\u{1b}' => {
                        while chars.peek().is_some_and(|next| !next.is_ascii_alphabetic() && *next != '~') {
                            chars.next();
                        }
                        chars.next();
                    },
                    c if (c as u32) < 0x20 => {
                        let line = std::mem::take(&mut self.line);
                        wire.extend(self.encode(&line));
                        wire.push(c as u8);
                    },
                    c => {
                        self.line.push(c);
                        let mut buffer = [0u8; 4];
                        screen.feed(c.encode_utf8(&mut buffer).as_bytes());
                    },
                }
            }
            return wire;
        }
        let text = String::from_utf8_lossy(bytes).into_owned();
        let mut segment = String::new();
        for c in text.chars() {
            if c == '\r' {
                wire.extend(self.encode(&std::mem::take(&mut segment)));
                wire.extend_from_slice(enter);
            } else {
                segment.push(c);
            }
        }
        wire.extend(self.encode(&segment));
        if self.echo_on() {
            screen.feed(&Self::echo_bytes(bytes));
        }
        wire
    }

    fn build(&self, text: &str, hex: bool, counter: u64, crc: bool) -> Result<Vec<u8>, String> {
        let mut bytes = payload::build_in(text, hex, counter, self.settings.codepage)?;
        if crc {
            bytes.extend(checksum::compute(self.crc_index, &bytes, self.crc_order));
        }
        Ok(bytes)
    }

    fn queue_reply(&mut self, text: &str, hex: bool) {
        if text.contains("{password}") {
            let Some(password) = self.password.clone() else {
                self.password_wait.push((text.to_string(), hex));
                return;
            };
            let mut bytes = Vec::new();
            for (index, part) in text.split("{password}").enumerate() {
                if index > 0 {
                    bytes.extend(self.encode(&password));
                }
                match payload::build_in(part, hex, 0, self.settings.codepage) {
                    Ok(part) => bytes.extend(part),
                    Err(error) => {
                        self.note(format!("Rule reply: {error}"));
                        return;
                    },
                }
            }
            self.outbox.push(bytes);
            return;
        }
        match payload::build_in(text, hex, 0, self.settings.codepage) {
            Ok(bytes) => self.outbox.push(bytes),
            Err(error) => self.note(format!("Rule reply: {error}")),
        }
    }

    fn start_log(&mut self, path: Option<PathBuf>) {
        let path = match path {
            Some(path) => path,
            None if !self.log_path.trim().is_empty() => crate::remote::expand_home(self.log_path.trim()),
            None => {
                let name = format!("mimir-{}.{}", jiff::Zoned::now().strftime("%Y%m%d-%H%M%S"), self.log_mode.extension());
                crate::remote::home().join(name)
            },
        };
        match Logger::open(path.clone(), self.log_mode) {
            Ok(logger) => {
                self.log_path = path.display().to_string();
                self.log_message = Some(format!("Logging to {}", path.display()));
                self.logger = Some(logger);
            },
            Err(error) => self.log_message = Some(error),
        }
    }

    fn stop_log(&mut self) {
        if let Some(mut logger) = self.logger.take() {
            logger.flush();
            self.log_message = Some(format!("Wrote {} bytes to {}.", logger.written, logger.path.display()));
        }
    }

    pub fn event(&mut self, event: Event, screen: &mut Screen) {
        match event {
            Event::Rx(bytes, at) => {
                let fired = self.engine.feed(&self.settings.rules, &bytes);
                let mut mark = false;
                for hit in fired {
                    if let Some((text, hex)) = hit.reply {
                        self.queue_reply(&text, hex);
                    }
                    if let Some(alarm) = hit.alarm {
                        mark = true;
                        self.alarm_count += 1;
                        self.alarms.push_back((alarm, Instant::now()));
                        while self.alarms.len() > 4 {
                            self.alarms.pop_front();
                        }
                    }
                    match hit.log {
                        LogAction::Start if self.logger.is_none() => self.start_log(None),
                        LogAction::Stop => self.stop_log(),
                        _ => {},
                    }
                }
                let codepage = self.settings.codepage;
                let wall = crate::traffic::wall(at);
                if let Some(logger) = self.logger.as_mut() {
                    logger.record(Dir::Rx, &bytes, wall, codepage);
                }
                self.scope.feed(&bytes);
                self.modbus.receive(&bytes);
                self.script.receive(&bytes);
                self.bridge.forward(&bytes);
                if let Some(splitter) = &self.splitter {
                    splitter.feed(&bytes);
                }
                let shown = self.display(&bytes);
                screen.feed(&shown);
                self.traffic.push(Dir::Rx, bytes, at, mark);
            },
            Event::Tx(bytes, at) => {
                let codepage = self.settings.codepage;
                if let Some(logger) = self.logger.as_mut() {
                    logger.record(Dir::Tx, &bytes, crate::traffic::wall(at), codepage);
                }
                self.traffic.push(Dir::Tx, bytes, at, false);
            },
            Event::Pins(pins) => self.pins = pins,
            Event::Slot(slot) => self.slot = Some(slot),
            Event::Note(text) => self.note(text),
            Event::Telnet { options, notes, remote_echo } => {
                self.telnet_options = options;
                self.remote_echo = remote_echo;
                for note in notes {
                    self.telnet_notes.push_back(note);
                }
                while self.telnet_notes.len() > 300 {
                    self.telnet_notes.pop_front();
                }
            },
        }
    }

    pub fn pump(&mut self, link: Option<&Link>, ctx: &egui::Context) {
        let now = Instant::now();
        let mut wake: Option<Duration> = None;
        let mut soonest = |delay: Duration| {
            wake = Some(wake.map_or(delay, |current: Duration| current.min(delay)));
        };
        let open = link.is_some() && self.connected;
        let mut due = Vec::new();
        for (index, buffer) in self.buffers.iter_mut().enumerate() {
            if buffer.repeat && open {
                let every = Duration::from_millis(buffer.every.max(10));
                match buffer.last {
                    Some(last) if now.duration_since(last) < every => soonest(every - now.duration_since(last)),
                    _ => {
                        buffer.last = Some(now);
                        due.push(index);
                        soonest(every);
                    },
                }
            }
        }
        for index in due {
            self.send_buffer(index);
        }
        for bytes in self.script.take() {
            self.outbox.push(bytes);
        }
        if self.script.running.is_some() {
            soonest(Duration::from_millis(250));
        }
        let from_net = self.bridge.take();
        if !from_net.is_empty() {
            self.outbox.push(from_net);
        }
        if let Some(splitter) = &self.splitter {
            let bytes = splitter.take();
            if !bytes.is_empty() {
                self.outbox.push(bytes);
            }
        }
        if let Some(started) = self.pending_break {
            if started.elapsed() >= Duration::from_millis(250) {
                self.pending_break = None;
                self.controls.push(Control::Break(false));
            } else {
                soonest(Duration::from_millis(250).saturating_sub(started.elapsed()));
            }
        }
        if let Some(frame) = self.modbus.tick(open && self.serial()) {
            self.outbox.push(frame);
        }
        if self.modbus.busy() {
            soonest(Duration::from_millis(20));
        }
        if !self.alarms.is_empty() {
            self.alarms.retain(|(_, when)| when.elapsed() < Duration::from_secs(6));
            soonest(Duration::from_millis(500));
        }
        if let Some(link) = link {
            for bytes in self.outbox.drain(..) {
                link.send(bytes);
            }
            for control in self.controls.drain(..) {
                link.control(control);
            }
        } else {
            self.outbox.clear();
            self.controls.clear();
        }
        let current = self.settings.to_json();
        if current != self.saved {
            match self.changed_at {
                None => self.changed_at = Some(now),
                Some(when) if when.elapsed() >= Duration::from_millis(800) => {
                    self.changed_at = None;
                    self.save_settings(current);
                },
                Some(_) => {},
            }
            soonest(Duration::from_millis(900));
        }
        let buffers: Vec<Value> = self.buffers.iter().map(Buffer::to_json).collect();
        if buffers != self.buffers_saved {
            if save_store("comm-buffers.json", &json!({ "buffers": buffers })).is_ok() {
                self.buffers_saved = buffers;
            }
        }
        if let Some(delay) = wake {
            ctx.request_repaint_after(delay);
        }
    }

    fn save_settings(&mut self, current: Value) {
        let mut hosts = match load_store("comm-hosts.json") {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        hosts.insert(self.key.clone(), current.clone());
        if let Err(error) = save_store("comm-hosts.json", &Value::Object(hosts)) {
            self.note(format!("Could not save the settings: {error}"));
        }
        self.saved = current;
    }

    fn send_buffer(&mut self, index: usize) {
        let Some(buffer) = self.buffers.get(index) else {
            return;
        };
        let (text, hex, crc, counter) = (buffer.text.clone(), buffer.hex, buffer.crc, buffer.counter);
        match self.build(&text, hex, counter, crc) {
            Ok(bytes) => {
                self.outbox.push(bytes);
                if payload::uses_counter(&text) {
                    self.buffers[index].counter = counter.wrapping_add(1);
                }
                self.send_error = None;
            },
            Err(error) => {
                self.buffers[index].repeat = false;
                self.send_error = Some(error);
            },
        }
    }

    fn send_box(&mut self) {
        let mut text = self.send_text.clone();
        if self.send_enter && !self.send_hex {
            text.push_str(match self.settings.enter {
                Enter::Cr => "\\r",
                Enter::Lf => "\\n",
                Enter::CrLf => "\\r\\n",
            });
        }
        match self.build(&text, self.send_hex, self.send_counter, self.crc_on) {
            Ok(bytes) => {
                self.outbox.push(bytes);
                if payload::uses_counter(&text) {
                    self.send_counter = self.send_counter.wrapping_add(1);
                }
                self.send_error = None;
            },
            Err(error) => self.send_error = Some(error),
        }
    }

    pub fn telnet_command(&mut self, command: u8) {
        self.controls.push(Control::TelnetCommand(command));
    }

    pub fn show(&mut self, ui: &mut egui::Ui, screen: &mut Screen, dark: bool) -> Option<crate::termview::ScreenOutput> {
        let id = self.id;
        let pal = crate::toolstyle::pal(ui);
        egui::Panel::top(egui::Id::unique(("mimir-comm-bar", id))).frame(crate::toolstyle::bar_frame(&pal)).show(ui, |ui| {
            crate::toolstyle::apply(ui, &pal);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if let Some(color) = self.color() {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(rect, 3.0, color);
                }
                ui.selectable_value(&mut self.view, View::Terminal, "Terminal");
                ui.selectable_value(&mut self.view, View::Hex, "Hex");
                ui.separator();
                if self.telnet() {
                    ui.menu_button("Send Command", |ui| {
                        for (code, name, description) in telnet::COMMANDS {
                            if ui.button(format!("{name}  {description}")).clicked() {
                                self.telnet_command(code);
                                ui.close();
                            }
                        }
                    });
                }
                if self.serial() {
                    if ui.selectable_label(self.rts, "RTS").on_hover_text("Request To Send line").clicked() {
                        self.rts = !self.rts;
                        self.controls.push(Control::Rts(self.rts));
                    }
                    if ui.selectable_label(self.dtr, "DTR").on_hover_text("Data Terminal Ready line").clicked() {
                        self.dtr = !self.dtr;
                        self.controls.push(Control::Dtr(self.dtr));
                    }
                }
                if self.settings.line_mode {
                    ui.label(RichText::new("Line mode").small().color(pal.muted));
                }
                if self.logger.is_some() {
                    ui.label(RichText::new("Logging").small().color(pal.accent_ink));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let open = self.tool.is_some();
                    if ui.selectable_label(open, "Tools").clicked() {
                        self.tool = if open { None } else { Some(Tool::Send) };
                    }
                    ui.label(RichText::new(format!("RX {}  TX {}", self.traffic.total_rx, self.traffic.total_tx)).small().monospace().color(pal.muted));
                    if self.alarm_count > 0 {
                        ui.label(RichText::new(format!("{} alarms", self.alarm_count)).small().color(pal.danger));
                    }
                });
            });
        });
        if let Some(tool) = self.tool {
            egui::Panel::right(egui::Id::unique(("mimir-comm-tools", id))).resizable(true).default_size(380.0).min_size(280.0).frame(egui::Frame::new().fill(pal.side).inner_margin(egui::Margin::symmetric(10, 8))).show(ui, |ui| {
                crate::toolstyle::apply(ui, &pal);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    let mut tools = vec![Tool::Send, Tool::Rules];
                    if self.serial() {
                        tools.push(Tool::Lines);
                    }
                    if self.telnet() {
                        tools.push(Tool::Telnet);
                    }
                    tools.extend([Tool::Scope, Tool::Modbus, Tool::Forward, Tool::Script, Tool::Log, Tool::Settings]);
                    for choice in tools {
                        if ui.selectable_label(tool == choice, choice.label()).clicked() {
                            self.tool = Some(choice);
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().id_salt(("mimir-comm-tool-scroll", id)).auto_shrink([false, false]).show(ui, |ui| {
                    match tool {
                        Tool::Send => self.show_send(ui),
                        Tool::Rules => {
                            let telnet = self.telnet();
                            rules::show(ui, &mut self.settings.rules, &self.engine, telnet);
                        },
                        Tool::Lines => self.show_lines(ui),
                        Tool::Telnet => self.show_telnet(ui),
                        Tool::Scope => self.scope.show(ui),
                        Tool::Modbus => {
                            let serial = self.serial();
                            self.modbus.show(ui, serial);
                        },
                        Tool::Forward => self.show_forward(ui),
                        Tool::Script => self.script.show(ui),
                        Tool::Log => self.show_log(ui),
                        Tool::Settings => self.show_settings(ui),
                    }
                    if !self.notes.is_empty() {
                        ui.separator();
                        for note in self.notes.iter().rev().take(5) {
                            ui.label(RichText::new(note).small().weak());
                        }
                    }
                });
            });
        }
        if !self.password_wait.is_empty() {
            self.show_password(ui);
        }
        let area = ui.max_rect();
        let output = match self.view {
            View::Terminal => Some(screen.show(ui, dark)),
            View::Hex => {
                egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                    let codepage = self.settings.codepage;
                    self.traffic.show(ui, codepage, id);
                });
                None
            },
        };
        if !self.alarms.is_empty() {
            let corner = area.right_top() + egui::vec2(-16.0, 12.0);
            egui::Area::new(egui::Id::unique(("mimir-comm-alarms", id))).order(egui::Order::Foreground).pivot(egui::Align2::RIGHT_TOP).fixed_pos(corner).interactable(false).show(ui.ctx(), |ui| {
                let fill = if ui.visuals().dark_mode { Color32::from_rgb(120, 60, 10) } else { Color32::from_rgb(255, 214, 140) };
                egui::Frame::popup(ui.style()).fill(fill).show(ui, |ui| {
                    ui.label(RichText::new("Alarm").strong());
                    for (text, when) in &self.alarms {
                        ui.label(RichText::new(format!("{} at {}", text, crate::traffic::clock(crate::traffic::wall(*when)))).color(ui.visuals().strong_text_color()));
                    }
                });
            });
        }
        output
    }

    fn show_password(&mut self, ui: &mut egui::Ui) {
        let mut done: Option<bool> = None;
        egui::Window::new("Password needed").id(egui::Id::unique(("mimir-comm-password", self.id))).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(ui.ctx(), |ui| {
            ui.label("A rule wants to send your password. It is kept in memory for this tab only and never saved.");
            let field = ui.add(egui::TextEdit::singleline(&mut self.password_text).password(true).desired_width(240.0));
            field.request_focus();
            let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.button("Send").clicked() || enter {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        match done {
            Some(true) => {
                self.password = Some(std::mem::take(&mut self.password_text));
                for (text, hex) in std::mem::take(&mut self.password_wait) {
                    self.queue_reply(&text, hex);
                }
            },
            Some(false) => {
                self.password_text.clear();
                self.password_wait.clear();
            },
            None => {},
        }
    }

    fn crc_picker(&mut self, ui: &mut egui::Ui) {
        egui::ComboBox::from_id_salt(("mimir-crc", self.id)).selected_text(checksum::CATALOG[self.crc_index].name).width(190.0).height(360.0).show_ui(ui, |ui| {
            for (index, entry) in checksum::CATALOG.iter().enumerate() {
                ui.selectable_value(&mut self.crc_index, index, entry.name);
            }
        });
        egui::ComboBox::from_id_salt(("mimir-crc-order", self.id)).selected_text(self.crc_order.label()).width(120.0).show_ui(ui, |ui| {
            for order in [Order::Auto, Order::Big, Order::Little] {
                ui.selectable_value(&mut self.crc_order, order, order.label());
            }
        });
    }

    fn show_send(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Send").strong());
        let field = ui.add(egui::TextEdit::singleline(&mut self.send_text).hint_text(if self.send_hex { "01 03 00 00 00 0A" } else { "text, \\r \\n \\x1B, {counter}" }).desired_width(ui.available_width()));
        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        ui.horizontal_wrapped(|ui| {
            if ui.button("Send").clicked() || enter {
                self.send_box();
                if enter {
                    field.request_focus();
                }
            }
            ui.checkbox(&mut self.send_hex, "Hex");
            if !self.send_hex {
                ui.checkbox(&mut self.send_enter, "Add Enter");
            }
            ui.checkbox(&mut self.crc_on, "Add checksum");
            if ui.button("Save as Buffer").clicked() && !self.send_text.is_empty() {
                let mut buffer = Buffer::new(&self.send_text, self.send_hex);
                buffer.crc = self.crc_on;
                self.buffers.push(buffer);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Checksum");
            self.crc_picker(ui);
        });
        match payload::build_in(&self.send_text, self.send_hex, self.send_counter, self.settings.codepage) {
            Ok(bytes) if !bytes.is_empty() => {
                let sum = checksum::compute(self.crc_index, &bytes, self.crc_order);
                ui.label(RichText::new(format!("{} bytes, {} = {}", bytes.len(), checksum::CATALOG[self.crc_index].name, payload::hex_string(&sum))).small().monospace().weak());
            },
            Ok(_) => {},
            Err(error) => {
                ui.label(RichText::new(error).small().color(ui.visuals().error_fg_color));
            },
        }
        if let Some(error) = &self.send_error {
            ui.label(RichText::new(error).small().color(ui.visuals().error_fg_color));
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Quick buffers").strong());
        ui.label(RichText::new("Saved payloads for every connection. Click Send, or repeat on a timer. {counter} counts up with each send ({counter:4} pads, {counter16} in hex buffers is two bytes).").small().weak());
        let mut send = None;
        let mut remove = None;
        for (index, buffer) in self.buffers.iter_mut().enumerate() {
            egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Send").clicked() {
                        send = Some(index);
                    }
                    ui.add(egui::TextEdit::singleline(&mut buffer.name).hint_text("name").desired_width(80.0));
                    ui.add(egui::TextEdit::singleline(&mut buffer.text).desired_width(ui.available_width() - 60.0));
                    if ui.small_button("Remove").clicked() {
                        remove = Some(index);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut buffer.hex, "Hex");
                    ui.checkbox(&mut buffer.crc, "Checksum");
                    if ui.checkbox(&mut buffer.repeat, "Every").changed() {
                        buffer.last = None;
                    }
                    ui.add(egui::DragValue::new(&mut buffer.every).range(10..=3_600_000).suffix(" ms"));
                    if payload::uses_counter(&buffer.text) {
                        ui.label(RichText::new(format!("counter {}", buffer.counter)).small().weak());
                        if ui.small_button("Reset").clicked() {
                            buffer.counter = 0;
                        }
                    }
                });
            });
        }
        if let Some(index) = send {
            self.send_buffer(index);
        }
        if let Some(index) = remove {
            self.buffers.remove(index);
        }
        if ui.button("Add Buffer").clicked() {
            self.buffers.push(Buffer::new("", false));
        }
    }

    fn indicator(ui: &mut egui::Ui, name: &str, state: Option<bool>) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
            let color = match state {
                Some(true) => Color32::from_rgb(70, 200, 90),
                Some(false) => ui.visuals().weak_text_color().gamma_multiply(0.5),
                None => Color32::TRANSPARENT,
            };
            ui.painter().circle_filled(rect.center(), 5.5, color);
            ui.painter().circle_stroke(rect.center(), 5.5, egui::Stroke::new(1.0, ui.visuals().weak_text_color()));
            ui.label(match state {
                Some(true) => format!("{name} on"),
                Some(false) => format!("{name} off"),
                None => format!("{name} not reported"),
            });
        });
    }

    fn show_lines(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Control lines").strong());
        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.rts, "RTS").changed() {
                self.controls.push(Control::Rts(self.rts));
            }
            if ui.checkbox(&mut self.dtr, "DTR").changed() {
                self.controls.push(Control::Dtr(self.dtr));
            }
            if ui.selectable_label(self.brk, "Break").on_hover_text("Holds the line in the break state until clicked again").clicked() {
                self.brk = !self.brk;
                self.controls.push(Control::Break(self.brk));
            }
            if ui.button("Send Break").on_hover_text("A 250 ms break").clicked() {
                self.controls.push(Control::Break(true));
                self.brk_pulse();
            }
        });
        ui.add_space(4.0);
        Self::indicator(ui, "CTS", self.pins.cts);
        Self::indicator(ui, "DSR", self.pins.dsr);
        Self::indicator(ui, "RI", self.pins.ri);
        Self::indicator(ui, "CD", self.pins.cd);
        ui.label(RichText::new("Virtual ports and some adapters do not report the input lines.").small().weak());
        ui.add_space(8.0);
        ui.label(RichText::new("Packets").strong());
        ui.horizontal(|ui| {
            ui.label("End a packet after a pause of");
            if ui.add(egui::DragValue::new(&mut self.settings.packet_timeout).range(0..=10_000).suffix(" ms")).changed() {
                self.controls.push(Control::PacketTimeout(self.settings.packet_timeout));
            }
        });
        ui.label(RichText::new("0 shows bytes as soon as they arrive. The Hex view shows the time from one received packet to the next.").small().weak());
        if let Some(slot) = self.slot {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("Port {} of {} open ({} at most).", slot + 1, crate::commlink::open_ports(), crate::commlink::MAX_PORTS)).small().weak());
        }
    }

    fn brk_pulse(&mut self) {
        self.brk = false;
        self.pending_break = Some(Instant::now());
    }

    fn show_telnet(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Options").strong());
        ui.label(RichText::new("Tick to ask the server to turn an option on, untick to turn it off. Mimir is the side that sends window size and terminal type; the server is the side that echoes.").small().weak());
        let mut known: Vec<u8> = telnet::OPTIONS.iter().map(|(code, _)| *code).collect();
        for (code, _) in &self.telnet_options {
            if !known.contains(code) {
                known.push(*code);
            }
        }
        let mut requests = Vec::new();
        egui::Grid::new(egui::Id::unique(("mimir-telnet-options", self.id))).striped(true).num_columns(3).show(ui, |ui| {
            ui.label(RichText::new("Option").strong());
            ui.label(RichText::new("Mimir").strong());
            ui.label(RichText::new("Server").strong());
            ui.end_row();
            for code in known {
                let state = self.telnet_options.iter().find(|(known, _)| *known == code).map(|(_, state)| *state).unwrap_or_default();
                ui.label(telnet::option_name(code));
                let mut local = state.local;
                if ui.checkbox(&mut local, "").changed() {
                    requests.push(Control::TelnetOption { local: true, option: code, enable: local });
                }
                let mut remote = state.remote;
                if ui.checkbox(&mut remote, "").changed() {
                    requests.push(Control::TelnetOption { local: false, option: code, enable: remote });
                }
                ui.end_row();
            }
        });
        self.controls.extend(requests);
        ui.add_space(6.0);
        ui.label(RichText::new("Commands").strong());
        ui.horizontal_wrapped(|ui| {
            for (code, name, description) in telnet::COMMANDS {
                if ui.button(name).on_hover_text(description).clicked() {
                    self.telnet_command(code);
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Keep-alive every");
            if ui.add(egui::DragValue::new(&mut self.settings.keepalive).range(0..=3600).suffix(" s")).changed() {
                self.controls.push(Control::KeepAlive(self.settings.keepalive));
            }
            ui.label(RichText::new("0 is off").small().weak());
        });
        ui.add_space(6.0);
        ui.label(RichText::new("Negotiation").strong());
        egui::ScrollArea::vertical().id_salt(("mimir-telnet-notes", self.id)).max_height(200.0).stick_to_bottom(true).show(ui, |ui| {
            for note in &self.telnet_notes {
                ui.label(RichText::new(note).small().monospace());
            }
        });
    }

    fn show_forward(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Network forwarding").strong());
        self.bridge.show(ui);
        ui.add_space(10.0);
        ui.label(RichText::new("Share as virtual ports").strong());
        ui.label(RichText::new("Other programs can open these ports at the same time as this tab: each one receives everything that arrives, and what they write is sent to this connection.").small().weak());
        if let Some(splitter) = &self.splitter {
            for (index, device) in splitter.devices.iter().enumerate() {
                let link = splitter.links.get(index).and_then(|link| link.as_ref()).map(|link| link.display().to_string()).unwrap_or_default();
                ui.label(RichText::new(format!("{device}  {link}")).monospace().small());
            }
            if ui.button("Stop Sharing").clicked() {
                self.splitter = None;
            }
        } else {
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.split_count).range(1..=8));
                ui.label("ports");
                if ui.button("Share").clicked() {
                    match Splitter::new(self.split_count) {
                        Ok(splitter) => {
                            self.splitter = Some(splitter);
                            self.split_message = None;
                        },
                        Err(error) => self.split_message = Some(error),
                    }
                }
            });
        }
        if let Some(message) = &self.split_message {
            ui.label(RichText::new(message).small().color(ui.visuals().error_fg_color));
        }
    }

    fn show_log(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Session log").strong());
        let running = self.logger.is_some();
        ui.add_enabled_ui(!running, |ui| {
            egui::ComboBox::from_id_salt(("mimir-log-mode", self.id)).selected_text(self.log_mode.label()).width(240.0).show_ui(ui, |ui| {
                for mode in LogMode::ALL {
                    ui.selectable_value(&mut self.log_mode, mode, mode.label());
                }
            });
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.log_path).hint_text("file (a dated name in your home folder)").desired_width(ui.available_width() - 80.0));
                if ui.button("Browse...").clicked() {
                    let name = format!("mimir.{}", self.log_mode.extension());
                    if let Some(path) = rfd::FileDialog::new().set_title("Log To").set_file_name(name).save_file() {
                        self.log_path = path.display().to_string();
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            if running {
                if ui.button("Stop Logging").clicked() {
                    self.stop_log();
                }
                if let Some(logger) = &self.logger {
                    ui.label(RichText::new(format!("{} bytes written", logger.written)).small().weak());
                }
            } else if ui.button("Start Logging").clicked() {
                self.start_log(None);
            }
        });
        if let Some(logger) = &self.logger {
            if let Some(error) = &logger.error {
                ui.label(RichText::new(error).small().color(ui.visuals().error_fg_color));
            }
        }
        if let Some(message) = &self.log_message {
            ui.label(RichText::new(message).small());
        }
        ui.label(RichText::new("Logs are appended to. Rules can start and stop logging when a pattern arrives. The Hex view can export the packet list as CSV or text.").small().weak());
    }

    fn show_settings(&mut self, ui: &mut egui::Ui) {
        let settings = &mut self.settings;
        egui::Grid::new(egui::Id::unique(("mimir-comm-settings", self.id))).num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            ui.label("Character set");
            egui::ComboBox::from_id_salt(("mimir-codepage", self.id)).selected_text(settings.codepage.label()).width(170.0).show_ui(ui, |ui| {
                for page in CodePage::ALL {
                    ui.selectable_value(&mut settings.codepage, page, page.label());
                }
            });
            ui.end_row();
            ui.label("Typing");
            ui.horizontal(|ui| {
                ui.radio_value(&mut settings.line_mode, false, "Each key").on_hover_text("Send every key at once");
                ui.radio_value(&mut settings.line_mode, true, "Whole lines").on_hover_text("Edit a line here and send it with Enter");
            });
            ui.end_row();
            ui.label("Local echo");
            ui.horizontal(|ui| {
                ui.radio_value(&mut settings.echo, Echo::Auto, "Automatic");
                ui.radio_value(&mut settings.echo, Echo::On, "On");
                ui.radio_value(&mut settings.echo, Echo::Off, "Off");
            });
            ui.end_row();
            ui.label("Enter sends");
            ui.horizontal(|ui| {
                ui.radio_value(&mut settings.enter, Enter::Cr, "CR");
                ui.radio_value(&mut settings.enter, Enter::Lf, "LF");
                ui.radio_value(&mut settings.enter, Enter::CrLf, "CR+LF");
            });
            ui.end_row();
            ui.label("Received lines");
            ui.vertical(|ui| {
                ui.radio_value(&mut settings.rx_newline, RxNewline::AsIs, "As received");
                ui.radio_value(&mut settings.rx_newline, RxNewline::LfToCrLf, "LF starts a new line");
                ui.radio_value(&mut settings.rx_newline, RxNewline::CrToCrLf, "CR starts a new line");
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut settings.show_controls, "Show control characters (STX, ACK, NAK...)");
            ui.end_row();
        });
        if self.protocol == Protocol::Telnet {
            ui.add_space(8.0);
            ui.label(RichText::new("Telnet negotiation").strong());
            let config = &mut self.settings.telnet;
            egui::Grid::new(egui::Id::unique(("mimir-telnet-settings", self.id))).num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Terminal type");
                ui.add(egui::TextEdit::singleline(&mut config.terminal_type).desired_width(150.0));
                ui.end_row();
                ui.label("");
                ui.vertical(|ui| {
                    ui.checkbox(&mut config.naws, "Send the window size (NAWS)");
                    ui.checkbox(&mut config.ttype, "Send the terminal type");
                    ui.checkbox(&mut config.sga, "Suppress go-ahead");
                    ui.checkbox(&mut config.server_echo, "Let the server echo");
                    ui.checkbox(&mut config.binary, "Binary transmission");
                });
                ui.end_row();
            });
            ui.label(RichText::new("These apply from the next connection; the Telnet tool changes options now.").small().weak());
        }
        ui.add_space(8.0);
        ui.label(RichText::new(format!("Remembered for {}.", self.key)).small().weak());
    }

    pub fn test(&mut self, command: &str) -> Result<(), String> {
        let (verb, rest) = command.split_once(' ').unwrap_or((command, ""));
        let on = |text: &str| matches!(text.trim(), "on" | "1" | "true");
        match verb {
            "view" => self.view = if rest == "hex" { View::Hex } else { View::Terminal },
            "tool" => self.tool = Tool::from_name(rest.trim()),
            "notools" => self.tool = None,
            "send" => {
                self.send_text = rest.to_string();
                self.send_hex = false;
                self.send_box();
            },
            "sendhex" => {
                self.send_text = rest.to_string();
                self.send_hex = true;
                self.send_box();
            },
            "crc" => {
                self.crc_on = !rest.is_empty();
                if let Some(index) = checksum::find(rest.trim()) {
                    self.crc_index = index;
                }
            },
            "buffer" => {
                let (text, every) = rest.split_once('|').unwrap_or((rest, ""));
                let hex = text.starts_with("hex:");
                let mut buffer = Buffer::new(text.trim_start_matches("hex:"), hex);
                if let Ok(every) = every.trim().parse::<u64>() {
                    buffer.every = every;
                    buffer.repeat = true;
                }
                self.buffers.push(buffer);
            },
            "stopbuffers" => {
                for buffer in &mut self.buffers {
                    buffer.repeat = false;
                }
            },
            "rule" => {
                let parts: Vec<&str> = rest.split('|').collect();
                let mut rule = Rule { pattern: parts.first().unwrap_or(&"").to_string(), ..Rule::default() };
                for part in &parts[1..] {
                    match part.split_once('=') {
                        Some(("reply", value)) => rule.reply = value.to_string(),
                        Some(("kind", "hex")) => rule.kind = rules::Match::Hex,
                        Some(("kind", "regex")) => rule.kind = rules::Match::Regex,
                        Some(("log", "start")) => rule.log = LogAction::Start,
                        Some(("log", "stop")) => rule.log = LogAction::Stop,
                        _ if *part == "alarm" => rule.alarm = true,
                        _ if *part == "once" => rule.once = true,
                        _ => {},
                    }
                }
                self.settings.rules.push(rule);
            },
            "log" => {
                let (mode, path) = rest.split_once(' ').unwrap_or((rest, ""));
                self.log_mode = match mode {
                    "text" => LogMode::Text,
                    "stripped" => LogMode::Stripped,
                    "binary" => LogMode::Binary,
                    _ => LogMode::Packets,
                };
                self.log_path = path.to_string();
                if !path.is_empty() && mode != "path" {
                    self.start_log(None);
                }
            },
            "logstop" => self.stop_log(),
            "export" => {
                let (kind, path) = rest.split_once(' ').unwrap_or(("csv", rest));
                let count = self.traffic.export(std::path::Path::new(path), kind == "csv", self.settings.codepage)?;
                self.note(format!("Exported {count} packets."));
            },
            "find" => {
                self.traffic.search = rest.to_string();
                self.traffic.find_next();
            },
            "filter" => self.traffic.set_filter(rest, !rest.is_empty()),
            "codepage" => self.settings.codepage = CodePage::from_key(rest.trim()),
            "linemode" => self.settings.line_mode = on(rest),
            "echo" => {
                self.settings.echo = match rest.trim() {
                    "on" => Echo::On,
                    "off" => Echo::Off,
                    _ => Echo::Auto,
                }
            },
            "enter" => self.settings.enter = enter_from(rest.trim(), self.settings.enter),
            "rxnewline" => {
                self.settings.rx_newline = match rest.trim() {
                    "lf" => RxNewline::LfToCrLf,
                    "cr" => RxNewline::CrToCrLf,
                    _ => RxNewline::AsIs,
                }
            },
            "controls" => self.settings.show_controls = on(rest),
            "rts" => {
                self.rts = on(rest);
                self.controls.push(Control::Rts(self.rts));
            },
            "dtr" => {
                self.dtr = on(rest);
                self.controls.push(Control::Dtr(self.dtr));
            },
            "break" => {
                self.brk = on(rest);
                self.controls.push(Control::Break(self.brk));
            },
            "timeout" => {
                self.settings.packet_timeout = rest.trim().parse().unwrap_or(0);
                self.controls.push(Control::PacketTimeout(self.settings.packet_timeout));
            },
            "telnet" => {
                let code = telnet::COMMANDS.iter().find(|(_, name, _)| name.eq_ignore_ascii_case(rest.trim())).map(|(code, _, _)| *code).ok_or("unknown command")?;
                self.telnet_command(code);
            },
            "topt" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if let [side, option, state] = parts[..] {
                    let option = option.parse().map_err(|_| "bad option")?;
                    self.controls.push(Control::TelnetOption { local: side == "local", option, enable: on(state) });
                }
            },
            "keepalive" => {
                self.settings.keepalive = rest.trim().parse().unwrap_or(0);
                self.controls.push(Control::KeepAlive(self.settings.keepalive));
            },
            "modbus" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.first() == Some(&"tcp") {
                    self.modbus.mode = crate::modbus::Mode::Tcp;
                    self.modbus.host = parts.get(1).unwrap_or(&"127.0.0.1").to_string();
                    self.modbus.port = parts.get(2).and_then(|port| port.parse().ok()).unwrap_or(502);
                } else {
                    self.modbus.mode = crate::modbus::Mode::Rtu;
                }
                let numbers: Vec<&str> = parts.iter().skip(if parts.first() == Some(&"tcp") { 3 } else { 1 }).copied().collect();
                if let [unit, function, address, rest_values @ ..] = &numbers[..] {
                    self.modbus.unit = unit.parse().unwrap_or(1);
                    self.modbus.function = function.parse().unwrap_or(3);
                    self.modbus.address = address.parse().unwrap_or(0);
                    if matches!(self.modbus.function, 1..=4) {
                        self.modbus.count = rest_values.first().and_then(|count| count.parse().ok()).unwrap_or(1);
                    } else {
                        self.modbus.values = rest_values.join(",");
                    }
                    self.modbus.request();
                }
            },
            "forward" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                match parts.first().copied() {
                    Some("stop") => self.bridge.stop(),
                    Some(kind) => {
                        self.bridge.mode = match kind {
                            "tcpclient" => crate::bridge::Mode::TcpClient,
                            "udp" => crate::bridge::Mode::Udp,
                            "post" => crate::bridge::Mode::HttpPost,
                            "get" => crate::bridge::Mode::HttpGet,
                            _ => crate::bridge::Mode::TcpServer,
                        };
                        if let Some(target) = parts.get(1) {
                            if target.starts_with("http") {
                                self.bridge.url = target.to_string();
                            } else if let Some((host, port)) = target.rsplit_once(':') {
                                self.bridge.host = host.to_string();
                                self.bridge.port = port.parse().unwrap_or(7000);
                            } else {
                                self.bridge.port = target.parse().unwrap_or(7000);
                            }
                        }
                        if let Some(local) = parts.get(2) {
                            self.bridge.local_port = local.parse().unwrap_or(7001);
                        }
                        self.bridge.start();
                    },
                    None => {},
                }
            },
            "script" => {
                self.script.path = rest.to_string();
                self.script.start();
            },
            "scriptstop" => self.script.stop(),
            "share" => {
                self.splitter = Some(Splitter::new(rest.trim().parse().unwrap_or(1))?);
                if let Some(splitter) = &self.splitter {
                    let list: Vec<String> = splitter.links.iter().zip(&splitter.devices).map(|(link, device)| link.as_ref().map(|link| link.display().to_string()).unwrap_or_else(|| device.clone())).collect();
                    self.note(format!("Shared as {}", list.join(", ")));
                }
            },
            "password" => {
                self.password = Some(rest.to_string());
                for (text, hex) in std::mem::take(&mut self.password_wait) {
                    self.queue_reply(&text, hex);
                }
            },
            _ => return Err(format!("unknown command {verb}")),
        }
        Ok(())
    }

    pub fn status_line(&self) -> String {
        let mut parts = vec![format!("rx={} tx={} packets={} alarms={}", self.traffic.total_rx, self.traffic.total_tx, self.traffic.len(), self.alarm_count)];
        if let Some(splitter) = &self.splitter {
            parts.push(format!("shared={}", splitter.devices.join(",")));
        }
        parts.push(format!("modbus={}", self.modbus.status));
        parts.push(format!("forward={}", self.bridge.status));
        parts.push(format!("script={}", self.script.log.iter().last().cloned().unwrap_or_default()));
        parts.join(" | ")
    }
}
