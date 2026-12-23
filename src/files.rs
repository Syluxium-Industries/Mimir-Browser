// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use egui::{Align2, Color32, FontId, Panel, RichText, Sense, Stroke, Vec2};

use crate::downloads;
use crate::remote::{self, Form, FormAction, Profile, Question};
use crate::remotefs::{self, Entry, Job, Note, Session};
use crate::transferq::{NewItem, Queue, Rule, State};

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Compare {
    OnlyHere,
    Newer,
    Older,
    Larger,
    Same,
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
    all: Vec<Entry>,
    entries: Vec<Entry>,
    filter: String,
    selected: BTreeSet<String>,
    anchor: Option<usize>,
    sort: Sort,
    ascending: bool,
    loading: bool,
    error: Option<String>,
    scroll_to: Option<String>,
}

impl Pane {
    fn new(side: Side, path: String) -> Self {
        Self {
            side,
            edit: path.clone(),
            path,
            all: Vec::new(),
            entries: Vec::new(),
            filter: String::new(),
            selected: BTreeSet::new(),
            anchor: None,
            sort: Sort::Name,
            ascending: true,
            loading: false,
            error: None,
            scroll_to: None,
        }
    }

    fn set_entries(&mut self, path: String, entries: Vec<Entry>) {
        if path != self.path {
            self.selected.clear();
            self.anchor = None;
        }
        self.path = path.clone();
        self.edit = path;
        let names: BTreeSet<String> = entries.iter().map(|entry| entry.name.clone()).collect();
        self.selected.retain(|name| names.contains(name));
        self.all = entries;
        self.loading = false;
        self.error = None;
        self.refilter();
    }

    fn refilter(&mut self) {
        let mut entries: Vec<Entry> = self.all.iter().filter(|entry| entry.dir || remotefs::matches_filter(&self.filter, &entry.name)).cloned().collect();
        self.sort_entries(&mut entries);
        self.entries = entries;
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
    Up,
    Open(Entry),
    Transfer(Vec<Entry>),
    Dropped(DragFiles),
    Edit(Entry),
    Rename(Entry),
    Delete(Vec<Entry>),
    Permissions(Vec<Entry>),
    Mkdir,
    Refresh,
    Find,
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
    Permissions { side: Side, items: Vec<Entry>, mode: u32, octal: String, recursive: bool },
}

enum Stage {
    Setup,
    Connecting(String),
    Ready,
    Closed(Option<String>),
}

struct Search {
    pattern: String,
    root: String,
    results: Vec<remotefs::Found>,
    running: bool,
    stop: Arc<AtomicBool>,
    status: String,
    focused: bool,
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
    queue: Queue,
    queue_open: bool,
    watched: Vec<Watched>,
    dialog: Option<Dialog>,
    message: Option<(String, bool)>,
    opens: Vec<PathBuf>,
    temp: PathBuf,
    edits: u64,
    compare: bool,
    synced: bool,
    search: Option<Search>,
    apply_all: bool,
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
        #[cfg(unix)]
        let mode = metadata.as_ref().map(|metadata| std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()));
        #[cfg(not(unix))]
        let mode = None;
        let modified = metadata.and_then(|metadata| metadata.modified().ok());
        out.push(Entry::new(name, dir, link, size, modified).with_mode(mode));
    }
    Ok(out)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

fn compare_map(this: &Pane, other: &Pane, tolerance: u64) -> HashMap<String, Compare> {
    let others: HashMap<&str, &Entry> = other.all.iter().map(|entry| (entry.name.as_str(), entry)).collect();
    let mut out = HashMap::new();
    for entry in &this.all {
        let state = match others.get(entry.name.as_str()) {
            None => Compare::OnlyHere,
            Some(found) if entry.dir || found.dir => Compare::Same,
            Some(found) => {
                let gap = match (entry.modified, found.modified) {
                    (Some(mine), Some(theirs)) => match mine.duration_since(theirs) {
                        Ok(ahead) if ahead.as_secs() > tolerance => Some(true),
                        Err(behind) if behind.duration().as_secs() > tolerance => Some(false),
                        _ => None,
                    },
                    _ => None,
                };
                match gap {
                    Some(true) => Compare::Newer,
                    Some(false) => Compare::Older,
                    None if entry.size > found.size => Compare::Larger,
                    None => Compare::Same,
                }
            },
        };
        out.insert(entry.name.clone(), state);
    }
    out
}

fn compare_color(state: Compare) -> Option<Color32> {
    match state {
        Compare::OnlyHere => Some(Color32::from_rgb(0x4a, 0x90, 0xe2)),
        Compare::Newer => Some(Color32::from_rgb(0x3c, 0xb3, 0x71)),
        Compare::Older => Some(Color32::from_rgb(0x9a, 0x9a, 0x9a)),
        Compare::Larger => Some(Color32::from_rgb(0xe8, 0x8a, 0x2e)),
        Compare::Same => None,
    }
}

