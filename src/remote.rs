// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use egui::RichText;
use tokio::sync::oneshot;

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static WAKE: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> = Mutex::new(None);

pub fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("mimir-net")
            .enable_all()
            .build()
            .expect("could not start the network runtime")
    })
}

pub fn init(wake: Arc<dyn Fn() + Send + Sync>) {
    if let Ok(mut slot) = WAKE.lock() {
        *slot = Some(wake);
    }
}

pub fn wake() {
    let wake = WAKE.lock().ok().and_then(|slot| slot.clone());
    if let Some(wake) = wake {
        wake();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Protocol {
    Ssh,
    Telnet,
    Raw,
    Serial,
    Local,
    Sftp,
    Ftp,
    Ftps,
    Vnc,
    Rdp,
}

impl Protocol {
    pub const TERMINAL: [Protocol; 5] = [Protocol::Ssh, Protocol::Telnet, Protocol::Raw, Protocol::Serial, Protocol::Local];
    pub const FILES: [Protocol; 3] = [Protocol::Sftp, Protocol::Ftp, Protocol::Ftps];
    pub const DESKTOP: [Protocol; 2] = [Protocol::Rdp, Protocol::Vnc];

    pub fn label(self) -> &'static str {
        match self {
            Protocol::Ssh => "SSH",
            Protocol::Telnet => "Telnet",
            Protocol::Raw => "Raw TCP",
            Protocol::Serial => "Serial",
            Protocol::Local => "Local shell",
            Protocol::Sftp => "SFTP",
            Protocol::Ftp => "FTP",
            Protocol::Ftps => "FTPS (FTP over TLS)",
            Protocol::Vnc => "VNC",
            Protocol::Rdp => "RDP (Windows Remote Desktop)",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Protocol::Ssh => "ssh",
            Protocol::Telnet => "telnet",
            Protocol::Raw => "raw",
            Protocol::Serial => "serial",
            Protocol::Local => "local",
            Protocol::Sftp => "sftp",
            Protocol::Ftp => "ftp",
            Protocol::Ftps => "ftps",
            Protocol::Vnc => "vnc",
            Protocol::Rdp => "rdp",
        }
    }

    fn from_key(key: &str) -> Option<Protocol> {
        Protocol::TERMINAL.into_iter().chain(Protocol::FILES).chain(Protocol::DESKTOP).find(|protocol| protocol.key() == key)
    }

    pub fn default_port(self) -> u16 {
        match self {
            Protocol::Ssh | Protocol::Sftp => 22,
            Protocol::Telnet | Protocol::Raw => 23,
            Protocol::Ftp | Protocol::Ftps => 21,
            Protocol::Vnc => 5900,
            Protocol::Rdp => 3389,
            Protocol::Serial | Protocol::Local => 0,
        }
    }

    pub fn is_files(self) -> bool {
        Protocol::FILES.contains(&self)
    }

    pub fn is_desktop(self) -> bool {
        Protocol::DESKTOP.contains(&self)
    }

    fn kind(self) -> Kind {
        if self.is_files() {
            Kind::Files
        } else if self.is_desktop() {
            Kind::Desktop
        } else {
            Kind::Terminal
        }
    }

    fn networked(self) -> bool {
        !matches!(self, Protocol::Serial | Protocol::Local)
    }

    fn has_user(self) -> bool {
        matches!(self, Protocol::Ssh | Protocol::Sftp | Protocol::Ftp | Protocol::Ftps | Protocol::Rdp)
    }

    fn uses_ssh(self) -> bool {
        matches!(self, Protocol::Ssh | Protocol::Sftp)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Terminal,
    Files,
    Desktop,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Enter {
    Cr,
    Lf,
    CrLf,
}

impl Enter {
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Enter::Cr => b"\r",
            Enter::Lf => b"\n",
            Enter::CrLf => b"\r\n",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Enter::Cr => "cr",
            Enter::Lf => "lf",
            Enter::CrLf => "crlf",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Parity {
    None,
    Even,
    Odd,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    None,
    Software,
    Hardware,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Profile {
    pub name: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key: String,
    pub path: String,
    pub active: bool,
    pub device: String,
    pub baud: u32,
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: u8,
    pub flow: Flow,
    pub enter: Enter,
    pub echo: bool,
    pub hex: bool,
    pub extra: crate::sitecfg::Extra,
}

impl Profile {
    pub fn new(protocol: Protocol) -> Self {
        Self {
            name: String::new(),
            protocol,
            host: String::new(),
            port: protocol.default_port(),
            user: String::new(),
            key: String::new(),
            path: String::new(),
            active: false,
            device: String::new(),
            baud: 115_200,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow: Flow::None,
            enter: Enter::Cr,
            echo: false,
            hex: false,
            extra: crate::sitecfg::Extra::default(),
        }
    }

    pub fn protocol_key(&self) -> &'static str {
        self.protocol.key()
    }

    pub fn label(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_string();
        }
        match self.protocol {
            Protocol::Local => "Local Shell".into(),
            Protocol::Serial => {
                let device = self.device.rsplit('/').next().unwrap_or(&self.device);
                format!("{device} {}", self.baud)
            },
            _ => {
                let host = self.host.trim();
                let user = self.user.trim();
                if user.is_empty() { host.to_string() } else { format!("{user}@{host}") }
            },
        }
    }

    pub fn address(&self) -> String {
        match self.protocol {
            Protocol::Local => String::new(),
            Protocol::Serial => format!("serial:{}?baud={}", self.device, self.baud),
            _ => {
                let user = if self.user.trim().is_empty() { String::new() } else { format!("{}@", self.user.trim()) };
                let host = self.host.trim();
                let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
                let port = if self.port == self.protocol.default_port() || self.port == 0 { String::new() } else { format!(":{}", self.port) };
                format!("{}://{user}{host}{port}", self.protocol.key())
            },
        }
    }

    pub fn from_url(text: &str) -> Option<(Profile, Option<String>)> {
        let text = text.trim();
        let (scheme, _) = text.split_once(':')?;
        let protocol = match scheme.to_ascii_lowercase().as_str() {
            "ssh" => Protocol::Ssh,
            "telnet" => Protocol::Telnet,
            "raw" => Protocol::Raw,
            "sftp" => Protocol::Sftp,
            "ftp" => Protocol::Ftp,
            "ftps" => Protocol::Ftps,
            "serial" => Protocol::Serial,
            "vnc" => Protocol::Vnc,
            "rdp" => Protocol::Rdp,
            _ => return None,
        };
        let mut profile = Profile::new(protocol);
        if protocol == Protocol::Serial {
            let rest = &text[scheme.len() + 1..];
            let rest = rest.trim_start_matches("//");
            let (device, query) = rest.split_once('?').unwrap_or((rest, ""));
            profile.device = decode(device);
            for pair in query.split('&') {
                if let Some(("baud", value)) = pair.split_once('=') {
                    if let Ok(baud) = value.parse() {
                        profile.baud = baud;
                    }
                }
            }
            return (!profile.device.is_empty()).then_some((profile, None));
        }
        let url = url::Url::parse(text).ok()?;
        let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']').to_string();
        if host.is_empty() {
            return None;
        }
        profile.host = host;
        profile.port = url.port().unwrap_or(protocol.default_port());
        profile.user = decode(url.username());
        if protocol.is_files() {
            let path = decode(url.path());
            if path != "/" || protocol != Protocol::Sftp {
                profile.path = path;
            }
            if profile.path == "/" && protocol == Protocol::Sftp {
                profile.path.clear();
            }
        }
        let password = url.password().map(decode);
        Some((profile, password))
    }
}

fn decode(text: &str) -> String {
    percent_encoding::percent_decode_str(text).decode_utf8_lossy().into_owned()
}

fn sessions_path() -> Option<PathBuf> {
    crate::settings::config_dir().map(|dir| dir.join("sessions"))
}

pub fn load_sessions() -> Vec<Profile> {
    let Some(text) = sessions_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
        return Vec::new();
    };
    let mut sessions = Vec::new();
    for block in text.split("\n\n") {
        let mut profile = Profile::new(Protocol::Ssh);
        let mut valid = false;
        for line in block.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.to_string();
            match key.trim() {
                "name" => profile.name = value,
                "protocol" => {
                    if let Some(protocol) = Protocol::from_key(&value) {
                        profile.protocol = protocol;
                        valid = true;
                    }
                },
                "host" => profile.host = value,
                "port" => profile.port = value.parse().unwrap_or(profile.port),
                "user" => profile.user = value,
                "key" => profile.key = value,
                "path" => profile.path = value,
                "active" => profile.active = value == "1",
                "device" => profile.device = value,
                "baud" => profile.baud = value.parse().unwrap_or(profile.baud),
                "data_bits" => profile.data_bits = value.parse().unwrap_or(8),
                "parity" => {
                    profile.parity = match value.as_str() {
                        "even" => Parity::Even,
                        "odd" => Parity::Odd,
                        _ => Parity::None,
                    }
                },
                "stop_bits" => profile.stop_bits = value.parse().unwrap_or(1),
                "flow" => {
                    profile.flow = match value.as_str() {
                        "software" => Flow::Software,
                        "hardware" => Flow::Hardware,
                        _ => Flow::None,
                    }
                },
                "enter" => {
                    profile.enter = match value.as_str() {
                        "lf" => Enter::Lf,
                        "crlf" => Enter::CrLf,
                        _ => Enter::Cr,
                    }
                },
                "echo" => profile.echo = value == "1",
                "hex" => profile.hex = value == "1",
                other => {
                    profile.extra.read(other, &value);
                },
            }
        }
        if valid && !profile.name.trim().is_empty() {
            sessions.push(profile);
        }
    }
    sessions
}

