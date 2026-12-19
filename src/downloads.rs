// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use url::Url;

#[derive(Clone, PartialEq)]
pub enum State {
    Running,
    Paused,
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Clone)]
pub struct Item {
    pub id: u64,
    pub url: Url,
    pub name: String,
    pub path: PathBuf,
    pub received: u64,
    pub total: Option<u64>,
    pub speed: u64,
    pub state: State,
    pub chromium: Option<u32>,
    pub finished_at: u64,
    cancel: Arc<AtomicBool>,
}

impl Item {
    pub fn finished(&self) -> bool {
        !matches!(self.state, State::Running | State::Paused)
    }

    pub fn fraction(&self) -> Option<f32> {
        self.total.filter(|total| *total > 0).map(|total| (self.received as f32 / total as f32).clamp(0.0, 1.0))
    }

    pub fn status(&self) -> String {
        match &self.state {
            State::Running => {
                let mut text = match self.total {
                    Some(total) => format!("{} of {}", size(self.received), size(total)),
                    None => size(self.received),
                };
                if self.speed > 0 {
                    text.push_str(&format!(" · {}/s", size(self.speed)));
                    if let Some(total) = self.total {
                        let left = total.saturating_sub(self.received) / self.speed.max(1);
                        text.push_str(&format!(" · {} left", duration(left)));
                    }
                }
                text
            },
            State::Paused => format!("Paused · {}", size(self.received)),
            State::Done => format!("Done · {}", size(self.total.unwrap_or(self.received))),
            State::Failed(reason) => format!("Failed · {reason}"),
            State::Cancelled => "Cancelled".into(),
        }
    }
}

struct List {
    items: Vec<Item>,
    loaded: bool,
}

static LIST: Mutex<List> = Mutex::new(List { items: Vec::new(), loaded: false });
static NEXT: AtomicU64 = AtomicU64::new(1);
static WAKE: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();
static ADDED: AtomicU64 = AtomicU64::new(0);
static PREFERENCES: Mutex<Option<(PathBuf, bool)>> = Mutex::new(None);
static ASK_ONCE: AtomicBool = AtomicBool::new(false);
static CHOSEN_ONCE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn choose_once(path: PathBuf) {
    if let Ok(mut chosen) = CHOSEN_ONCE.lock() {
        *chosen = Some(path);
    }
}

pub fn take_chosen() -> Option<PathBuf> {
    CHOSEN_ONCE.lock().ok().and_then(|mut chosen| chosen.take())
}

pub fn ask_once() {
    ASK_ONCE.store(true, Ordering::SeqCst);
}

pub fn clear_since(since: u64) {
    list().items.retain(|item| !item.finished() || item.finished_at < since);
    save_history();
    wake();
}

pub fn set_preferences(dir: Option<PathBuf>, ask: bool) {
    if let Ok(mut preferences) = PREFERENCES.lock() {
        *preferences = Some((dir.unwrap_or_else(default_dir), ask));
    }
}

pub fn folder() -> PathBuf {
    PREFERENCES.lock().ok().and_then(|preferences| preferences.as_ref().map(|(dir, _)| dir.clone())).unwrap_or_else(default_dir)
}

fn ask() -> bool {
    PREFERENCES.lock().ok().and_then(|preferences| preferences.as_ref().map(|(_, ask)| *ask)).unwrap_or(false)
}

pub fn choose_path(name: &str) -> Option<PathBuf> {
    let dir = folder();
    if let Some(path) = take_chosen() {
        ASK_ONCE.store(false, Ordering::SeqCst);
        return Some(path);
    }
    if ASK_ONCE.swap(false, Ordering::SeqCst) || ask() {
        return rfd::FileDialog::new().set_title("Save File").set_directory(&dir).set_file_name(name).save_file();
    }
    Some(unique_path(&dir, name))
}

pub fn download(url: Url, referer: Option<Url>) {
    let dir = folder();
    if ask() {
        if let Some(path) = choose_path(&name_from_url(&url)) {
            start(url, Some(path), &dir, referer);
        }
    } else {
        start(url, None, &dir, referer);
    }
}

