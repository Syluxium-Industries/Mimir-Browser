// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

pub mod cef;
pub mod protocol;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};

pub const SCHEME: &str = "mimir-ubo";
pub const EXT: &str = "mimir-ubo://ext/";
pub const PRIVILEGED_URL: &str = "mimir-ubo://ext/dashboard.html";
pub const BACKGROUND_URL: &str = "mimir-ubo://ext/background.html";

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Debug, Default)]
pub struct Decision {
    pub cancel: bool,
    pub redirect: Option<String>,
}

pub struct RequestInfo {
    pub tab: String,
    pub url: String,
    pub method: String,
    pub kind: &'static str,
    pub main_frame: bool,
    pub initiator: Option<String>,
}

#[derive(Clone, Default)]
struct TabInfo {
    id: i64,
    url: String,
    title: String,
    loading: bool,
}

struct Frame {
    id: i64,
    url: String,
}

struct Ctx {
    tab: i64,
    frame: i64,
    url: String,
    queue: Vec<Value>,
    notify: Arc<Notify>,
    seen: Instant,
}

enum Waiter {
    Value(oneshot::Sender<Value>),
    Callback(Box<dyn FnOnce(Value) + Send>),
    Decision(Box<dyn FnOnce(Decision) + Send>),
    Exec { results: Vec<Value>, left: usize, done: Option<oneshot::Sender<Value>> },
}

struct Pending {
    waiter: Waiter,
    deadline: Instant,
}

#[derive(Default)]
struct State {
    ready: bool,
    started: bool,
    contexts: HashMap<String, Ctx>,
    pending: HashMap<u64, Pending>,
    tabs: HashMap<String, TabInfo>,
    frames: HashMap<(i64, String), Frame>,
    next_frame: i64,
    active: Option<String>,
    requests: Vec<HostRequest>,
    filtering: bool,
    suspend: bool,
    held: Vec<(u64, RequestInfo)>,
}

pub enum HostRequest {
    OpenTab(String),
    Navigate(i64, String),
    Close(i64),
    Reload(i64),
}

pub struct Host {
    pub dir: PathBuf,
    storage: PathBuf,
    state: Mutex<State>,
    enabled: AtomicBool,
    next: AtomicU64,
    wake: Mutex<Option<Wake>>,
}

static HOST: OnceLock<Option<Arc<Host>>> = OnceLock::new();
static RUNTIME: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();

pub fn spawn(future: impl std::future::Future<Output = ()> + Send + 'static) {
    let runtime = RUNTIME.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("mimir-blocker-io").enable_all().build().ok());
    if let Some(runtime) = runtime {
        runtime.spawn(future);
    }
}

fn find_dir() -> Option<PathBuf> {
    let ok = |dir: &PathBuf| dir.join("manifest.json").is_file() && dir.join("background.html").is_file();
    if let Some(dir) = std::env::var_os("MIMIR_UBO_DIR").map(PathBuf::from).filter(ok) {
        return Some(dir);
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("ubo"))).filter(ok) {
        return Some(dir);
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("../lib/mimir/ubo"))).filter(ok) {
        return Some(dir);
    }
    Some(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/ubo"))).filter(ok)
}

fn read_suspend(storage: &Path) -> bool {
    let name: String = "suspendUntilListsAreLoaded".bytes().map(|byte| format!("{byte:02x}")).collect();
    std::fs::read(storage.join(name)).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()).and_then(|value| value.as_bool()).unwrap_or(false)
}

pub fn host() -> Option<Arc<Host>> {
    HOST.get_or_init(|| {
        let dir = find_dir()?;
        let storage = crate::bookmarks::data_dir()?.join("content-blocker");
        let suspend = read_suspend(&storage);
        std::fs::create_dir_all(&storage).ok()?;
        let host = Arc::new(Host {
            dir,
            storage,
            state: Mutex::new(State { next_frame: 1, suspend, ..State::default() }),
            enabled: AtomicBool::new(false),
            next: AtomicU64::new(1),
            wake: Mutex::new(None),
        });
        let reaper = Arc::downgrade(&host);
        std::thread::Builder::new()
            .name("mimir-blocker".into())
            .spawn(move || {
                while let Some(host) = reaper.upgrade() {
                    host.expire();
                    drop(host);
                    std::thread::sleep(Duration::from_millis(100));
                }
            })
            .ok()?;
        Some(host)
    })
    .clone()
}

pub fn available() -> bool {
    host().is_some()
}

pub fn enabled() -> bool {
    host().is_some_and(|host| host.enabled.load(Ordering::SeqCst))
}

