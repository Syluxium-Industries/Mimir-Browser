// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

use egui::{Align2, Color32, FontId, Panel, RichText, Sense, Stroke, Vec2};

use crate::downloads;
use crate::remote::{self, Form, FormAction, Profile, Question};
use crate::remotefs::{self, Entry, Job, Note, Session, Transfer};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Local,
    Remote,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Name,
    Size,
    Modified,
}

#[derive(Clone)]
struct DragFiles {
    side: Side,
    names: Vec<String>,
}

struct Pane {
    side: Side,
    path: String,
    edit: String,
    entries: Vec<Entry>,
    selected: BTreeSet<String>,
    anchor: Option<usize>,
    sort: Sort,
    ascending: bool,
    loading: bool,
    error: Option<String>,
}

impl Pane {
    fn new(side: Side, path: String) -> Self {
        Self {
            side,
            edit: path.clone(),
            path,
            entries: Vec::new(),
            selected: BTreeSet::new(),
            anchor: None,
            sort: Sort::Name,
            ascending: true,
            loading: false,
            error: None,
        }
    }

    fn set_entries(&mut self, path: String, mut entries: Vec<Entry>) {
        if path != self.path {
            self.selected.clear();
            self.anchor = None;
        }
        self.path = path.clone();
        self.edit = path;
        let names: BTreeSet<String> = entries.iter().map(|entry| entry.name.clone()).collect();
        self.selected.retain(|name| names.contains(name));
        self.sort_entries(&mut entries);
        self.entries = entries;
        self.loading = false;
        self.error = None;
    }

    fn sort_entries(&self, entries: &mut [Entry]) {
        let sort = self.sort;
        let ascending = self.ascending;
        entries.sort_by(|a, b| {
            b.dir.cmp(&a.dir).then_with(|| {
                let order = match sort {
                    Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    Sort::Size => a.size.cmp(&b.size),
                    Sort::Modified => a.modified.cmp(&b.modified),
                };
                if ascending { order } else { order.reverse() }
            })
        });
    }

    fn resort(&mut self) {
        let mut entries = std::mem::take(&mut self.entries);
        self.sort_entries(&mut entries);
        self.entries = entries;
    }

    fn chosen(&self) -> Vec<Entry> {
        self.entries.iter().filter(|entry| self.selected.contains(&entry.name)).cloned().collect()
    }

    fn child(&self, name: &str) -> String {
        match self.side {
            Side::Local => Path::new(&self.path).join(name).display().to_string(),
            Side::Remote => remotefs::join(&self.path, name),
        }
    }

    fn parent(&self) -> String {
        match self.side {
            Side::Local => Path::new(&self.path).parent().map(|parent| parent.display().to_string()).unwrap_or_else(|| self.path.clone()),
            Side::Remote => remotefs::parent(&self.path),
        }
    }
}

enum PaneEvent {
    Navigate(String),
    Open(Entry),
    Transfer(Vec<Entry>),
    Dropped(DragFiles),
    Edit(Entry),
    Rename(Entry),
    Delete(Vec<Entry>),
    Mkdir,
    Refresh,
}

#[derive(PartialEq)]
enum TransferState {
    Running,
    Done,
    Failed(String),
}

struct TransferView {
    id: u64,
    name: String,
    upload: bool,
    done: u64,
    total: u64,
    state: TransferState,
    cancel: Arc<AtomicBool>,
    started: Instant,
    local_dir: String,
    remote_dir: String,
}

struct Watched {
    local: PathBuf,
    remote: String,
    modified: Option<SystemTime>,
}

enum Dialog {
    Rename { side: Side, old: String, name: String, focused: bool },
    Mkdir { side: Side, name: String, focused: bool },
    Delete { side: Side, items: Vec<Entry> },
}

enum Stage {
    Setup,
    Connecting(String),
    Ready,
    Closed(Option<String>),
}

pub struct Files {
    pub id: u64,
    form: Form,
    stage: Stage,
    profile: Option<Profile>,
    password: Option<String>,
    session: Option<Session>,
    question: Option<Question>,
    local: Pane,
    remote: Pane,
    transfers: Vec<TransferView>,
    next_transfer: u64,
    watched: Vec<Watched>,
    dialog: Option<Dialog>,
    message: Option<(String, bool)>,
    opens: Vec<PathBuf>,
    temp: PathBuf,
    edits: u64,
}

