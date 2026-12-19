// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use url::Url;

const MIN_SEGMENT: u64 = 1024 * 1024;

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Queued,
    Running,
    Waiting(String),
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
    pub limit: Option<u64>,
    pub connections: usize,
    pub resumable: bool,
    pub expired: bool,
    pub note: Option<String>,
    pub order: u64,
}

impl Item {
    pub fn finished(&self) -> bool {
        matches!(self.state, State::Done | State::Failed(_) | State::Cancelled)
    }

    pub fn active(&self) -> bool {
        matches!(self.state, State::Running | State::Waiting(_))
    }

    pub fn fraction(&self) -> Option<f32> {
        self.total.filter(|total| *total > 0).map(|total| (self.received as f32 / total as f32).clamp(0.0, 1.0))
    }

    pub fn status(&self) -> String {
        let amount = match self.total {
            Some(total) => format!("{} of {}", size(self.received), size(total)),
            None => size(self.received),
        };
        match &self.state {
            State::Queued => format!("Queued · {amount}"),
            State::Running => {
                let mut text = amount;
                if self.speed > 0 {
                    text.push_str(&format!(" · {}/s", size(self.speed)));
                    if let Some(total) = self.total {
                        let left = total.saturating_sub(self.received) / self.speed.max(1);
                        text.push_str(&format!(" · {} left", duration(left)));
                    }
                }
                if self.connections > 1 {
                    text.push_str(&format!(" · {} connections", self.connections));
                }
                if let Some(limit) = self.limit {
                    text.push_str(&format!(" · limited to {}/s", size(limit)));
                }
                text
            },
            State::Waiting(reason) => format!("{reason} · {amount}"),
            State::Paused => format!("Paused · {amount}"),
            State::Done => format!("Done · {}", size(self.total.unwrap_or(self.received))),
            State::Failed(reason) => format!("Failed · {reason}"),
            State::Cancelled => "Cancelled".into(),
        }
    }
}

#[derive(Clone)]
pub struct Category {
    pub name: String,
    pub folder: String,
    pub extensions: String,
}

pub fn default_categories() -> Vec<Category> {
    let entry = |name: &str, extensions: &str| Category { name: name.into(), folder: name.into(), extensions: extensions.into() };
    vec![
        entry("Video", "mp4 mkv avi mov webm m4v wmv flv mpg mpeg ts"),
        entry("Music", "mp3 flac wav ogg oga m4a aac opus wma aiff"),
        entry("Pictures", "jpg jpeg png gif webp bmp svg heic heif tif tiff avif raw"),
        entry("Documents", "pdf doc docx xls xlsx ppt pptx odt ods odp rtf txt csv epub md"),
        entry("Archives", "zip rar 7z tar gz tgz xz bz2 zst iso img"),
        entry("Programs", "exe msi deb rpm appimage dmg pkg apk flatpakref run jar"),
    ]
}

#[derive(Clone)]
pub struct Options {
    pub max_active: usize,
    pub segments: usize,
    pub global_limit: Option<u64>,
    pub sort: bool,
    pub categories: Vec<Category>,
}

impl Default for Options {
    fn default() -> Self {
        Self { max_active: 3, segments: 8, global_limit: None, sort: false, categories: default_categories() }
    }
}

#[derive(Clone)]
struct Segment {
    start: u64,
    end: u64,
    pos: u64,
    owned: bool,
}

struct Record {
    url: Url,
    referer: Option<Url>,
    total: Option<u64>,
    etag: Option<String>,
    modified: Option<String>,
    resumable: bool,
    segments: Vec<Segment>,
    fixed: bool,
}

struct Job {
    record: Mutex<Record>,
    generation: AtomicU64,
    stop: AtomicBool,
    cancel: AtomicBool,
    received: AtomicU64,
    bucket: Mutex<Bucket>,
}

struct Bucket {
    rate: Option<u64>,
    tokens: f64,
    last: Instant,
}

struct List {
    items: Vec<Item>,
    loaded: bool,
}

static LIST: Mutex<List> = Mutex::new(List { items: Vec::new(), loaded: false });
static JOBS: Mutex<Option<HashMap<u64, Arc<Job>>>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);
static ORDER: AtomicU64 = AtomicU64::new(1);
static WAKE: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();
static ADDED: AtomicU64 = AtomicU64::new(0);
static PREFERENCES: Mutex<Option<(PathBuf, bool)>> = Mutex::new(None);
static OPTIONS: Mutex<Option<Options>> = Mutex::new(None);
static GLOBAL: LazyLock<Mutex<Bucket>> = LazyLock::new(|| Mutex::new(Bucket { rate: None, tokens: 0.0, last: Instant::now() }));
static ASK_ONCE: AtomicBool = AtomicBool::new(false);
static CHOSEN_ONCE: Mutex<Option<PathBuf>> = Mutex::new(None);
static RESUMED: AtomicBool = AtomicBool::new(false);

fn options() -> Options {
    OPTIONS.lock().ok().and_then(|options| options.clone()).unwrap_or_default()
}

pub fn configure(new: Options) {
    let limit = new.global_limit;
    let changed = OPTIONS.lock().map(|mut options| {
        let changed = options.as_ref().is_none_or(|old| old.max_active != new.max_active);
        *options = Some(new);
        changed
    });
    if let Ok(mut bucket) = GLOBAL.lock() {
        bucket.rate = limit;
    }
    if !RESUMED.swap(true, Ordering::SeqCst) || changed.unwrap_or(false) {
        drop(list());
        schedule();
    }
}

