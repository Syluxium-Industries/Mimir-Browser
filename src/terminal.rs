// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::RichText;

use crate::remote::{Form, FormAction, Profile, Protocol, Question};
use crate::termio::{self, Link, Output};
use crate::termview::Screen;

enum Status {
    Setup,
    Connecting(String),
    Connected,
    Closed(Option<String>),
}

pub struct Terminal {
    pub id: u64,
    pub finished: bool,
    form: Form,
    profile: Option<Profile>,
    password: Option<String>,
    link: Option<Link>,
    screen: Screen,
    status: Status,
    question: Option<Question>,
    hex_column: usize,
    setup_error: Option<String>,
    copy: Option<String>,
    pending: bool,
    ssh_panel: crate::sshpanel::Panel,
    open_files: Option<Profile>,
}

impl Terminal {
    pub fn new(id: u64, profile: Option<Profile>, password: Option<String>) -> Self {
        let connect_now = profile.is_some();
        let mut terminal = Self {
            id,
            finished: false,
            form: Form::new(false, profile.clone()),
            profile: None,
            password: None,
            link: None,
            screen: Screen::new(id),
            status: Status::Setup,
            question: None,
            hex_column: 0,
            setup_error: None,
            copy: None,
            pending: false,
            ssh_panel: crate::sshpanel::Panel::new(),
            open_files: None,
        };
        if let Some(password) = password {
            terminal.form.password = password;
        }
        if connect_now {
            terminal.connect();
        }
        terminal
    }

    pub fn local(id: u64) -> Self {
        Self::new(id, Some(Profile::new(Protocol::Local)), None)
    }

    fn connect(&mut self) {
        let profile = self.form.profile.clone();
        let password = Some(std::mem::take(&mut self.form.password)).filter(|password| !password.is_empty()).or_else(|| self.password.clone());
        self.password = password.clone();
        self.screen = Screen::new(self.id);
        self.hex_column = 0;
        self.question = None;
        self.status = Status::Connecting(format!("Connecting to {}...", profile.label()));
        self.link = None;
        self.pending = true;
        self.profile = Some(profile);
        self.screen.focus_request = true;
    }

    fn reconnect(&mut self) {
        if let Some(profile) = self.profile.clone() {
            self.form.profile = profile;
            self.connect();
        }
    }

    pub fn label(&self) -> String {
        match (&self.status, &self.profile) {
            (Status::Setup, _) | (_, None) => "New Terminal".into(),
            (_, Some(profile)) => {
                let base = self.screen.title.clone().unwrap_or_else(|| profile.label());
                match self.status {
                    Status::Closed(_) => format!("{base} (closed)"),
                    _ => base,
                }
            },
        }
    }

    pub fn address(&self) -> String {
        self.profile.as_ref().map(|profile| profile.address()).unwrap_or_default()
    }

    pub fn take_open_files(&mut self) -> Option<Profile> {
        self.open_files.take()
    }

    pub fn test(&mut self, command: &str) {
        match command.split_once('=') {
            Some(("session", name)) => {
                if let Some(profile) = crate::remote::load_sessions().into_iter().find(|profile| profile.name == name) {
                    self.form.profile = profile;
                    self.connect();
                }
            },
            Some(("send", text)) => {
                if let Some(link) = self.link.as_ref() {
                    link.send(text.replace("\\n", "\r").into_bytes());
                }
            },
            _ if command == "openfiles" => {
                if let Some(profile) = self.profile.as_ref() {
                    let mut files = profile.clone();
                    files.protocol = Protocol::Sftp;
                    files.path.clear();
                    self.open_files = Some(files);
                }
            },
            _ => self.ssh_panel.show_page(command),
        }
    }

    pub fn zoom(&mut self, step: i32) {
        self.screen.zoom(step);
    }

    pub fn edit(&mut self, ctx: &egui::Context, command: &str) {
        match command {
            "copy" => self.screen.copy(ctx),
            "paste" => self.screen.paste(ctx),
            "select_all" => self.screen.select_all(),
            _ => {},
        }
    }

    pub fn claim_keys(&mut self, ctx: &egui::Context) {
        if matches!(self.status, Status::Connected | Status::Connecting(_)) && self.question.is_none() {
            self.screen.claim_keys(ctx);
        }
    }