pub fn set_enabled(on: bool) {
    if let Some(host) = host() {
        host.enabled.store(on, Ordering::SeqCst);
    }
}

pub fn set_wake(wake: Wake) {
    if let Some(host) = host() {
        *host.wake.lock().unwrap() = Some(wake);
    }
}

pub fn ready() -> bool {
    host().is_some_and(|host| host.state.lock().unwrap().ready)
}

pub fn mark_started() -> bool {
    host().is_some_and(|host| {
        let mut state = host.state.lock().unwrap();
        let first = !state.started;
        state.started = true;
        first
    })
}

pub fn shutdown() {
    let Some(host) = host() else {
        return;
    };
    host.enabled.store(false, Ordering::SeqCst);
    let (contexts, pending) = {
        let mut state = host.state.lock().unwrap();
        state.ready = false;
        state.held.clear();
        let contexts: Vec<Arc<Notify>> = state.contexts.drain().map(|(_, ctx)| ctx.notify).collect();
        let pending: Vec<Pending> = state.pending.drain().map(|(_, pending)| pending).collect();
        (contexts, pending)
    };
    for notify in contexts {
        notify.notify_waiters();
        notify.notify_one();
    }
    for pending in pending {
        match pending.waiter {
            Waiter::Value(sender) => drop(sender.send(Value::Null)),
            Waiter::Callback(callback) => callback(Value::Null),
            Waiter::Decision(callback) => callback(Decision::default()),
            Waiter::Exec { results, done, .. } => {
                if let Some(done) = done {
                    let _ = done.send(Value::Array(results));
                }
            },
        }
    }
}

pub fn take_requests() -> Vec<HostRequest> {
    host().map(|host| std::mem::take(&mut host.state.lock().unwrap().requests)).unwrap_or_default()
}

pub fn content_script() -> Option<String> {
    let host = host()?;
    let read = |name: &str| std::fs::read_to_string(host.dir.join("js").join(name)).ok();
    let files = [read("vapi.js")?, read("vapi-client.js")?, read("contentscript.js")?].join("\n;\n");
    Some(format!("{}(function(self, globalThis, chrome, browser) {{\n{files}\n}});\n", include_str!("content.js")))
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs_f64() * 1000.0).unwrap_or_default()
}

fn origin_of(url: &str) -> String {
    url::Url::parse(url).map(|url| url.origin().ascii_serialization()).unwrap_or_default()
}