fn jobs() -> MutexGuard<'static, Option<HashMap<u64, Arc<Job>>>> {
    JOBS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn job(id: u64) -> Option<Arc<Job>> {
    jobs().as_ref().and_then(|jobs| jobs.get(&id).cloned())
}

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
    if crate::torrent::enabled() && crate::torrent::is_torrent_url(&url) {
        let added = if url.scheme() == "magnet" { crate::torrent::add_magnet(url.as_str(), &dir) } else { crate::torrent::add_url(&url, &dir) };
        if added.is_ok() {
            ADDED.fetch_add(1, Ordering::SeqCst);
            wake();
            return;
        }
    }
    if ask() || ASK_ONCE.load(Ordering::SeqCst) {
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
        let mut items = load_active();
        items.extend(load_history());
        list.items = items;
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
    list().items.iter().filter(|item| item.active() || item.state == State::Queued).count()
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
        save_active();
    }
    wake();
}

fn add_item(url: Url, name: String, path: PathBuf, chromium: Option<u32>, state: State) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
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
            state,
            chromium,
            finished_at: 0,
            limit: None,
            connections: 0,
            resumable: false,
            expired: false,
            note: None,
            order: ORDER.fetch_add(1, Ordering::SeqCst),
        },
    );
    ADDED.fetch_add(1, Ordering::SeqCst);
    wake();
    id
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
    if let Some(chromium_id) = item.chromium {
        crate::chromium::cancel_download(chromium_id);
        return;
    }
    if let Some(job) = job(id) {
        job.cancel.store(true, Ordering::SeqCst);
        job.stop.store(true, Ordering::SeqCst);
        job.generation.fetch_add(1, Ordering::SeqCst);
    }
    let _ = std::fs::remove_file(partial_path(&item.path));
    update(id, |item| {
        item.state = State::Cancelled;
        item.speed = 0;
        item.connections = 0;
    });
    forget(id);
    schedule();
}

pub fn pause(id: u64, paused: bool) {
    let item = list().items.iter().find(|item| item.id == id).cloned();
    let Some(item) = item else {
        return;
    };
    if let Some(chromium_id) = item.chromium {
        crate::chromium::pause_download(chromium_id, paused);
        update(id, |item| item.state = if paused { State::Paused } else { State::Running });
        return;
    }
    if paused {
        if let Some(job) = job(id) {
            job.stop.store(true, Ordering::SeqCst);
            job.generation.fetch_add(1, Ordering::SeqCst);
        }
        update(id, |item| {
            item.state = State::Paused;
            item.speed = 0;
            item.connections = 0;
            if !item.resumable && item.received > 0 {
                item.note = Some("This server can't resume, so the download will start again from the beginning".into());
            }
        });
        save_active();
        schedule();
    } else if matches!(item.state, State::Paused | State::Failed(_) | State::Cancelled) {
        if matches!(item.state, State::Failed(_) | State::Cancelled) && job(id).is_none() {
            retry(id, &folder());
            return;
        }
        update(id, |item| {
            item.state = State::Queued;
            item.note = None;
        });
        schedule();
    }
}

pub fn pause_all(paused: bool) {
    let ids: Vec<u64> = list()
        .items
        .iter()
        .filter(|item| item.chromium.is_none() && if paused { item.active() || item.state == State::Queued } else { item.state == State::Paused })
        .map(|item| item.id)
        .collect();
    for id in ids {
        pause(id, paused);
    }
}

pub fn start_now(id: u64) {
    let first = list().items.iter().map(|item| item.order).min().unwrap_or(1);
    update(id, |item| {
        item.order = first.saturating_sub(1);
        if matches!(item.state, State::Paused) {
            item.state = State::Queued;
        }
    });
    let max = options().max_active;
    let active: Vec<u64> = {
        let list = list();
        let mut running: Vec<&Item> = list.items.iter().filter(|item| item.active() && item.chromium.is_none()).collect();
        running.sort_by_key(|item| std::cmp::Reverse(item.order));
        if running.len() >= max { running.first().map(|item| vec![item.id]).unwrap_or_default() } else { Vec::new() }
    };
    for other in active {
        if other != id {
            if let Some(job) = job(other) {
                job.stop.store(true, Ordering::SeqCst);
                job.generation.fetch_add(1, Ordering::SeqCst);
            }
            update(other, |item| {
                item.state = State::Queued;
                item.speed = 0;
            });
        }
    }
    save_active();
    schedule();
}

pub fn move_in_queue(id: u64, earlier: bool) {
    let mut list = list();
    let mut waiting: Vec<(u64, u64)> = list
        .items
        .iter()
        .filter(|item| !item.finished() && item.chromium.is_none())
        .map(|item| (item.id, item.order))
        .collect();
    waiting.sort_by_key(|(_, order)| *order);
    let Some(position) = waiting.iter().position(|(other, _)| *other == id) else {
        return;
    };
    let swap = if earlier { position.checked_sub(1) } else { (position + 1 < waiting.len()).then_some(position + 1) };
    if let Some(swap) = swap {
        let (a, b) = (waiting[position], waiting[swap]);
        for item in list.items.iter_mut() {
            if item.id == a.0 {
                item.order = b.1;
            } else if item.id == b.0 {
                item.order = a.1;
            }
        }
    }
    drop(list);
    save_active();
    wake();
}