fn list() -> MutexGuard<'static, List> {
    let mut list = LIST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !list.loaded {
        list.loaded = true;
        list.items = load_history();
    }
    list
}

fn wake() {
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

pub fn init(on_change: Arc<dyn Fn() + Send + Sync>) {
    let _ = WAKE.set(on_change);
}

pub fn items() -> Vec<Item> {
    list().items.clone()
}

pub fn added() -> u64 {
    ADDED.load(Ordering::SeqCst)
}

pub fn running() -> usize {
    list().items.iter().filter(|item| !item.finished()).count()
}

fn update(id: u64, change: impl FnOnce(&mut Item)) {
    let mut finished = false;
    {
        let mut list = list();
        if let Some(item) = list.items.iter_mut().find(|item| item.id == id) {
            let was = item.finished();
            change(item);
            if item.finished() && !was {
                item.finished_at = now();
                finished = true;
            }
        }
    }
    if finished {
        save_history();
    }
    wake();
}

fn add(url: Url, name: String, path: PathBuf, chromium: Option<u32>) -> (u64, Arc<AtomicBool>) {
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    let cancel = Arc::new(AtomicBool::new(false));
    list().items.insert(
        0,
        Item {
            id,
            url,
            name,
            path,
            received: 0,
            total: None,
            speed: 0,
            state: State::Running,
            chromium,
            finished_at: 0,
            cancel: cancel.clone(),
        },
    );
    ADDED.fetch_add(1, Ordering::SeqCst);
    wake();
    (id, cancel)
}

pub fn remove(id: u64) {
    list().items.retain(|item| item.id != id || !item.finished());
    save_history();
    wake();
}

pub fn clear_finished() {
    list().items.retain(|item| !item.finished());
    save_history();
    wake();
}

pub fn cancel(id: u64) {
    let item = list().items.iter().find(|item| item.id == id).cloned();
    let Some(item) = item else {
        return;
    };
    match item.chromium {
        Some(chromium_id) => crate::chromium::cancel_download(chromium_id),
        None => item.cancel.store(true, Ordering::SeqCst),
    }
}

pub fn pause(id: u64, paused: bool) {
    let chromium_id = list().items.iter().find(|item| item.id == id).and_then(|item| item.chromium);
    if let Some(chromium_id) = chromium_id {
        crate::chromium::pause_download(chromium_id, paused);
        update(id, |item| item.state = if paused { State::Paused } else { State::Running });
    }
}

pub fn retry(id: u64, dir: &Path) {
    let item = list().items.iter().find(|item| item.id == id).cloned();
    if let Some(item) = item {
        list().items.retain(|existing| existing.id != id);
        start(item.url, None, dir, None);
    }
}

pub fn chromium_begin(chromium_id: u32, url: Url, name: String, path: PathBuf, total: Option<u64>) {
    let (id, _) = add(url, name, path, Some(chromium_id));
    update(id, |item| item.total = total);
}

pub fn chromium_update(chromium_id: u32, received: u64, total: Option<u64>, speed: u64, path: Option<PathBuf>, state: Option<State>) {
    let id = list().items.iter().find(|item| item.chromium == Some(chromium_id) && !item.finished()).map(|item| item.id);
    if let Some(id) = id {
        update(id, |item| {
            item.received = received;
            item.total = total.or(item.total);
            item.speed = speed;
            if let Some(path) = path.filter(|path| !path.as_os_str().is_empty()) {
                item.name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| item.name.clone());
                item.path = path;
            }
            if let Some(state) = state {
                if state == State::Done {
                    item.total = Some(item.received.max(item.total.unwrap_or(0)));
                }
                item.state = state;
            }
        });
    }
}

pub fn default_dir() -> PathBuf {
    if cfg!(windows) {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile).join("Downloads");
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    if let Ok(text) = std::fs::read_to_string(config.join("user-dirs.dirs")) {
        for line in text.lines() {
            if let Some(value) = line.trim().strip_prefix("XDG_DOWNLOAD_DIR=") {
                let value = value.trim().trim_matches('"').replace("$HOME", &home.to_string_lossy());
                if !value.is_empty() {
                    return PathBuf::from(value);
                }
            }
        }
    }
    home.join("Downloads")
}