impl Host {
    fn id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst)
    }

    fn wake(&self) {
        if let Some(wake) = self.wake.lock().unwrap().clone() {
            wake();
        }
    }

    fn push(state: &mut State, ctx: &str, event: Value) {
        if let Some(target) = state.contexts.get_mut(ctx) {
            target.queue.push(event);
            target.notify.notify_one();
        }
    }

    fn to_background(&self, event: Value) {
        let mut state = self.state.lock().unwrap();
        if !state.contexts.contains_key("bg") {
            return;
        }
        Self::push(&mut state, "bg", event);
    }

    fn expire(&self) {
        let now = Instant::now();
        let expired: Vec<Pending> = {
            let mut state = self.state.lock().unwrap();
            let ids: Vec<u64> = state.pending.iter().filter(|(_, pending)| pending.deadline <= now).map(|(id, _)| *id).collect();
            let gone = ids.into_iter().filter_map(|id| state.pending.remove(&id)).collect();
            state.contexts.retain(|name, ctx| name == "bg" || now.duration_since(ctx.seen) < Duration::from_secs(90));
            gone
        };
        for pending in expired {
            match pending.waiter {
                Waiter::Value(sender) => drop(sender.send(Value::Null)),
                Waiter::Callback(callback) => callback(Value::Null),
                Waiter::Decision(callback) => callback(Decision::default()),
                Waiter::Exec { results, done, .. } => {
                    if let Some(done) = done {
                        let _ = done.send(Value::Array(results));
                    }
                },
            }
        }
    }

    fn wait(&self, id: u64, timeout: Duration) -> oneshot::Receiver<Value> {
        let (sender, receiver) = oneshot::channel();
        self.state.lock().unwrap().pending.insert(id, Pending { waiter: Waiter::Value(sender), deadline: Instant::now() + timeout });
        receiver
    }

    fn resolve(&self, id: u64, value: Value) {
        let waiter = {
            let mut state = self.state.lock().unwrap();
            match state.pending.get_mut(&id) {
                Some(Pending { waiter: Waiter::Exec { results, left, .. }, .. }) => {
                    results.push(value.clone());
                    *left = left.saturating_sub(1);
                    if *left > 0 {
                        return;
                    }
                    state.pending.remove(&id)
                },
                Some(_) => state.pending.remove(&id),
                None => None,
            }
        };
        if std::env::var_os("MIMIR_BLOCKER_LOG").is_some() {
            if let Some(Pending { waiter: Waiter::Decision(_), deadline }) = &waiter {
                let waited = Duration::from_millis(2500).saturating_sub(deadline.saturating_duration_since(Instant::now()));
                eprintln!("mimir blocker: waited {id} {}", waited.as_micros());
            }
        }
        match waiter.map(|pending| pending.waiter) {
            Some(Waiter::Value(sender)) => {
                let _ = sender.send(value);
            },
            Some(Waiter::Callback(callback)) => callback(value),
            Some(Waiter::Decision(callback)) => {
                let decision = Decision {
                    cancel: value.get("cancel").and_then(Value::as_bool).unwrap_or(false),
                    redirect: value.get("redirectUrl").and_then(Value::as_str).map(str::to_string),
                };
                if std::env::var_os("MIMIR_BLOCKER_LOG").is_some() && (decision.cancel || decision.redirect.is_some()) {
                    eprintln!("mimir blocker: decided {id} {}", if decision.cancel { "blocked" } else { "redirected" });
                }
                callback(decision);
            },
            Some(Waiter::Exec { results, done, .. }) => {
                if let Some(done) = done {
                    let _ = done.send(Value::Array(results));
                }
            },
            None => {},
        }
    }

    fn tab_json(info: &TabInfo, active: bool) -> Value {
        json!({
            "id": info.id, "index": info.id, "windowId": 1, "active": active, "highlighted": active,
            "url": info.url, "title": info.title, "status": if info.loading { "loading" } else { "complete" },
            "incognito": false, "discarded": false, "pinned": false, "audible": false,
        })
    }

    fn tab_by_id(state: &State, id: i64) -> Option<(&String, &TabInfo)> {
        state.tabs.iter().find(|(_, info)| info.id == id)
    }

    fn storage_path(&self, key: &str) -> PathBuf {
        let name: String = key.bytes().map(|byte| format!("{byte:02x}")).collect();
        self.storage.join(name)
    }

    fn storage_keys(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.storage) else {
            return Vec::new();
        };
        entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| !name.ends_with(".tmp"))
            .filter_map(|name| {
                let bytes: Option<Vec<u8>> = (0..name.len()).step_by(2).map(|at| u8::from_str_radix(name.get(at..at + 2)?, 16).ok()).collect();
                String::from_utf8(bytes?).ok()
            })
            .collect()
    }

    fn storage_get(&self, arg: &Value) -> Value {
        let mut out = serde_json::Map::new();
        let read = |key: &str| std::fs::read(self.storage_path(key)).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        match arg {
            Value::Null => {
                for key in self.storage_keys() {
                    if let Some(value) = read(&key) {
                        out.insert(key, value);
                    }
                }
            },
            Value::String(key) => {
                if let Some(value) = read(key) {
                    out.insert(key.clone(), value);
                }
            },
            Value::Array(keys) => {
                for key in keys.iter().filter_map(Value::as_str) {
                    if let Some(value) = read(key) {
                        out.insert(key.to_string(), value);
                    }
                }
            },
            Value::Object(defaults) => {
                for (key, fallback) in defaults {
                    out.insert(key.clone(), read(key).unwrap_or_else(|| fallback.clone()));
                }
            },
            _ => {},
        }
        Value::Object(out)
    }

    fn storage_set(&self, arg: &Value) {
        let Some(items) = arg.as_object() else {
            return;
        };
        if let Some(suspend) = items.get("suspendUntilListsAreLoaded").and_then(Value::as_bool) {
            self.state.lock().unwrap().suspend = suspend;
        }
        for (key, value) in items {
            let path = self.storage_path(key);
            let temp = path.with_extension("tmp");
            if std::fs::write(&temp, value.to_string()).is_ok() {
                let _ = std::fs::rename(&temp, &path);
            }
        }
    }

    fn storage_remove(&self, arg: &Value) {
        let keys: Vec<String> = match arg {
            Value::String(key) => vec![key.clone()],
            Value::Array(keys) => keys.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            _ => Vec::new(),
        };
        for key in keys {
            let _ = std::fs::remove_file(self.storage_path(&key));
        }
    }

    fn storage_bytes(&self) -> u64 {
        std::fs::read_dir(&self.storage).map(|entries| entries.filter_map(|entry| entry.ok()?.metadata().ok()).map(|meta| meta.len()).sum()).unwrap_or(0)
    }

    fn targets(state: &State, tab: i64, frame: Option<i64>, all: bool) -> Vec<String> {
        state
            .contexts
            .iter()
            .filter(|(name, ctx)| name.as_str() != "bg" && ctx.tab == tab && (all || ctx.frame == frame.unwrap_or(0)))
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn frame_json(frame: &Frame) -> Value {
        json!({ "frameId": frame.id, "parentFrameId": if frame.id == 0 { -1 } else { 0 }, "url": frame.url, "errorOccurred": false })
    }

    pub async fn call(self: &Arc<Self>, ctx: &str, method: &str, args: Value, caller: Caller) -> Value {
        if std::env::var_os("MIMIR_BLOCKER_LOG").is_some() {
            eprintln!("mimir blocker: {ctx} {method} {}", args.to_string().chars().take(200).collect::<String>());
        }
        if ctx == "bg" {
            if let Some(bg) = self.state.lock().unwrap().contexts.get_mut("bg") {
                bg.seen = Instant::now();
            }
            return self.background_call(method, args).await;
        }
        self.content_call(ctx, method, args, caller).await
    }

    async fn background_call(self: &Arc<Self>, method: &str, args: Value) -> Value {
        let arg = |index: usize| args.get(index).cloned().unwrap_or(Value::Null);
        let ok = |value: Value| json!({ "r": value });
        match method {
            "filtering" => {
                let held = {
                    let mut state = self.state.lock().unwrap();
                    state.filtering = true;
                    std::mem::take(&mut state.held)
                };
                for (id, info) in held {
                    self.dispatch(id, info);
                }
                ok(Value::Null)
            },
            "ready" => {
                let mut state = self.state.lock().unwrap();
                state.ready = true;
                let tabs: Vec<Value> = state.tabs.values().map(|info| Self::tab_json(info, false)).collect();
                drop(state);
                for tab in tabs {
                    self.to_background(json!({ "t": "tabs", "n": "onCreated", "a": [tab] }));
                }
                self.wake();
                ok(Value::Null)
            },
            "replies" => {
                for item in args.as_array().into_iter().flatten() {
                    let Some(id) = item.get("id").and_then(Value::as_u64) else {
                        continue;
                    };
                    let value = item.get("r").cloned().unwrap_or(Value::Null);
                    self.resolve(id, value);
                }
                ok(Value::Null)
            },
            "storage.get" => ok(self.storage_get(&arg(0))),
            "storage.set" => {
                self.storage_set(&arg(0));
                ok(Value::Null)
            },
            "storage.remove" => {
                self.storage_remove(&arg(0));
                ok(Value::Null)
            },
            "storage.clear" => {
                for key in self.storage_keys() {
                    let _ = std::fs::remove_file(self.storage_path(&key));
                }
                ok(Value::Null)
            },
            "storage.bytes" => ok(json!(self.storage_bytes())),
            "tabs.query" => {
                let query = arg(0);
                let state = self.state.lock().unwrap();
                let active = state.active.clone();
                let tabs: Vec<Value> = state
                    .tabs
                    .iter()
                    .filter(|(key, _)| query.get("active").and_then(Value::as_bool).is_none_or(|wanted| (active.as_ref() == Some(*key)) == wanted))
                    .filter(|(_, info)| {
                        query.get("url").is_none() || info.url.starts_with("http://") || info.url.starts_with("https://")
                    })
                    .map(|(key, info)| Self::tab_json(info, active.as_ref() == Some(key)))
                    .collect();
                ok(Value::Array(tabs))
            },
            "tabs.get" => {
                let id = arg(0).as_i64().unwrap_or(-1);
                let state = self.state.lock().unwrap();
                let active = state.active.clone();
                ok(Self::tab_by_id(&state, id).map(|(key, info)| Self::tab_json(info, active.as_ref() == Some(key))).unwrap_or(Value::Null))
            },
            "tabs.create" => {
                if let Some(url) = arg(0).get("url").and_then(Value::as_str) {
                    let url = if url.starts_with('/') || !url.contains(':') { format!("{EXT}{}", url.trim_start_matches('/')) } else { url.to_string() };
                    self.state.lock().unwrap().requests.push(HostRequest::OpenTab(url));
                    self.wake();
                }
                ok(Value::Null)
            },
            "tabs.update" => {
                let id = arg(0).as_i64().unwrap_or(-1);
                if let Some(url) = arg(1).get("url").and_then(Value::as_str) {
                    self.state.lock().unwrap().requests.push(HostRequest::Navigate(id, url.to_string()));
                    self.wake();
                }
                ok(Value::Null)
            },
            "tabs.remove" => {
                let ids: Vec<i64> = match arg(0) {
                    Value::Array(ids) => ids.iter().filter_map(Value::as_i64).collect(),
                    other => other.as_i64().into_iter().collect(),
                };
                let mut state = self.state.lock().unwrap();
                state.requests.extend(ids.into_iter().map(HostRequest::Close));
                drop(state);
                self.wake();
                ok(Value::Null)
            },
            "tabs.reload" => {
                if let Some(id) = arg(0).as_i64() {
                    self.state.lock().unwrap().requests.push(HostRequest::Reload(id));
                    self.wake();
                }
                ok(Value::Null)
            },
            "tabs.move" | "windows.create" => ok(Value::Null),
            "tabs.executeScript" => {
                let tab = arg(0).as_i64().unwrap_or(-1);
                let details = arg(1);
                let code = details.get("code").and_then(Value::as_str).unwrap_or_default().to_string();
                let frame = details.get("frameId").and_then(Value::as_i64);
                let all = details.get("allFrames").and_then(Value::as_bool).unwrap_or(false);
                let id = self.id();
                let (sender, receiver) = oneshot::channel();
                {
                    let mut state = self.state.lock().unwrap();
                    let targets = Self::targets(&state, tab, frame, all);
                    if targets.is_empty() {
                        return ok(Value::Array(Vec::new()));
                    }
                    state.pending.insert(id, Pending {
                        waiter: Waiter::Exec { results: Vec::new(), left: targets.len(), done: Some(sender) },
                        deadline: Instant::now() + Duration::from_secs(3),
                    });
                    for target in targets {
                        Self::push(&mut state, &target, json!({ "t": "exec", "id": id, "code": code }));
                    }
                }
                ok(receiver.await.unwrap_or(Value::Array(Vec::new())))
            },
            "tabs.css" => {
                let tab = arg(0).as_i64().unwrap_or(-1);
                let details = arg(1);
                let code = details.get("code").cloned().unwrap_or(Value::Null);
                let field = if details.get("op").and_then(Value::as_str) == Some("remove") { "remove" } else { "add" };
                let frame = details.get("frameId").and_then(Value::as_i64);
                let all = details.get("allFrames").and_then(Value::as_bool).unwrap_or(false);
                let mut state = self.state.lock().unwrap();
                for target in Self::targets(&state, tab, frame, all) {
                    Self::push(&mut state, &target, json!({ "t": "css", field: [code.clone()] }));
                }
                ok(Value::Null)
            },
            "tabs.sendMessage" => {
                let tab = arg(0).as_i64().unwrap_or(-1);
                let frame = arg(2).get("frameId").and_then(Value::as_i64);
                let mut state = self.state.lock().unwrap();
                for target in Self::targets(&state, tab, frame, frame.is_none()) {
                    Self::push(&mut state, &target, json!({ "t": "msg", "msg": arg(1) }));
                }
                ok(Value::Null)
            },
            "nav.getFrame" => {
                let query = arg(0);
                let tab = query.get("tabId").and_then(Value::as_i64).unwrap_or(-1);
                let frame = query.get("frameId").and_then(Value::as_i64).unwrap_or(0);
                let state = self.state.lock().unwrap();
                let found = state.frames.iter().find(|((owner, _), info)| *owner == tab && info.id == frame).map(|(_, info)| Self::frame_json(info));
                let found = found.or_else(|| (frame == 0).then(|| Self::tab_by_id(&state, tab).map(|(_, info)| json!({ "frameId": 0, "parentFrameId": -1, "url": info.url, "errorOccurred": false }))).flatten());
                ok(found.unwrap_or(Value::Null))
            },
            "nav.getAllFrames" => {
                let tab = arg(0).get("tabId").and_then(Value::as_i64).unwrap_or(-1);
                let state = self.state.lock().unwrap();
                let frames: Vec<Value> = state.frames.iter().filter(|((owner, _), _)| *owner == tab).map(|(_, info)| Self::frame_json(info)).collect();
                ok(Value::Array(frames))
            },
            "badge.text" => ok(Value::Null),
            _ => ok(Value::Null),
        }
    }

    async fn content_call(self: &Arc<Self>, ctx: &str, method: &str, args: Value, caller: Caller) -> Value {
        match method {
            "hello" => self.hello(args, caller).await,
            "msg" => {
                let (tab, frame, url) = {
                    let mut state = self.state.lock().unwrap();
                    let Some(info) = state.contexts.get_mut(ctx) else {
                        return Value::Null;
                    };
                    info.seen = Instant::now();
                    (info.tab, info.frame, info.url.clone())
                };
                let tab_json = {
                    let state = self.state.lock().unwrap();
                    Self::tab_by_id(&state, tab).map(|(_, info)| Self::tab_json(info, false)).unwrap_or(json!({ "id": tab }))
                };
                let sender = json!({ "id": "mimir", "url": url, "origin": origin_of(&url), "frameId": frame, "tab": tab_json });
                let id = self.id();
                let receiver = self.wait(id, Duration::from_secs(20));
                self.to_background(json!({ "t": "msg", "id": id, "msg": args.get("msg").cloned().unwrap_or(Value::Null), "sender": sender }));
                json!({ "r": receiver.await.unwrap_or(Value::Null) })
            },
            "execResult" => {
                if let Some(id) = args.get("id").and_then(Value::as_u64) {
                    self.resolve(id, args.get("r").cloned().unwrap_or(Value::Null));
                }
                Value::Null
            },
            "bye" => {
                let mut state = self.state.lock().unwrap();
                if let Some(info) = state.contexts.remove(ctx) {
                    if info.frame != 0 {
                        state.frames.retain(|(owner, _), frame| !(*owner == info.tab && frame.id == info.frame));
                    }
                }
                Value::Null
            },
            _ => Value::Null,
        }
    }

    async fn hello(self: &Arc<Self>, args: Value, caller: Caller) -> Value {
        let no = json!({ "ok": false });
        if !self.enabled.load(Ordering::SeqCst) {
            return no;
        }
        let url = args.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
        let top = args.get("top").and_then(Value::as_bool).unwrap_or(false);
        let (name, tab, frame) = {
            let mut state = self.state.lock().unwrap();
            if !state.ready {
                return no;
            }
            let Some(tab) = caller.tab.as_ref().and_then(|key| state.tabs.get(key)).map(|info| info.id) else {
                return no;
            };
            let frame = if top {
                state.frames.retain(|(owner, _), _| *owner != tab);
                0
            } else {
                let key = (tab, caller.frame.clone().unwrap_or_default());
                match state.frames.get(&key) {
                    Some(known) => known.id,
                    None => {
                        let id = state.next_frame;
                        state.next_frame += 1;
                        id
                    },
                }
            };
            state.frames.insert((tab, caller.frame.clone().unwrap_or_default()), Frame { id: frame, url: url.clone() });
            let name = format!("c{}", self.id());
            state.contexts.insert(name.clone(), Ctx { tab, frame, url: url.clone(), queue: Vec::new(), notify: Arc::new(Notify::new()), seen: Instant::now() });
            (name, tab, frame)
        };
        let id = self.id();
        let receiver = self.wait(id, Duration::from_millis(600));
        let details = json!({ "tabId": tab, "frameId": frame, "parentFrameId": if frame == 0 { -1 } else { 0 }, "url": url, "timeStamp": now_ms(), "transitionType": "link", "transitionQualifiers": [], "documentLifecycle": "active", "frameType": if frame == 0 { "outermost_frame" } else { "sub_frame" } });
        self.to_background(json!({ "t": "nav", "n": "onCommitted", "id": id, "d": details }));
        let code = receiver.await.unwrap_or(Value::Null);
        json!({ "ok": true, "ctx": name, "code": if code.is_array() { code } else { json!([]) } })
    }

    pub async fn poll(self: &Arc<Self>, ctx: &str) -> Option<Value> {
        let notify = {
            let mut state = self.state.lock().unwrap();
            if ctx == "bg" && !state.contexts.contains_key("bg") {
                state.contexts.insert("bg".into(), Ctx { tab: -1, frame: 0, url: BACKGROUND_URL.into(), queue: Vec::new(), notify: Arc::new(Notify::new()), seen: Instant::now() });
            }
            let target = state.contexts.get_mut(ctx)?;
            target.seen = Instant::now();
            if !target.queue.is_empty() {
                return Some(Value::Array(std::mem::take(&mut target.queue)));
            }
            target.notify.clone()
        };
        let _ = tokio::time::timeout(Duration::from_secs(20), notify.notified()).await;
        let mut state = self.state.lock().unwrap();
        let target = state.contexts.get_mut(ctx)?;
        target.seen = Instant::now();
        Some(Value::Array(std::mem::take(&mut target.queue)))
    }

    pub fn file(&self, path: &str) -> Option<(Vec<u8>, &'static str)> {
        let path = path.trim_start_matches('/');
        if path.split('/').any(|part| part == ".." || part.is_empty()) {
            return None;
        }
        if path == "mimir-bg.js" {
            return Some((include_str!("bg.js").as_bytes().to_vec(), "text/javascript"));
        }
        let full = self.dir.join(path);
        let mut bytes = std::fs::read(&full).ok()?;
        if path == "background.html" {
            let text = String::from_utf8_lossy(&bytes).replacen("<script", "<script src=\"mimir-bg.js\"></script>\n<script", 1);
            bytes = text.into_bytes();
        }
        Some((bytes, mime_for(&full)))
    }
}