pub fn queue_position(id: u64) -> Option<usize> {
    let list = list();
    let mut waiting: Vec<&Item> = list.items.iter().filter(|item| item.state == State::Queued).collect();
    waiting.sort_by_key(|item| item.order);
    waiting.iter().position(|item| item.id == id).map(|index| index + 1)
}

pub fn set_limit(id: u64, limit: Option<u64>) {
    if let Some(job) = job(id) {
        if let Ok(mut bucket) = job.bucket.lock() {
            bucket.rate = limit;
        }
    }
    update(id, |item| item.limit = limit);
    save_active();
}

pub fn retry(id: u64, dir: &Path) {
    let item = list().items.iter().find(|item| item.id == id).cloned();
    if let Some(item) = item {
        list().items.retain(|existing| existing.id != id);
        forget(id);
        start(item.url, None, dir, None);
    }
}

pub fn refresh_link(id: u64, url: Url) {
    let _ = std::thread::Builder::new().name("mimir-refresh-link".into()).spawn(move || {
        let wanted = job(id).and_then(|job| job.record.lock().ok().map(|record| (record.total, record.etag.clone())));
        update(id, |item| item.note = Some("Checking the new link...".into()));
        match probe(&url, None) {
            Ok(found) => {
                let (total, etag) = wanted.unwrap_or((None, None));
                let size_matches = total.is_none() || found.total == total;
                let tag_matches = match (&etag, &found.etag) {
                    (Some(old), Some(new)) => old == new || !found.resumable,
                    _ => true,
                };
                if !size_matches || !tag_matches {
                    update(id, |item| {
                        item.note = Some(format!(
                            "That link is for a different file ({} instead of {})",
                            found.total.map(size).unwrap_or_else(|| "unknown size".into()),
                            total.map(size).unwrap_or_default()
                        ))
                    });
                    return;
                }
                if let Some(job) = job(id) {
                    if let Ok(mut record) = job.record.lock() {
                        record.url = url.clone();
                        if found.etag.is_some() {
                            record.etag = found.etag.clone();
                        }
                    }
                }
                update(id, |item| {
                    item.url = url.clone();
                    item.expired = false;
                    item.note = Some("New link accepted; the download continues where it stopped".into());
                    item.state = State::Queued;
                });
                save_active();
                schedule();
            },
            Err(error) => update(id, |item| item.note = Some(format!("The new link didn't work: {}", error.text()))),
        }
    });
}

pub fn chromium_begin(chromium_id: u32, url: Url, name: String, path: PathBuf, total: Option<u64>) {
    let id = add_item(url, name, path, Some(chromium_id), State::Running);
    update(id, |item| item.total = total);
}

pub fn chromium_update(chromium_id: u32, received: u64, total: Option<u64>, speed: u64, path: Option<PathBuf>, state: Option<State>) {
    let id = list().items.iter().find(|item| item.chromium == Some(chromium_id) && !item.finished()).map(|item| item.id);
    if let Some(id) = id {
        let done = state == Some(State::Done);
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
        if done {
            sort_finished(id);
        }
    }
}

fn schedule() {
    let max = options().max_active.max(1);
    let starting: Vec<u64> = {
        let mut list = list();
        let active = list.items.iter().filter(|item| item.active() && item.chromium.is_none()).count();
        let mut waiting: Vec<(u64, u64)> = list.items.iter().filter(|item| item.state == State::Queued).map(|item| (item.order, item.id)).collect();
        waiting.sort();
        let ids: Vec<u64> = waiting.into_iter().take(max.saturating_sub(active)).map(|(_, id)| id).collect();
        for item in list.items.iter_mut() {
            if ids.contains(&item.id) {
                item.state = State::Running;
                item.note = None;
            }
        }
        ids
    };
    for id in starting {
        let _ = std::thread::Builder::new().name("mimir-download".into()).spawn(move || run(id));
    }
    wake();
}

fn forget(id: u64) {
    if let Some(jobs) = jobs().as_mut() {
        jobs.remove(&id);
    }
}

pub fn start(url: Url, chosen: Option<PathBuf>, dir: &Path, referer: Option<Url>) {
    let guessed = name_from_url(&url);
    let fixed = chosen.is_some();
    let path = chosen.unwrap_or_else(|| unique_path(dir, &guessed));
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or(guessed);
    let id = add_item(url.clone(), name, path, None, State::Queued);
    let record = Record { url, referer, total: None, etag: None, modified: None, resumable: false, segments: Vec::new(), fixed };
    insert_job(id, record, None);
    schedule();
}

fn insert_job(id: u64, record: Record, limit: Option<u64>) -> Arc<Job> {
    let job = Arc::new(Job {
        record: Mutex::new(record),
        generation: AtomicU64::new(0),
        stop: AtomicBool::new(false),
        cancel: AtomicBool::new(false),
        received: AtomicU64::new(0),
        bucket: Mutex::new(Bucket { rate: limit, tokens: 0.0, last: Instant::now() }),
    });
    jobs().get_or_insert_with(HashMap::new).insert(id, job.clone());
    job
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) Mimir")
        .http_status_as_error(false)
        .build()
        .into()
}

enum Problem {
    Network(String),
    Expired(u16),
    Fatal(String),
}

impl Problem {
    fn text(&self) -> String {
        match self {
            Problem::Network(text) | Problem::Fatal(text) => text.clone(),
            Problem::Expired(code) => format!("the server answered {code}"),
        }
    }
}