pub fn save_sessions(sessions: &[Profile]) -> Result<(), String> {
    let path = sessions_path().ok_or("no configuration folder")?;
    let clean = |text: &str| text.replace(['\n', '\r'], " ");
    let mut out = String::new();
    for profile in sessions {
        let parity = match profile.parity {
            Parity::None => "none",
            Parity::Even => "even",
            Parity::Odd => "odd",
        };
        let flow = match profile.flow {
            Flow::None => "none",
            Flow::Software => "software",
            Flow::Hardware => "hardware",
        };
        out.push_str(&format!(
            "name={}\nprotocol={}\nhost={}\nport={}\nuser={}\nkey={}\npath={}\nactive={}\ndevice={}\nbaud={}\ndata_bits={}\nparity={parity}\nstop_bits={}\nflow={flow}\nenter={}\necho={}\nhex={}\n{}\n",
            clean(&profile.name),
            profile.protocol.key(),
            clean(&profile.host),
            profile.port,
            clean(&profile.user),
            clean(&profile.key),
            clean(&profile.path),
            u8::from(profile.active),
            clean(&profile.device),
            profile.baud,
            profile.data_bits,
            profile.stop_bits,
            profile.enter.key(),
            u8::from(profile.echo),
            u8::from(profile.hex),
            profile.extra.write(),
        ));
    }
    crate::settings::write_atomic(&path, &out)
}

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