fn read_local(path: &Path) -> Result<Vec<Entry>, String> {
    let entries = std::fs::read_dir(path).map_err(|error| format!("Could not open {}: {error}", path.display()))?;
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let link = entry.file_type().map(|kind| kind.is_symlink()).unwrap_or(false);
        let metadata = entry.path().metadata().ok();
        let dir = metadata.as_ref().is_some_and(|metadata| metadata.is_dir());
        let size = metadata.as_ref().map(|metadata| metadata.len()).unwrap_or(0);
        let modified = metadata.and_then(|metadata| metadata.modified().ok());
        out.push(Entry::new(name, dir, link, size, modified));
    }
    Ok(out)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

impl Files {
    pub fn new(id: u64, profile: Option<Profile>, password: Option<String>) -> Self {
        let connect_now = profile.is_some();
        let start = remote::home().display().to_string();
        let mut files = Self {
            id,
            form: Form::new(true, profile),
            stage: Stage::Setup,
            profile: None,
            password: None,
            session: None,
            question: None,
            local: Pane::new(Side::Local, start.clone()),
            remote: Pane::new(Side::Remote, "/".into()),
            transfers: Vec::new(),
            next_transfer: 1,
            watched: Vec::new(),
            dialog: None,
            message: None,
            opens: Vec::new(),
            temp: std::env::temp_dir().join(format!("mimir-remote-{}", std::process::id())).join(id.to_string()),
            edits: 0,
        };
        files.reload_local(start);
        if let Some(password) = password {
            files.form.password = password;
        }
        if connect_now {
            files.connect();
        }
        files
    }

    fn connect(&mut self) {
        let profile = self.form.profile.clone();
        let password = Some(std::mem::take(&mut self.form.password)).filter(|password| !password.is_empty()).or_else(|| self.password.clone());
        self.password = password.clone();
        self.stage = Stage::Connecting(format!("Connecting to {}...", profile.label()));
        self.session = Some(remotefs::start(profile.clone(), password));
        self.profile = Some(profile);
        self.question = None;
        self.message = None;
        self.remote.entries.clear();
    }

    pub fn label(&self) -> String {
        match (&self.stage, &self.profile) {
            (Stage::Setup, _) | (_, None) => "New File Transfer".into(),
            (Stage::Closed(_), Some(profile)) => format!("{} (closed)", profile.label()),
            (_, Some(profile)) => profile.label(),
        }
    }

    pub fn address(&self) -> String {
        match &self.profile {
            Some(profile) if matches!(self.stage, Stage::Ready) => format!("{}{}", profile.address(), self.remote.path),
            Some(profile) => profile.address(),
            None => String::new(),
        }
    }