struct Probe {
    total: Option<u64>,
    resumable: bool,
    etag: Option<String>,
    modified: Option<String>,
    name: Option<String>,
}

fn header(response: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    response.headers().get(name).and_then(|value| value.to_str().ok()).map(str::to_string)
}

fn probe(url: &Url, referer: Option<&Url>) -> Result<Probe, Problem> {
    let mut request = agent().get(url.as_str()).header("Range", "bytes=0-0");
    if let Some(referer) = referer {
        request = request.header("Referer", referer.as_str());
    }
    let response = request.call().map_err(|error| Problem::Network(error.to_string()))?;
    let status = response.status().as_u16();
    if matches!(status, 401 | 403 | 404 | 410) {
        return Err(Problem::Expired(status));
    }
    if status >= 400 {
        return Err(Problem::Fatal(format!("the server answered {status}")));
    }
    let name = header(&response, "content-disposition").and_then(|value| disposition_name(&value)).map(|name| clean_name(&name));
    let etag = header(&response, "etag");
    let modified = header(&response, "last-modified");
    if status == 206 {
        let total = header(&response, "content-range").and_then(|value| value.rsplit('/').next().and_then(|total| total.trim().parse::<u64>().ok()));
        return Ok(Probe { total, resumable: total.is_some(), etag, modified, name });
    }
    let total = header(&response, "content-length").and_then(|value| value.parse::<u64>().ok());
    Ok(Probe { total, resumable: false, etag, modified, name })
}

fn partial_path(path: &Path) -> PathBuf {
    path.with_file_name(format!("{}.part", path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default()))
}