pub fn expand_home(text: &str) -> PathBuf {
    if let Some(rest) = text.strip_prefix("~/") {
        home().join(rest)
    } else if text == "~" {
        home()
    } else {
        PathBuf::from(text)
    }
}

#[derive(Default, Debug)]
pub struct HostConfig {
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_files: Vec<PathBuf>,
    pub proxy_jump: Option<String>,
    pub alive_interval: Option<u32>,
    pub forward_agent: Option<bool>,
    pub forward_x11: Option<bool>,
    pub certificate_files: Vec<PathBuf>,
}

fn pattern_matches(pattern: &str, text: &str) -> bool {
    fn inner(pattern: &[char], text: &[char]) -> bool {
        match pattern.first() {
            None => text.is_empty(),
            Some('*') => (0..=text.len()).any(|skip| inner(&pattern[1..], &text[skip..])),
            Some('?') => !text.is_empty() && inner(&pattern[1..], &text[1..]),
            Some(c) => text.first().is_some_and(|t| t.eq_ignore_ascii_case(c)) && inner(&pattern[1..], &text[1..]),
        }
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    inner(&pattern, &text)
}

pub fn ssh_config(alias: &str) -> HostConfig {
    let mut config = HostConfig::default();
    let path = home().join(".ssh/config");
    let Ok(text) = std::fs::read_to_string(path) else {
        return config;
    };
    let mut applies = true;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((key, value)) => (key.to_ascii_lowercase(), value.trim().trim_start_matches('=').trim().trim_matches('"').to_string()),
            None => continue,
        };
        match key.as_str() {
            "host" => {
                let mut matched = false;
                let mut negated = false;
                for pattern in value.split_whitespace() {
                    if let Some(pattern) = pattern.strip_prefix('!') {
                        if pattern_matches(pattern, alias) {
                            negated = true;
                        }
                    } else if pattern_matches(pattern, alias) {
                        matched = true;
                    }
                }
                applies = matched && !negated;
            },
            "match" => applies = false,
            _ if !applies => {},
            "hostname" if config.host_name.is_none() => config.host_name = Some(value.replace("%h", alias)),
            "user" if config.user.is_none() => config.user = Some(value),
            "port" if config.port.is_none() => config.port = value.parse().ok(),
            "identityfile" => config.identity_files.push(expand_home(&value)),
            "certificatefile" => config.certificate_files.push(expand_home(&value)),
            "proxyjump" if config.proxy_jump.is_none() => config.proxy_jump = Some(value),
            "serveraliveinterval" if config.alive_interval.is_none() => config.alive_interval = value.parse().ok(),
            "forwardagent" if config.forward_agent.is_none() => config.forward_agent = Some(value.eq_ignore_ascii_case("yes")),
            "forwardx11" if config.forward_x11.is_none() => config.forward_x11 = Some(value.eq_ignore_ascii_case("yes")),
            _ => {},
        }
    }
    config
}

pub enum Ask {
    HostKey { host: String, algorithm: String, fingerprint: String, changed: bool },
    Secret { title: String, prompt: String, echo: bool },
    Certificate { host: String, fingerprint: String, problem: String },
}

pub struct Question {
    pub ask: Ask,
    pub reply: Option<oneshot::Sender<Option<String>>>,
    pub text: String,
    focused: bool,
}

impl Question {
    pub fn new(ask: Ask, reply: oneshot::Sender<Option<String>>) -> Self {
        Self { ask, reply: Some(reply), text: String::new(), focused: false }
    }