    fn hex(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len() * 3);
        for byte in bytes {
            out.extend_from_slice(format!("{byte:02X} ").as_bytes());
            self.hex_column += 1;
            if self.hex_column == 16 {
                out.extend_from_slice(b"\r\n");
                self.hex_column = 0;
            }
        }
        out
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let mut changed = false;
        let mut budget = 8 * 1024 * 1024usize;
        let hex = self.profile.as_ref().is_some_and(|profile| profile.hex && matches!(profile.protocol, Protocol::Serial | Protocol::Raw));
        loop {
            let Some(link) = self.link.as_ref() else {
                break;
            };
            let message = match link.output.try_recv() {
                Ok(message) => message,
                Err(_) => break,
            };
            changed = true;
            match message {
                Output::Status(text) => self.status = Status::Connecting(text),
                Output::Connected => self.status = Status::Connected,
                Output::Data(bytes) => {
                    budget = budget.saturating_sub(bytes.len());
                    if hex {
                        let text = self.hex(&bytes);
                        self.screen.feed(&text);
                    } else {
                        self.screen.feed(&bytes);
                    }
                },
                Output::Ask(question) => self.question = Some(question),
                Output::Closed(error) => {
                    let local = self.profile.as_ref().is_some_and(|profile| matches!(profile.protocol, Protocol::Local));
                    if local && matches!(self.status, Status::Connected) {
                        self.finished = true;
                    }
                    self.status = Status::Closed(error);
                    self.question = None;
                    self.link = None;
                },
            }
            if budget == 0 {
                ctx.request_repaint();
                break;
            }
        }
        let (writes, copy) = self.screen.take_writes();
        if let Some(link) = self.link.as_ref() {
            link.send(writes);
        }
        if copy.is_some() {
            self.copy = copy;
            ctx.request_repaint();
        }
        changed
    }

    pub fn show(&mut self, ui: &mut egui::Ui, dark: bool) {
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
        let mut action = None;
        match &self.status {
            Status::Connecting(text) => {
                let text = text.clone();
                let corner = ui.max_rect().right_top() + egui::vec2(-12.0, 12.0);
                egui::Area::new(egui::Id::unique(("mimir-terminal-status", self.id)))
                    .order(egui::Order::Foreground)
                    .pivot(egui::Align2::RIGHT_TOP)
                    .fixed_pos(corner)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(text);
                                if ui.button("Cancel").clicked() {
                                    action = Some(1);
                                }
                            });
                        });
                    });
            },
            Status::Closed(error) => {
                let (text, failed) = match error {
                    Some(error) => (error.clone(), true),
                    None => ("The session has ended.".to_string(), false),
                };
                egui::Panel::bottom(egui::Id::unique(("mimir-terminal-closed", self.id))).show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let color = if failed { ui.visuals().error_fg_color } else { ui.visuals().text_color() };
                        ui.label(RichText::new(text).color(color));
                        if ui.button("Reconnect").clicked() {
                            action = Some(2);
                        }
                        if ui.button("Change Connection...").clicked() {
                            action = Some(3);
                        }
                    });
                    ui.add_space(4.0);
                });
            },
            _ => {},
        }
        match action {
            Some(1) => {
                self.link = None;
                self.pending = false;
                self.question = None;
                self.status = Status::Closed(Some("Connection cancelled.".into()));
            },
            Some(2) => self.reconnect(),
            Some(3) => {
                if let Some(profile) = self.profile.clone() {
                    self.form.profile = profile;
                }
                self.status = Status::Setup;
            },
            _ => {},
        }
        if let Some(question) = self.question.as_mut() {
            let mut done = false;
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                done = question.show(ui);
            });
            if done {
                self.question = None;
                self.screen.focus_request = true;
            }
            return;
        }
        if let Some(state) = self.link.as_ref().and_then(|link| link.ssh.clone()) {
            if let Some(crate::sshpanel::PanelAction::OpenFiles) = self.ssh_panel.show(ui, self.id, &state) {
                if let Some(profile) = self.profile.as_ref() {
                    let mut files = profile.clone();
                    files.protocol = Protocol::Sftp;
                    files.path.clear();
                    self.open_files = Some(files);
                }
            }
        }
        let output = self.screen.show(ui, dark);
        if self.pending {
            self.pending = false;
            if let Some(profile) = self.profile.as_ref() {
                self.link = Some(termio::start(profile, self.password.clone(), self.screen.size()));
            }
            return;
        }
        if let Some(link) = self.link.as_ref() {
            if let Some(size) = output.resize {
                link.resize(size);
            }
            link.send(output.bytes);
        }
    }
}
