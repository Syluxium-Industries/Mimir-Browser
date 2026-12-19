// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use crate::remote;
use crate::remotefs::{self, CANCELLED, Connector, Fs, Note, Out};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule {
    Ask,
    Overwrite,
    Newer,
    SizeDiffers,
    Resume,
    Rename,
    Skip,
}

impl Rule {
    pub const ALL: [Rule; 7] = [Rule::Ask, Rule::Overwrite, Rule::Newer, Rule::SizeDiffers, Rule::Resume, Rule::Rename, Rule::Skip];

    pub fn label(self) -> &'static str {
        match self {
            Rule::Ask => "Ask",
            Rule::Overwrite => "Overwrite",
            Rule::Newer => "Overwrite if the source is newer",
            Rule::SizeDiffers => "Overwrite if the size differs",
            Rule::Resume => "Resume if the target is smaller",
            Rule::Rename => "Keep both (rename the new file)",
            Rule::Skip => "Skip",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Rule::Ask => "ask",
            Rule::Overwrite => "overwrite",
            Rule::Newer => "newer",
            Rule::SizeDiffers => "size",
            Rule::Resume => "resume",
            Rule::Rename => "rename",
            Rule::Skip => "skip",
        }
    }

    fn from_key(key: &str) -> Rule {
        Rule::ALL.into_iter().find(|rule| rule.key() == key).unwrap_or(Rule::Ask)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Queued,
    Running,
    Paused,
    Asking,
    Done,
    Skipped(String),
    Failed(String),
}

impl State {
    pub fn finished(&self) -> bool {
        matches!(self, State::Done | State::Skipped(_) | State::Failed(_))
    }
}

#[derive(Clone, Debug)]
pub struct Conflict {
    pub source_size: u64,
    pub source_time: Option<SystemTime>,
    pub target_size: u64,
    pub target_time: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: u64,
    pub upload: bool,
    pub local: PathBuf,
    pub remote: String,
    pub dir: bool,
    pub size: u64,
    pub done: u64,
    pub modified: Option<SystemTime>,
    pub state: State,
    pub limit: u64,
    pub rule: Option<Rule>,
    pub conflict: Option<Conflict>,
    pub speed: f64,
    pub partial: bool,
    retries: u32,
    pause: bool,
    cancel: bool,
}

impl Item {
    pub fn name(&self) -> String {
        if self.upload { remote::file_name(&self.local) } else { remote::file_name(Path::new(&self.remote)) }
    }
}

struct Bucket {
    start: Instant,
    bytes: u64,
    rate: u64,
}

impl Bucket {
    fn new() -> Self {
        Self { start: Instant::now(), bytes: 0, rate: 0 }
    }

    fn consume(&mut self, rate: u64, count: u64) -> Duration {
        if rate == 0 {
            self.rate = 0;
            return Duration::ZERO;
        }
        if rate != self.rate || self.start.elapsed() > Duration::from_secs(3) {
            self.rate = rate;
            self.start = Instant::now();
            self.bytes = 0;
        }
        self.bytes += count;
        let wanted = self.bytes as f64 / rate as f64;
        let elapsed = self.start.elapsed().as_secs_f64();
        if wanted > elapsed { Duration::from_secs_f64((wanted - elapsed).min(2.0)) } else { Duration::ZERO }
    }
}

pub struct Inner {
    pub items: Vec<Item>,
    pub max_parallel: usize,
    pub limit: u64,
    pub rule: Rule,
    pub paused: bool,
    next: u64,
    closed: bool,
    global: Bucket,
}

#[derive(Clone)]
pub struct Queue(Arc<(Mutex<Inner>, Condvar)>);

pub const MAX_WORKERS: usize = 10;

fn settings_path() -> Option<PathBuf> {
    crate::settings::config_dir().map(|dir| dir.join("transfers"))
}