const LIMITS: [(u64, &str); 7] = [(0, "No limit"), (64 * 1024, "64 KB/s"), (256 * 1024, "256 KB/s"), (1024 * 1024, "1 MB/s"), (5 * 1024 * 1024, "5 MB/s"), (10 * 1024 * 1024, "10 MB/s"), (50 * 1024 * 1024, "50 MB/s")];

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
            queue: Queue::new(),
            queue_open: false,
            watched: Vec::new(),
            dialog: None,
            message: None,
            opens: Vec::new(),
            temp: std::env::temp_dir().join(format!("mimir-remote-{}", std::process::id())).join(id.to_string()),
            edits: 0,
            compare: false,
            synced: false,
            search: None,
            apply_all: false,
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
        self.queue.reopen();
        self.session = Some(remotefs::start(profile.clone(), password, self.queue.clone()));
        let local = profile.extra.local_path.trim();
        if !local.is_empty() {
            self.reload_local(remote::expand_home(local).display().to_string());
        }
        self.profile = Some(profile);
        self.question = None;
        self.message = None;
        self.remote.all.clear();
        self.remote.entries.clear();
    }

    fn disconnect(&mut self) {
        self.queue.shutdown();
        self.session = None;
        self.question = None;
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

    pub fn drop_files(&mut self, paths: Vec<PathBuf>) -> bool {
        if !matches!(self.stage, Stage::Ready) || self.session.is_none() {
            return false;
        }
        for path in paths {
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            let name = remote::file_name(&path);
            self.queue.add(NewItem { upload: true, local: path, remote: remotefs::join(&self.remote.path, &name), dir: metadata.is_dir(), size: metadata.len(), modified: metadata.modified().ok() });
        }
        self.queue_open = true;
        true
    }

    pub fn test(&mut self, command: &str) {
        let (name, argument) = command.split_once('=').unwrap_or((command, ""));
        match name {
            "session" => {
                if let Some(profile) = remote::load_sessions().into_iter().find(|profile| profile.name == argument) {
                    self.form.profile = profile;
                    self.connect();
                }
            },
            "compare" => self.compare = true,
            "keys" => self.form.open_keys(),
            "sync" => self.synced = true,
            "queue" => self.queue_open = true,
            "pause" | "resume" => {
                let id = self.queue.lock().items.iter().find(|item| item.name() == argument).map(|item| item.id);
                if let Some(id) = id {
                    if name == "pause" {
                        self.queue.pause(id);
                    } else {
                        self.queue.resume(id);
                    }
                }
            },
            "pauseall" => self.queue.pause_all(true),
            "resumeall" => self.queue.pause_all(false),
            "filter" => {
                self.remote.filter = argument.to_string();
                self.remote.refilter();
                self.local.filter = argument.to_string();
                self.local.refilter();
            },
            "local" => self.reload_local(argument.to_string()),
            "remote" => self.list_remote(argument.to_string()),
            "enter" => {
                if let Some(entry) = self.local.entries.iter().find(|entry| entry.name == argument).cloned() {
                    self.handle(Side::Local, PaneEvent::Open(entry));
                }
            },
            "upload" | "download" => {
                let side = if name == "upload" { Side::Local } else { Side::Remote };
                let pane = if side == Side::Local { &self.local } else { &self.remote };
                let entries: Vec<Entry> = pane.entries.iter().filter(|entry| argument.split(',').any(|wanted| wanted == entry.name)).cloned().collect();
                self.handle(side, PaneEvent::Transfer(entries));
            },
            "rule" => {
                if let Some(rule) = Rule::ALL.into_iter().find(|rule| format!("{rule:?}").eq_ignore_ascii_case(argument)) {
                    self.queue.lock().rule = rule;
                }
            },
            "limit" => self.queue.lock().limit = argument.parse().unwrap_or(0),
            "parallel" => {
                self.queue.lock().max_parallel = argument.parse().unwrap_or(2);
                self.queue.notify();
            },
            "find" => {
                self.open_search();
                if let Some(search) = self.search.as_mut() {
                    search.pattern = argument.to_string();
                }
                self.start_search();
            },
            "chmod" => {
                let items: Vec<Entry> = self.remote.entries.iter().filter(|entry| entry.name == argument).cloned().collect();
                self.handle(Side::Remote, PaneEvent::Permissions(items));
            },
            "edit" => {
                if let Some(entry) = self.remote.entries.iter().find(|entry| entry.name == argument).cloned() {
                    self.handle(Side::Remote, PaneEvent::Edit(entry));
                }
            },
            "chmodset" => {
                if let Some((name, mode)) = argument.split_once(':') {
                    if let Ok(mode) = u32::from_str_radix(mode, 8) {
                        let paths = vec![self.remote.child(name)];
                        self.job(Job::Chmod { paths, mode, recursive: false });
                    }
                }
            },
            "export" => {
                let site = self.profile.as_ref().map(|profile| profile.address()).unwrap_or_default();
                let _ = std::fs::write(argument, self.queue.export_xml(&site));
            },
            "import" => {
                if let Ok(text) = std::fs::read_to_string(argument) {
                    if let Err(error) = self.queue.import_xml(&text) {
                        self.message = Some((error, true));
                    }
                }
                self.queue_open = true;
            },
            "drop" => {
                self.drop_files(vec![PathBuf::from(argument)]);
            },
            _ => {},
        }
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

    fn queue_entries(&mut self, upload: bool, entries: Vec<Entry>) {
        if self.session.is_none() {
            return;
        }
        for entry in entries {
            self.queue.add(NewItem {
                upload,
                local: Path::new(&self.local.path).join(&entry.name),
                remote: remotefs::join(&self.remote.path, &entry.name),
                dir: entry.dir,
                size: if entry.dir { 0 } else { entry.size },
                modified: entry.modified,
            });
        }
        self.queue_open = true;
    }

    fn open_search(&mut self) {
        if self.search.is_none() {
            self.search = Some(Search { pattern: String::new(), root: self.remote.path.clone(), results: Vec::new(), running: false, stop: Arc::new(AtomicBool::new(false)), status: String::new(), focused: false });
        }
    }

    fn start_search(&mut self) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        if search.pattern.trim().is_empty() {
            return;
        }
        search.stop.store(true, Ordering::SeqCst);
        search.stop = Arc::new(AtomicBool::new(false));
        search.results.clear();
        search.running = true;
        search.status = format!("Searching {}...", search.root);
        let job = Job::Find { root: search.root.clone(), pattern: search.pattern.trim().to_string(), stop: search.stop.clone() };
        self.job(job);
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
                    let filter = std::mem::take(&mut self.remote.filter);
                    self.remote = Pane::new(Side::Remote, home.clone());
                    self.remote.filter = filter;
                    self.list_remote(home);
                },
                Note::Listing { path, entries } => {
                    self.remote.set_entries(path, entries);
                    if let Some(name) = self.remote.scroll_to.clone() {
                        if self.remote.entries.iter().any(|entry| entry.name == name) {
                            self.remote.selected.clear();
                            self.remote.selected.insert(name);
                        }
                    }
                },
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
                    self.queue.shutdown();
                    self.session = None;
                },
                Note::Found(found) => {
                    if let Some(search) = self.search.as_mut() {
                        search.results.extend(found);
                    }
                },
                Note::FindDone { error, scanned } => {
                    if let Some(search) = self.search.as_mut() {
                        search.running = false;
                        search.status = match error {
                            Some(error) => format!("{error} {} matches in {scanned} folders.", search.results.len()),
                            None => format!("{} matches in {scanned} folders.", search.results.len()),
                        };
                    }
                },
                Note::Transferred { upload, local_dir, remote_dir } => {
                    if upload && (remote_dir == self.remote.path || remotefs::parent(&remote_dir) == self.remote.path) {
                        refresh_remote = true;
                    }
                    let here = PathBuf::from(&self.local.path);
                    if !upload && (local_dir == here || local_dir.parent() == Some(here.as_path())) {
                        refresh_local = true;
                    }
                },
            }
        }
        if refresh_remote && matches!(self.stage, Stage::Ready) && !self.remote.loading {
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
            PaneEvent::Up => {
                match side {
                    Side::Local => self.reload_local(self.local.parent()),
                    Side::Remote => self.list_remote(self.remote.parent()),
                }
                if self.synced && matches!(self.stage, Stage::Ready) {
                    match side {
                        Side::Local => self.list_remote(self.remote.parent()),
                        Side::Remote => self.reload_local(self.local.parent()),
                    }
                }
            },
            PaneEvent::Refresh => match side {
                Side::Local => self.reload_local(self.local.path.clone()),
                Side::Remote => self.list_remote(self.remote.path.clone()),
            },
            PaneEvent::Open(entry) => {
                match side {
                    Side::Local if entry.dir => self.reload_local(self.local.child(&entry.name)),
                    Side::Local => downloads::open(&Path::new(&self.local.path).join(&entry.name)),
                    Side::Remote if entry.dir => self.list_remote(self.remote.child(&entry.name)),
                    Side::Remote => self.queue_entries(false, vec![entry.clone()]),
                }
                if entry.dir && self.synced && matches!(self.stage, Stage::Ready) {
                    let other = if side == Side::Local { &self.remote } else { &self.local };
                    if other.all.iter().any(|found| found.dir && found.name == entry.name) {
                        match side {
                            Side::Local => self.list_remote(self.remote.child(&entry.name)),
                            Side::Remote => self.reload_local(self.local.child(&entry.name)),
                        }
                    } else {
                        self.message = Some((format!("Synchronized browsing: \u{201c}{}\u{201d} does not exist on the other side.", entry.name), true));
                    }
                }
            },
            PaneEvent::Transfer(entries) => self.queue_entries(side == Side::Local, entries),
            PaneEvent::Dropped(drag) => {
                if drag.side != side {
                    let pane = if drag.side == Side::Local { &self.local } else { &self.remote };
                    let entries: Vec<Entry> = pane.entries.iter().filter(|entry| drag.names.contains(&entry.name)).cloned().collect();
                    self.queue_entries(drag.side == Side::Local, entries);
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
            PaneEvent::Permissions(items) => {
                if let Some(first) = items.first() {
                    let mode = first.mode.unwrap_or(if first.dir { 0o755 } else { 0o644 });
                    self.dialog = Some(Dialog::Permissions { side, items, mode, octal: format!("{mode:03o}"), recursive: false });
                }
            },
            PaneEvent::Mkdir => self.dialog = Some(Dialog::Mkdir { side, name: String::new(), focused: false }),
            PaneEvent::Find => self.open_search(),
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
            Dialog::Permissions { side, items, mode, recursive, .. } => match side {
                Side::Local => {
                    #[cfg(unix)]
                    for item in items {
                        use std::os::unix::fs::PermissionsExt;
                        let path = Path::new(&self.local.path).join(&item.name);
                        if let Err(error) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)) {
                            self.message = Some((format!("Could not change {}: {error}", item.name), true));
                        }
                    }
                    #[cfg(not(unix))]
                    let _ = (items, mode);
                    let _ = recursive;
                    self.reload_local(self.local.path.clone());
                },
                Side::Remote => {
                    let paths = items.iter().map(|item| self.remote.child(&item.name)).collect();
                    self.job(Job::Chmod { paths, mode, recursive });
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
        let pal = crate::toolstyle::pal(ui);
        crate::toolstyle::apply(ui, &pal);
        Panel::top(egui::Id::unique(("mimir-files-top", self.id))).frame(crate::toolstyle::bar_frame(&pal)).show(ui, |ui| {
            crate::toolstyle::apply(ui, &pal);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let profile = self.profile.as_ref().map(|profile| format!("{} \u{2014} {}", profile.protocol.label(), profile.label())).unwrap_or_default();
                match &self.stage {
                    Stage::Connecting(text) => {
                        ui.spinner();
                        ui.label(text.as_str());
                    },
                    Stage::Ready => {
                        let (dot, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 4.0, egui::Color32::from_rgb(0x3f, 0xb9, 0x50));
                        ui.label(crate::settingsui::bold(profile, 14.0).color(pal.text));
                    },
                    Stage::Closed(error) => {
                        let text = error.clone().unwrap_or_else(|| "Disconnected.".into());
                        ui.label(RichText::new(text).color(pal.danger));
                    },
                    Stage::Setup => {},
                }
                if let Some((message, error)) = &self.message {
                    ui.separator();
                    let color = if *error { pal.danger } else { pal.muted };
                    ui.label(RichText::new(message.as_str()).color(color));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    match self.stage {
                        Stage::Closed(_) => {
                            if ui.button("Change Connection...").clicked() {
                                action = 3;
                            }
                            if crate::toolstyle::primary(ui, &pal, "Reconnect").clicked() {
                                action = 2;
                            }
                        },
                        _ => {
                            if ui.button("Disconnect").clicked() {
                                action = 1;
                            }
                        },
                    }
                    ui.separator();
                    let count = self.queue.lock().items.len();
                    let label = if count > 0 { format!("Queue ({count})") } else { "Queue".into() };
                    ui.toggle_value(&mut self.queue_open, label);
                    ui.toggle_value(&mut self.synced, "Synchronized Browsing").on_hover_text("Entering a folder on one side enters the folder with the same name on the other side");
                    ui.toggle_value(&mut self.compare, "Compare").on_hover_text("Colour files by how they differ between the two sides");
                });
            });
            if self.compare {
                ui.horizontal(|ui| {
                    for (state, label) in [(Compare::OnlyHere, "only on this side"), (Compare::Newer, "newer"), (Compare::Older, "older"), (Compare::Larger, "same time, larger"), (Compare::Same, "same")] {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 12.0), Sense::hover());
                        match compare_color(state) {
                            Some(color) => {
                                ui.painter().rect_filled(rect, 2.0, color);
                            },
                            None => {
                                ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, ui.visuals().weak_text_color()), egui::StrokeKind::Inside);
                            },
                        }
                        ui.label(RichText::new(label).small());
                        ui.add_space(8.0);
                    }
                });
            }
            ui.add_space(2.0);
        });
        match action {
            1 => {
                self.disconnect();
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
        let bottom = if self.queue_open { self.queue_panel(ui) } else { f32::INFINITY };
        if self.search.is_some() {
            self.search_panel(ui);
        }
        let ready = matches!(self.stage, Stage::Ready);
        let tolerance = match self.profile.as_ref().map(|profile| profile.protocol) {
            Some(remote::Protocol::Ftp | remote::Protocol::Ftps) => 60,
            _ => 2,
        };
        let (local_marks, remote_marks) = if self.compare && ready { (Some(compare_map(&self.local, &self.remote, tolerance)), Some(compare_map(&self.remote, &self.local, tolerance))) } else { (None, None) };
        let mut events = Vec::new();
        ui.columns(2, |columns| {
            for event in pane_ui(&mut columns[0], &mut self.local, ready, self.id, local_marks.as_ref(), bottom) {
                events.push((Side::Local, event));
            }
            if ready {
                for event in pane_ui(&mut columns[1], &mut self.remote, true, self.id, remote_marks.as_ref(), bottom) {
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
        self.conflict_dialog(ui.ctx());
    }

    fn search_panel(&mut self, ui: &mut egui::Ui) {
        let mut close = false;
        let mut start = false;
        let mut go: Option<String> = None;
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let pal = crate::toolstyle::pal(ui);
        Panel::right(egui::Id::unique(("mimir-files-search", self.id))).resizable(true).default_size(340.0).frame(egui::Frame::new().fill(pal.side).inner_margin(egui::Margin::symmetric(12, 10))).show(ui, |ui| {
            crate::toolstyle::apply(ui, &pal);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Find on the server").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label("Name");
                let field = ui.add(egui::TextEdit::singleline(&mut search.pattern).hint_text("*.log or part of a name").desired_width(180.0));
                if !search.focused {
                    field.request_focus();
                    search.focused = true;
                }
                if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    start = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label("In");
                ui.add(egui::TextEdit::singleline(&mut search.root).desired_width(180.0).font(egui::TextStyle::Monospace));
            });
            ui.horizontal(|ui| {
                if search.running {
                    ui.spinner();
                    if ui.button("Stop").clicked() {
                        search.stop.store(true, Ordering::SeqCst);
                    }
                } else if ui.button("Search").clicked() {
                    start = true;
                }
                ui.label(RichText::new(search.status.as_str()).weak());
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 20.0, search.results.len(), |ui, range| {
                for index in range {
                    let found = &search.results[index];
                    let text = if found.entry.dir { format!("{}/", found.path) } else { format!("{}  ({})", found.path, downloads::size(found.entry.size)) };
                    let response = ui.add(egui::Label::new(RichText::new(text).monospace().small()).truncate().sense(Sense::click()));
                    if response.double_clicked() || response.clicked() {
                        go = Some(found.path.clone());
                    }
                    response.on_hover_text("Click to show it in the server pane");
                }
            });
        });
        if close {
            search.stop.store(true, Ordering::SeqCst);
            self.search = None;
        }
        if start {
            self.start_search();
        }
        if let Some(path) = go {
            let name = remote::file_name(Path::new(&path));
            self.remote.scroll_to = Some(name);
            self.list_remote(remotefs::parent(&path));
        }
    }

    fn queue_panel(&mut self, ui: &mut egui::Ui) -> f32 {
        let mut import = false;
        let mut export = false;
        let mut save = false;
        let pal = crate::toolstyle::pal(ui);
        let top = Panel::bottom(egui::Id::unique(("mimir-files-queue", self.id))).resizable(true).default_size(190.0).frame(egui::Frame::new().fill(pal.side).inner_margin(egui::Margin::symmetric(12, 8))).show(ui, |ui| {
            crate::toolstyle::apply(ui, &pal);
            let mut inner = self.queue.lock();
            let running = inner.items.iter().filter(|item| item.state == State::Running).count();
            let waiting = inner.items.iter().filter(|item| item.state == State::Queued).count();
            let speed: f64 = inner.items.iter().filter(|item| item.state == State::Running).map(|item| item.speed).sum();
            ui.horizontal(|ui| {
                let mut title = "Transfer queue".to_string();
                if running > 0 || waiting > 0 {
                    title = format!("Transfer queue ({running} running, {waiting} waiting, {}/s)", downloads::size(speed as u64));
                }
                ui.label(RichText::new(title).strong());
                ui.separator();
                let paused = inner.paused;
                if ui.button(if paused { "Resume Queue" } else { "Pause Queue" }).clicked() {
                    inner.paused = !paused;
                    save = true;
                }
                ui.label("At once");
                if ui.add(egui::DragValue::new(&mut inner.max_parallel).range(1..=crate::transferq::MAX_WORKERS)).changed() {
                    save = true;
                }
                ui.label("Speed limit");
                let mut kilobytes = inner.limit / 1024;
                if ui.add(egui::DragValue::new(&mut kilobytes).range(0..=10_000_000).suffix(" KB/s")).on_hover_text("For all transfers together; 0 means no limit").changed() {
                    inner.limit = kilobytes * 1024;
                    save = true;
                }
                ui.label("If the file exists");
                let rule = inner.rule;
                egui::ComboBox::from_id_salt(("mimir-queue-rule", self.id)).selected_text(rule.label()).width(220.0).show_ui(ui, |ui| {
                    for choice in Rule::ALL {
                        if ui.selectable_label(rule == choice, choice.label()).clicked() {
                            inner.rule = choice;
                            save = true;
                        }
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Clear Finished").clicked() {
                        inner.items.retain(|item| !item.state.finished());
                    }
                    if ui.button("Import...").clicked() {
                        import = true;
                    }
                    if ui.button("Export...").clicked() {
                        export = true;
                    }
                });
            });
            let items = inner.items.clone();
            drop(inner);
            let mut commands: Vec<(u64, &'static str, u64)> = Vec::new();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new(egui::Id::unique(("mimir-queue-grid", self.id))).num_columns(5).spacing([12.0, 5.0]).striped(true).show(ui, |ui| {
                    for item in &items {
                        let direction = match (item.upload, item.dir) {
                            (true, true) => "Upload folder",
                            (true, false) => "Upload",
                            (false, true) => "Download folder",
                            (false, false) => "Download",
                        };
                        ui.label(direction);
                        let path = if item.upload { item.remote.clone() } else { item.local.display().to_string() };
                        let name = ui
                            .allocate_ui_with_layout(Vec2::new(220.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_width(220.0);
                                ui.add(egui::Label::new(item.name()).truncate())
                            })
                            .inner
                            .on_hover_text(format!("{}\n{}", item.local.display(), item.remote));
                        name.context_menu(|ui| {
                            if ui.button("Move to Top").clicked() {
                                commands.push((item.id, "top", 0));
                                ui.close();
                            }
                            if ui.button("Move to Bottom").clicked() {
                                commands.push((item.id, "bottom", 0));
                                ui.close();
                            }
                            ui.separator();
                            ui.label(RichText::new("Speed limit for this transfer").weak());
                            for (limit, label) in LIMITS {
                                if ui.selectable_label(item.limit == limit, label).clicked() {
                                    commands.push((item.id, "limit", limit));
                                    ui.close();
                                }
                            }
                        });
                        let _ = path;
                        let fraction = if item.size > 0 { (item.done as f32 / item.size as f32).min(1.0) } else if item.state == State::Done { 1.0 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(fraction).desired_width(160.0));
                        let mut status = match &item.state {
                            State::Queued => if item.partial && item.done > 0 { format!("Waiting to resume at {}", downloads::size(item.done)) } else { "Waiting".to_string() },
                            State::Running => {
                                if item.dir {
                                    "Reading the folder...".to_string()
                                } else if item.size > 0 {
                                    format!("{} of {}, {}/s", downloads::size(item.done), downloads::size(item.size), downloads::size(item.speed as u64))
                                } else {
                                    format!("{}, {}/s", downloads::size(item.done), downloads::size(item.speed as u64))
                                }
                            },
                            State::Paused => format!("Paused at {}", downloads::size(item.done)),
                            State::Asking => "The target exists".to_string(),
                            State::Done => if item.dir { "Folder read".to_string() } else { format!("Done, {}", downloads::size(item.size.max(item.done))) },
                            State::Skipped(reason) => format!("Skipped: {reason}"),
                            State::Failed(error) => error.clone(),
                        };
                        if item.limit > 0 {
                            status.push_str(&format!(" (limit {}/s)", downloads::size(item.limit)));
                        }
                        let color = if matches!(item.state, State::Failed(_)) { ui.visuals().error_fg_color } else { ui.visuals().text_color() };
                        ui.label(RichText::new(status).color(color));
                        ui.horizontal(|ui| {
                            match item.state {
                                State::Running | State::Queued => {
                                    if ui.small_button("Pause").clicked() {
                                        commands.push((item.id, "pause", 0));
                                    }
                                },
                                State::Paused | State::Failed(_) => {
                                    if ui.small_button(if matches!(item.state, State::Failed(_)) { "Retry" } else { "Resume" }).clicked() {
                                        commands.push((item.id, "resume", 0));
                                    }
                                },
                                _ => {},
                            }
                            if item.state.finished() {
                                if ui.small_button("Remove").clicked() {
                                    commands.push((item.id, "remove", 0));
                                }
                            } else if ui.small_button("Cancel").clicked() {
                                commands.push((item.id, "cancel", 0));
                            }
                            if !item.state.finished() {
                                if ui.small_button("Up").clicked() {
                                    commands.push((item.id, "up", 0));
                                }
                                if ui.small_button("Down").clicked() {
                                    commands.push((item.id, "down", 0));
                                }
                            }
                        });
                        ui.end_row();
                    }
                });
            });
            for (id, command, value) in commands {
                match command {
                    "pause" => self.queue.pause(id),
                    "resume" => self.queue.resume(id),
                    "cancel" => self.queue.cancel(id),
                    "remove" => self.queue.remove(id),
                    "up" => self.queue.move_item(id, -1),
                    "down" => self.queue.move_item(id, 1),
                    "top" => self.queue.move_item(id, isize::MIN),
                    "bottom" => self.queue.move_item(id, isize::MAX),
                    "limit" => self.queue.set_limit(id, value),
                    _ => {},
                }
            }
        })
        .response
        .rect
        .min
        .y;
        if save {
            self.queue.notify();
            self.queue.save_settings();
        }
        if export {
            if let Some(path) = rfd::FileDialog::new().set_title("Export the Transfer Queue").add_filter("XML", &["xml"]).set_file_name("mimir-queue.xml").save_file() {
                let site = self.profile.as_ref().map(|profile| profile.address()).unwrap_or_default();
                self.message = Some(match std::fs::write(&path, self.queue.export_xml(&site)) {
                    Ok(()) => (format!("Saved the queue to {}.", path.display()), false),
                    Err(error) => (format!("Could not save the queue: {error}"), true),
                });
            }
        }
        if import {
            if let Some(path) = rfd::FileDialog::new().set_title("Import a Transfer Queue").add_filter("XML", &["xml"]).pick_file() {
                self.message = Some(match std::fs::read_to_string(&path).map_err(|error| error.to_string()).and_then(|text| self.queue.import_xml(&text)) {
                    Ok(count) => (format!("Added {count} transfers from {}.", path.display()), false),
                    Err(error) => (format!("Could not import the queue: {error}"), true),
                });
            }
        }
        top
    }

    fn conflict_dialog(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let asking = {
            let inner = self.queue.lock();
            inner.items.iter().find(|item| item.state == State::Asking).cloned()
        };
        let Some(item) = asking else {
            return;
        };
        let Some(conflict) = item.conflict.clone() else {
            return;
        };
        let mut answer = None;
        egui::Window::new("The target already exists")
            .id(egui::Id::unique(("mimir-files-conflict", self.id)))
            .frame(crate::toolstyle::popup_frame(&crate::settingsui::pal_ctx(ctx)).inner_margin(egui::Margin::same(18)))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let (source, target) = if item.upload { ("on this computer", "on the server") } else { ("on the server", "on this computer") };
                ui.label(format!("\u{201c}{}\u{201d} already exists {target}.", item.name()));
                ui.add_space(6.0);
                let time = |value: Option<SystemTime>| value.map(remotefs::format_time).unwrap_or_else(|| "unknown time".into());
                egui::Grid::new(egui::Id::unique(("mimir-conflict-grid", self.id))).num_columns(3).spacing([12.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new(format!("New file ({source})")).weak());
                    ui.label(downloads::size(conflict.source_size));
                    ui.label(time(conflict.source_time));
                    ui.end_row();
                    ui.label(RichText::new(format!("Existing file ({target})")).weak());
                    ui.label(downloads::size(conflict.target_size));
                    ui.label(time(conflict.target_time));
                    ui.end_row();
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for rule in [Rule::Overwrite, Rule::Newer, Rule::SizeDiffers, Rule::Resume, Rule::Rename, Rule::Skip] {
                        let label = match rule {
                            Rule::Overwrite => "Overwrite",
                            Rule::Newer => "Overwrite If Newer",
                            Rule::SizeDiffers => "Overwrite If Size Differs",
                            Rule::Resume => "Resume",
                            Rule::Rename => "Keep Both",
                            _ => "Skip",
                        };
                        let button = ui.add_enabled(rule != Rule::Resume || conflict.target_size < conflict.source_size, egui::Button::new(label));
                        if button.clicked() {
                            answer = Some(rule);
                        }
                    }
                });
                ui.checkbox(&mut self.apply_all, "Do this for all files from now on");
            });
        if let Some(rule) = answer {
            self.queue.answer(item.id, rule, self.apply_all);
            self.apply_all = false;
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
            Dialog::Permissions { .. } => "Permissions",
        };
        egui::Window::new(title)
            .id(egui::Id::unique(("mimir-files-dialog", self.id)))
            .frame(crate::toolstyle::popup_frame(&crate::settingsui::pal_ctx(ctx)).inner_margin(egui::Margin::same(18)))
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
                Dialog::Permissions { side, items, mode, octal, recursive } => {
                    let what = if items.len() == 1 { format!("\u{201c}{}\u{201d}", items[0].name) } else { format!("{} items", items.len()) };
                    ui.label(format!("Permissions of {what}"));
                    ui.add_space(6.0);
                    let before = *mode;
                    egui::Grid::new(egui::Id::unique(("mimir-chmod-grid", self.id))).num_columns(4).spacing([14.0, 4.0]).show(ui, |ui| {
                        ui.label("");
                        ui.label("Read");
                        ui.label("Write");
                        ui.label("Execute");
                        ui.end_row();
                        for (label, shift) in [("Owner", 6u32), ("Group", 3), ("Others", 0)] {
                            ui.label(label);
                            for bit in [4u32, 2, 1] {
                                let mask = bit << shift;
                                let mut on = *mode & mask != 0;
                                if ui.checkbox(&mut on, "").changed() {
                                    if on {
                                        *mode |= mask;
                                    } else {
                                        *mode &= !mask;
                                    }
                                }
                            }
                            ui.end_row();
                        }
                    });
                    if *mode != before {
                        *octal = format!("{:03o}", *mode & 0o7777);
                    }
                    ui.horizontal(|ui| {
                        ui.label("Numeric");
                        if ui.add(egui::TextEdit::singleline(octal).desired_width(60.0).font(egui::TextStyle::Monospace)).changed() {
                            if let Ok(value) = u32::from_str_radix(octal.trim(), 8) {
                                if value <= 0o7777 {
                                    *mode = value;
                                }
                            }
                        }
                        ui.monospace(remotefs::mode_text(*mode));
                    });
                    if *side == Side::Remote && items.iter().any(|item| item.dir) {
                        ui.checkbox(recursive, "Also change everything inside the folders");
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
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
        self.queue.shutdown();
        if let Some(search) = &self.search {
            search.stop.store(true, Ordering::SeqCst);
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

fn pane_ui(ui: &mut egui::Ui, pane: &mut Pane, connected: bool, tab: u64, marks: Option<&HashMap<String, Compare>>, bottom: f32) -> Vec<PaneEvent> {
    let mut events = Vec::new();
    let side_id = (tab, pane.side == Side::Local);
    let pal = crate::toolstyle::pal(ui);
    ui.vertical(|ui| {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(crate::settingsui::bold(if pane.side == Side::Local { "THIS COMPUTER" } else { "SERVER" }, 11.5).color(pal.muted));
            if pane.loading {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let chosen = pane.chosen();
                let (label, enabled) = if pane.side == Side::Local { ("Upload", connected) } else { ("Download", true) };
                if ui.add_enabled(enabled && !chosen.is_empty(), egui::Button::new(label)).clicked() {
                    events.push(PaneEvent::Transfer(chosen));
                }
                if pane.side == Side::Remote && ui.button("Find...").clicked() {
                    events.push(PaneEvent::Find);
                }
                if ui.button("New Folder").clicked() {
                    events.push(PaneEvent::Mkdir);
                }
                if ui.button("Refresh").clicked() {
                    events.push(PaneEvent::Refresh);
                }
                if ui.button("Up").clicked() {
                    events.push(PaneEvent::Up);
                }
            });
        });
        ui.horizontal(|ui| {
            let filter_width = 130.0;
            let field = ui.add(egui::TextEdit::singleline(&mut pane.edit).desired_width(ui.available_width() - filter_width - 8.0).font(egui::TextStyle::Monospace));
            if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                let target = pane.edit.trim().to_string();
                let target = if pane.side == Side::Local { remote::expand_home(&target).display().to_string() } else { target };
                events.push(PaneEvent::Navigate(target));
            }
            if ui.add(egui::TextEdit::singleline(&mut pane.filter).hint_text("Filter: *.txt;!*.tmp").desired_width(filter_width)).changed() {
                pane.refilter();
            }
        });
        if let Some(error) = &pane.error {
            ui.label(RichText::new(error.as_str()).color(pal.danger));
        }
        if !pane.filter.trim().is_empty() {
            let hidden = pane.all.len() - pane.entries.len();
            if hidden > 0 {
                ui.label(RichText::new(format!("{hidden} files hidden by the filter")).small().weak());
            }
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
        let header_color = pal.muted;
        ui.painter().rect_filled(header_rect.expand2(Vec2::new(0.0, 3.0)), 6.0, pal.tile);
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
        let mut available = ui.available_rect_before_wrap();
        available.max.y = available.max.y.min(bottom - 4.0).max(available.min.y);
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
        let scroll_target = pane.scroll_to.take().and_then(|name| pane.entries.iter().position(|entry| entry.name == name));
        let mut area = egui::ScrollArea::vertical().id_salt(("mimir-pane-scroll", side_id)).auto_shrink([false, false]).max_height(available.height());
        if let Some(index) = scroll_target {
            area = area.vertical_scroll_offset((index as f32 * (row_height + ui.spacing().item_spacing.y) - 60.0).max(0.0));
        }
        area.show_rows(ui, row_height, count, |ui, range| {
            for index in range {
                let Some(entry) = pane.entries.get(index).cloned() else {
                    continue;
                };
                let (rect, response) = ui.allocate_exact_size(Vec2::new(width, row_height), Sense::click_and_drag());
                let selected = pane.selected.contains(&entry.name);
                let painter = ui.painter().with_clip_rect(available);
                if selected {
                    painter.rect_filled(rect, 3.0, visuals.selection.bg_fill);
                } else if response.hovered() {
                    painter.rect_filled(rect, 3.0, visuals.widgets.hovered.weak_bg_fill);
                }
                let mark = marks.and_then(|marks| marks.get(&entry.name)).copied().and_then(compare_color);
                if let Some(color) = mark {
                    painter.rect_filled(egui::Rect::from_min_size(rect.min, Vec2::new(3.0, row_height)), 1.0, color);
                }
                let color = if selected { visuals.selection.stroke.color } else { mark.unwrap_or(text_color) };
                paint_icon(&painter, egui::Rect::from_min_size(rect.min + Vec2::new(4.0, 0.0), Vec2::new(18.0, row_height)), entry.dir, folder_color, weak);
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
                let response = if let Some(mode) = entry.mode { response.on_hover_text(format!("{}  {:03o}", remotefs::mode_text(mode), mode)) } else { response };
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
                    if ui.button("Permissions...").clicked() {
                        events.push(PaneEvent::Permissions(chosen.clone()));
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