fn take_tokens(bucket: &Mutex<Bucket>, amount: u64, stop: &AtomicBool) {
    loop {
        let wait = {
            let Ok(mut bucket) = bucket.lock() else {
                return;
            };
            let Some(rate) = bucket.rate.filter(|rate| *rate > 0) else {
                return;
            };
            let now = Instant::now();
            let elapsed = now.saturating_duration_since(bucket.last).as_secs_f64();
            bucket.last = now;
            bucket.tokens = (bucket.tokens + elapsed * rate as f64).min(rate as f64);
            if bucket.tokens >= amount as f64 {
                bucket.tokens -= amount as f64;
                return;
            }
            let missing = amount as f64 - bucket.tokens;
            if amount as f64 > rate as f64 {
                bucket.tokens = 0.0;
                return;
            }
            Duration::from_secs_f64((missing / rate as f64).min(0.25))
        };
        if stop.load(Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(wait);
    }
}

#[cfg(unix)]
fn write_at(file: &std::fs::File, buffer: &[u8], offset: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(buffer, offset)
}

#[cfg(windows)]
fn write_at(file: &std::fs::File, mut buffer: &[u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buffer.is_empty() {
        let written = file.seek_write(buffer, offset)?;
        buffer = &buffer[written..];
        offset += written as u64;
    }
    Ok(())
}

fn path_of(id: u64) -> Option<PathBuf> {
    list().items.iter().find(|item| item.id == id).map(|item| item.path.clone())
}

fn adopt_paused(id: u64, url: &Url, name: &str, found: &Probe) -> bool {
    let Some(total) = found.total.filter(|_| found.resumable) else {
        return false;
    };
    let base = |text: &str| {
        let path = Path::new(text);
        let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        let stem = match stem.rfind(" (") {
            Some(index) if stem.ends_with(')') => stem[..index].to_string(),
            _ => stem,
        };
        let extension = path.extension().map(|extension| extension.to_string_lossy().into_owned()).unwrap_or_default();
        format!("{stem}.{extension}").to_lowercase()
    };
    let wanted = base(name);
    let candidate = list()
        .items
        .iter()
        .find(|item| {
            item.id != id
                && item.chromium.is_none()
                && (item.state == State::Paused || item.expired || matches!(item.state, State::Failed(_)))
                && item.received > 0
                && item.total == Some(total)
                && base(&item.name) == wanted
        })
        .map(|item| item.id);
    let Some(other) = candidate else {
        return false;
    };
    let Some(other_job) = job(other) else {
        return false;
    };
    let compatible = other_job.record.lock().map(|record| match (&record.etag, &found.etag) {
        (Some(old), Some(new)) => old == new,
        _ => true,
    });
    if !compatible.unwrap_or(false) {
        return false;
    }
    if let Ok(mut record) = other_job.record.lock() {
        record.url = url.clone();
    }
    list().items.retain(|item| item.id != id);
    forget(id);
    update(other, |item| {
        item.url = url.clone();
        item.expired = false;
        item.state = State::Queued;
        item.note = Some("Continued with the new link instead of starting again".into());
    });
    save_active();
    true
}

fn run(id: u64) {
    let Some(job) = job(id) else {
        update(id, |item| item.state = State::Failed("the download details were lost".into()));
        return;
    };
    job.stop.store(false, Ordering::SeqCst);
    let generation = job.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let mut delay = 1u64;
    loop {
        let outcome = attempt(id, &job, generation);
        if job.generation.load(Ordering::SeqCst) != generation || job.stop.load(Ordering::SeqCst) {
            save_active();
            schedule();
            return;
        }
        match outcome {
            Ok(()) => {
                finish(id, &job);
                schedule();
                return;
            },
            Err(Problem::Expired(code)) => {
                update(id, |item| {
                    item.expired = true;
                    item.speed = 0;
                    item.connections = 0;
                    item.state = State::Failed(format!(
                        "the link stopped working (the server answered {code}). Give a new link, or download it again and Mimir continues where it stopped"
                    ));
                });
                save_active();
                schedule();
                return;
            },
            Err(Problem::Fatal(text)) => {
                update(id, |item| {
                    item.speed = 0;
                    item.connections = 0;
                    item.state = State::Failed(text);
                });
                save_active();
                schedule();
                return;
            },
            Err(Problem::Network(text)) => {
                tracing::warn!("download {id}: {text}");
                for left in (1..=delay).rev() {
                    if job.generation.load(Ordering::SeqCst) != generation || job.stop.load(Ordering::SeqCst) {
                        save_active();
                        schedule();
                        return;
                    }
                    update(id, |item| {
                        item.speed = 0;
                        item.state = State::Waiting(format!("Connection lost, trying again in {left} s"));
                    });
                    std::thread::sleep(Duration::from_secs(1));
                }
                delay = (delay * 2).min(60);
                update(id, |item| item.state = State::Running);
            },
        }
    }
}

fn attempt(id: u64, job: &Arc<Job>, generation: u64) -> Result<(), Problem> {
    let (url, referer, has_progress, fixed) = {
        let record = job.record.lock().map_err(|_| Problem::Fatal("internal error".into()))?;
        let progress = record.segments.iter().any(|segment| segment.pos > segment.start);
        (record.url.clone(), record.referer.clone(), progress, record.fixed)
    };
    let found = probe(&url, referer.as_ref())?;
    if !has_progress && !fixed {
        if let Some(name) = found.name.clone() {
            let dir = path_of(id).and_then(|path| path.parent().map(Path::to_path_buf)).unwrap_or_else(folder);
            let own = path_of(id);
            let path = unique_path_for(&dir, &name, own.as_deref());
            update(id, |item| {
                item.name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or(name);
                item.path = path;
            });
        }
        let name = list().items.iter().find(|item| item.id == id).map(|item| item.name.clone()).unwrap_or_default();
        if adopt_paused(id, &url, &name, &found) {
            job.stop.store(true, Ordering::SeqCst);
            return Ok(());
        }
    }
    let path = path_of(id).ok_or_else(|| Problem::Fatal("the download was removed".into()))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| Problem::Fatal(error.to_string()))?;
    }
    let partial = partial_path(&path);
    let segments_wanted = options().segments.clamp(1, 16);
    let restart = {
        let mut record = job.record.lock().map_err(|_| Problem::Fatal("internal error".into()))?;
        let changed = record.total.is_some()
            && (record.total != found.total
                || matches!((&record.etag, &found.etag), (Some(old), Some(new)) if old != new)
                || matches!((&record.modified, &found.modified), (Some(old), Some(new)) if old != new && record.etag.is_none()));
        let restart = changed || !found.resumable || record.segments.is_empty() || !partial.exists();
        record.total = found.total;
        record.etag = found.etag.clone();
        record.modified = found.modified.clone();
        record.resumable = found.resumable;
        if restart {
            record.segments.clear();
            if let Some(total) = found.total.filter(|_| found.resumable) {
                let count = if total >= 4 * MIN_SEGMENT { segments_wanted as u64 } else { 1 };
                let step = total.div_ceil(count.max(1)).max(1);
                let mut start = 0;
                while start < total {
                    let end = (start + step).min(total);
                    record.segments.push(Segment { start, end, pos: start, owned: false });
                    start = end;
                }
            }
        }
        for segment in record.segments.iter_mut() {
            segment.owned = false;
        }
        if changed && has_progress {
            update(id, |item| item.note = Some("The file changed on the server, so the download started again".into()));
        }
        restart
    };
    let resumable = found.resumable && found.total.is_some();
    update(id, |item| {
        item.total = found.total;
        item.resumable = resumable;
        item.state = State::Running;
    });
    if !resumable {
        return single_stream(id, job, generation, &url, referer.as_ref(), &path, &partial);
    }
    let total = found.total.unwrap_or(0);
    let file = if restart || !partial.exists() {
        let file = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(&partial).map_err(|error| Problem::Fatal(error.to_string()))?;
        file.set_len(total).map_err(|error| Problem::Fatal(error.to_string()))?;
        file
    } else {
        std::fs::OpenOptions::new().write(true).open(&partial).map_err(|error| Problem::Fatal(error.to_string()))?
    };
    let file = Arc::new(file);
    let done_already: u64 = job.record.lock().map(|record| record.segments.iter().map(|segment| segment.pos - segment.start).sum()).unwrap_or(0);
    job.received.store(done_already, Ordering::SeqCst);
    let failure: Arc<Mutex<Option<Problem>>> = Arc::new(Mutex::new(None));
    let abandon = Arc::new(AtomicBool::new(false));
    let workers = job.record.lock().map(|record| record.segments.iter().filter(|segment| segment.pos < segment.end).count()).unwrap_or(1).clamp(1, segments_wanted);
    let mut handles = Vec::new();
    for _ in 0..workers {
        let job = job.clone();
        let file = file.clone();
        let failure = failure.clone();
        let url = url.clone();
        let referer = referer.clone();
        let abandon = abandon.clone();
        handles.push(std::thread::spawn(move || worker(&job, generation, &abandon, &file, &url, referer.as_ref(), &failure)));
    }
    if monitor(id, job, generation, &handles) {
        abandon.store(true, Ordering::SeqCst);
        if let Ok(mut record) = job.record.lock() {
            for segment in record.segments.iter_mut() {
                segment.owned = false;
            }
        }
        return Err(Problem::Network("no data arrived for 20 seconds".into()));
    }
    for handle in handles {
        let _ = handle.join();
    }
    let _ = file.sync_all();
    if let Some(problem) = failure.lock().ok().and_then(|mut failure| failure.take()) {
        return Err(problem);
    }
    if job.generation.load(Ordering::SeqCst) != generation || job.stop.load(Ordering::SeqCst) {
        return Ok(());
    }
    let complete = job.record.lock().map(|record| record.segments.iter().all(|segment| segment.pos >= segment.end)).unwrap_or(false);
    if !complete {
        return Err(Problem::Network("the connection closed early".into()));
    }
    drop(file);
    std::fs::rename(&partial, &path).map_err(|error| Problem::Fatal(error.to_string()))?;
    update(id, |item| {
        item.received = total;
        item.total = Some(total);
    });
    Ok(())
}