    pub fn take_opens(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.opens)
    }

    fn reload_local(&mut self, path: String) {
        match read_local(Path::new(&path)) {
            Ok(entries) => self.local.set_entries(path, entries),
            Err(error) => {
                self.local.error = Some(error);
                self.local.edit = self.local.path.clone();
            },
        }
    }

    fn job(&mut self, job: Job) {
        if let Some(session) = self.session.as_ref() {
            let _ = session.jobs.send(job);
        }
    }

    fn list_remote(&mut self, path: String) {
        self.remote.loading = true;
        self.job(Job::List(path));
    }

    fn queue(&mut self, upload: bool, entries: Vec<Entry>) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        for entry in entries {
            let id = self.next_transfer;
            self.next_transfer += 1;
            let cancel = Arc::new(AtomicBool::new(false));
            let transfer = Transfer {
                id,
                upload,
                local: Path::new(&self.local.path).join(&entry.name),
                remote: remotefs::join(&self.remote.path, &entry.name),
                dir: entry.dir,
                cancel: cancel.clone(),
            };
            if session.transfers.send(transfer).is_ok() {
                self.transfers.push(TransferView {
                    id,
                    name: entry.name.clone(),
                    upload,
                    done: 0,
                    total: if entry.dir { 0 } else { entry.size },
                    state: TransferState::Running,
                    cancel,
                    started: Instant::now(),
                    local_dir: self.local.path.clone(),
                    remote_dir: self.remote.path.clone(),
                });
            }
        }
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        let mut refresh_remote = false;
        let mut refresh_local = false;
        loop {
            let Some(session) = self.session.as_ref() else {
                break;
            };
            let Ok(note) = session.notes.try_recv() else {
                break;
            };
            changed = true;
            match note {
                Note::Status(text) => self.stage = Stage::Connecting(text),
                Note::Connected { home } => {
                    self.stage = Stage::Ready;
                    self.remote = Pane::new(Side::Remote, home.clone());
                    self.list_remote(home);
                },
                Note::Listing { path, entries } => self.remote.set_entries(path, entries),
                Note::ListFailed { path, error } => {
                    self.remote.loading = false;
                    self.remote.edit = self.remote.path.clone();
                    self.remote.error = Some(format!("Could not open {path}: {error}"));
                },
                Note::Error(error) => self.message = Some((error, true)),
                Note::Info(text) => self.message = Some((text, false)),
                Note::Changed => refresh_remote = true,
                Note::Ask(question) => self.question = Some(question),
                Note::Opened { local, remote } => {
                    let stamp = modified(&local);
                    self.watched.retain(|watched| watched.local != local);
                    self.watched.push(Watched { local: local.clone(), remote, modified: stamp });
                    self.opens.push(local);
                },
                Note::Closed(error) => {
                    self.stage = Stage::Closed(error);
                    self.question = None;
                    self.session = None;
                    for transfer in &mut self.transfers {
                        if transfer.state == TransferState::Running {
                            transfer.state = TransferState::Failed("Disconnected".into());
                        }
                    }
                },
                Note::Progress { id, done, total } => {
                    if let Some(transfer) = self.transfers.iter_mut().find(|transfer| transfer.id == id) {
                        transfer.done = done;
                        if total > 0 {
                            transfer.total = total;
                        }
                    }
                },
                Note::Finished { id, error } => {
                    if let Some(transfer) = self.transfers.iter_mut().find(|transfer| transfer.id == id) {
                        transfer.state = match error {
                            None => {
                                transfer.done = transfer.total.max(transfer.done);
                                TransferState::Done
                            },
                            Some(error) => TransferState::Failed(error),
                        };
                        if transfer.upload && transfer.remote_dir == self.remote.path {
                            refresh_remote = true;
                        }
                        if !transfer.upload && transfer.local_dir == self.local.path {
                            refresh_local = true;
                        }
                    }
                },
            }
        }
        if refresh_remote && matches!(self.stage, Stage::Ready) {
            let path = self.remote.path.clone();
            self.list_remote(path);
        }
        if refresh_local {
            let path = self.local.path.clone();
            self.reload_local(path);
        }
        let mut saves = Vec::new();
        for watched in &mut self.watched {
            let now = modified(&watched.local);
            if now.is_some() && now != watched.modified {
                watched.modified = now;
                saves.push(Job::SaveBack { local: watched.local.clone(), remote: watched.remote.clone() });
            }
        }
        for save in saves {
            self.job(save);
            changed = true;
        }
        changed
    }

    fn handle(&mut self, side: Side, event: PaneEvent) {
        match event {
            PaneEvent::Navigate(path) => match side {
                Side::Local => self.reload_local(path),
                Side::Remote => self.list_remote(path),
            },
            PaneEvent::Refresh => match side {
                Side::Local => self.reload_local(self.local.path.clone()),
                Side::Remote => self.list_remote(self.remote.path.clone()),
            },
            PaneEvent::Open(entry) => match side {
                Side::Local if entry.dir => self.reload_local(self.local.child(&entry.name)),
                Side::Local => downloads::open(&Path::new(&self.local.path).join(&entry.name)),
                Side::Remote if entry.dir => self.list_remote(self.remote.child(&entry.name)),
                Side::Remote => self.queue(false, vec![entry]),
            },
            PaneEvent::Transfer(entries) => self.queue(side == Side::Local, entries),
            PaneEvent::Dropped(drag) => {
                if drag.side != side {
                    let pane = if drag.side == Side::Local { &self.local } else { &self.remote };
                    let entries: Vec<Entry> = pane.entries.iter().filter(|entry| drag.names.contains(&entry.name)).cloned().collect();
                    self.queue(drag.side == Side::Local, entries);
                }
            },
            PaneEvent::Edit(entry) => match side {
                Side::Local => self.opens.push(Path::new(&self.local.path).join(&entry.name)),
                Side::Remote => {
                    let remote = self.remote.child(&entry.name);
                    if let Some(watched) = self.watched.iter().find(|watched| watched.remote == remote) {
                        self.opens.push(watched.local.clone());
                        return;
                    }
                    self.edits += 1;
                    let local = self.temp.join(self.edits.to_string()).join(&entry.name);
                    self.message = Some((format!("Opening {}...", entry.name), false));
                    self.job(Job::Edit { remote, local });
                },
            },
            PaneEvent::Rename(entry) => self.dialog = Some(Dialog::Rename { side, old: entry.name.clone(), name: entry.name, focused: false }),
            PaneEvent::Delete(items) => {
                if !items.is_empty() {
                    self.dialog = Some(Dialog::Delete { side, items });
                }
            },
            PaneEvent::Mkdir => self.dialog = Some(Dialog::Mkdir { side, name: String::new(), focused: false }),
        }
    }

    fn apply_dialog(&mut self, dialog: Dialog) {
        match dialog {
            Dialog::Rename { side, old, name, .. } => {
                let name = name.trim().to_string();
                if name.is_empty() || name == old || name.contains('/') {
                    return;
                }
                match side {
                    Side::Local => {
                        let dir = PathBuf::from(&self.local.path);
                        if let Err(error) = std::fs::rename(dir.join(&old), dir.join(&name)) {
                            self.message = Some((format!("Could not rename {old}: {error}"), true));
                        }
                        self.reload_local(self.local.path.clone());
                    },
                    Side::Remote => {
                        let from = self.remote.child(&old);
                        let to = self.remote.child(&name);
                        self.job(Job::Rename(from, to));
                    },
                }
            },
            Dialog::Mkdir { side, name, .. } => {
                let name = name.trim().to_string();
                if name.is_empty() || name.contains('/') {
                    return;
                }
                match side {
                    Side::Local => {
                        if let Err(error) = std::fs::create_dir(Path::new(&self.local.path).join(&name)) {
                            self.message = Some((format!("Could not create {name}: {error}"), true));
                        }
                        self.reload_local(self.local.path.clone());
                    },
                    Side::Remote => {
                        let path = self.remote.child(&name);
                        self.job(Job::Mkdir(path));
                    },
                }
            },
            Dialog::Delete { side, items } => match side {
                Side::Local => {
                    for item in items {
                        let path = Path::new(&self.local.path).join(&item.name);
                        let result = if item.dir && !item.link { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
                        if let Err(error) = result {
                            self.message = Some((format!("Could not delete {}: {error}", item.name), true));
                        }
                    }
                    self.reload_local(self.local.path.clone());
                },
                Side::Remote => {
                    let list = items.iter().map(|item| (self.remote.child(&item.name), item.dir && !item.link)).collect();
                    self.job(Job::Delete(list));
                },
            },
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if matches!(self.stage, Stage::Setup) {
            if let Some(FormAction::Connect) = self.form.show(ui, None) {
                self.connect();
            }
            return;
        }
        let mut action = 0;
        Panel::top(egui::Id::unique(("mimir-files-top", self.id))).show(ui, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let profile = self.profile.as_ref().map(|profile| format!("{} \u{2014} {}", profile.protocol.label(), profile.label())).unwrap_or_default();
                match &self.stage {
                    Stage::Connecting(text) => {
                        ui.spinner();
                        ui.label(text.as_str());
                    },
                    Stage::Ready => {
                        ui.label(RichText::new(profile).strong());
                    },
                    Stage::Closed(error) => {
                        let text = error.clone().unwrap_or_else(|| "Disconnected.".into());
                        ui.label(RichText::new(text).color(ui.visuals().error_fg_color));
                    },
                    Stage::Setup => {},
                }
                if let Some((message, error)) = &self.message {
                    ui.separator();
                    let color = if *error { ui.visuals().error_fg_color } else { ui.visuals().weak_text_color() };
                    ui.label(RichText::new(message.as_str()).color(color));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match self.stage {
                    Stage::Closed(_) => {
                        if ui.button("Change Connection...").clicked() {
                            action = 3;
                        }
                        if ui.button("Reconnect").clicked() {
                            action = 2;
                        }
                    },
                    _ => {
                        if ui.button("Disconnect").clicked() {
                            action = 1;
                        }
                    },
                });
            });
            ui.add_space(2.0);
        });
        match action {
            1 => {
                self.session = None;
                self.question = None;
                self.stage = Stage::Closed(None);
            },
            2 => {
                if let Some(profile) = self.profile.clone() {
                    self.form.profile = profile;
                    self.connect();
                }
            },
            3 => {
                if let Some(profile) = self.profile.clone() {
                    self.form.profile = profile;
                }
                self.stage = Stage::Setup;
                return;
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
            }
            return;
        }
        if !self.transfers.is_empty() {
            self.transfers_panel(ui);
        }
        let ready = matches!(self.stage, Stage::Ready);
        let mut events = Vec::new();
        ui.columns(2, |columns| {
            for event in pane_ui(&mut columns[0], &mut self.local, ready, self.id) {
                events.push((Side::Local, event));
            }
            if ready {
                for event in pane_ui(&mut columns[1], &mut self.remote, true, self.id) {
                    events.push((Side::Remote, event));
                }
            } else {
                columns[1].vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.label(RichText::new("Not connected").weak());
                });
            }
        });
        for (side, event) in events {
            self.handle(side, event);
        }
        self.dialogs(ui.ctx());
    }

    fn transfers_panel(&mut self, ui: &mut egui::Ui) {
        let mut clear = false;
        let mut remove = None;
        Panel::bottom(egui::Id::unique(("mimir-files-transfers", self.id))).resizable(true).default_size(150.0).show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let running = self.transfers.iter().filter(|transfer| transfer.state == TransferState::Running).count();
                ui.label(RichText::new(if running > 0 { format!("Transfers ({running} running)") } else { "Transfers".into() }).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Clear Finished").clicked() {
                        clear = true;
                    }
                });
            });
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new(egui::Id::unique(("mimir-transfer-grid", self.id))).num_columns(5).spacing([14.0, 6.0]).show(ui, |ui| {
                    for transfer in self.transfers.iter().rev() {
                        ui.label(if transfer.upload { "Upload" } else { "Download" });
                        ui.add(egui::Label::new(transfer.name.as_str()).truncate());
                        let fraction = if transfer.total > 0 { (transfer.done as f32 / transfer.total as f32).min(1.0) } else if transfer.state == TransferState::Done { 1.0 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(fraction).desired_width(180.0));
                        let status = match &transfer.state {
                            TransferState::Running => {
                                let seconds = transfer.started.elapsed().as_secs_f64().max(0.1);
                                let speed = (transfer.done as f64 / seconds) as u64;
                                if transfer.total > 0 {
                                    format!("{} of {}, {}/s", downloads::size(transfer.done), downloads::size(transfer.total), downloads::size(speed))
                                } else {
                                    format!("{}, {}/s", downloads::size(transfer.done), downloads::size(speed))
                                }
                            },
                            TransferState::Done => format!("Done, {}", downloads::size(transfer.done.max(transfer.total))),
                            TransferState::Failed(error) => error.clone(),
                        };
                        let color = if matches!(transfer.state, TransferState::Failed(_)) { ui.visuals().error_fg_color } else { ui.visuals().text_color() };
                        ui.label(RichText::new(status).color(color));
                        if transfer.state == TransferState::Running {
                            if ui.small_button("Cancel").clicked() {
                                transfer.cancel.store(true, Ordering::SeqCst);
                            }
                        } else if ui.small_button("Remove").clicked() {
                            remove = Some(transfer.id);
                        }
                        ui.end_row();
                    }
                });
            });
        });
        if clear {
            self.transfers.retain(|transfer| transfer.state == TransferState::Running);
        }
        if let Some(id) = remove {
            self.transfers.retain(|transfer| transfer.id != id);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        let mut result = None;
        let title = match dialog {
            Dialog::Rename { .. } => "Rename",
            Dialog::Mkdir { .. } => "New Folder",
            Dialog::Delete { .. } => "Delete",
        };
        egui::Window::new(title)
            .id(egui::Id::unique(("mimir-files-dialog", self.id)))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| match dialog {
                Dialog::Rename { name, focused, .. } | Dialog::Mkdir { name, focused, .. } => {
                    let field = ui.add(egui::TextEdit::singleline(name).desired_width(280.0));
                    if !*focused {
                        field.request_focus();
                        *focused = true;
                    }
                    let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() || enter {
                            result = Some(true);
                        }
                        if ui.button("Cancel").clicked() || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                            result = Some(false);
                        }
                    });
                },
                Dialog::Delete { side, items } => {
                    let place = if *side == Side::Local { "from this computer" } else { "from the server" };
                    let text = if items.len() == 1 {
                        let item = &items[0];
                        if item.dir { format!("Delete the folder \u{201c}{}\u{201d} and everything in it {place}?", item.name) } else { format!("Delete \u{201c}{}\u{201d} {place}?", item.name) }
                    } else {
                        format!("Delete {} items {place}? Folders are deleted with everything in them.", items.len())
                    };
                    ui.label(text);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            result = Some(true);
                        }
                        if ui.button("Cancel").clicked() || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                            result = Some(false);
                        }
                    });
                },
            });
        if let Some(confirmed) = result {
            if let Some(dialog) = self.dialog.take() {
                if confirmed {
                    self.apply_dialog(dialog);
                }
            }
        }
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for transfer in &self.transfers {
            transfer.cancel.store(true, Ordering::SeqCst);
        }
        let _ = std::fs::remove_dir_all(&self.temp);
    }
}

