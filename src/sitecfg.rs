// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::RichText;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProxyKind {
    None,
    Socks5,
    Http,
    FtpUser,
}

impl ProxyKind {
    pub fn label(self) -> &'static str {
        match self {
            ProxyKind::None => "No proxy",
            ProxyKind::Socks5 => "SOCKS5",
            ProxyKind::Http => "HTTP CONNECT",
            ProxyKind::FtpUser => "FTP proxy (USER user@host)",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ProxyKind::None => "none",
            ProxyKind::Socks5 => "socks5",
            ProxyKind::Http => "http",
            ProxyKind::FtpUser => "ftpuser",
        }
    }

    fn from_key(key: &str) -> ProxyKind {
        match key {
            "socks5" => ProxyKind::Socks5,
            "http" => ProxyKind::Http,
            "ftpuser" => ProxyKind::FtpUser,
            _ => ProxyKind::None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransferMode {
    Binary,
    Ascii,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ForwardKind {
    Local,
    Remote,
    Dynamic,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Forward {
    pub kind: ForwardKind,
    pub bind: String,
    pub port: u16,
    pub host: String,
    pub host_port: u16,
}

impl Forward {
    pub fn parse(text: &str) -> Result<Forward, String> {
        let text = text.trim();
        let (kind, rest) = match text.split_once(|c: char| c == ' ' || c == ':') {
            Some((head, rest)) if head.eq_ignore_ascii_case("L") || head.eq_ignore_ascii_case("-L") => (ForwardKind::Local, rest),
            Some((head, rest)) if head.eq_ignore_ascii_case("R") || head.eq_ignore_ascii_case("-R") => (ForwardKind::Remote, rest),
            Some((head, rest)) if head.eq_ignore_ascii_case("D") || head.eq_ignore_ascii_case("-D") => (ForwardKind::Dynamic, rest),
            _ => return Err(format!("\u{201c}{text}\u{201d} must start with L, R or D.")),
        };
        let parts = split_address(rest.trim());
        let number = |part: &str| part.parse::<u16>().map_err(|_| format!("\u{201c}{part}\u{201d} is not a port number."));
        let default_bind = if kind == ForwardKind::Remote { "localhost" } else { "127.0.0.1" };
        match (kind, parts.len()) {
            (ForwardKind::Dynamic, 1) => Ok(Forward { kind, bind: default_bind.into(), port: number(&parts[0])?, host: String::new(), host_port: 0 }),
            (ForwardKind::Dynamic, 2) => Ok(Forward { kind, bind: parts[0].clone(), port: number(&parts[1])?, host: String::new(), host_port: 0 }),
            (ForwardKind::Dynamic, _) => Err("A dynamic tunnel is D:[address:]port.".into()),
            (_, 3) => Ok(Forward { kind, bind: default_bind.into(), port: number(&parts[0])?, host: parts[1].clone(), host_port: number(&parts[2])? }),
            (_, 4) => Ok(Forward { kind, bind: parts[0].clone(), port: number(&parts[1])?, host: parts[2].clone(), host_port: number(&parts[3])? }),
            _ => Err("A tunnel is L:[address:]port:host:hostport or R:[address:]port:host:hostport.".into()),
        }
    }

    pub fn text(&self) -> String {
        let wrap = |host: &str| if host.contains(':') { format!("[{host}]") } else { host.to_string() };
        match self.kind {
            ForwardKind::Dynamic => format!("D:{}:{}", wrap(&self.bind), self.port),
            ForwardKind::Local => format!("L:{}:{}:{}:{}", wrap(&self.bind), self.port, wrap(&self.host), self.host_port),
            ForwardKind::Remote => format!("R:{}:{}:{}:{}", wrap(&self.bind), self.port, wrap(&self.host), self.host_port),
        }
    }

    pub fn describe(&self) -> String {
        match self.kind {
            ForwardKind::Local => format!("Local {}:{} to {}:{} on the server side", self.bind, self.port, self.host, self.host_port),
            ForwardKind::Remote => format!("Server {}:{} to {}:{} on this computer", self.bind, self.port, self.host, self.host_port),
            ForwardKind::Dynamic => format!("SOCKS proxy on {}:{}", self.bind, self.port),
        }
    }
}

fn split_address(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('[') {
            if let Some(close) = after.find(']') {
                parts.push(after[..close].to_string());
                rest = after[close + 1..].trim_start_matches(':');
                continue;
            }
        }
        match rest.split_once(':') {
            Some((head, tail)) => {
                parts.push(head.to_string());
                rest = tail;
            },
            None => {
                parts.push(rest.to_string());
                rest = "";
            },
        }
    }
    parts
}

#[derive(Clone, PartialEq, Debug)]
pub struct Extra {
    pub folder: String,
    pub proxy: ProxyKind,
    pub proxy_host: String,
    pub proxy_port: u16,
    pub proxy_user: String,
    pub local_path: String,
    pub mode: TransferMode,
    pub keepalive: u32,
    pub reconnect: bool,
    pub jump: String,
    pub forwards: Vec<Forward>,
    pub x11: bool,
    pub agent_forward: bool,
    pub kex: String,
    pub ciphers: String,
    pub macs: String,
    pub host_keys: String,
    pub remember: bool,
    pub domain: String,
    pub clipboard: bool,
}

impl Default for Extra {
    fn default() -> Self {
        Self {
            folder: String::new(),
            proxy: ProxyKind::None,
            proxy_host: String::new(),
            proxy_port: 1080,
            proxy_user: String::new(),
            local_path: String::new(),
            mode: TransferMode::Binary,
            keepalive: 30,
            reconnect: false,
            jump: String::new(),
            forwards: Vec::new(),
            x11: false,
            agent_forward: false,
            kex: String::new(),
            ciphers: String::new(),
            macs: String::new(),
            host_keys: String::new(),
            remember: false,
            domain: String::new(),
            clipboard: true,
        }
    }
}

impl Extra {
    pub fn read(&mut self, key: &str, value: &str) -> bool {
        match key {
            "folder" => self.folder = value.to_string(),
            "proxy" => self.proxy = ProxyKind::from_key(value),
            "proxy_host" => self.proxy_host = value.to_string(),
            "proxy_port" => self.proxy_port = value.parse().unwrap_or(1080),
            "proxy_user" => self.proxy_user = value.to_string(),
            "local_path" => self.local_path = value.to_string(),
            "mode" => self.mode = if value == "ascii" { TransferMode::Ascii } else { TransferMode::Binary },
            "keepalive" => self.keepalive = value.parse().unwrap_or(30),
            "reconnect" => self.reconnect = value == "1",
            "jump" => self.jump = value.to_string(),
            "forward" => {
                if let Ok(forward) = Forward::parse(value) {
                    self.forwards.push(forward);
                }
            },
            "x11" => self.x11 = value == "1",
            "agent_forward" => self.agent_forward = value == "1",
            "kex" => self.kex = value.to_string(),
            "ciphers" => self.ciphers = value.to_string(),
            "macs" => self.macs = value.to_string(),
            "host_keys" => self.host_keys = value.to_string(),
            "remember" => self.remember = value == "1",
            "domain" => self.domain = value.to_string(),
            "clipboard" => self.clipboard = value != "0",
            _ => return false,
        }
        true
    }

    pub fn write(&self) -> String {
        let clean = |text: &str| text.replace(['\n', '\r'], " ");
        let defaults = Extra::default();
        let mut out = String::new();
        let mut line = |key: &str, value: String| {
            out.push_str(key);
            out.push('=');
            out.push_str(&clean(&value));
            out.push('\n');
        };
        if !self.folder.is_empty() {
            line("folder", self.folder.clone());
        }
        if !self.domain.is_empty() {
            line("domain", self.domain.clone());
        }
        if !self.clipboard {
            line("clipboard", "0".into());
        }
        if self.proxy != ProxyKind::None {
            line("proxy", self.proxy.key().into());
            line("proxy_host", self.proxy_host.clone());
            line("proxy_port", self.proxy_port.to_string());
            line("proxy_user", self.proxy_user.clone());
        }
        if !self.local_path.is_empty() {
            line("local_path", self.local_path.clone());
        }
        if self.mode == TransferMode::Ascii {
            line("mode", "ascii".into());
        }
        if self.keepalive != defaults.keepalive {
            line("keepalive", self.keepalive.to_string());
        }
        if self.reconnect {
            line("reconnect", "1".into());
        }
        if !self.jump.is_empty() {
            line("jump", self.jump.clone());
        }
        for forward in &self.forwards {
            line("forward", forward.text());
        }
        if self.x11 {
            line("x11", "1".into());
        }
        if self.agent_forward {
            line("agent_forward", "1".into());
        }
        for (key, value) in [("kex", &self.kex), ("ciphers", &self.ciphers), ("macs", &self.macs), ("host_keys", &self.host_keys)] {
            if !value.trim().is_empty() {
                line(key, value.clone());
            }
        }
        if self.remember {
            line("remember", "1".into());
        }
        out
    }

    pub fn pool_key(&self) -> String {
        format!("{}|{}:{}|{}|{}|{}|{}|{}|{}|{}|{}", self.proxy.key(), self.proxy_host, self.proxy_port, self.proxy_user, self.jump, self.kex, self.ciphers, self.macs, self.host_keys, self.x11, self.agent_forward)
    }
}

pub fn clean_host(host: &str) -> String {
    host.trim().trim_start_matches('[').trim_end_matches(']').to_string()
}

pub struct OptionsState {
    pub forward_text: String,
    pub forward_error: Option<String>,
}

impl OptionsState {
    pub fn new() -> Self {
        Self { forward_text: String::new(), forward_error: None }
    }
}

pub fn options_ui(ui: &mut egui::Ui, extra: &mut Extra, uses_ssh: bool, ftp: bool, files: bool, state: &mut OptionsState) {
    egui::CollapsingHeader::new("Connection options").id_salt(egui::Id::unique(("mimir-site-options", files))).show(ui, |ui| {
        egui::Grid::new(egui::Id::unique(("mimir-site-grid", files))).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Folder in list");
            ui.add(egui::TextEdit::singleline(&mut extra.folder).hint_text("for example Work/Web servers").desired_width(260.0));
            ui.end_row();
            ui.label("Proxy");
            egui::ComboBox::from_id_salt("mimir-proxy-kind").selected_text(extra.proxy.label()).width(220.0).show_ui(ui, |ui| {
                for kind in [ProxyKind::None, ProxyKind::Socks5, ProxyKind::Http] {
                    ui.selectable_value(&mut extra.proxy, kind, kind.label());
                }
                if ftp {
                    ui.selectable_value(&mut extra.proxy, ProxyKind::FtpUser, ProxyKind::FtpUser.label());
                }
            });
            ui.end_row();
            if extra.proxy == ProxyKind::FtpUser && !ftp {
                extra.proxy = ProxyKind::None;
            }
            if extra.proxy != ProxyKind::None {
                ui.label("Proxy host");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut extra.proxy_host).hint_text("name or address").desired_width(180.0));
                    ui.label("Port");
                    ui.add(egui::DragValue::new(&mut extra.proxy_port).range(1..=65535));
                });
                ui.end_row();
                ui.label("Proxy user");
                ui.add(egui::TextEdit::singleline(&mut extra.proxy_user).hint_text("optional").desired_width(180.0));
                ui.end_row();
            }
            if files {
                ui.label("Local folder");
                ui.add(egui::TextEdit::singleline(&mut extra.local_path).hint_text("start folder on this computer").desired_width(260.0));
                ui.end_row();
            }
            if ftp {
                ui.label("Transfer mode");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut extra.mode, TransferMode::Binary, "Binary");
                    ui.radio_value(&mut extra.mode, TransferMode::Ascii, "ASCII");
                });
                ui.end_row();
            }
            ui.label("Keep-alive");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut extra.keepalive).range(0..=3600).suffix(" s"));
                ui.label(RichText::new("0 turns it off").weak());
            });
            ui.end_row();
            if uses_ssh {
                ui.label("Jump hosts");
                ui.add(egui::TextEdit::singleline(&mut extra.jump).hint_text("user@jump1:22,jump2 (or ProxyJump in ~/.ssh/config)").desired_width(260.0));
                ui.end_row();
                if !files {
                    ui.label("");
                    ui.checkbox(&mut extra.reconnect, "Reconnect automatically when the link drops");
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut extra.x11, "Forward X11 to this display");
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut extra.agent_forward, "Forward the ssh-agent to the server");
                    ui.end_row();
                }
                ui.label("Key exchange");
                ui.add(egui::TextEdit::singleline(&mut extra.kex).hint_text("default").desired_width(260.0));
                ui.end_row();
                ui.label("Ciphers");
                ui.add(egui::TextEdit::singleline(&mut extra.ciphers).hint_text("default").desired_width(260.0));
                ui.end_row();
                ui.label("MACs");
                ui.add(egui::TextEdit::singleline(&mut extra.macs).hint_text("default").desired_width(260.0));
                ui.end_row();
                ui.label("Host key types");
                ui.add(egui::TextEdit::singleline(&mut extra.host_keys).hint_text("default").desired_width(260.0));
                ui.end_row();
            }
        });
        if uses_ssh {
            ui.label(RichText::new(crate::ssh::algorithm_hint()).small().weak());
        }
        if uses_ssh && !files {
            ui.add_space(6.0);
            ui.label(RichText::new("Tunnels").strong());
            let mut remove = None;
            for (index, forward) in extra.forwards.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.monospace(forward.text());
                    if ui.small_button("Remove").clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                extra.forwards.remove(index);
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut state.forward_text).hint_text("L:8080:localhost:80, R:9000:localhost:22 or D:1080").desired_width(260.0));
                if ui.button("Add Tunnel").clicked() {
                    match Forward::parse(&state.forward_text) {
                        Ok(forward) => {
                            extra.forwards.push(forward);
                            state.forward_text.clear();
                            state.forward_error = None;
                        },
                        Err(error) => state.forward_error = Some(error),
                    }
                }
            });
            if let Some(error) = &state.forward_error {
                ui.label(RichText::new(error.as_str()).color(ui.visuals().error_fg_color));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_forwards() {
        let forward = Forward::parse("L:8080:localhost:80").unwrap();
        assert_eq!(forward.kind, ForwardKind::Local);
        assert_eq!(forward.port, 8080);
        assert_eq!(forward.host, "localhost");
        assert_eq!(forward.host_port, 80);
        let forward = Forward::parse("R:[::1]:9000:[fe80::1]:22").unwrap();
        assert_eq!(forward.bind, "::1");
        assert_eq!(forward.host, "fe80::1");
        let forward = Forward::parse("D:1080").unwrap();
        assert_eq!(forward.kind, ForwardKind::Dynamic);
        assert_eq!(Forward::parse(&forward.text()).unwrap(), forward);
        assert!(Forward::parse("X:1").is_err());
    }

    #[test]
    fn round_trips() {
        let mut extra = Extra { folder: "Work/Web".into(), proxy: ProxyKind::Socks5, proxy_host: "::1".into(), jump: "a,b".into(), ..Default::default() };
        extra.forwards.push(Forward::parse("D:1080").unwrap());
        let mut back = Extra::default();
        for line in extra.write().lines() {
            let (key, value) = line.split_once('=').unwrap();
            assert!(back.read(key, value));
        }
        assert_eq!(back, extra);
    }
}