fn claim(job: &Job) -> Option<usize> {
    let mut record = job.record.lock().ok()?;
    if let Some(index) = record.segments.iter().position(|segment| !segment.owned && segment.pos < segment.end) {
        record.segments[index].owned = true;
        return Some(index);
    }
    let (index, left) = record
        .segments
        .iter()
        .enumerate()
        .filter(|(_, segment)| segment.owned)
        .map(|(index, segment)| (index, segment.end.saturating_sub(segment.pos)))
        .max_by_key(|(_, left)| *left)?;
    if left < 2 * MIN_SEGMENT {
        return None;
    }
    let segment = record.segments[index].clone();
    let middle = segment.pos + left / 2;
    record.segments[index].end = middle;
    record.segments.push(Segment { start: middle, end: segment.end, pos: middle, owned: true });
    Some(record.segments.len() - 1)
}

fn worker(job: &Arc<Job>, generation: u64, abandon: &AtomicBool, file: &std::fs::File, url: &Url, referer: Option<&Url>, failure: &Mutex<Option<Problem>>) {
    let alive = || job.generation.load(Ordering::SeqCst) == generation && !job.stop.load(Ordering::SeqCst) && !abandon.load(Ordering::SeqCst);
    while alive() {
        if failure.lock().map(|failure| failure.is_some()).unwrap_or(true) {
            return;
        }
        let Some(index) = claim(job) else {
            return;
        };
        let (pos, end) = match job.record.lock() {
            Ok(record) => (record.segments[index].pos, record.segments[index].end),
            Err(_) => return,
        };
        if pos >= end {
            continue;
        }
        let mut request = agent().get(url.as_str()).header("Range", format!("bytes={pos}-{}", end - 1));
        if let Some(referer) = referer {
            request = request.header("Referer", referer.as_str());
        }
        let release = |job: &Job| {
            if let Ok(mut record) = job.record.lock() {
                record.segments[index].owned = false;
            }
        };
        let mut response = match request.call() {
            Ok(response) => response,
            Err(error) => {
                release(job);
                if let Ok(mut failure) = failure.lock() {
                    failure.get_or_insert(Problem::Network(error.to_string()));
                }
                return;
            },
        };
        let status = response.status().as_u16();
        if status != 206 {
            release(job);
            if let Ok(mut failure) = failure.lock() {
                failure.get_or_insert(if matches!(status, 401 | 403 | 404 | 410) {
                    Problem::Expired(status)
                } else if status == 200 {
                    Problem::Network("the server stopped allowing resumed downloads".into())
                } else {
                    Problem::Network(format!("the server answered {status}"))
                });
            }
            return;
        }
        let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            if !alive() {
                release(job);
                return;
            }
            let limited = job.bucket.lock().map(|bucket| bucket.rate.is_some()).unwrap_or(false) || GLOBAL.lock().map(|bucket| bucket.rate.is_some()).unwrap_or(false);
            let chunk = if limited { 16 * 1024 } else { buffer.len() };
            let (pos, end) = match job.record.lock() {
                Ok(record) => (record.segments[index].pos, record.segments[index].end),
                Err(_) => return,
            };
            if pos >= end {
                release(job);
                break;
            }
            let wanted = ((end - pos) as usize).min(chunk);
            let count = match reader.read(&mut buffer[..wanted]) {
                Ok(0) => {
                    release(job);
                    if let Ok(mut failure) = failure.lock() {
                        failure.get_or_insert(Problem::Network("the connection closed early".into()));
                    }
                    return;
                },
                Ok(count) => count,
                Err(error) => {
                    release(job);
                    if let Ok(mut failure) = failure.lock() {
                        failure.get_or_insert(Problem::Network(error.to_string()));
                    }
                    return;
                },
            };
            take_tokens(&job.bucket, count as u64, &job.stop);
            take_tokens(&GLOBAL, count as u64, &job.stop);
            let Ok(mut record) = job.record.lock() else {
                return;
            };
            if job.generation.load(Ordering::SeqCst) != generation || abandon.load(Ordering::SeqCst) {
                return;
            }
            let segment = &mut record.segments[index];
            let usable = (segment.end.saturating_sub(segment.pos) as usize).min(count);
            if usable == 0 {
                segment.owned = false;
                break;
            }
            if let Err(error) = write_at(file, &buffer[..usable], segment.pos) {
                segment.owned = false;
                drop(record);
                if let Ok(mut failure) = failure.lock() {
                    failure.get_or_insert(Problem::Fatal(format!("could not write the file: {error}")));
                }
                return;
            }
            segment.pos += usable as u64;
            job.received.fetch_add(usable as u64, Ordering::SeqCst);
        }
    }
}