pub fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()).unwrap_or_default() {
        "js" | "mjs" => "text/javascript",
        "html" => "text/html",
        "css" => "text/css",
        "json" => "application/json",
        "wasm" => "application/wasm",
        "png" => "image/png",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "txt" => "text/plain",
        "xml" => "text/xml",
        _ => "application/octet-stream",
    }
}

#[derive(Clone, Default)]
pub struct Caller {
    pub tab: Option<String>,
    pub frame: Option<String>,
}

pub fn tab_opened(key: &str) {
    let Some(host) = host() else {
        return;
    };
    let tab = {
        let mut state = host.state.lock().unwrap();
        if state.tabs.contains_key(key) {
            return;
        }
        let id = state.tabs.values().map(|info| info.id).max().unwrap_or(0) + 1;
        let info = TabInfo { id, ..TabInfo::default() };
        let tab = Host::tab_json(&info, false);
        state.tabs.insert(key.to_string(), info);
        tab
    };
    host.to_background(json!({ "t": "tabs", "n": "onCreated", "a": [tab] }));
}

pub fn tab_closed(key: &str) {
    let Some(host) = host() else {
        return;
    };
    let id = {
        let mut state = host.state.lock().unwrap();
        let Some(info) = state.tabs.remove(key) else {
            return;
        };
        state.frames.retain(|(owner, _), _| *owner != info.id);
        state.contexts.retain(|name, ctx| name == "bg" || ctx.tab != info.id);
        info.id
    };
    host.to_background(json!({ "t": "tabs", "n": "onRemoved", "a": [id, { "windowId": 1, "isWindowClosing": false }] }));
}