fn paint_icon(painter: &egui::Painter, rect: egui::Rect, dir: bool, color: Color32, line: Color32) {
    let center = rect.center();
    if dir {
        let body = egui::Rect::from_center_size(center + Vec2::new(0.0, 1.0), Vec2::new(14.0, 10.0));
        let tab = egui::Rect::from_min_size(body.min - Vec2::new(0.0, 2.5), Vec2::new(6.0, 3.0));
        painter.rect_filled(tab, 1.0, color);
        painter.rect_filled(body, 1.5, color);
    } else {
        let page = egui::Rect::from_center_size(center, Vec2::new(10.0, 13.0));
        painter.rect_stroke(page, 1.0, Stroke::new(1.2, line), egui::StrokeKind::Inside);
    }
}

fn pane_ui(ui: &mut egui::Ui, pane: &mut Pane, connected: bool, tab: u64) -> Vec<PaneEvent> {
    let mut events = Vec::new();
    let side_id = (tab, pane.side == Side::Local);
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(if pane.side == Side::Local { "This computer" } else { "Server" }).strong());
            if pane.loading {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let chosen = pane.chosen();
                let (label, enabled) = if pane.side == Side::Local { ("Upload", connected) } else { ("Download", true) };
                if ui.add_enabled(enabled && !chosen.is_empty(), egui::Button::new(label)).clicked() {
                    events.push(PaneEvent::Transfer(chosen));
                }
                if ui.button("New Folder").clicked() {
                    events.push(PaneEvent::Mkdir);
                }
                if ui.button("Refresh").clicked() {
                    events.push(PaneEvent::Refresh);
                }
                if ui.button("Up").clicked() {
                    events.push(PaneEvent::Navigate(pane.parent()));
                }
            });
        });
        let field = ui.add(egui::TextEdit::singleline(&mut pane.edit).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
        if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            let target = pane.edit.trim().to_string();
            let target = if pane.side == Side::Local { remote::expand_home(&target).display().to_string() } else { target };
            events.push(PaneEvent::Navigate(target));
        }
        if let Some(error) = &pane.error {
            ui.label(RichText::new(error.as_str()).color(ui.visuals().error_fg_color));
        }
        ui.add_space(2.0);
        let width = ui.available_width();
        let size_width = 80.0;
        let date_width = 128.0;
        let name_width = (width - size_width - date_width - 12.0).max(80.0);
        let (header_rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), Sense::hover());
        let columns = [
            ("Name", Sort::Name, header_rect.min.x + 26.0, Align2::LEFT_CENTER),
            ("Size", Sort::Size, header_rect.min.x + name_width + size_width - 4.0, Align2::RIGHT_CENTER),
            ("Modified", Sort::Modified, header_rect.min.x + name_width + size_width + 12.0, Align2::LEFT_CENTER),
        ];
        let header_font = FontId::proportional(12.0);
        let header_color = ui.visuals().strong_text_color();
        for (index, (label, sort, x, align)) in columns.into_iter().enumerate() {
            let galley = ui.painter().layout_no_wrap(label.to_string(), header_font.clone(), header_color);
            let text_width = galley.size().x;
            let text_rect = align.anchor_size(egui::pos2(x, header_rect.center().y), galley.size());
            let hit = text_rect.expand2(Vec2::new(10.0, 2.0)).union(egui::Rect::from_min_size(text_rect.right_top(), Vec2::new(12.0, text_rect.height())));
            let response = ui.interact(hit, egui::Id::unique(("mimir-header", side_id, index)), Sense::click());
            ui.painter().galley(text_rect.min, galley, header_color);
            if pane.sort == sort {
                let tip = egui::pos2(text_rect.min.x + text_width + 8.0, header_rect.center().y);
                let points = if pane.ascending {
                    vec![tip + Vec2::new(-4.0, 2.5), tip + Vec2::new(4.0, 2.5), tip + Vec2::new(0.0, -2.5)]
                } else {
                    vec![tip + Vec2::new(-4.0, -2.5), tip + Vec2::new(4.0, -2.5), tip + Vec2::new(0.0, 2.5)]
                };
                ui.painter().add(egui::Shape::convex_polygon(points, header_color, Stroke::NONE));
            }
            if response.clicked() {
                if pane.sort == sort {
                    pane.ascending = !pane.ascending;
                } else {
                    pane.sort = sort;
                    pane.ascending = true;
                }
                pane.resort();
            }
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        ui.separator();
        let row_height = 22.0;
        let available = ui.available_rect_before_wrap();
        let background = ui.interact(available, egui::Id::unique(("mimir-pane", side_id)), Sense::click());
        if let Some(drag) = background.dnd_release_payload::<DragFiles>() {
            events.push(PaneEvent::Dropped((*drag).clone()));
        }
        if background.dnd_hover_payload::<DragFiles>().is_some_and(|drag| drag.side != pane.side) {
            ui.painter().rect_stroke(available.shrink(1.0), 4.0, Stroke::new(2.0, ui.visuals().selection.stroke.color), egui::StrokeKind::Inside);
        }
        if background.clicked() {
            pane.selected.clear();
        }
        background.context_menu(|ui| {
            if ui.button("New Folder").clicked() {
                events.push(PaneEvent::Mkdir);
                ui.close();
            }
            if ui.button("Refresh").clicked() {
                events.push(PaneEvent::Refresh);
                ui.close();
            }
        });
        let count = pane.entries.len();
        let visuals = ui.visuals().clone();
        let folder_color = Color32::from_rgb(0xe8, 0xb0, 0x40);
        let weak = visuals.weak_text_color();
        let text_color = visuals.text_color();
        let font = FontId::proportional(13.5);
        let small = FontId::proportional(12.5);
        egui::ScrollArea::vertical().id_salt(("mimir-pane-scroll", side_id)).auto_shrink([false, false]).show_rows(ui, row_height, count, |ui, range| {
            for index in range {
                let Some(entry) = pane.entries.get(index).cloned() else {
                    continue;
                };
                let (rect, response) = ui.allocate_exact_size(Vec2::new(width, row_height), Sense::click_and_drag());
                let selected = pane.selected.contains(&entry.name);
                let painter = ui.painter();
                if selected {
                    painter.rect_filled(rect, 3.0, visuals.selection.bg_fill);
                } else if response.hovered() {
                    painter.rect_filled(rect, 3.0, visuals.widgets.hovered.weak_bg_fill);
                }
                let color = if selected { visuals.selection.stroke.color } else { text_color };
                paint_icon(painter, egui::Rect::from_min_size(rect.min + Vec2::new(4.0, 0.0), Vec2::new(18.0, row_height)), entry.dir, folder_color, weak);
                let name_rect = egui::Rect::from_min_size(rect.min + Vec2::new(26.0, 0.0), Vec2::new(name_width - 30.0, row_height));
                let name = if entry.link { format!("{}@", entry.name) } else { entry.name.clone() };
                painter.with_clip_rect(name_rect).text(name_rect.left_center(), Align2::LEFT_CENTER, name, font.clone(), color);
                if !entry.dir {
                    painter.text(egui::pos2(rect.min.x + name_width + size_width - 4.0, rect.center().y), Align2::RIGHT_CENTER, downloads::size(entry.size), small.clone(), weak);
                }
                painter.text(egui::pos2(rect.min.x + name_width + size_width + 12.0, rect.center().y), Align2::LEFT_CENTER, entry.modified_text.as_str(), small.clone(), weak);
                let modifiers = ui.input(|input| input.modifiers);
                if response.clicked() || (response.secondary_clicked() && !selected) || (response.drag_started() && !selected) {
                    if modifiers.command && response.clicked() {
                        if !pane.selected.remove(&entry.name) {
                            pane.selected.insert(entry.name.clone());
                        }
                        pane.anchor = Some(index);
                    } else if modifiers.shift && response.clicked() {
                        let anchor = pane.anchor.unwrap_or(index);
                        let (start, end) = if anchor <= index { (anchor, index) } else { (index, anchor) };
                        pane.selected = pane.entries[start..=end.min(count - 1)].iter().map(|entry| entry.name.clone()).collect();
                    } else {
                        pane.selected.clear();
                        pane.selected.insert(entry.name.clone());
                        pane.anchor = Some(index);
                    }
                }
                if response.double_clicked() {
                    events.push(PaneEvent::Open(entry.clone()));
                }
                if response.drag_started() {
                    let names: Vec<String> = if pane.selected.contains(&entry.name) { pane.selected.iter().cloned().collect() } else { vec![entry.name.clone()] };
                    response.dnd_set_drag_payload(DragFiles { side: pane.side, names });
                }
                if response.dragged() {
                    if let Some(drag) = egui::DragAndDrop::payload::<DragFiles>(ui.ctx()) {
                        let label = if drag.names.len() == 1 { drag.names[0].clone() } else { format!("{} items", drag.names.len()) };
                        if let Some(pos) = ui.ctx().pointer_interact_pos() {
                            egui::Area::new(egui::Id::unique(("mimir-drag", side_id))).order(egui::Order::Tooltip).fixed_pos(pos + Vec2::new(14.0, 8.0)).show(ui.ctx(), |ui| {
                                egui::Frame::popup(ui.style()).show(ui, |ui| {
                                    ui.label(label);
                                });
                            });
                        }
                    }
                }
                if let Some(drag) = response.dnd_release_payload::<DragFiles>() {
                    events.push(PaneEvent::Dropped((*drag).clone()));
                }
                response.context_menu(|ui| {
                    let chosen = pane.chosen();
                    let chosen = if chosen.is_empty() { vec![entry.clone()] } else { chosen };
                    let (label, enabled) = if pane.side == Side::Local { ("Upload", connected) } else { ("Download", true) };
                    if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                        events.push(PaneEvent::Transfer(chosen.clone()));
                        ui.close();
                    }
                    if entry.dir {
                        if ui.button("Open Folder").clicked() {
                            events.push(PaneEvent::Open(entry.clone()));
                            ui.close();
                        }
                    } else {
                        if ui.button("Open in Editor").clicked() {
                            events.push(PaneEvent::Edit(entry.clone()));
                            ui.close();
                        }
                        if pane.side == Side::Local && ui.button("Open with Default App").clicked() {
                            events.push(PaneEvent::Open(entry.clone()));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("Rename...").clicked() {
                        events.push(PaneEvent::Rename(entry.clone()));
                        ui.close();
                    }
                    if ui.button("Delete...").clicked() {
                        events.push(PaneEvent::Delete(chosen));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("New Folder...").clicked() {
                        events.push(PaneEvent::Mkdir);
                        ui.close();
                    }
                });
            }
        });
        if ui.input(|input| input.key_pressed(egui::Key::Delete)) && !pane.selected.is_empty() && ui.memory(|memory| memory.focused().is_none()) && ui.rect_contains_pointer(available) {
            events.push(PaneEvent::Delete(pane.chosen()));
        }
    });
    events
}