fn monitor(id: u64, job: &Arc<Job>, generation: u64, handles: &[std::thread::JoinHandle<()>]) -> bool {
    let mut window = (Instant::now(), job.received.load(Ordering::SeqCst));
    let mut saved = Instant::now();
    let mut progress = (Instant::now(), job.received.load(Ordering::SeqCst));
    loop {
        std::thread::sleep(Duration::from_millis(400));
        let received = job.received.load(Ordering::SeqCst);
        if received != progress.1 {
            progress = (Instant::now(), received);
        } else if progress.0.elapsed() >= Duration::from_secs(20) && job.generation.load(Ordering::SeqCst) == generation && !job.stop.load(Ordering::SeqCst) {
            save_active();
            return true;
        }
        let elapsed = window.0.elapsed().as_secs_f64().max(0.001);
        let speed = (received.saturating_sub(window.1) as f64 / elapsed) as u64;
        if window.0.elapsed() >= Duration::from_secs(3) {
            window = (Instant::now(), received);
        }
        let connections = job.record.lock().map(|record| record.segments.iter().filter(|segment| segment.owned).count()).unwrap_or(0);
        let current = job.generation.load(Ordering::SeqCst) == generation && !job.stop.load(Ordering::SeqCst);
        if current {
            update(id, |item| {
                item.received = received;
                item.speed = speed;
                item.connections = connections;
                if matches!(item.state, State::Waiting(_)) {
                    item.state = State::Running;
                }
            });
        }
        if saved.elapsed() >= Duration::from_secs(2) {
            save_active();
            saved = Instant::now();
        }
        if handles.iter().all(|handle| handle.is_finished()) {
            return false;
        }
    }
}

fn single_stream(id: u64, job: &Arc<Job>, generation: u64, url: &Url, referer: Option<&Url>, path: &Path, partial: &Path) -> Result<(), Problem> {
    let mut request = agent().get(url.as_str());
    if let Some(referer) = referer {
        request = request.header("Referer", referer.as_str());
    }
    let mut response = request.call().map_err(|error| Problem::Network(error.to_string()))?;
    let status = response.status().as_u16();
    if matches!(status, 401 | 403 | 404 | 410) {
        return Err(Problem::Expired(status));
    }
    if status >= 400 {
        return Err(Problem::Fatal(format!("the server answered {status}")));
    }
    let file = std::fs::File::create(partial).map_err(|error| Problem::Fatal(error.to_string()))?;
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut received = 0u64;
    job.received.store(0, Ordering::SeqCst);
    let mut window = (Instant::now(), 0u64);
    let mut reported = Instant::now();
    loop {
        if job.generation.load(Ordering::SeqCst) != generation || job.stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) => return Err(Problem::Network(error.to_string())),
        };
        take_tokens(&job.bucket, count as u64, &job.stop);
        take_tokens(&GLOBAL, count as u64, &job.stop);
        write_at(&file, &buffer[..count], received).map_err(|error| Problem::Fatal(format!("could not write the file: {error}")))?;
        received += count as u64;
        job.received.store(received, Ordering::SeqCst);
        if reported.elapsed() >= Duration::from_millis(400) {
            let elapsed = window.0.elapsed().as_secs_f64().max(0.001);
            let speed = ((received - window.1) as f64 / elapsed) as u64;
            if window.0.elapsed() >= Duration::from_secs(3) {
                window = (Instant::now(), received);
            }
            reported = Instant::now();
            update(id, |item| {
                item.received = received;
                item.speed = speed;
                item.connections = 1;
            });
        }
    }
    drop(file);
    std::fs::rename(partial, path).map_err(|error| Problem::Fatal(error.to_string()))?;
    update(id, |item| {
        item.received = received;
        item.total = Some(received);
    });
    Ok(())
}

fn finish(id: u64, job: &Arc<Job>) {
    if job.stop.load(Ordering::SeqCst) {
        return;
    }
    update(id, |item| {
        item.speed = 0;
        item.connections = 0;
        item.state = State::Done;
    });
    forget(id);
    sort_finished(id);
    save_active();
}