pub fn tab_activated(key: &str) {
    let Some(host) = host() else {
        return;
    };
    let id = {
        let mut state = host.state.lock().unwrap();
        if state.active.as_deref() == Some(key) {
            return;
        }
        state.active = Some(key.to_string());
        match state.tabs.get(key) {
            Some(info) => info.id,
            None => return,
        }
    };
    host.to_background(json!({ "t": "tabs", "n": "onActivated", "a": [{ "tabId": id, "windowId": 1 }] }));
}

pub fn tab_updated(key: &str, url: Option<&str>, title: Option<&str>, loading: Option<bool>) {
    let Some(host) = host() else {
        return;
    };
    let event = {
        let mut state = host.state.lock().unwrap();
        let active = state.active.as_deref() == Some(key);
        let Some(info) = state.tabs.get_mut(key) else {
            return;
        };
        let mut change = serde_json::Map::new();
        if let Some(url) = url.filter(|url| *url != info.url) {
            info.url = url.to_string();
            change.insert("url".into(), json!(url));
        }
        if let Some(title) = title.filter(|title| *title != info.title) {
            info.title = title.to_string();
            change.insert("title".into(), json!(title));
        }
        if let Some(loading) = loading.filter(|loading| *loading != info.loading) {
            info.loading = loading;
            change.insert("status".into(), json!(if loading { "loading" } else { "complete" }));
        }
        if change.is_empty() {
            return;
        }
        json!({ "t": "tabs", "n": "onUpdated", "a": [info.id, change, Host::tab_json(info, active)] })
    };
    host.to_background(event);
}