    fn answer(&mut self, value: Option<String>) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(value);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let mut reply: Option<Option<String>> = None;
        let pal = crate::toolstyle::pal(ui);
        let error = pal.danger;
        crate::settingsui::dialog_frame(&pal).show(ui, |ui| {
            crate::toolstyle::apply(ui, &pal);
            ui.set_max_width(560.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            match &self.ask {
                Ask::HostKey { host, algorithm, fingerprint, changed } => {
                    let changed = *changed;
                    if changed {
                        ui.label(crate::settingsui::bold("The host key has changed", 20.0).color(error));
                        ui.add_space(4.0);
                        ui.label(format!(
                            "The key that {host} sent does not match the one saved in your known hosts file. \
                             Someone could be intercepting the connection, or the server was reinstalled."
                        ));
                    } else {
                        ui.label(crate::settingsui::bold("Unknown host", 20.0).color(pal.text));
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(crate::toolstyle::muted(&pal, format!("This is the first connection to {host}. Check that the fingerprint is the server's before you trust it."))).wrap());
                    }
                    ui.add_space(8.0);
                    egui::Frame::new().fill(pal.field).stroke(egui::Stroke::new(1.0, pal.tile_stroke)).corner_radius(8).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        egui::Grid::new(egui::Id::unique("mimir-host-key")).num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
                            ui.label(crate::toolstyle::muted(&pal, "Key type"));
                            ui.monospace(algorithm.as_str());
                            ui.end_row();
                            ui.label(crate::toolstyle::muted(&pal, "Fingerprint"));
                            ui.add(egui::Label::new(RichText::new(fingerprint.as_str()).monospace()).selectable(true));
                            ui.end_row();
                        });
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let save = if changed { "Replace Saved Key and Connect" } else { "Trust and Save" };
                        if crate::toolstyle::primary(ui, &pal, save).clicked() {
                            reply = Some(Some("save".into()));
                        }
                        if ui.button("Connect Once").clicked() {
                            reply = Some(Some("once".into()));
                        }
                        if ui.button("Cancel").clicked() {
                            reply = Some(None);
                        }
                    });
                },
                Ask::Certificate { host, fingerprint, problem } => {
                    ui.label(crate::settingsui::bold("Untrusted certificate", 20.0).color(error));
                    ui.add_space(4.0);
                    ui.label(format!("The TLS certificate of {host} could not be verified: {problem}"));
                    ui.add_space(8.0);
                    ui.label("SHA-256 fingerprint");
                    ui.add(egui::Label::new(RichText::new(fingerprint.as_str()).monospace()).selectable(true));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if crate::toolstyle::primary(ui, &pal, "Trust This Certificate").clicked() {
                            reply = Some(Some("save".into()));
                        }
                        if ui.button("Cancel").clicked() {
                            reply = Some(None);
                        }
                    });
                },
                Ask::Secret { title, prompt, echo } => {
                    ui.label(crate::settingsui::bold(title.as_str(), 20.0).color(pal.text));
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(crate::toolstyle::muted(&pal, prompt.as_str())).wrap());
                    ui.add_space(6.0);
                    let field = ui.add(egui::TextEdit::singleline(&mut self.text).password(!*echo).desired_width(320.0));
                    if !self.focused {
                        field.request_focus();
                        self.focused = true;
                    }
                    let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if crate::toolstyle::primary(ui, &pal, "OK").clicked() || enter {
                            let text = std::mem::take(&mut self.text);
                            reply = Some(Some(text));
                        }
                        if ui.button("Cancel").clicked() {
                            reply = Some(None);
                        }
                    });
                },
            }
        });
        match reply {
            Some(value) => {
                self.answer(value);
                true
            },
            None => false,
        }
    }
}

impl Drop for Question {
    fn drop(&mut self) {
        self.answer(None);
    }
}

pub type Asker = Arc<dyn Fn(Ask) -> oneshot::Receiver<Option<String>> + Send + Sync>;

pub struct Form {
    pub profile: Profile,
    pub password: String,
    sessions: Vec<Profile>,
    selected: Option<usize>,
    ports: Vec<String>,
    message: Option<String>,
    files: bool,
    kind: Kind,
    custom_baud: bool,
    options: crate::sitecfg::OptionsState,
    keys: Option<crate::sshkeys::Manager>,
    collapsed: std::collections::HashSet<String>,
}

pub enum FormAction {
    Connect,
    Tool(String),
}

const BAUDS: [u32; 15] = [300, 1200, 2400, 4800, 9600, 14_400, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 921_600, 1_000_000, 2_000_000];

impl Form {
    pub fn new(files: bool, profile: Option<Profile>) -> Self {
        Self::of_kind(if files { Kind::Files } else { Kind::Terminal }, profile)
    }

    pub fn of_kind(kind: Kind, profile: Option<Profile>) -> Self {
        let files = kind == Kind::Files;
        let profile = profile.unwrap_or_else(|| {
            Profile::new(match kind {
                Kind::Files => Protocol::Sftp,
                Kind::Desktop => Protocol::Rdp,
                Kind::Terminal => Protocol::Ssh,
            })
        });
        let custom_baud = !BAUDS.contains(&profile.baud);
        let mut form = Self {
            profile,
            password: String::new(),
            sessions: load_sessions().into_iter().filter(|session| session.protocol.kind() == kind).collect(),
            selected: None,
            ports: Vec::new(),
            message: None,
            files,
            kind,
            custom_baud,
            options: crate::sitecfg::OptionsState::new(),
            keys: None,
            collapsed: std::collections::HashSet::new(),
        };
        form.refresh_ports();
        form
    }

    pub fn open_keys(&mut self) {
        self.keys = Some(crate::sshkeys::Manager::new());
    }

    fn refresh_ports(&mut self) {
        self.ports = serialport::available_ports().map(|ports| ports.into_iter().map(|port| port.port_name).collect()).unwrap_or_default();
        self.ports.sort();
        if self.profile.device.is_empty() {
            if let Some(first) = self.ports.first() {
                self.profile.device = first.clone();
            }
        }
    }