fn sort_finished(id: u64) {
    let options = options();
    if !options.sort {
        return;
    }
    let Some(path) = path_of(id) else {
        return;
    };
    let base = folder();
    if path.parent() != Some(base.as_path()) {
        return;
    }
    let extension = path.extension().map(|extension| extension.to_string_lossy().to_lowercase()).unwrap_or_default();
    let category = options.categories.iter().find(|category| {
        category
            .extensions
            .split([' ', ',', ';'])
            .map(|entry| entry.trim().trim_start_matches('.').to_lowercase())
            .any(|entry| !entry.is_empty() && entry == extension)
    });
    let Some(category) = category else {
        return;
    };
    let target_dir = {
        let folder = PathBuf::from(category.folder.trim());
        if folder.as_os_str().is_empty() {
            return;
        }
        if folder.is_absolute() { folder } else { base.join(folder) }
    };
    if std::fs::create_dir_all(&target_dir).is_err() {
        return;
    }
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let target = unique_path(&target_dir, &name);
    let moved = std::fs::rename(&path, &target).is_ok() || (std::fs::copy(&path, &target).is_ok() && std::fs::remove_file(&path).is_ok());
    if moved {
        let label = category.name.clone();
        update(id, |item| {
            item.name = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            item.path = target.clone();
            item.note = Some(format!("Sorted into {label}"));
        });
        save_history();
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
    unique_path_for(dir, name, None)
}

fn unique_path_for(dir: &Path, name: &str, own: Option<&Path>) -> PathBuf {
    let taken = reserved();
    let wanted = dir.join(name);
    if own.is_some_and(|own| own == wanted) {
        return wanted;
    }
    let free = |path: &Path| !path.exists() && !partial_path(path).exists() && !taken.iter().any(|existing| existing == path);
    if free(&wanted) {
        return wanted;
    }
    let lower = name.to_lowercase();
    let double = [".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst", ".tar.lz", ".tar.lzma"].iter().find(|ending| lower.ends_with(*ending) && lower.len() > ending.len());
    let split = match double {
        Some(ending) => Some(name.len() - ending.len()),
        None => name.rfind('.').filter(|index| *index > 0),
    };
    let (stem, extension) = match split {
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

fn active_path() -> Option<PathBuf> {
    if crate::instance::private() || !crate::instance::primary() {
        return None;
    }
    crate::bookmarks::data_dir().map(|dir| dir.join("downloads-active.json"))
}

fn save_active() {
    let Some(path) = active_path() else {
        return;
    };
    let items: Vec<Item> = list().items.iter().filter(|item| !item.finished() && item.chromium.is_none()).cloned().collect();
    let mut entries = Vec::new();
    for item in items {
        let Some(job) = job(item.id) else {
            continue;
        };
        let Ok(record) = job.record.lock() else {
            continue;
        };
        let segments: Vec<serde_json::Value> = record.segments.iter().map(|segment| serde_json::json!([segment.start, segment.end, segment.pos])).collect();
        entries.push(serde_json::json!({
            "url": record.url.as_str(),
            "referer": record.referer.as_ref().map(|url| url.as_str()),
            "path": item.path.to_string_lossy(),
            "total": record.total,
            "etag": record.etag,
            "modified": record.modified,
            "resumable": record.resumable,
            "fixed": record.fixed,
            "segments": segments,
            "limit": item.limit,
            "paused": item.state == State::Paused,
            "expired": item.expired,
            "order": item.order,
        }));
    }
    let text = serde_json::Value::Array(entries).to_string();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temporary = path.with_extension("tmp");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

fn load_active() -> Vec<Item> {
    let Some(text) = active_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Array(entries)) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries {
        let Some(url) = entry.get("url").and_then(|value| value.as_str()).and_then(|value| Url::parse(value).ok()) else {
            continue;
        };
        let Some(path) = entry.get("path").and_then(|value| value.as_str()).map(PathBuf::from) else {
            continue;
        };
        let segments: Vec<Segment> = entry
            .get("segments")
            .and_then(|value| value.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|segment| {
                        let values = segment.as_array()?;
                        Some(Segment { start: values.first()?.as_u64()?, end: values.get(1)?.as_u64()?, pos: values.get(2)?.as_u64()?, owned: false })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let total = entry.get("total").and_then(|value| value.as_u64());
        let received: u64 = segments.iter().map(|segment| segment.pos - segment.start).sum();
        let paused = entry.get("paused").and_then(|value| value.as_bool()).unwrap_or(false);
        let expired = entry.get("expired").and_then(|value| value.as_bool()).unwrap_or(false);
        let limit = entry.get("limit").and_then(|value| value.as_u64());
        let order = entry.get("order").and_then(|value| value.as_u64()).unwrap_or_else(|| ORDER.fetch_add(1, Ordering::SeqCst));
        ORDER.fetch_max(order + 1, Ordering::SeqCst);
        let record = Record {
            url: url.clone(),
            referer: entry.get("referer").and_then(|value| value.as_str()).and_then(|value| Url::parse(value).ok()),
            total,
            etag: entry.get("etag").and_then(|value| value.as_str()).map(str::to_string),
            modified: entry.get("modified").and_then(|value| value.as_str()).map(str::to_string),
            resumable: entry.get("resumable").and_then(|value| value.as_bool()).unwrap_or(false),
            segments,
            fixed: entry.get("fixed").and_then(|value| value.as_bool()).unwrap_or(false),
        };
        let resumable = record.resumable;
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        insert_job(id, record, limit);
        items.push(Item {
            id,
            name: path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            url,
            path,
            received,
            total,
            speed: 0,
            state: if expired {
                State::Failed("the link stopped working. Give a new link, or download it again and Mimir continues where it stopped".into())
            } else if paused {
                State::Paused
            } else {
                State::Queued
            },
            chromium: None,
            finished_at: 0,
            limit,
            connections: 0,
            resumable,
            expired,
            note: (!paused && !expired).then(|| "Resumed after Mimir was closed".into()),
            order,
        });
    }
    items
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
                limit: None,
                connections: 0,
                resumable: false,
                expired: false,
                note: None,
                order: 0,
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
        .filter(|item| item.finished() && !(item.expired && job(item.id).is_some()))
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

pub fn save_all() {
    save_active();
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