pub fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    if cleaned.is_empty() { "download".into() } else { cleaned.chars().take(200).collect() }
}

pub fn name_from_url(url: &Url) -> String {
    let segment = url
        .path_segments()
        .and_then(|mut segments| segments.next_back().map(str::to_string))
        .filter(|segment| !segment.is_empty())
        .map(|segment| percent_encoding::percent_decode_str(&segment).decode_utf8_lossy().into_owned());
    clean_name(&segment.unwrap_or_else(|| url.host_str().unwrap_or("download").to_string()))
}

fn reserved() -> Vec<PathBuf> {
    list().items.iter().filter(|item| !item.finished()).map(|item| item.path.clone()).collect()
}

pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let taken = reserved();
    let wanted = dir.join(name);
    let free = |path: &Path| !path.exists() && !taken.iter().any(|existing| existing == path);
    if free(&wanted) {
        return wanted;
    }
    let (stem, extension) = match name.find('.').filter(|index| *index > 0) {
        Some(index) => (&name[..index], &name[index..]),
        None => (name, ""),
    };
    (1..10000).map(|n| dir.join(format!("{stem} ({n}){extension}"))).find(|path| free(path)).unwrap_or(wanted)
}

fn disposition_name(header: &str) -> Option<String> {
    let lower = header.to_lowercase();
    if let Some(index) = lower.find("filename*=") {
        let value = header[index + 10..].split(';').next()?.trim().trim_matches('"');
        let encoded = value.splitn(3, '\'').nth(2).unwrap_or(value);
        return Some(percent_encoding::percent_decode_str(encoded).decode_utf8_lossy().into_owned());
    }
    let index = lower.find("filename=")?;
    Some(header[index + 9..].split(';').next()?.trim().trim_matches('"').to_string())
}

pub fn start(url: Url, chosen: Option<PathBuf>, dir: &Path, referer: Option<Url>) {
    let guessed = name_from_url(&url);
    let fixed = chosen.is_some();
    let path = chosen.unwrap_or_else(|| unique_path(dir, &guessed));
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or(guessed);
    let (id, cancel) = add(url.clone(), name, path.clone(), None);
    let dir = dir.to_path_buf();
    let _ = std::thread::Builder::new().name("mimir-download".into()).spawn(move || {
        let result = fetch(id, &url, path, fixed, &dir, referer, &cancel);
        update(id, |item| {
            item.speed = 0;
            item.state = match result {
                Ok(()) => State::Done,
                Err(_) if cancel.load(Ordering::SeqCst) => State::Cancelled,
                Err(error) => State::Failed(error),
            };
        });
    });
}

fn fetch(id: u64, url: &Url, mut path: PathBuf, fixed: bool, dir: &Path, referer: Option<Url>, cancel: &AtomicBool) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) Mimir")
        .build()
        .into();
    let mut request = agent.get(url.as_str());
    if let Some(referer) = referer {
        request = request.header("Referer", referer.as_str());
    }
    let mut response = request.call().map_err(|error| error.to_string())?;
    let total = response.headers().get("content-length").and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
    if !fixed {
        let named = response
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok())
            .and_then(disposition_name)
            .map(|name| clean_name(&name));
        if let Some(name) = named {
            path = unique_path(dir, &name);
        }
    }
    let shown = path.clone();
    update(id, |item| {
        item.total = total;
        item.name = shown.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        item.path = shown;
    });
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let partial = path.with_file_name(format!("{}.part", path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default()));
    let mut file = std::fs::File::create(&partial).map_err(|error| error.to_string())?;
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut received = 0u64;
    let mut window = (Instant::now(), 0u64);
    let mut reported = Instant::now();
    let outcome = loop {
        if cancel.load(Ordering::SeqCst) {
            break Err("cancelled".to_string());
        }
        let count = match reader.read(&mut buffer) {
            Ok(0) => break Ok(()),
            Ok(count) => count,
            Err(error) => break Err(error.to_string()),
        };
        if let Err(error) = file.write_all(&buffer[..count]) {
            break Err(error.to_string());
        }
        received += count as u64;
        if reported.elapsed() >= Duration::from_millis(250) {
            let elapsed = window.0.elapsed().as_secs_f64().max(0.001);
            let speed = ((received - window.1) as f64 / elapsed) as u64;
            if window.0.elapsed() >= Duration::from_secs(2) {
                window = (Instant::now(), received);
            }
            reported = Instant::now();
            update(id, |item| {
                item.received = received;
                item.speed = speed;
            });
        }
    };
    drop(file);
    match outcome {
        Ok(()) => {
            std::fs::rename(&partial, &path).map_err(|error| error.to_string())?;
            update(id, |item| {
                item.received = received;
                item.total = Some(received);
            });
            Ok(())
        },
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            Err(error)
        },
    }
}