    fn save_session(&mut self) {
        if crate::instance::private() {
            self.message = Some("Sessions are not saved in a private window.".into());
            return;
        }
        if self.profile.name.trim().is_empty() {
            self.profile.name = self.profile.label();
        }
        let mut all = load_sessions();
        match all.iter().position(|session| session.name == self.profile.name) {
            Some(index) => all[index] = self.profile.clone(),
            None => all.push(self.profile.clone()),
        }
        all.sort_by_key(|session| (session.extra.folder.to_lowercase(), session.name.to_lowercase()));
        self.message = Some(match save_sessions(&all) {
            Ok(()) => format!("Saved \u{201c}{}\u{201d}.", self.profile.name),
            Err(error) => format!("Could not save the session: {error}"),
        });
        if self.profile.extra.remember && !self.password.is_empty() {
            if let Err(error) = crate::secrets::save(&crate::secrets::account(&self.profile), &self.password) {
                self.message = Some(error);
            }
        } else if !self.profile.extra.remember {
            crate::secrets::forget(&crate::secrets::account(&self.profile));
        }
        self.sessions = all.into_iter().filter(|session| session.protocol.kind() == self.kind).collect();
        self.selected = self.sessions.iter().position(|session| session.name == self.profile.name);
    }

    fn delete_session(&mut self, name: &str) {
        let all: Vec<Profile> = load_sessions().into_iter().filter(|session| session.name != name).collect();
        if let Err(error) = save_sessions(&all) {
            self.message = Some(format!("Could not save the sessions: {error}"));
        }
        self.sessions = all.into_iter().filter(|session| session.protocol.kind() == self.kind).collect();
        self.selected = None;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, error: Option<&str>) -> Option<FormAction> {
        let mut action = None;
        let pal = crate::toolstyle::pal(ui);
        crate::toolstyle::apply(ui, &pal);
        let width = (ui.available_width() - 48.0).clamp(300.0, 900.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let left = ((ui.available_width() - width) / 2.0).max(0.0);
            ui.add_space(28.0);
            ui.horizontal_top(|ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width((width - 190.0).max(200.0));
                            let (eyebrow, title, subtitle) = match self.kind {
                                Kind::Files => ("File transfer", "New File Transfer", "Browse and transfer files over SFTP, FTP or FTPS."),
                                Kind::Desktop => ("Remote desktop", "New Remote Desktop", "See and control another computer over RDP or VNC, right in this tab."),
                                Kind::Terminal => ("Terminal", "New Terminal", "Open a shell on this computer, or connect over SSH, Telnet, raw TCP or a serial port."),
                            };
                            crate::toolstyle::header(ui, &pal, eyebrow, title, subtitle);
                        });
                        if self.kind == Kind::Terminal {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if crate::toolstyle::primary(ui, &pal, "Open a Local Shell").clicked() {
                                    self.profile = Profile::new(Protocol::Local);
                                    action = Some(FormAction::Connect);
                                }
                            });
                        }
                    });
                    if let Some(error) = error {
                        ui.add_space(10.0);
                        egui::Frame::new().fill(crate::settingsui::shade(pal.card, pal.danger, 0.12)).stroke(egui::Stroke::new(1.0, crate::settingsui::shade(pal.stroke, pal.danger, 0.5))).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                            ui.set_width(width - 26.0);
                            ui.add(egui::Label::new(RichText::new(error).color(pal.danger)).wrap());
                        });
                    }
                });
            });
            ui.add_space(18.0);
            ui.horizontal_top(|ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.set_width(236.0);
                    crate::toolstyle::section(ui, &pal, "Saved sessions");
                    ui.add_space(6.0);
                    crate::toolstyle::card_frame(&pal).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                        ui.set_min_height(280.0);
                        ui.set_width(214.0);
                        if self.sessions.is_empty() {
                            ui.add(egui::Label::new(crate::toolstyle::muted(&pal, if crate::instance::private() { "None saved." } else { "None yet. Fill in the form and choose Save Session." })).wrap());
                        }
                        let mut chosen = None;
                        let mut connect = false;
                        let mut delete = None;
                        let mut duplicate = None;
                        let mut folders: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
                        for session in &self.sessions {
                            let folder = session.extra.folder.trim().trim_matches('/');
                            let mut path = String::new();
                            for part in folder.split('/').map(str::trim).filter(|part| !part.is_empty()) {
                                if !path.is_empty() {
                                    path.push('/');
                                }
                                path.push_str(part);
                                folders.insert(path.clone());
                            }
                        }
                        let mut rows: Vec<(usize, Option<String>, Option<usize>)> = Vec::new();
                        fn walk(prefix: &str, depth: usize, folders: &std::collections::BTreeSet<String>, sessions: &[Profile], collapsed: &std::collections::HashSet<String>, rows: &mut Vec<(usize, Option<String>, Option<usize>)>) {
                            for folder in folders.iter().filter(|folder| folder.rsplit_once('/').map(|(head, _)| head).unwrap_or("") == prefix && !folder.is_empty()) {
                                rows.push((depth, Some(folder.clone()), None));
                                if !collapsed.contains(folder) {
                                    walk(folder, depth + 1, folders, sessions, collapsed, rows);
                                }
                            }
                            for (index, session) in sessions.iter().enumerate() {
                                let folder: Vec<&str> = session.extra.folder.trim().trim_matches('/').split('/').map(str::trim).filter(|part| !part.is_empty()).collect();
                                if folder.join("/") == prefix {
                                    rows.push((depth, None, Some(index)));
                                }
                            }
                        }
                        walk("", 0, &folders, &self.sessions, &self.collapsed, &mut rows);
                        let selected = self.selected;
                        let mut toggle = None;
                        for (depth, folder, index) in rows {
                            ui.horizontal(|ui| {
                                ui.add_space(depth as f32 * 14.0);
                                if let Some(folder) = folder {
                                    let open = !self.collapsed.contains(&folder);
                                    let name = folder.rsplit('/').next().unwrap_or(&folder).to_string();
                                    let response = ui.add(egui::Button::new(RichText::new(format!("      {name}")).strong()).frame(false));
                                    let center = egui::pos2(response.rect.min.x + 8.0, response.rect.center().y);
                                    let color = ui.visuals().text_color();
                                    let points = if open {
                                        vec![center + egui::vec2(-4.0, -2.5), center + egui::vec2(4.0, -2.5), center + egui::vec2(0.0, 3.0)]
                                    } else {
                                        vec![center + egui::vec2(-2.5, -4.0), center + egui::vec2(3.0, 0.0), center + egui::vec2(-2.5, 4.0)]
                                    };
                                    ui.painter().add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
                                    if response.clicked() {
                                        toggle = Some(folder);
                                    }
                                    return;
                                }
                                let Some(index) = index else {
                                    return;
                                };
                                let session = &self.sessions[index];
                                let response = ui.selectable_label(selected == Some(index), &session.name).on_hover_text(session.address());
                                if response.clicked() {
                                    chosen = Some(index);
                                }
                                if response.double_clicked() {
                                    chosen = Some(index);
                                    connect = true;
                                }
                                response.context_menu(|ui| {
                                    if ui.button("Connect").clicked() {
                                        chosen = Some(index);
                                        connect = true;
                                        ui.close();
                                    }
                                    if ui.button("Duplicate").clicked() {
                                        duplicate = Some(index);
                                        ui.close();
                                    }
                                    if ui.button("Delete").clicked() {
                                        delete = Some(session.name.clone());
                                        ui.close();
                                    }
                                });
                            });
                        }
                        if let Some(folder) = toggle {
                            if !self.collapsed.remove(&folder) {
                                self.collapsed.insert(folder);
                            }
                        }
                        if let Some(index) = duplicate {
                            let mut copy = self.sessions[index].clone();
                            let base = copy.name.clone();
                            let mut number = 2;
                            while self.sessions.iter().any(|session| session.name == format!("{base} ({number})")) {
                                number += 1;
                            }
                            copy.name = format!("{base} ({number})");
                            self.profile = copy;
                            self.save_session();
                        }
                        if let Some(index) = chosen {
                            self.selected = Some(index);
                            self.profile = self.sessions[index].clone();
                            self.password.clear();
                            self.custom_baud = !BAUDS.contains(&self.profile.baud);
                            if connect {
                                action = Some(FormAction::Connect);
                            }
                        }
                        if let Some(name) = delete {
                            self.delete_session(&name);
                        }
                    });
                });
                ui.add_space(18.0);
                ui.vertical(|ui| {
                    let right = (width - 254.0).max(360.0);
                    ui.set_width(right);
                    crate::toolstyle::section(ui, &pal, "Connection");
                    ui.add_space(6.0);
                    crate::toolstyle::card_frame(&pal).inner_margin(egui::Margin::same(18)).show(ui, |ui| {
                        ui.set_width(right - 38.0);
                        if self.fields(ui) {
                            action = Some(FormAction::Connect);
                        }
                        let protocol = self.profile.protocol;
                        if protocol.uses_ssh() || protocol.is_files() {
                            ui.add_space(8.0);
                            crate::sitecfg::options_ui(ui, &mut self.profile.extra, protocol.uses_ssh(), matches!(protocol, Protocol::Ftp | Protocol::Ftps), self.files, &mut self.options);
                        }
                        ui.add_space(14.0);
                        let private = crate::instance::private();
                        ui.horizontal(|ui| {
                            if crate::toolstyle::primary(ui, &pal, "Connect").clicked() {
                                action = Some(FormAction::Connect);
                            }
                            if !private {
                                ui.add_space(12.0);
                                ui.label(crate::toolstyle::muted(&pal, "Name"));
                                let hint = self.profile.label();
                                ui.add(egui::TextEdit::singleline(&mut self.profile.name).hint_text(hint).desired_width(150.0));
                                if ui.button("Save Session").clicked() {
                                    self.save_session();
                                }
                            }
                        });
                        if let Some(message) = &self.message {
                            ui.add_space(6.0);
                            ui.label(RichText::new(message).color(pal.accent_ink));
                        }
                        ui.add_space(10.0);
                        if private {
                            ui.add(egui::Label::new(crate::toolstyle::muted(&pal, "This is a private window, so Mimir saves no sessions or passwords here.").small()).wrap());
                        } else {
                            if self.profile.protocol.has_user() || self.profile.protocol.is_desktop() {
                                ui.checkbox(&mut self.profile.extra.remember, "Remember the password in the system keyring");
                            }
                            ui.add(egui::Label::new(crate::toolstyle::muted(&pal, "Passwords are only kept in the system keyring, never in Mimir's files. Otherwise Mimir asks for them when it connects.").small()).wrap());
                        }
                        if self.profile.protocol.uses_ssh() {
                            ui.add_space(8.0);
                            if ui.button("SSH Keys...").clicked() {
                                self.keys = Some(crate::sshkeys::Manager::new());
                            }
                        }
                    });
                    if self.kind == Kind::Terminal {
                        ui.add_space(16.0);
                        crate::toolstyle::section(ui, &pal, "Tools");
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for (label, name) in [("Hex Editor...", "hex"), ("USB Map", "usb"), ("Virtual Serial Ports", "ports")] {
                                if ui.button(label).clicked() {
                                    action = Some(FormAction::Tool(name.into()));
                                }
                            }
                        });
                    }
                    ui.add_space(24.0);
                });
            });
        });
        if matches!(action, Some(FormAction::Tool(_))) {
            return action;
        }
        if let Some(keys) = self.keys.as_mut() {
            let mut open = true;
            if let Some(path) = keys.window(ui.ctx(), &mut open) {
                self.profile.key = path;
            }
            if !open {
                self.keys = None;
            }
        }
        if action.is_some() && self.profile.protocol.networked() && self.profile.host.trim().is_empty() {
            self.message = Some("Enter a host name or address first.".into());
            return None;
        }
        if action.is_some() && self.profile.protocol == Protocol::Serial && self.profile.device.trim().is_empty() {
            self.message = Some("Choose a serial port first.".into());
            return None;
        }
        action
    }

    fn fields(&mut self, ui: &mut egui::Ui) -> bool {
        let mut submit = false;
        let protocols: &[Protocol] = match self.kind {
            Kind::Files => &Protocol::FILES,
            Kind::Desktop => &Protocol::DESKTOP,
            Kind::Terminal => &Protocol::TERMINAL,
        };
        let profile = &mut self.profile;
        egui::Grid::new(egui::Id::unique(("mimir-connect", self.kind as u8))).num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Protocol");
            let before = profile.protocol;
            egui::ComboBox::from_id_salt("mimir-protocol").selected_text(profile.protocol.label()).width(220.0).show_ui(ui, |ui| {
                for protocol in protocols {
                    ui.selectable_value(&mut profile.protocol, *protocol, protocol.label());
                }
            });
            if before != profile.protocol && (profile.port == before.default_port() || profile.port == 0) {
                profile.port = profile.protocol.default_port();
            }
            ui.end_row();
            let enter_pressed = |response: &egui::Response, ui: &egui::Ui| response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            match profile.protocol {
                Protocol::Local => {
                    ui.label("");
                    let (shell, _) = native_shell();
                    ui.label(RichText::new(format!("Runs {shell} on this computer.")).weak());
                    ui.end_row();
                },
                Protocol::Serial => {
                    ui.label("Port");
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("mimir-serial-port")
                            .selected_text(if profile.device.is_empty() { "None found" } else { profile.device.as_str() })
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for port in &self.ports {
                                    ui.selectable_value(&mut profile.device, port.clone(), port);
                                }
                            });
                        if ui.button("Refresh").clicked() {
                            self.ports = serialport::available_ports().map(|ports| ports.into_iter().map(|port| port.port_name).collect()).unwrap_or_default();
                            self.ports.sort();
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.add(egui::TextEdit::singleline(&mut profile.device).hint_text("or type a device path").desired_width(260.0));
                    ui.end_row();
                    ui.label("Baud rate");
                    ui.horizontal(|ui| {
                        let shown = if self.custom_baud { "Custom".to_string() } else { profile.baud.to_string() };
                        egui::ComboBox::from_id_salt("mimir-baud").selected_text(shown).width(110.0).show_ui(ui, |ui| {
                            for baud in BAUDS {
                                if ui.selectable_label(!self.custom_baud && profile.baud == baud, baud.to_string()).clicked() {
                                    profile.baud = baud;
                                    self.custom_baud = false;
                                }
                            }
                            if ui.selectable_label(self.custom_baud, "Custom").clicked() {
                                self.custom_baud = true;
                            }
                        });
                        if self.custom_baud {
                            ui.add(egui::DragValue::new(&mut profile.baud).range(50..=12_000_000));
                        }
                    });
                    ui.end_row();
                    ui.label("Data bits");
                    ui.horizontal(|ui| {
                        for bits in [5u8, 6, 7, 8] {
                            ui.radio_value(&mut profile.data_bits, bits, bits.to_string());
                        }
                    });
                    ui.end_row();
                    ui.label("Parity");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut profile.parity, Parity::None, "None");
                        ui.radio_value(&mut profile.parity, Parity::Even, "Even");
                        ui.radio_value(&mut profile.parity, Parity::Odd, "Odd");
                    });
                    ui.end_row();
                    ui.label("Stop bits");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut profile.stop_bits, 1, "1");
                        ui.radio_value(&mut profile.stop_bits, 2, "2");
                    });
                    ui.end_row();
                    ui.label("Flow control");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut profile.flow, Flow::None, "None");
                        ui.radio_value(&mut profile.flow, Flow::Software, "XON/XOFF");
                        ui.radio_value(&mut profile.flow, Flow::Hardware, "RTS/CTS");
                    });
                    ui.end_row();
                },
                _ => {
                    ui.label("Host");
                    ui.horizontal(|ui| {
                        let host = ui.add(egui::TextEdit::singleline(&mut profile.host).hint_text("name or address").desired_width(260.0));
                        if enter_pressed(&host, ui) {
                            submit = true;
                        }
                        ui.label("Port");
                        ui.add(egui::DragValue::new(&mut profile.port).range(1..=65535));
                    });
                    ui.end_row();
                    if profile.protocol.has_user() {
                        ui.label("User");
                        let hint = if profile.protocol.uses_ssh() {
                            std::env::var("USER").unwrap_or_default()
                        } else if profile.protocol == Protocol::Rdp {
                            "user name".to_string()
                        } else {
                            "anonymous".to_string()
                        };
                        let user = ui.add(egui::TextEdit::singleline(&mut profile.user).hint_text(hint).desired_width(260.0));
                        if enter_pressed(&user, ui) {
                            submit = true;
                        }
                        ui.end_row();
                        if profile.protocol == Protocol::Rdp {
                            ui.label("Domain");
                            let domain = ui.add(egui::TextEdit::singleline(&mut profile.extra.domain).hint_text("optional").desired_width(260.0));
                            if enter_pressed(&domain, ui) {
                                submit = true;
                            }
                            ui.end_row();
                        }
                        ui.label("Password");
                        let password = ui.add(
                            egui::TextEdit::singleline(&mut self.password)
                                .password(true)
                                .hint_text(if profile.protocol.uses_ssh() { "leave empty to use keys or be asked" } else { "leave empty to be asked" })
                                .desired_width(260.0),
                        );
                        if enter_pressed(&password, ui) {
                            submit = true;
                        }
                        ui.end_row();
                    }
                    if profile.protocol.uses_ssh() {
                        ui.label("Key file");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut profile.key).hint_text("automatic (~/.ssh, ssh-agent)").desired_width(260.0));
                            if ui.button("Browse...").clicked() {
                                if let Some(path) = rfd::FileDialog::new().set_title("Choose a Private Key").set_directory(home().join(".ssh")).pick_file() {
                                    profile.key = path.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                    }
                    if profile.protocol.is_files() {
                        ui.label("Folder");
                        ui.add(egui::TextEdit::singleline(&mut profile.path).hint_text("start folder (optional)").desired_width(260.0));
                        ui.end_row();
                    }
                    if matches!(profile.protocol, Protocol::Ftp | Protocol::Ftps) {
                        ui.label("");
                        ui.checkbox(&mut profile.active, "Active mode (passive is the default)");
                        ui.end_row();
                    }
                    if profile.protocol == Protocol::Vnc {
                        ui.label("Password");
                        let password = ui.add(egui::TextEdit::singleline(&mut self.password).password(true).hint_text("leave empty to be asked if the server needs one").desired_width(260.0));
                        if enter_pressed(&password, ui) {
                            submit = true;
                        }
                        ui.end_row();
                    }
                    if profile.protocol.is_desktop() {
                        ui.label("");
                        ui.checkbox(&mut profile.extra.clipboard, "Share the clipboard (text) with the remote computer");
                        ui.end_row();
                    }
                },
            }
            if matches!(profile.protocol, Protocol::Serial | Protocol::Raw) {
                ui.label("Enter sends");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut profile.enter, Enter::Cr, "CR");
                    ui.radio_value(&mut profile.enter, Enter::Lf, "LF");
                    ui.radio_value(&mut profile.enter, Enter::CrLf, "CR+LF");
                });
                ui.end_row();
                ui.label("");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut profile.echo, "Local echo");
                    ui.checkbox(&mut profile.hex, "Start in the hex view");
                });
                ui.end_row();
            }
        });
        submit
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls() {
        let (profile, password) = Profile::from_url("sftp://anna:secret@example.org:2222/srv/www").unwrap();
        assert_eq!(profile.protocol, Protocol::Sftp);
        assert_eq!(profile.user, "anna");
        assert_eq!(profile.port, 2222);
        assert_eq!(profile.path, "/srv/www");
        assert_eq!(password.as_deref(), Some("secret"));
        let (profile, _) = Profile::from_url("telnet://router:2323").unwrap();
        assert_eq!(profile.protocol, Protocol::Telnet);
        assert_eq!(profile.port, 2323);
        let (profile, _) = Profile::from_url("serial:/dev/ttyUSB0?baud=9600").unwrap();
        assert_eq!(profile.device, "/dev/ttyUSB0");
        assert_eq!(profile.baud, 9600);
        assert!(Profile::from_url("https://example.org").is_none());
    }

    #[test]
    fn matches_patterns() {
        assert!(pattern_matches("*.example.org", "a.example.org"));
        assert!(pattern_matches("web?", "web1"));
        assert!(!pattern_matches("web?", "web12"));
    }
}

#[cfg(target_os = "linux")]
fn account_shell() -> Option<String> {
    let entry = unsafe { libc::getpwuid(libc::getuid()) };
    if entry.is_null() {
        return None;
    }
    let shell = unsafe { std::ffi::CStr::from_ptr((*entry).pw_shell) }.to_string_lossy().into_owned();
    (!shell.is_empty() && std::path::Path::new(&shell).exists()).then_some(shell)
}

#[cfg(not(target_os = "linux"))]
fn account_shell() -> Option<String> {
    None
}

pub fn native_shell() -> (String, Vec<String>) {
    if cfg!(windows) {
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let powershell = format!("{system}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        if std::path::Path::new(&powershell).exists() {
            return (powershell, vec!["-NoLogo".into()]);
        }
        return (std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()), Vec::new());
    }
    let shell = account_shell()
        .or_else(|| std::env::var("SHELL").ok().filter(|shell| !shell.is_empty() && std::path::Path::new(shell).exists()))
        .unwrap_or_else(|| "/bin/sh".into());
    let arguments = if cfg!(target_os = "macos") { vec!["-l".to_string()] } else { Vec::new() };
    (shell, arguments)
}