pub struct NewItem {
    pub upload: bool,
    pub local: PathBuf,
    pub remote: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

impl Queue {
    pub fn new() -> Self {
        let mut inner = Inner { items: Vec::new(), max_parallel: 2, limit: 0, rule: Rule::Ask, paused: false, next: 1, closed: false, global: Bucket::new() };
        if let Some(text) = settings_path().and_then(|path| std::fs::read_to_string(path).ok()) {
            for line in text.lines() {
                match line.split_once('=') {
                    Some(("parallel", value)) => inner.max_parallel = value.parse().unwrap_or(2),
                    Some(("limit", value)) => inner.limit = value.parse().unwrap_or(0),
                    Some(("rule", value)) => inner.rule = Rule::from_key(value),
                    _ => {},
                }
            }
        }
        inner.max_parallel = inner.max_parallel.clamp(1, MAX_WORKERS);
        Queue(Arc::new((Mutex::new(inner), Condvar::new())))
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn notify(&self) {
        self.0.1.notify_all();
    }

    pub fn save_settings(&self) {
        let (parallel, limit, rule) = {
            let inner = self.lock();
            (inner.max_parallel, inner.limit, inner.rule)
        };
        if let Some(path) = settings_path() {
            let _ = crate::settings::write_atomic(&path, &format!("parallel={parallel}\nlimit={limit}\nrule={}\n", rule.key()));
        }
    }

    pub fn add(&self, new: NewItem) -> u64 {
        let mut inner = self.lock();
        let id = inner.next;
        inner.next += 1;
        inner.items.push(Item {
            id,
            upload: new.upload,
            local: new.local,
            remote: new.remote,
            dir: new.dir,
            size: new.size,
            done: 0,
            modified: new.modified,
            state: State::Queued,
            limit: 0,
            rule: None,
            conflict: None,
            speed: 0.0,
            partial: false,
            retries: 0,
            pause: false,
            cancel: false,
        });
        drop(inner);
        self.notify();
        id
    }

    pub fn shutdown(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        for item in &mut inner.items {
            item.cancel = true;
        }
        drop(inner);
        self.notify();
    }

    pub fn reopen(&self) {
        let mut inner = self.lock();
        inner.closed = false;
        for item in &mut inner.items {
            item.cancel = false;
            item.pause = false;
            if matches!(item.state, State::Running | State::Queued) {
                item.state = State::Paused;
                item.partial = item.done > 0;
            }
        }
    }

    fn with(&self, id: u64, change: impl FnOnce(&mut Item)) {
        let mut inner = self.lock();
        if let Some(item) = inner.items.iter_mut().find(|item| item.id == id) {
            change(item);
        }
        drop(inner);
        self.notify();
    }

    pub fn pause(&self, id: u64) {
        self.with(id, |item| match item.state {
            State::Running => item.pause = true,
            State::Queued | State::Asking => item.state = State::Paused,
            _ => {},
        });
    }

    pub fn resume(&self, id: u64) {
        self.with(id, |item| {
            if matches!(item.state, State::Paused | State::Failed(_)) {
                item.partial = item.partial || item.done > 0;
                item.state = State::Queued;
                item.pause = false;
                item.cancel = false;
                item.retries = 0;
            }
        });
    }

    pub fn cancel(&self, id: u64) {
        self.with(id, |item| match item.state {
            State::Running => item.cancel = true,
            State::Queued | State::Paused | State::Asking => item.state = State::Failed(CANCELLED.into()),
            _ => {},
        });
    }

    pub fn remove(&self, id: u64) {
        let mut inner = self.lock();
        if let Some(position) = inner.items.iter().position(|item| item.id == id) {
            if inner.items[position].state == State::Running {
                inner.items[position].cancel = true;
            } else {
                inner.items.remove(position);
            }
        }
    }

    pub fn set_limit(&self, id: u64, limit: u64) {
        self.with(id, |item| item.limit = limit);
    }

    pub fn answer(&self, id: u64, rule: Rule, all: bool) {
        let mut inner = self.lock();
        if all {
            inner.rule = rule;
            for item in &mut inner.items {
                if item.state == State::Asking {
                    item.rule = Some(rule);
                    item.state = State::Queued;
                }
            }
        }
        if let Some(item) = inner.items.iter_mut().find(|item| item.id == id) {
            item.rule = Some(rule);
            if item.state == State::Asking {
                item.state = State::Queued;
            }
        }
        drop(inner);
        self.notify();
        if all {
            self.save_settings();
        }
    }

    pub fn move_item(&self, id: u64, to: isize) {
        let mut inner = self.lock();
        let Some(position) = inner.items.iter().position(|item| item.id == id) else {
            return;
        };
        let item = inner.items.remove(position);
        let length = inner.items.len() as isize;
        let target = match to {
            isize::MIN => 0,
            isize::MAX => length,
            delta => (position as isize + delta).clamp(0, length),
        } as usize;
        inner.items.insert(target, item);
    }

    pub fn pause_all(&self, paused: bool) {
        self.lock().paused = paused;
        self.notify();
    }

    pub fn export_xml(&self, site: &str) -> String {
        let inner = self.lock();
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str(&format!("<MimirQueue version=\"1\" site=\"{}\">\n", escape(site)));
        for item in inner.items.iter().filter(|item| !matches!(item.state, State::Done | State::Skipped(_))) {
            let state = if matches!(item.state, State::Paused) { "paused" } else { "queued" };
            let modified = item.modified.and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|time| time.as_secs()).unwrap_or(0);
            out.push_str(&format!(
                "  <File direction=\"{}\" local=\"{}\" remote=\"{}\" folder=\"{}\" size=\"{}\" modified=\"{modified}\" limit=\"{}\" state=\"{state}\"/>\n",
                if item.upload { "upload" } else { "download" },
                escape(&item.local.display().to_string()),
                escape(&item.remote),
                item.dir,
                item.size,
                item.limit,
            ));
        }
        out.push_str("</MimirQueue>\n");
        out
    }