pub fn open(path: &Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

pub fn show_in_folder(path: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let uri = Url::from_file_path(path).map(|url| url.to_string()).unwrap_or_default();
        let shown = zbus::blocking::Connection::session().ok().is_some_and(|connection| {
            connection
                .call_method(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    Some("org.freedesktop.FileManager1"),
                    "ShowItems",
                    &(vec![uri.as_str()], ""),
                )
                .is_ok()
        });
        if !shown {
            if let Some(parent) = path.parent() {
                open(parent);
            }
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

fn history_path() -> Option<PathBuf> {
    if crate::instance::private() {
        return None;
    }
    crate::bookmarks::data_dir().map(|dir| dir.join("downloads.tsv"))
}

fn load_history() -> Vec<Item> {
    let Some(text) = history_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let state = fields.next()?;
            let finished_at = fields.next()?.parse().ok()?;
            let total = fields.next()?.parse().ok()?;
            let url = Url::parse(fields.next()?).ok()?;
            let path = PathBuf::from(fields.next()?);
            let state = match state {
                "done" => State::Done,
                "cancelled" => State::Cancelled,
                _ => State::Failed(fields.next().unwrap_or("interrupted").to_string()),
            };
            Some(Item {
                id: NEXT.fetch_add(1, Ordering::SeqCst),
                name: path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
                url,
                path,
                received: total,
                total: Some(total),
                speed: 0,
                state,
                chromium: None,
                finished_at,
                cancel: Arc::new(AtomicBool::new(false)),
            })
        })
        .take(500)
        .collect()
}

fn save_history() {
    let Some(path) = history_path() else {
        return;
    };
    let text: String = list()
        .items
        .iter()
        .filter(|item| item.finished())
        .map(|item| {
            let (state, reason) = match &item.state {
                State::Done => ("done", String::new()),
                State::Cancelled => ("cancelled", String::new()),
                State::Failed(reason) => ("failed", reason.replace(['\t', '\n'], " ")),
                _ => ("failed", String::new()),
            };
            format!(
                "{state}\t{}\t{}\t{}\t{}\t{reason}\n",
                item.finished_at,
                item.total.unwrap_or(item.received),
                item.url,
                item.path.display()
            )
        })
        .collect();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temporary = path.with_extension("tmp");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

pub fn size(bytes: u64) -> String {
    let value = bytes as f64;
    if value >= 1e9 {
        format!("{:.2} GB", value / 1e9)
    } else if value >= 1e6 {
        format!("{:.1} MB", value / 1e6)
    } else if value >= 1e3 {
        format!("{:.0} KB", value / 1e3)
    } else {
        format!("{bytes} bytes")
    }
}

fn duration(seconds: u64) -> String {
    if seconds >= 3600 {
        format!("{} h {} min", seconds / 3600, (seconds % 3600) / 60)
    } else if seconds >= 60 {
        format!("{} min {} s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds} s")
    }
}

pub fn looks_like_download(url: &Url) -> bool {
    let path = url.path().to_lowercase();
    const ENDINGS: [&str; 30] = [
        ".zip", ".7z", ".rar", ".gz", ".tgz", ".xz", ".bz2", ".zst", ".tar", ".iso", ".img", ".deb", ".rpm", ".appimage",
        ".flatpakref", ".exe", ".msi", ".dmg", ".pkg", ".apk", ".jar", ".torrent", ".bin", ".run", ".docx", ".xlsx", ".pptx",
        ".odt", ".ods", ".epub",
    ];
    ENDINGS.iter().any(|ending| path.ends_with(ending))
}