pub fn tab_id(key: &str) -> Option<i64> {
    let host = host()?;
    let state = host.state.lock().unwrap();
    state.tabs.get(key).map(|info| info.id)
}

pub fn tab_key(id: i64) -> Option<String> {
    let host = host()?;
    let state = host.state.lock().unwrap();
    Host::tab_by_id(&state, id).map(|(key, _)| key.clone())
}

pub fn check_request(info: RequestInfo, callback: Box<dyn FnOnce(Decision) + Send>) -> Option<Box<dyn FnOnce(Decision) + Send>> {
    if let Some(decision) = crate::extensions::check_request(&info.tab, &info.url, info.kind, &info.method, info.initiator.as_deref()) {
        callback(decision);
        return None;
    }
    if crate::extensions::webrequest_wanted(&info.url, info.kind, &info.tab) {
        let (tab, url, kind, method, initiator) = (info.tab.clone(), info.url.clone(), info.kind, info.method.clone(), info.initiator.clone());
        crate::extensions::webrequest_check(&tab, &url, kind, &method, initiator.as_deref(), Box::new(move |decision| {
            if decision.cancel || decision.redirect.is_some() {
                callback(decision);
            } else if let Some(callback) = blocker_check(info, callback) {
                callback(Decision::default());
            }
        }));
        return None;
    }
    blocker_check(info, callback)
}