    pub fn import_xml(&self, text: &str) -> Result<usize, String> {
        let document = roxmltree::Document::parse(text).map_err(|error| format!("The file is not valid XML: {error}"))?;
        let root = document.root_element();
        if root.tag_name().name() != "MimirQueue" {
            return Err("This is not a Mimir transfer queue.".into());
        }
        let mut count = 0;
        for node in root.children().filter(|node| node.has_tag_name("File")) {
            let (Some(local), Some(remote)) = (node.attribute("local"), node.attribute("remote")) else {
                continue;
            };
            let modified = node.attribute("modified").and_then(|value| value.parse::<u64>().ok()).filter(|seconds| *seconds > 0).map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds));
            let id = self.add(NewItem {
                upload: node.attribute("direction") == Some("upload"),
                local: PathBuf::from(local),
                remote: remote.to_string(),
                dir: node.attribute("folder") == Some("true"),
                size: node.attribute("size").and_then(|value| value.parse().ok()).unwrap_or(0),
                modified,
            });
            let limit = node.attribute("limit").and_then(|value| value.parse().ok()).unwrap_or(0);
            let paused = node.attribute("state") == Some("paused");
            self.with(id, |item| {
                item.limit = limit;
                item.partial = true;
                if paused {
                    item.state = State::Paused;
                }
            });
            count += 1;
        }
        Ok(count)
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

enum Outcome {
    Done,
    Skipped(String),
    Asking(Conflict),
    Paused,
    Cancelled,
    Failed(String, bool),
    Expanded(Vec<NewItem>),
}

pub fn spawn_workers(queue: Queue, connector: Arc<Connector>, out: Out, keepalive: Duration, use_keepalive: bool) {
    for index in 0..MAX_WORKERS {
        let queue = queue.clone();
        let connector = connector.clone();
        let out = out.clone();
        let _ = std::thread::Builder::new().name(format!("mimir-transfer-{index}")).spawn(move || worker(index, queue, connector, out, keepalive, use_keepalive));
    }
}

fn worker(index: usize, queue: Queue, connector: Arc<Connector>, out: Out, keepalive: Duration, use_keepalive: bool) {
    let mut fs: Option<Box<dyn Fs>> = None;
    let mut last = Instant::now();
    loop {
        let item = {
            let mut inner = queue.lock();
            loop {
                if inner.closed {
                    drop(inner);
                    if let Some(mut active) = fs.take() {
                        active.close();
                    }
                    return;
                }
                let running = inner.items.iter().filter(|item| item.state == State::Running).count();
                if index < inner.max_parallel && !inner.paused && running < inner.max_parallel {
                    if let Some(item) = inner.items.iter_mut().find(|item| item.state == State::Queued) {
                        item.state = State::Running;
                        item.pause = false;
                        item.cancel = false;
                        break Some(item.clone());
                    }
                }
                if index >= inner.max_parallel && fs.is_some() {
                    break None;
                }
                let (guard, _) = queue.0.1.wait_timeout(inner, Duration::from_secs(1)).unwrap_or_else(|poisoned| poisoned.into_inner());
                inner = guard;
                if fs.is_some() && use_keepalive && last.elapsed() >= keepalive {
                    break None;
                }
            }
        };
        let Some(item) = item else {
            let max = queue.lock().max_parallel;
            if index >= max {
                if let Some(mut active) = fs.take() {
                    active.close();
                }
            } else if let Some(active) = fs.as_mut() {
                last = Instant::now();
                if active.keepalive().is_err() {
                    if let Some(mut broken) = fs.take() {
                        broken.close();
                    }
                }
            }
            continue;
        };
        remote::wake();
        if fs.is_none() {
            match connector.open() {
                Ok(opened) => fs = Some(opened),
                Err(error) => {
                    queue.with(item.id, |found| found.state = State::Failed(error.clone()));
                    remote::wake();
                    continue;
                },
            }
        }
        let Some(active) = fs.as_mut() else {
            continue;
        };
        let outcome = if item.dir { expand(active.as_mut(), &item) } else { transfer(active.as_mut(), &queue, &item) };
        last = Instant::now();
        let mut broken = false;
        {
            let mut inner = queue.lock();
            let position = inner.items.iter().position(|found| found.id == item.id);
            match outcome {
                Outcome::Expanded(children) => {
                    let count = children.len();
                    if let Some(position) = position {
                        inner.items[position].state = State::Done;
                        inner.items[position].done = inner.items[position].size;
                        let mut insert = position + 1;
                        let (limit, rule) = (inner.items[position].limit, inner.items[position].rule);
                        for child in children {
                            let id = inner.next;
                            inner.next += 1;
                            inner.items.insert(
                                insert,
                                Item {
                                    id,
                                    upload: child.upload,
                                    local: child.local,
                                    remote: child.remote,
                                    dir: false,
                                    size: child.size,
                                    done: 0,
                                    modified: child.modified,
                                    state: State::Queued,
                                    limit,
                                    rule,
                                    conflict: None,
                                    speed: 0.0,
                                    partial: false,
                                    retries: 0,
                                    pause: false,
                                    cancel: false,
                                },
                            );
                            insert += 1;
                        }
                    }
                    let _ = count;
                },
                other => {
                    if let Some(position) = position {
                        let found = &mut inner.items[position];
                        found.speed = 0.0;
                        match other {
                            Outcome::Done => {
                                found.state = State::Done;
                                found.done = found.done.max(found.size);
                            },
                            Outcome::Skipped(reason) => found.state = State::Skipped(reason),
                            Outcome::Asking(conflict) => {
                                found.conflict = Some(conflict);
                                found.state = State::Asking;
                            },
                            Outcome::Paused => {
                                found.state = State::Paused;
                                found.partial = true;
                            },
                            Outcome::Cancelled => found.state = State::Failed(CANCELLED.into()),
                            Outcome::Failed(error, network) => {
                                broken = network;
                                if network && found.retries < 2 && !found.cancel {
                                    found.retries += 1;
                                    found.partial = true;
                                    found.state = State::Queued;
                                } else {
                                    found.state = State::Failed(error);
                                }
                            },
                            Outcome::Expanded(_) => {},
                        }
                        found.pause = false;
                        if found.cancel && found.state == State::Failed(CANCELLED.into()) {
                            let id = found.id;
                            if !found.upload && !found.partial {
                                let _ = std::fs::remove_file(&found.local);
                            }
                            let _ = id;
                        }
                    }
                },
            }
        }
        queue.notify();
        if broken {
            if let Some(mut active) = fs.take() {
                active.close();
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let local_dir = if item.dir { item.local.clone() } else { item.local.parent().map(Path::to_path_buf).unwrap_or_default() };
        let remote_dir = if item.dir { item.remote.clone() } else { remotefs::parent(&item.remote) };
        out.send(Note::Transferred { upload: item.upload, local_dir, remote_dir });
    }
}

fn expand(fs: &mut dyn Fs, item: &Item) -> Outcome {
    let mut children = Vec::new();
    if item.upload {
        if let Err(error) = fs.mkdir(&item.remote) {
            if fs.list(&item.remote).is_err() {
                return Outcome::Failed(format!("Could not create {}: {error}", item.remote), false);
            }
        }
        let mut pending = vec![(item.local.clone(), item.remote.clone(), 0usize)];
        while let Some((local, remote_dir, depth)) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&local) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                let source = entry.path();
                let target = remotefs::join(&remote_dir, &name);
                let Ok(metadata) = std::fs::metadata(&source) else {
                    continue;
                };
                if metadata.is_dir() {
                    if depth < 32 {
                        let _ = fs.mkdir(&target);
                        pending.push((source, target, depth + 1));
                    }
                } else {
                    children.push(NewItem { upload: true, local: source, remote: target, dir: false, size: metadata.len(), modified: metadata.modified().ok() });
                }
            }
        }
    } else {
        if let Err(error) = std::fs::create_dir_all(&item.local) {
            return Outcome::Failed(format!("Could not create {}: {error}", item.local.display()), false);
        }
        let mut pending = vec![(item.remote.clone(), item.local.clone(), 0usize)];
        while let Some((remote_dir, local, depth)) = pending.pop() {
            let entries = match fs.list(&remote_dir) {
                Ok(entries) => entries,
                Err(error) if depth == 0 => return Outcome::Failed(format!("Could not open {remote_dir}: {error}"), false),
                Err(_) => continue,
            };
            let mut entries = entries;
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            for entry in entries {
                let source = remotefs::join(&remote_dir, &entry.name);
                let target = local.join(&entry.name);
                if entry.dir && !entry.link {
                    if depth < 32 {
                        let _ = std::fs::create_dir_all(&target);
                        pending.push((source, target, depth + 1));
                    }
                } else {
                    children.push(NewItem { upload: false, local: target, remote: source, dir: false, size: entry.size, modified: entry.modified });
                }
            }
        }
    }
    Outcome::Expanded(children)
}