fn blocker_check(info: RequestInfo, callback: Box<dyn FnOnce(Decision) + Send>) -> Option<Box<dyn FnOnce(Decision) + Send>> {
    let Some(host) = host() else {
        return Some(callback);
    };
    if !host.enabled.load(Ordering::SeqCst) {
        return Some(callback);
    }
    let id = host.id();
    {
        let mut state = host.state.lock().unwrap();
        if !state.filtering && state.suspend {
            state.pending.insert(id, Pending { waiter: Waiter::Decision(callback), deadline: Instant::now() + Duration::from_secs(90) });
            state.held.push((id, info));
            return None;
        }
        if !state.ready || !state.contexts.contains_key("bg") || !state.tabs.contains_key(&info.tab) {
            return Some(callback);
        }
        state.pending.insert(id, Pending { waiter: Waiter::Decision(callback), deadline: Instant::now() + Duration::from_millis(2500) });
    }
    host.dispatch(id, info);
    None
}

impl Host {
    fn dispatch(&self, id: u64, info: RequestInfo) {
        let (tab, frame) = {
            let mut state = self.state.lock().unwrap();
            let Some(tab) = state.tabs.get(&info.tab).map(|tab| tab.id).filter(|_| state.contexts.contains_key("bg")) else {
                drop(state);
                self.resolve(id, Value::Null);
                return;
            };
            if let Some(pending) = state.pending.get_mut(&id) {
                pending.deadline = Instant::now() + Duration::from_millis(2500);
            }
            let frame = if info.kind == "sub_frame" {
                state.next_frame += 1;
                state.next_frame
            } else {
                0
            };
            (tab, frame)
        };
        let stamp = now_ms();
        if info.main_frame {
            let details = json!({ "tabId": tab, "frameId": 0, "parentFrameId": -1, "url": info.url, "timeStamp": stamp });
            self.to_background(json!({ "t": "nav", "n": "onBeforeNavigate", "d": details }));
        }
        let mut details = json!({
            "requestId": id.to_string(), "url": info.url, "method": info.method, "frameId": frame,
            "parentFrameId": if info.main_frame { -1 } else { 0 }, "tabId": tab, "type": info.kind, "timeStamp": stamp,
        });
        if let Some(initiator) = info.initiator.filter(|_| !info.main_frame) {
            details["initiator"] = json!(origin_of(&initiator));
            details["documentUrl"] = json!(initiator);
        }
        if std::env::var_os("MIMIR_BLOCKER_LOG").is_some() {
            eprintln!("mimir blocker: request {id} {tab} {} {}", info.kind, info.url.chars().take(160).collect::<String>());
        }
        self.to_background(json!({ "t": "wr", "n": "onBeforeRequest", "id": id, "d": details }));
    }
}

pub fn request(channel: &str, msg: Value, callback: Box<dyn FnOnce(Value) + Send>) -> bool {
    let Some(host) = host() else {
        return false;
    };
    let id = host.id();
    {
        let mut state = host.state.lock().unwrap();
        if !state.ready || !state.contexts.contains_key("bg") {
            return false;
        }
        state.pending.insert(id, Pending { waiter: Waiter::Callback(callback), deadline: Instant::now() + Duration::from_secs(60) });
    }
    let sender = json!({ "id": "mimir", "url": PRIVILEGED_URL, "origin": "mimir-ubo://ext" });
    host.to_background(json!({ "t": "msg", "id": id, "msg": { "channel": channel, "msg": msg }, "sender": sender }));
    true
}

pub fn redirect_body(url: &str) -> Option<(Vec<u8>, &'static str)> {
    if url.starts_with("mimir-ext:") {
        return crate::extensions::redirect_body(url);
    }
    let host = host()?;
    let rest = url.strip_prefix(EXT)?;
    let path = rest.split(['?', '#']).next()?;
    host.file(path)
}