fn renamed_local(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let extension = path.extension().map(|extension| format!(".{}", extension.to_string_lossy())).unwrap_or_default();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    (1..10_000).map(|number| dir.join(format!("{stem} ({number}){extension}"))).find(|candidate| !candidate.exists()).unwrap_or_else(|| path.to_path_buf())
}

fn renamed_remote(fs: &mut dyn Fs, path: &str) -> String {
    let dir = remotefs::parent(path);
    let name = remote::file_name(Path::new(path));
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_string(), format!(".{extension}")),
        _ => (name.clone(), String::new()),
    };
    (1..1000).map(|number| remotefs::join(&dir, &format!("{stem} ({number}){extension}"))).find(|candidate| fs.stat(candidate).is_none()).unwrap_or_else(|| path.to_string())
}

fn transfer(fs: &mut dyn Fs, queue: &Queue, item: &Item) -> Outcome {
    let (source_size, source_time) = if item.upload {
        match std::fs::metadata(&item.local) {
            Ok(metadata) => (metadata.len(), metadata.modified().ok()),
            Err(error) => return Outcome::Failed(format!("Could not read {}: {error}", item.local.display()), false),
        }
    } else {
        match fs.stat(&item.remote) {
            Some(entry) => (entry.size, entry.modified.or(item.modified)),
            None => (item.size, item.modified),
        }
    };
    let target = if item.upload {
        fs.stat(&item.remote).map(|entry| (entry.size, entry.modified))
    } else {
        std::fs::metadata(&item.local).ok().filter(|metadata| metadata.is_file()).map(|metadata| (metadata.len(), metadata.modified().ok()))
    };
    let mut local = item.local.clone();
    let mut remote_path = item.remote.clone();
    let mut offset = 0u64;
    if let Some((target_size, target_time)) = target {
        let rule = if item.partial { Rule::Resume } else { item.rule.unwrap_or_else(|| queue.lock().rule) };
        let newer = match (source_time, target_time) {
            (Some(source), Some(target)) => source.duration_since(target).map(|gap| gap > Duration::from_secs(1)).unwrap_or(false),
            _ => true,
        };
        match rule {
            Rule::Ask => return Outcome::Asking(Conflict { source_size, source_time, target_size, target_time }),
            Rule::Overwrite => {},
            Rule::Newer => {
                if !newer {
                    return Outcome::Skipped("The target is as new or newer".into());
                }
            },
            Rule::SizeDiffers => {
                if source_size == target_size {
                    return Outcome::Skipped("Same size".into());
                }
            },
            Rule::Resume => {
                if target_size == source_size {
                    queue.with(item.id, |found| found.done = source_size);
                    return Outcome::Done;
                }
                if target_size < source_size {
                    offset = target_size;
                }
            },
            Rule::Rename => {
                if item.upload {
                    remote_path = renamed_remote(fs, &item.remote);
                } else {
                    local = renamed_local(&item.local);
                }
            },
            Rule::Skip => return Outcome::Skipped("The target exists".into()),
        }
    }
    if local != item.local || remote_path != item.remote {
        let (new_local, new_remote) = (local.clone(), remote_path.clone());
        queue.with(item.id, |found| {
            found.local = new_local;
            found.remote = new_remote;
        });
    }
    {
        let mut inner = queue.lock();
        if let Some(found) = inner.items.iter_mut().find(|found| found.id == item.id) {
            found.size = source_size;
            found.done = offset;
        }
    }
    let id = item.id;
    let mut done = offset;
    let mut bucket = Bucket::new();
    let mut last = Instant::now();
    let mut window_start = Instant::now();
    let mut window_bytes = 0u64;
    let mut speed = 0.0f64;
    let mut stop: Option<bool> = None;
    let mut progress = |count: u64| -> bool {
        done += count;
        window_bytes += count;
        let (own_limit, global_wait) = {
            let mut inner = queue.lock();
            let limit = inner.limit;
            let wait = inner.global.consume(limit, count);
            let own = inner.items.iter().find(|found| found.id == id).map(|found| found.limit).unwrap_or(0);
            (own, wait)
        };
        let own_wait = bucket.consume(own_limit, count);
        let wait = global_wait.max(own_wait);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
        if last.elapsed() >= Duration::from_millis(150) {
            last = Instant::now();
            let seconds = window_start.elapsed().as_secs_f64();
            if seconds >= 0.5 {
                let current = window_bytes as f64 / seconds;
                speed = if speed == 0.0 { current } else { speed * 0.5 + current * 0.5 };
                window_start = Instant::now();
                window_bytes = 0;
            }
            let mut inner = queue.lock();
            let Some(found) = inner.items.iter_mut().find(|found| found.id == id) else {
                stop = Some(false);
                return false;
            };
            found.done = done;
            found.speed = speed;
            if found.cancel {
                stop = Some(false);
            } else if found.pause {
                stop = Some(true);
            }
            drop(inner);
            remote::wake();
        }
        stop.is_none()
    };
    let result = if item.upload { fs.upload(&local, &remote_path, offset, &mut progress) } else { fs.download(&remote_path, &local, offset, &mut progress) };
    match result {
        Ok(()) => {
            if let Some(time) = source_time {
                if item.upload {
                    fs.set_modified(&remote_path, time);
                } else if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&local) {
                    let _ = file.set_modified(time);
                }
            }
            Outcome::Done
        },
        Err(error) if error == CANCELLED => match stop {
            Some(true) => Outcome::Paused,
            _ => {
                if !item.upload && offset == 0 {
                    let _ = std::fs::remove_file(&local);
                }
                Outcome::Cancelled
            },
        },
        Err(error) => Outcome::Failed(error, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_and_imports() {
        let queue = Queue(Arc::new((Mutex::new(Inner { items: Vec::new(), max_parallel: 2, limit: 0, rule: Rule::Ask, paused: false, next: 1, closed: false, global: Bucket::new() }), Condvar::new())));
        queue.add(NewItem { upload: true, local: PathBuf::from("/tmp/a & b.txt"), remote: "/srv/\"x\".txt".into(), dir: false, size: 5_000_000_000, modified: None });
        let id = queue.add(NewItem { upload: false, local: PathBuf::from("/tmp/dir"), remote: "/srv/dir".into(), dir: true, size: 0, modified: None });
        queue.pause(id);
        let xml = queue.export_xml("sftp://example");
        let other = Queue(Arc::new((Mutex::new(Inner { items: Vec::new(), max_parallel: 2, limit: 0, rule: Rule::Ask, paused: false, next: 1, closed: false, global: Bucket::new() }), Condvar::new())));
        assert_eq!(other.import_xml(&xml).unwrap(), 2);
        let inner = other.lock();
        assert_eq!(inner.items[0].local, PathBuf::from("/tmp/a & b.txt"));
        assert_eq!(inner.items[0].remote, "/srv/\"x\".txt");
        assert_eq!(inner.items[0].size, 5_000_000_000);
        assert!(inner.items[1].dir);
        assert_eq!(inner.items[1].state, State::Paused);
    }

    #[test]
    fn moves_items() {
        let queue = Queue(Arc::new((Mutex::new(Inner { items: Vec::new(), max_parallel: 2, limit: 0, rule: Rule::Ask, paused: false, next: 1, closed: false, global: Bucket::new() }), Condvar::new())));
        let ids: Vec<u64> = (0..3).map(|n| queue.add(NewItem { upload: true, local: PathBuf::from(format!("/{n}")), remote: format!("/{n}"), dir: false, size: 0, modified: None })).collect();
        queue.move_item(ids[2], isize::MIN);
        assert_eq!(queue.lock().items.iter().map(|item| item.id).collect::<Vec<_>>(), vec![ids[2], ids[0], ids[1]]);
        queue.move_item(ids[2], 1);
        assert_eq!(queue.lock().items.iter().map(|item| item.id).collect::<Vec<_>>(), vec![ids[0], ids[2], ids[1]]);
    }

    #[test]
    fn throttles() {
        let mut bucket = Bucket::new();
        assert!(bucket.consume(0, 1_000_000).is_zero());
        let wait = bucket.consume(1_000_000, 1_000_000);
        assert!(wait > Duration::from_millis(900));
    }
}
