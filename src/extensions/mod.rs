// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

pub mod cef;
pub mod protocol;
mod registry;
pub mod rules;
pub mod updates;
pub mod search;
mod native;
mod storage;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};

pub use registry::Ext;

pub const SCHEME: &str = "mimir-ext";
pub const API_HOST: &str = "host";

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Background,
    Page,
    Content,
}

struct Ctx {
    ext: String,
    kind: Kind,
    tab: i64,
    frame: i64,
    url: String,
    queue: Vec<Value>,
    notify: Arc<Notify>,
    seen: Instant,
}

enum Waiter {
    Value(oneshot::Sender<Value>),
    Gather { left: usize, done: Option<oneshot::Sender<Value>> },
    Collect { left: usize, results: Vec<Value>, done: Option<oneshot::Sender<Value>> },
}

struct Pending {
    waiter: Waiter,
    deadline: Instant,
}

#[derive(Clone, Default)]
struct TabInfo {
    id: i64,
    url: String,
    title: String,
    loading: bool,
    favicon: String,
    container: Option<String>,
}

#[derive(Clone, Default)]
pub struct ActionState {
    pub badge: HashMap<i64, String>,
    pub badge_all: String,
    pub color: String,
    pub text_color: String,
    pub title: HashMap<i64, String>,
    pub title_all: Option<String>,
    pub popup: HashMap<i64, String>,
    pub popup_all: Option<String>,
    pub icon: HashMap<i64, String>,
    pub icon_all: Option<String>,
    pub disabled: HashSet<i64>,
    pub disabled_all: bool,
}

#[derive(Clone)]
pub struct MenuItem {
    pub ext: String,
    pub id: String,
    pub parent: Option<String>,
    pub title: String,
    pub contexts: Vec<String>,
    pub kind: String,
    pub checked: bool,
    pub enabled: bool,
    pub visible: bool,
    pub patterns: Vec<String>,
    pub target_patterns: Vec<String>,
}

struct Port {
    ext: String,
    ends: Vec<(String, String)>,
}

pub enum HostRequest {
    OpenTab(String, bool),
    Navigate(i64, String),
    Close(i64),
    Reload(i64),
    Activate(i64),
    OpenPopup(String),
    OpenTabIn(String, bool, Option<String>),
    OpenSidePanel(String),
    StartOffscreen(String, String),
    StopOffscreen(String),
    Cookies(u64, String, Value),
    Capture(u64, String, u8),
    Notify(String, String, String, String),
    StartBackground(String),
    StopBackground(String),
    Download(String, Option<String>),
}

#[derive(Default)]
struct State {
    contexts: HashMap<String, Ctx>,
    pending: HashMap<u64, Pending>,
    tabs: HashMap<String, TabInfo>,
    next_tab: i64,
    frames: HashMap<(i64, String), (i64, String)>,
    next_frame: i64,
    active: Option<String>,
    requests: Vec<HostRequest>,
    bg_issued: HashSet<String>,
    greeted: HashSet<String>,
    actions: HashMap<String, ActionState>,
    menus: Vec<MenuItem>,
    ports: HashMap<u64, Port>,
    session: HashMap<String, serde_json::Map<String, Value>>,
    registered: HashMap<String, Vec<Value>>,
    notifications: HashMap<String, Vec<String>>,
    listeners: HashMap<String, Vec<Listener>>,
    side: HashMap<String, SidePanel>,
    offscreen: HashMap<String, String>,
    prompts: Vec<PermissionPrompt>,
}

#[derive(Clone)]
pub struct PermissionPrompt {
    pub id: u64,
    pub host: String,
    pub name: String,
    pub items: Vec<String>,
}

#[derive(Clone, Default)]
pub struct SidePanel {
    pub path: Option<String>,
    pub tab_paths: HashMap<i64, String>,
    pub enabled: bool,
    pub open_on_click: bool,
}

#[derive(Clone)]
struct Listener {
    event: String,
    urls: Vec<String>,
    types: Vec<String>,
    tab: Option<i64>,
    blocking: bool,
    headers: bool,
    removed: bool,
}

pub struct Runtime {
    data: PathBuf,
    state: Mutex<State>,
    exts: Mutex<Vec<Ext>>,
    next: AtomicU64,
    wake: Mutex<Option<Wake>>,
}

static RUNTIME: OnceLock<Option<Arc<Runtime>>> = OnceLock::new();

pub fn runtime() -> Option<Arc<Runtime>> {
    RUNTIME
        .get_or_init(|| {
            if crate::instance::private() {
                return None;
            }
            let data = crate::bookmarks::data_dir()?.join("extensions");
            std::fs::create_dir_all(&data).ok()?;
            let exts = registry::load(&data);
            rules::sync(&exts, &data.join("storage"));
            updates::start_schedule();
            let mut registered = HashMap::new();
            for ext in &exts {
                if let Some(Value::Array(list)) = std::fs::read_to_string(data.join("storage").join(&ext.host).join("registered-scripts.json")).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()) {
                    registered.insert(ext.host.clone(), list);
                }
            }
            let runtime = Arc::new(Runtime {
                data,
                state: Mutex::new(State { next_tab: 1, next_frame: 1, registered, ..State::default() }),
                exts: Mutex::new(exts),
                next: AtomicU64::new(1),
                wake: Mutex::new(None),
            });
            let reaper = Arc::downgrade(&runtime);
            std::thread::Builder::new()
                .name("mimir-extensions".into())
                .spawn(move || {
                    while let Some(runtime) = reaper.upgrade() {
                        runtime.expire();
                        drop(runtime);
                        std::thread::sleep(Duration::from_millis(200));
                    }
                })
                .ok()?;
            Some(runtime)
        })
        .clone()
}

pub fn wake() {
    if let Some(runtime) = runtime() {
        runtime.wake();
    }
}

pub fn set_wake(wake: Wake) {
    if let Some(runtime) = runtime() {
        *runtime.wake.lock().unwrap() = Some(wake);
    }
}

pub fn list() -> Vec<Ext> {
    runtime().map(|runtime| runtime.exts.lock().unwrap().clone()).unwrap_or_default()
}

pub fn enabled_list() -> Vec<Ext> {
    list().into_iter().filter(|ext| ext.enabled).collect()
}

pub fn any_enabled() -> bool {
    runtime().is_some_and(|runtime| runtime.exts.lock().unwrap().iter().any(|ext| ext.enabled))
}

pub fn find(host: &str) -> Option<Ext> {
    runtime()?.ext(host)
}

pub fn install_file(path: &Path) -> Result<Ext, String> {
    let runtime = runtime().ok_or("Extensions are not available in private windows.")?;
    let ext = registry::install_file(&runtime.data, path, &runtime.exts.lock().unwrap())?;
    runtime.added(ext.clone());
    Ok(ext)
}

pub fn install_bytes(bytes: &[u8], name_hint: &str) -> Result<Ext, String> {
    let runtime = runtime().ok_or("Extensions are not available in private windows.")?;
    let ext = registry::install_bytes(&runtime.data, bytes, name_hint, &runtime.exts.lock().unwrap())?;
    runtime.added(ext.clone());
    Ok(ext)
}

pub fn install_bytes_from(bytes: &[u8], _hint: &str, source: &str) -> Result<Ext, String> {
    let runtime = runtime().ok_or("Extensions are not available in private windows.")?;
    let ext = registry::install_bytes(&runtime.data, bytes, source, &runtime.exts.lock().unwrap())?;
    runtime.added(ext.clone());
    Ok(ext)
}

pub fn install_url(link: &str) -> Result<Ext, String> {
    let url = registry::store_download_url(link)?;
    let bytes = registry::download(&url)?;
    install_bytes(&bytes, link)
}

pub fn set_enabled(host: &str, on: bool) -> Result<(), String> {
    let runtime = runtime().ok_or("Extensions are not available.")?;
    {
        let mut exts = runtime.exts.lock().unwrap();
        let ext = exts.iter_mut().find(|ext| ext.host == host).ok_or("That extension is not installed.")?;
        ext.enabled = on;
        registry::save(&runtime.data, &exts)?;
        rules::sync(&exts, &runtime.data.join("storage"));
    }
    let mut state = runtime.state.lock().unwrap();
    if on {
        state.requests.push(HostRequest::StartBackground(host.to_string()));
    } else {
        Runtime::drop_contexts(&mut state, host);
        state.requests.push(HostRequest::StopBackground(host.to_string()));
        state.menus.retain(|menu| menu.ext != host);
    }
    drop(state);
    runtime.wake();
    Ok(())
}

pub fn set_pinned(host: &str, pinned: bool) {
    if let Some(runtime) = runtime() {
        let mut exts = runtime.exts.lock().unwrap();
        if let Some(ext) = exts.iter_mut().find(|ext| ext.host == host) {
            ext.pinned = pinned;
        }
        let _ = registry::save(&runtime.data, &exts);
    }
}

pub fn remove(host: &str) -> Result<(), String> {
    let runtime = runtime().ok_or("Extensions are not available.")?;
    let ext = runtime.ext(host).ok_or("That extension is not installed.")?;
    {
        let mut state = runtime.state.lock().unwrap();
        Runtime::drop_contexts(&mut state, host);
        state.requests.push(HostRequest::StopBackground(host.to_string()));
        state.menus.retain(|menu| menu.ext != host);
        state.actions.remove(host);
        state.session.remove(host);
        state.registered.remove(host);
    }
    {
        let mut exts = runtime.exts.lock().unwrap();
        exts.retain(|known| known.host != host);
        registry::save(&runtime.data, &exts)?;
        rules::sync(&exts, &runtime.data.join("storage"));
    }
    let _ = std::fs::remove_dir_all(&ext.dir);
    let _ = std::fs::remove_dir_all(runtime.data.join("storage").join(host));
    runtime.wake();
    Ok(())
}

pub fn background_stopped(host: &str) {
    if let Some(runtime) = runtime() {
        let mut state = runtime.state.lock().unwrap();
        let gone: Vec<String> = state.contexts.iter().filter(|(_, ctx)| ctx.ext == host && ctx.kind == Kind::Background).map(|(name, _)| name.clone()).collect();
        for name in &gone {
            if let Some(ctx) = state.contexts.remove(name) {
                ctx.notify.notify_waiters();
                ctx.notify.notify_one();
            }
        }
        Runtime::close_ports_of(&mut state, &gone);
        state.bg_issued.remove(host);
        state.listeners.remove(host);
    }
}

pub fn webrequest_wanted(url: &str, kind: &str, tab_key: &str) -> bool {
    let Some(runtime) = runtime() else {
        return false;
    };
    let state = runtime.state.lock().unwrap();
    let tab = state.tabs.get(tab_key).map(|info| info.id).unwrap_or(-1);
    state.listeners.values().any(|list| list.iter().any(|listener| listener.blocking && listener_matches(listener, "onBeforeRequest", url, kind, tab)))
}

fn listener_matches(listener: &Listener, event: &str, url: &str, kind: &str, tab: i64) -> bool {
    !listener.removed
        && listener.event == event
        && (listener.urls.is_empty() || api::matches_any(&listener.urls, url))
        && (listener.types.is_empty() || listener.types.iter().any(|known| known == kind))
        && listener.tab.is_none_or(|wanted| wanted == tab)
}

pub fn webrequest_check(tab_key: &str, url: &str, kind: &str, method: &str, initiator: Option<&str>, done: Box<dyn FnOnce(crate::ubo::Decision) + Send>) {
    let Some(runtime) = runtime() else {
        done(crate::ubo::Decision::default());
        return;
    };
    let (tab, frame_url) = {
        let state = runtime.state.lock().unwrap();
        let info = state.tabs.get(tab_key);
        (info.map(|info| info.id).unwrap_or(-1), info.map(|info| info.url.clone()).unwrap_or_default())
    };
    let request_id = runtime.id();
    let details = json!({
        "requestId": request_id.to_string(), "url": url, "method": method.to_ascii_uppercase(), "frameId": if kind == "main_frame" { 0 } else { 0 }, "parentFrameId": -1,
        "tabId": tab, "type": kind, "timeStamp": now_ms(), "initiator": initiator, "originUrl": initiator, "documentUrl": if kind == "main_frame" { Value::Null } else { json!(frame_url) },
        "frameType": "outermost_frame", "documentLifecycle": "active", "thirdParty": false,
    });
    let mut targets: Vec<(String, Vec<usize>, bool)> = Vec::new();
    {
        let state = runtime.state.lock().unwrap();
        for (host, list) in &state.listeners {
            let indices: Vec<usize> = list.iter().filter(|listener| listener.event == "onBeforeRequest").enumerate().filter(|(_, listener)| listener_matches(listener, "onBeforeRequest", url, kind, tab)).map(|(index, _)| index).collect();
            if indices.is_empty() {
                continue;
            }
            let blocking = list.iter().filter(|listener| listener.event == "onBeforeRequest").enumerate().any(|(index, listener)| indices.contains(&index) && listener.blocking);
            if let Some(bg) = Runtime::contexts_of(&state, host, &[Kind::Background]).into_iter().next() {
                targets.push((bg, indices, blocking));
            }
        }
    }
    let (waiting, passive): (Vec<_>, Vec<_>) = targets.into_iter().partition(|(_, _, blocking)| *blocking);
    {
        let mut state = runtime.state.lock().unwrap();
        for (ctx, indices, _) in &passive {
            Runtime::push(&mut state, ctx, json!({ "t": "wr", "n": "onBeforeRequest", "idx": indices, "d": details }));
        }
    }
    if waiting.is_empty() {
        done(crate::ubo::Decision::default());
        return;
    }
    let runtime = runtime.clone();
    spawn(async move {
        let id = runtime.id();
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = runtime.state.lock().unwrap();
            state.pending.insert(id, Pending { waiter: Waiter::Collect { left: waiting.len(), results: Vec::new(), done: Some(sender) }, deadline: Instant::now() + Duration::from_millis(1500) });
            for (ctx, indices, _) in &waiting {
                Runtime::push(&mut state, ctx, json!({ "t": "wr", "id": id, "n": "onBeforeRequest", "idx": indices, "d": details }));
            }
        }
        let results = receiver.await.unwrap_or(Value::Array(Vec::new()));
        let mut decision = crate::ubo::Decision::default();
        for result in results.as_array().into_iter().flatten() {
            if result.get("cancel").and_then(Value::as_bool) == Some(true) {
                decision.cancel = true;
                decision.redirect = None;
                break;
            }
            if decision.redirect.is_none() {
                decision.redirect = result.get("redirectUrl").and_then(Value::as_str).map(str::to_string);
            }
        }
        done(decision);
    });
}

pub fn finish_request(id: u64, value: Value) {
    if let Some(runtime) = runtime() {
        runtime.resolve(id, value, true);
    }
}

pub fn cookie_changed(host_filter: Option<&str>, cookie: Value, removed: bool, cause: &str) {
    let Some(runtime) = runtime() else {
        return;
    };
    let hosts: Vec<String> = runtime.exts.lock().unwrap().iter().filter(|ext| ext.enabled && ext.has_permission("cookies") && host_filter.is_none_or(|_| true)).map(|ext| ext.host.clone()).collect();
    for host in hosts {
        runtime.fire(&host, "cookies.onChanged", json!([{ "removed": removed, "cookie": cookie, "cause": cause }]), &[Kind::Background, Kind::Page]);
    }
}

pub fn permission_prompt() -> Option<PermissionPrompt> {
    runtime()?.state.lock().unwrap().prompts.first().cloned()
}

pub fn answer_permissions(id: u64, allow: bool) {
    let Some(runtime) = runtime() else {
        return;
    };
    let prompt = {
        let mut state = runtime.state.lock().unwrap();
        let Some(index) = state.prompts.iter().position(|prompt| prompt.id == id) else {
            return;
        };
        state.prompts.remove(index)
    };
    if allow {
        let mut exts = runtime.exts.lock().unwrap();
        if let Some(ext) = exts.iter_mut().find(|ext| ext.host == prompt.host) {
            for item in &prompt.items {
                if !ext.granted.contains(item) {
                    ext.granted.push(item.clone());
                }
            }
        }
        let _ = registry::save(&runtime.data, &exts);
        drop(exts);
        let (permissions, origins): (Vec<String>, Vec<String>) = prompt.items.iter().cloned().partition(|item| !item.contains("://") && item != "<all_urls>");
        runtime.fire(&prompt.host, "permissions.onAdded", json!([{ "permissions": permissions, "origins": origins }]), &[Kind::Background, Kind::Page]);
    }
    runtime.resolve(id, json!(allow), true);
}

pub fn describe_permission(item: &str) -> String {
    match item {
        "<all_urls>" | "*://*/*" | "http://*/*" | "https://*/*" => "Read and change your data on all websites".into(),
        "tabs" => "Read your browsing history and the addresses of your tabs".into(),
        "history" => "Read and change your browsing history".into(),
        "bookmarks" => "Read and change your bookmarks".into(),
        "cookies" => "Read and change cookies".into(),
        "downloads" => "Manage your downloads".into(),
        "notifications" => "Show notifications".into(),
        "clipboardRead" => "Read what you copy and paste".into(),
        "clipboardWrite" => "Change what you copy and paste".into(),
        "geolocation" => "Know your location".into(),
        "webRequest" | "webRequestBlocking" | "declarativeNetRequest" | "declarativeNetRequestWithHostAccess" => "Block or change what pages load".into(),
        "scripting" | "activeTab" => "Change the pages you visit".into(),
        "management" => "Manage your other extensions".into(),
        "nativeMessaging" => "Talk to programs installed on this computer".into(),
        "privacy" => "Change privacy settings".into(),
        "proxy" => "Control proxy settings".into(),
        "storage" | "unlimitedStorage" => "Store data on this computer".into(),
        other if other.contains("://") => format!("Read and change your data on {}", other.split("://").nth(1).unwrap_or(other).trim_end_matches("/*").trim_start_matches("*.")),
        other => format!("Use the {other} feature"),
    }
}

pub fn side_panel_url(host: &str, tab: Option<i64>) -> Option<String> {
    let runtime = runtime()?;
    let ext = runtime.ext(host).filter(|ext| ext.enabled)?;
    let state = runtime.state.lock().unwrap();
    let side = state.side.get(host);
    let path = tab
        .and_then(|tab| side.and_then(|side| side.tab_paths.get(&tab).cloned()))
        .or_else(|| side.and_then(|side| side.path.clone()))
        .or_else(|| ext.manifest.pointer("/side_panel/default_path").or_else(|| ext.manifest.pointer("/sidebar_action/default_panel")).and_then(Value::as_str).map(str::to_string))?;
    Some(if path.contains("://") { path } else { ext_url(host, &path) })
}

pub fn opens_side_panel_on_click(host: &str) -> bool {
    runtime().is_some_and(|runtime| runtime.state.lock().unwrap().side.get(host).is_some_and(|side| side.open_on_click))
}

pub fn open_side_panel(host: &str) {
    let Some(runtime) = runtime() else {
        return;
    };
    let active = runtime.state.lock().unwrap().active.clone();
    let tab = active.and_then(|key| tab_id(&key));
    if let Some(url) = side_panel_url(host, tab) {
        runtime.state.lock().unwrap().requests.push(HostRequest::OpenSidePanel(url));
        runtime.wake();
    }
}

pub fn new_tab_override() -> Option<String> {
    let runtime = runtime()?;
    let exts = runtime.exts.lock().unwrap();
    let ext = exts.iter().rev().find(|ext| ext.enabled && ext.manifest.pointer("/chrome_url_overrides/newtab").is_some())?;
    let path = ext.manifest.pointer("/chrome_url_overrides/newtab").and_then(Value::as_str)?;
    Some(ext_url(&ext.host, path))
}

pub fn redirect_body(target: &str) -> Option<(Vec<u8>, &'static str)> {
    let host = host_of_url(target)?;
    let path = target.splitn(4, '/').nth(3).unwrap_or_default();
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let runtime = runtime()?;
    let ext = runtime.ext(&host).filter(|ext| ext.enabled)?;
    let full = ext.dir.join(percent_decode(path));
    if !full.starts_with(&ext.dir) {
        return None;
    }
    Some((std::fs::read(&full).ok()?, crate::ubo::mime_for(&full)))
}

pub fn check_request(tab_key: &str, url: &str, kind: &str, method: &str, initiator: Option<&str>) -> Option<crate::ubo::Decision> {
    if !rules::active() {
        return None;
    }
    let tab = tab_id(tab_key).unwrap_or(-1);
    rules::check(url, kind, method, initiator, tab)
}

fn kind_for(destination: &str, main_frame: bool, navigation: bool) -> &'static str {
    match destination {
        "document" if main_frame => "main_frame",
        "document" | "iframe" | "frame" if navigation || !main_frame => "sub_frame",
        "script" | "serviceworker" | "sharedworker" | "worker" | "audioworklet" | "paintworklet" => "script",
        "style" => "stylesheet",
        "image" => "image",
        "font" => "font",
        "audio" | "video" | "track" => "media",
        "object" | "embed" => "object",
        "report" => "csp_report",
        "none" | "" => "xmlhttprequest",
        _ => "other",
    }
}

fn header_pairs(headers: &servo::protocol_handler::HeaderMap) -> Vec<(String, String)> {
    headers.iter().map(|(name, value)| (name.as_str().to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned())).collect()
}

fn write_pairs(headers: &mut servo::protocol_handler::HeaderMap, pairs: &[(String, String)]) {
    headers.clear();
    for (name, value) in pairs {
        if let (Ok(name), Ok(value)) = (http::HeaderName::from_bytes(name.as_bytes()), http::HeaderValue::from_str(value)) {
            headers.append(name, value);
        }
    }
}

fn header_listeners(event: &str, url: &str, kind: &str, tab: i64) -> Vec<(String, Vec<usize>, bool, bool)> {
    let Some(runtime) = runtime() else {
        return Vec::new();
    };
    let state = runtime.state.lock().unwrap();
    let mut out = Vec::new();
    for (host, list) in &state.listeners {
        let same: Vec<&Listener> = list.iter().filter(|listener| listener.event == event).collect();
        let indices: Vec<usize> = same.iter().enumerate().filter(|(_, listener)| listener_matches(listener, event, url, kind, tab)).map(|(index, _)| index).collect();
        if indices.is_empty() {
            continue;
        }
        let blocking = indices.iter().any(|index| same[*index].blocking);
        let wants_headers = indices.iter().any(|index| same[*index].headers);
        if let Some(bg) = Runtime::contexts_of(&state, host, &[Kind::Background]).into_iter().next() {
            out.push((bg, indices, blocking, wants_headers));
        }
    }
    out
}

fn header_event(event: &str, field: &str, details: Value, headers: &[(String, String)], url: &str, kind: &str, tab: i64) -> Option<Vec<(String, String)>> {
    let targets = header_listeners(event, url, kind, tab);
    if targets.is_empty() {
        return None;
    }
    let runtime = runtime()?;
    let list: Vec<Value> = headers.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
    let mut waiting = Vec::new();
    {
        let mut state = runtime.state.lock().unwrap();
        for (ctx, indices, blocking, wants) in targets {
            let mut payload = details.clone();
            if wants || blocking {
                payload[field] = json!(list);
            }
            if blocking {
                waiting.push((ctx, indices, payload));
            } else {
                Runtime::push(&mut state, &ctx, json!({ "t": "wr", "n": event, "idx": indices, "d": payload }));
            }
        }
    }
    if waiting.is_empty() {
        return None;
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    let id = runtime.id();
    let (done, wait) = oneshot::channel();
    {
        let mut state = runtime.state.lock().unwrap();
        state.pending.insert(id, Pending { waiter: Waiter::Collect { left: waiting.len(), results: Vec::new(), done: Some(done) }, deadline: Instant::now() + Duration::from_millis(900) });
        for (ctx, indices, payload) in &waiting {
            Runtime::push(&mut state, ctx, json!({ "t": "wr", "id": id, "n": event, "idx": indices, "d": payload }));
        }
    }
    spawn(async move {
        let _ = sender.send(wait.await.unwrap_or(Value::Array(Vec::new())));
    });
    let results = receiver.recv_timeout(Duration::from_millis(1000)).ok()?;
    let mut changed = None;
    for result in results.as_array().into_iter().flatten() {
        if let Some(items) = result.get(field).and_then(Value::as_array) {
            changed = Some(items.iter().filter_map(|item| Some((item.get("name")?.as_str()?.to_string(), item.get("value").and_then(Value::as_str).unwrap_or_default().to_string()))).collect());
        }
    }
    changed
}

pub fn install_header_hooks() {
    if runtime().is_none() {
        return;
    }
    servo::protocol_handler::set_request_header_hook(Box::new(|info, headers| {
        if !blocking_active() {
            return;
        }
        let destination = format!("{:?}", info.destination).to_lowercase();
        let kind = kind_for(&destination, info.is_main_frame, info.is_navigation);
        let url = info.url.as_str().to_string();
        let tab = info.webview_id.and_then(|id| tab_id(&format!("s{id:?}"))).unwrap_or(-1);
        let method = info.method.as_str().to_string();
        let mut pairs = header_pairs(headers);
        let mut dirty = rules::request_headers(&url, kind, &method, info.initiator.as_deref(), tab, &mut pairs);
        let details = json!({ "url": url, "method": method, "type": kind, "tabId": tab, "frameId": 0, "parentFrameId": -1, "timeStamp": now_ms(), "initiator": info.initiator, "requestId": format!("h{}", rand::random::<u32>()) });
        if !info.is_preflight {
            if let Some(changed) = header_event("onBeforeSendHeaders", "requestHeaders", details.clone(), &pairs, &url, kind, tab) {
                pairs = changed;
                dirty = true;
            }
            let _ = header_event("onSendHeaders", "requestHeaders", details, &pairs, &url, kind, tab);
        }
        if dirty {
            write_pairs(headers, &pairs);
        }
    }));
    servo::protocol_handler::set_response_header_hook(Box::new(|info, headers| {
        if !blocking_active() {
            return;
        }
        let destination = format!("{:?}", info.destination).to_lowercase();
        let kind = kind_for(&destination, info.is_main_frame, info.is_navigation);
        let url = info.url.as_str().to_string();
        let tab = info.webview_id.and_then(|id| tab_id(&format!("s{id:?}"))).unwrap_or(-1);
        let method = info.method.as_str().to_string();
        let mut pairs = header_pairs(headers);
        let mut dirty = rules::response_headers(&url, kind, &method, info.initiator.as_deref(), tab, &mut pairs);
        let details = json!({ "url": url, "method": method, "type": kind, "tabId": tab, "frameId": 0, "parentFrameId": -1, "timeStamp": now_ms(), "initiator": info.initiator, "statusCode": info.status.unwrap_or(0), "statusLine": format!("HTTP/1.1 {}", info.status.unwrap_or(0)), "requestId": format!("h{}", rand::random::<u32>()) });
        if !info.is_preflight {
            if let Some(changed) = header_event("onHeadersReceived", "responseHeaders", details.clone(), &pairs, &url, kind, tab) {
                pairs = changed;
                dirty = true;
            }
            let _ = header_event("onResponseStarted", "responseHeaders", details.clone(), &pairs, &url, kind, tab);
            let _ = header_event("onCompleted", "responseHeaders", details, &pairs, &url, kind, tab);
        }
        if dirty {
            write_pairs(headers, &pairs);
        }
    }));
}

pub fn chromium_request_headers(tab_key: &str, url: &str, kind: &str, method: &str, initiator: Option<&str>, headers: &mut Vec<(String, String)>) -> bool {
    if !blocking_active() {
        return false;
    }
    let tab = tab_id(tab_key).unwrap_or(-1);
    let mut dirty = rules::request_headers(url, kind, method, initiator, tab, headers);
    let details = json!({ "url": url, "method": method, "type": kind, "tabId": tab, "frameId": 0, "parentFrameId": -1, "timeStamp": now_ms(), "initiator": initiator, "requestId": format!("c{}", rand::random::<u32>()) });
    if let Some(changed) = header_event("onBeforeSendHeaders", "requestHeaders", details, headers, url, kind, tab) {
        *headers = changed;
        dirty = true;
    }
    dirty
}

pub fn chromium_needs_response_rewrite(tab_key: &str, url: &str, kind: &str, method: &str) -> bool {
    if !blocking_active() {
        return false;
    }
    let tab = tab_id(tab_key).unwrap_or(-1);
    let mut probe = Vec::new();
    if rules::response_headers(url, kind, method, None, tab, &mut probe) {
        return true;
    }
    header_listeners("onHeadersReceived", url, kind, tab).iter().any(|(_, _, blocking, _)| *blocking)
}

pub fn chromium_response_headers(tab_key: &str, url: &str, kind: &str, method: &str, status: u16, headers: &mut Vec<(String, String)>) {
    let tab = tab_id(tab_key).unwrap_or(-1);
    rules::response_headers(url, kind, method, None, tab, headers);
    let details = json!({ "url": url, "method": method, "type": kind, "tabId": tab, "frameId": 0, "parentFrameId": -1, "timeStamp": now_ms(), "statusCode": status, "statusLine": format!("HTTP/1.1 {status}"), "requestId": format!("c{}", rand::random::<u32>()) });
    if let Some(changed) = header_event("onHeadersReceived", "responseHeaders", details, headers, url, kind, tab) {
        *headers = changed;
    }
}

pub fn blocking_active() -> bool {
    rules::active() || runtime().is_some_and(|runtime| runtime.exts.lock().unwrap().iter().any(|ext| ext.enabled && (ext.has_permission("webRequest") || ext.has_permission("webRequestBlocking"))))
}

pub fn take_requests() -> Vec<HostRequest> {
    runtime().map(|runtime| std::mem::take(&mut runtime.state.lock().unwrap().requests)).unwrap_or_default()
}

pub fn action(host: &str) -> ActionState {
    runtime().and_then(|runtime| runtime.state.lock().unwrap().actions.get(host).cloned()).unwrap_or_default()
}

pub fn menus() -> Vec<MenuItem> {
    runtime().map(|runtime| runtime.state.lock().unwrap().menus.clone()).unwrap_or_default()
}

pub fn background_url(host: &str) -> String {
    format!("{SCHEME}://{host}/__mimir/background.html")
}

pub fn ext_url(host: &str, path: &str) -> String {
    format!("{SCHEME}://{host}/{}", path.trim_start_matches('/'))
}

pub fn host_of_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix(SCHEME)?.strip_prefix("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty() && host != API_HOST).then(|| host.to_string())
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs_f64() * 1000.0).unwrap_or_default()
}

fn token() -> String {
    format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>())
}

fn origin_of(url: &str) -> String {
    if let Some(host) = host_of_url(url) {
        return format!("{SCHEME}://{host}");
    }
    url::Url::parse(url).map(|url| url.origin().ascii_serialization()).unwrap_or_default()
}

pub fn spawn(future: impl std::future::Future<Output = ()> + Send + 'static) {
    crate::ubo::spawn(future);
}

#[derive(Clone, Default)]
pub struct Caller {
    pub tab: Option<String>,
    pub frame: Option<String>,
    pub origin: Option<String>,
}

impl Runtime {
    fn id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst)
    }

    fn wake(&self) {
        if let Some(wake) = self.wake.lock().unwrap().clone() {
            wake();
        }
    }

    fn ext(&self, host: &str) -> Option<Ext> {
        self.exts.lock().unwrap().iter().find(|ext| ext.host == host).cloned()
    }

    fn added(&self, ext: Ext) {
        let host = ext.host.clone();
        let reason = {
            let mut exts = self.exts.lock().unwrap();
            let previous = exts.iter().position(|known| known.host == host);
            let reason = match previous {
                Some(index) => {
                    let old = exts.remove(index);
                    json!({ "reason": "update", "previousVersion": old.version })
                },
                None => json!({ "reason": "install" }),
            };
            exts.push(ext);
            let _ = registry::save(&self.data, &exts);
            rules::sync(&exts, &self.data.join("storage"));
            reason
        };
        let mut state = self.state.lock().unwrap();
        Self::drop_contexts(&mut state, &host);
        state.requests.push(HostRequest::StopBackground(host.clone()));
        state.requests.push(HostRequest::StartBackground(host.clone()));
        let path = self.data.join("storage").join(&host);
        let _ = std::fs::create_dir_all(&path);
        let _ = std::fs::write(path.join("install-reason.json"), reason.to_string());
        drop(state);
        self.wake();
    }

    fn drop_contexts(state: &mut State, host: &str) {
        let gone: Vec<String> = state.contexts.iter().filter(|(_, ctx)| ctx.ext == host).map(|(name, _)| name.clone()).collect();
        for name in gone {
            if let Some(ctx) = state.contexts.remove(&name) {
                ctx.notify.notify_waiters();
                ctx.notify.notify_one();
            }
        }
        state.bg_issued.remove(host);
        state.listeners.remove(host);
        state.offscreen.remove(host);
        state.ports.retain(|_, port| port.ext != host);
    }

    fn expire(&self) {
        let now = Instant::now();
        let (expired, closed_ports) = {
            let mut state = self.state.lock().unwrap();
            let ids: Vec<u64> = state.pending.iter().filter(|(_, pending)| pending.deadline <= now).map(|(id, _)| *id).collect();
            let gone: Vec<Pending> = ids.into_iter().filter_map(|id| state.pending.remove(&id)).collect();
            let stale: Vec<String> = state
                .contexts
                .iter()
                .filter(|(_, ctx)| ctx.kind != Kind::Background && now.duration_since(ctx.seen) > Duration::from_secs(60))
                .map(|(name, _)| name.clone())
                .collect();
            for name in &stale {
                state.contexts.remove(name);
            }
            let closed = Self::close_ports_of(&mut state, &stale);
            (gone, closed)
        };
        for pending in expired {
            Self::finish(pending.waiter, Value::Null);
        }
        if closed_ports {
            self.wake();
        }
    }

    fn close_ports_of(state: &mut State, names: &[String]) -> bool {
        if names.is_empty() {
            return false;
        }
        let mut touched = false;
        let ids: Vec<u64> = state.ports.keys().copied().collect();
        for id in ids {
            let Some(port) = state.ports.get_mut(&id) else {
                continue;
            };
            let before = port.ends.len();
            port.ends.retain(|(ctx, _)| !names.contains(ctx));
            if port.ends.len() == before {
                continue;
            }
            touched = true;
            let left: Vec<(String, String)> = port.ends.clone();
            state.ports.remove(&id);
            for (ctx, _) in left {
                Self::push(state, &ctx, json!({ "t": "portClose", "port": id }));
            }
        }
        touched
    }

    fn finish(waiter: Waiter, value: Value) {
        match waiter {
            Waiter::Value(sender) => drop(sender.send(value)),
            Waiter::Gather { done, .. } => {
                if let Some(done) = done {
                    let _ = done.send(json!({ "none": true }));
                }
            },
            Waiter::Collect { results, done, .. } => {
                if let Some(done) = done {
                    let _ = done.send(Value::Array(results));
                }
            },
        }
    }

    fn push(state: &mut State, ctx: &str, event: Value) {
        if let Some(target) = state.contexts.get_mut(ctx) {
            target.queue.push(event);
            target.notify.notify_one();
        }
    }

    fn contexts_of(state: &State, host: &str, kinds: &[Kind]) -> Vec<String> {
        state.contexts.iter().filter(|(_, ctx)| ctx.ext == host && kinds.contains(&ctx.kind)).map(|(name, _)| name.clone()).collect()
    }

    fn fire(&self, host: &str, name: &str, args: Value, kinds: &[Kind]) {
        let mut state = self.state.lock().unwrap();
        for ctx in Self::contexts_of(&state, host, kinds) {
            Self::push(&mut state, &ctx, json!({ "t": "ev", "n": name, "a": args }));
        }
    }

    fn fire_all(&self, name: &str, args: Value) {
        let hosts: Vec<String> = self.exts.lock().unwrap().iter().filter(|ext| ext.enabled).map(|ext| ext.host.clone()).collect();
        for host in hosts {
            self.fire(&host, name, args.clone(), &[Kind::Background, Kind::Page]);
        }
    }

    fn resolve(&self, id: u64, value: Value, handled: bool) {
        let finished = {
            let mut state = self.state.lock().unwrap();
            let Some(pending) = state.pending.get_mut(&id) else {
                return;
            };
            match &mut pending.waiter {
                Waiter::Gather { left, done } => {
                    if handled {
                        if let Some(done) = done.take() {
                            let _ = done.send(json!({ "r": value }));
                        }
                        state.pending.remove(&id);
                        None
                    } else {
                        *left = left.saturating_sub(1);
                        if *left == 0 { state.pending.remove(&id) } else { None }
                    }
                },
                Waiter::Collect { left, results, .. } => {
                    results.push(value.clone());
                    *left = left.saturating_sub(1);
                    if *left == 0 { state.pending.remove(&id) } else { None }
                },
                Waiter::Value(_) => state.pending.remove(&id),
            }
        };
        if let Some(pending) = finished {
            match pending.waiter {
                Waiter::Value(sender) => drop(sender.send(value)),
                other => Self::finish(other, Value::Null),
            }
        }
    }

    fn tab_json(info: &TabInfo, active: bool, index: usize) -> Value {
        json!({
            "id": info.id, "index": index, "windowId": 1, "active": active, "highlighted": active, "selected": active,
            "url": info.url, "pendingUrl": Value::Null, "title": info.title, "favIconUrl": info.favicon,
            "status": if info.loading { "loading" } else { "complete" },
            "incognito": false, "discarded": false, "autoDiscardable": true, "pinned": false, "audible": false,
            "mutedInfo": { "muted": false }, "groupId": -1, "width": 1280, "height": 800, "lastAccessed": now_ms(),
            "cookieStoreId": info.container.clone().unwrap_or_else(|| crate::containers::DEFAULT_STORE.to_string()),
        })
    }

    fn tabs_sorted(state: &State) -> Vec<(String, TabInfo)> {
        let mut tabs: Vec<(String, TabInfo)> = state.tabs.iter().map(|(key, info)| (key.clone(), info.clone())).collect();
        tabs.sort_by_key(|(_, info)| info.id);
        tabs
    }

    fn tab_value(state: &State, id: i64) -> Option<Value> {
        let tabs = Self::tabs_sorted(state);
        let (index, (key, info)) = tabs.iter().enumerate().find(|(_, (_, info))| info.id == id)?;
        Some(Self::tab_json(info, state.active.as_deref() == Some(key.as_str()), index))
    }

    fn tab_key_of(state: &State, id: i64) -> Option<String> {
        state.tabs.iter().find(|(_, info)| info.id == id).map(|(key, _)| key.clone())
    }

    fn sender_of(state: &State, ctx: &Ctx, ext: &Ext) -> Value {
        let mut sender = json!({ "id": ext.id, "url": ctx.url, "origin": origin_of(&ctx.url) });
        if ctx.kind == Kind::Content {
            sender["frameId"] = json!(ctx.frame);
            sender["documentLifecycle"] = json!("active");
            if let Some(tab) = Self::tab_value(state, ctx.tab) {
                sender["tab"] = tab;
            }
        } else if ctx.tab > 0 {
            if let Some(tab) = Self::tab_value(state, ctx.tab) {
                sender["tab"] = tab;
                sender["frameId"] = json!(0);
            }
        }
        sender
    }

    fn register_context(&self, host: &str, kind: Kind, tab: i64, frame: i64, url: &str) -> String {
        self.register_shared(host, kind, tab, frame, url, Arc::new(Notify::new()))
    }

    fn register_shared(&self, host: &str, kind: Kind, tab: i64, frame: i64, url: &str, notify: Arc<Notify>) -> String {
        let name = token();
        let mut state = self.state.lock().unwrap();
        state.contexts.insert(name.clone(), Ctx { ext: host.to_string(), kind, tab, frame, url: url.to_string(), queue: Vec::new(), notify, seen: Instant::now() });
        name
    }

    pub async fn poll_many(self: &Arc<Self>, names: &[String]) -> Option<Value> {
        let collect = |state: &mut State| -> Vec<Value> {
            let mut out = Vec::new();
            for name in names {
                if let Some(target) = state.contexts.get_mut(name) {
                    target.seen = Instant::now();
                    if !target.queue.is_empty() {
                        out.push(json!({ "c": name, "e": std::mem::take(&mut target.queue) }));
                    }
                }
            }
            out
        };
        let notify = {
            let mut state = self.state.lock().unwrap();
            let first = names.iter().find_map(|name| state.contexts.get(name).map(|ctx| ctx.notify.clone()))?;
            let ready = collect(&mut state);
            if !ready.is_empty() {
                return Some(Value::Array(ready));
            }
            first
        };
        let _ = tokio::time::timeout(Duration::from_secs(20), notify.notified()).await;
        let mut state = self.state.lock().unwrap();
        if !names.iter().any(|name| state.contexts.contains_key(name)) {
            return None;
        }
        Some(Value::Array(collect(&mut state)))
    }

    pub fn ext_for_war(&self, host: &str, path: &str) -> bool {
        self.ext(host).is_some_and(|ext| ext.enabled && ext.web_accessible(path))
    }

    pub fn may_proxy(&self, host: &str, url: &str) -> bool {
        self.ext(host).is_some_and(|ext| ext.enabled && api::matches_any(&ext.host_patterns(), url))
    }

    pub fn issue_background(&self, host: &str) -> Option<String> {
        {
            let mut state = self.state.lock().unwrap();
            if !state.bg_issued.insert(host.to_string()) {
                return None;
            }
        }
        let ext = self.ext(host).filter(|ext| ext.enabled)?;
        Some(self.register_context(&ext.host, Kind::Background, -1, 0, &background_url(&ext.host)))
    }

    pub fn issue_page(&self, host: &str, caller: &Caller, url: &str) -> Option<String> {
        let ext = self.ext(host).filter(|ext| ext.enabled)?;
        if caller.origin.as_deref().is_some_and(|origin| origin != format!("{SCHEME}://{host}")) {
            return None;
        }
        let tab = {
            let state = self.state.lock().unwrap();
            caller.tab.as_ref().and_then(|key| state.tabs.get(key)).map(|info| info.id).unwrap_or(-1)
        };
        Some(self.register_context(&ext.host, Kind::Page, tab, 0, url))
    }

    pub fn api_config(&self, host: &str, ctx: &str, kind: Kind) -> Option<Value> {
        let ext = self.ext(host)?;
        let reason = std::fs::read_to_string(self.data.join("storage").join(host).join("install-reason.json")).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
        if kind == Kind::Background && reason.is_some() {
            let _ = std::fs::remove_file(self.data.join("storage").join(host).join("install-reason.json"));
        }
        Some(json!({
            "id": ext.id,
            "host": ext.host,
            "ctx": ctx,
            "kind": match kind { Kind::Background => "bg", Kind::Page => "page", Kind::Content => "content" },
            "firefox": ext.firefox,
            "manifest": ext.manifest,
            "messages": ext.messages(),
            "lang": ext.ui_lang(),
            "installed": if kind == Kind::Background { reason.unwrap_or(Value::Null) } else { Value::Null },
            "worker": ext.manifest.pointer("/background/service_worker").is_some(),
        }))
    }

    pub async fn poll(self: &Arc<Self>, host: &str, ctx: &str) -> Option<Value> {
        let notify = {
            let mut state = self.state.lock().unwrap();
            let target = state.contexts.get_mut(ctx).filter(|target| target.ext == host)?;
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

    pub async fn call(self: &Arc<Self>, host: &str, ctx: &str, method: &str, args: Value, caller: Caller) -> Value {
        if method == "hello" && host == API_HOST {
            return self.hello(args, caller);
        }
        if host == API_HOST && method.starts_with("autofill.") {
            return crate::autofill::call(method, &args, &caller).await;
        }
        let (kind, ext) = {
            let mut state = self.state.lock().unwrap();
            let Some(info) = state.contexts.get_mut(ctx) else {
                return json!({ "e": "This extension context is no longer valid." });
            };
            if host != API_HOST && info.ext != host {
                return json!({ "e": "This extension context is no longer valid." });
            }
            info.seen = Instant::now();
            (info.kind, info.ext.clone())
        };
        let Some(ext) = self.ext(&ext).filter(|ext| ext.enabled) else {
            return json!({ "e": "The extension is turned off." });
        };
        if std::env::var_os("MIMIR_EXT_LOG").is_some() {
            eprintln!("mimir extension {} {method} {}", ext.name, args.to_string().chars().take(160).collect::<String>());
        }
        match crate::extensions::api::call(self, &ext, ctx, kind, method, &args).await {
            Ok(value) => json!({ "r": value }),
            Err(message) => json!({ "e": message }),
        }
    }

    fn hello(self: &Arc<Self>, args: Value, caller: Caller) -> Value {
        let url = args.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
        let top = args.get("top").and_then(Value::as_bool).unwrap_or(false);
        let started = args.get("started").and_then(Value::as_bool).unwrap_or(true);
        let frame_key = format!("{}|{}|{}", caller.tab.clone().unwrap_or_default(), caller.frame.clone().unwrap_or_default(), url);
        let exts: Vec<Ext> = self.exts.lock().unwrap().iter().filter(|ext| ext.enabled).cloned().collect();
        if exts.is_empty() {
            return json!({ "ok": false });
        }
        let (tab, frame) = {
            let mut state = self.state.lock().unwrap();
            if caller.frame.is_some() && !state.greeted.insert(frame_key) {
                return json!({ "ok": false });
            }
            if state.greeted.len() > 4096 {
                state.greeted.clear();
            }
            let Some(tab) = caller.tab.as_ref().and_then(|key| state.tabs.get(key)).map(|info| info.id) else {
                return json!({ "ok": false });
            };
            let frame = if top {
                state.frames.retain(|(owner, _), _| *owner != tab);
                0
            } else {
                let key = (tab, caller.frame.clone().unwrap_or_default());
                match state.frames.get(&key) {
                    Some((id, _)) => *id,
                    None => {
                        let id = state.next_frame;
                        state.next_frame += 1;
                        id
                    },
                }
            };
            state.frames.insert((tab, caller.frame.clone().unwrap_or_default()), (frame, url.clone()));
            (tab, frame)
        };
        let mut list = Vec::new();
        let notify = Arc::new(Notify::new());
        for ext in &exts {
            let registered = self.state.lock().unwrap().registered.get(&ext.host).cloned().unwrap_or_default();
            let scripts = ext.content_scripts_for(&url, top, &registered);
            let scriptable = ext.has_permission("activeTab") || !registered.is_empty() || api::matches_any(&ext.host_patterns(), &url);
            if scripts.is_empty() && !scriptable {
                continue;
            }
            let ctx = self.register_shared(&ext.host, Kind::Content, tab, frame, &url, notify.clone());
            let Some(mut config) = self.api_config(&ext.host, &ctx, Kind::Content) else {
                continue;
            };
            config["frameId"] = json!(frame);
            config["tabId"] = json!(tab);
            list.push(json!({ "config": config, "scripts": scripts }));
        }
        let _ = started;
        let details = json!({ "tabId": tab, "frameId": frame, "parentFrameId": if frame == 0 { -1 } else { 0 }, "url": url, "timeStamp": now_ms(), "transitionType": "link", "transitionQualifiers": [], "documentLifecycle": "active", "frameType": if frame == 0 { "outermost_frame" } else { "sub_frame" } });
        self.fire_all("webNavigation.onCommitted", json!([details]));
        if list.is_empty() {
            return json!({ "ok": false });
        }
        json!({ "ok": true, "list": list })
    }

    pub fn file(&self, host: &str, path: &str, caller: &Caller) -> Option<(Vec<u8>, &'static str)> {
        let ext = self.ext(host)?;
        let path = path.trim_start_matches('/');
        let path = percent_decode(path);
        if path.split('/').any(|part| part == ".." || part.starts_with('.') && part.len() > 1 && part != ".well-known") {
            return None;
        }
        let path = if let Some(name) = path.strip_prefix("__mimir/") {
            if let Some(found) = self.generated(&ext, name, caller) {
                return Some(found);
            }
            if matches!(name, "background.html" | "bg-api.js" | "page-api.js") {
                return None;
            }
            name.to_string()
        } else {
            path
        };
        let full = ext.dir.join(&path);
        if !full.starts_with(&ext.dir) {
            return None;
        }
        let bytes = std::fs::read(&full).ok()?;
        let mime = crate::ubo::mime_for(&full);
        if mime.starts_with("text/html") {
            let text = String::from_utf8_lossy(&bytes);
            return Some((inject_api(&text).into_bytes(), mime));
        }
        Some((bytes, mime))
    }

    fn generated(&self, ext: &Ext, name: &str, caller: &Caller) -> Option<(Vec<u8>, &'static str)> {
        match name {
            "background.html" => {
                let mut html = String::from("<!doctype html>\n<html><head><meta charset=\"utf-8\">\n<script src=\"/__mimir/bg-api.js\"></script>\n");
                if let Some(page) = ext.manifest.pointer("/background/page").and_then(Value::as_str) {
                    let text = std::fs::read_to_string(ext.dir.join(page.trim_start_matches('/'))).ok()?;
                    let base = format!("<base href=\"/{}\">", page.trim_start_matches('/'));
                    return Some((text.replacen("<head>", &format!("<head>{base}<script src=\"/__mimir/bg-api.js\"></script>"), 1).into_bytes(), "text/html; charset=utf-8"));
                }
                if let Some(worker) = ext.manifest.pointer("/background/service_worker").and_then(Value::as_str) {
                    let module = ext.manifest.pointer("/background/type").and_then(Value::as_str) == Some("module");
                    html.push_str(&format!("<script src=\"/{}\"{}></script>\n", worker.trim_start_matches('/'), if module { " type=\"module\"" } else { "" }));
                } else {
                    let module = ext.manifest.pointer("/background/type").and_then(Value::as_str) == Some("module");
                    for script in ext.manifest.pointer("/background/scripts").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        html.push_str(&format!("<script src=\"/{}\"{}></script>\n", script.trim_start_matches('/'), if module { " type=\"module\"" } else { "" }));
                    }
                }
                html.push_str("</head><body></body></html>\n");
                Some((html.into_bytes(), "text/html; charset=utf-8"))
            },
            "bg-api.js" => {
                let ctx = self.issue_background(&ext.host)?;
                let config = self.api_config(&ext.host, &ctx, Kind::Background)?;
                Some((api_script(&config).into_bytes(), "text/javascript"))
            },
            "page-api.js" => {
                let ctx = self.issue_page(&ext.host, caller, &caller_url(caller, ext))?;
                let config = self.api_config(&ext.host, &ctx, Kind::Page)?;
                Some((api_script(&config).into_bytes(), "text/javascript"))
            },
            _ => None,
        }
    }
}

fn caller_url(caller: &Caller, ext: &Ext) -> String {
    caller.origin.clone().unwrap_or_else(|| format!("{SCHEME}://{}/", ext.host))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Some(byte) = text.get(index + 1..index + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn inject_api(html: &str) -> String {
    let tag = "<script src=\"/__mimir/page-api.js\"></script>";
    let lower = html.to_ascii_lowercase();
    if let Some(at) = lower.find("<head") {
        if let Some(end) = lower[at..].find('>') {
            let split = at + end + 1;
            return format!("{}{tag}{}", &html[..split], &html[split..]);
        }
    }
    if let Some(at) = lower.find("<html") {
        if let Some(end) = lower[at..].find('>') {
            let split = at + end + 1;
            return format!("{}<head>{tag}</head>{}", &html[..split], &html[split..]);
        }
    }
    format!("{tag}{html}")
}

pub fn api_script(config: &Value) -> String {
    format!("{}\n({});\n", include_str!("api.js"), config)
}

pub fn loader_script() -> String {
    format!("{}\n", include_str!("loader.js").replace("__MIMIR_API__", &format!("({})", include_str!("api.js").trim().trim_end_matches(';'))))
}

pub fn tab_opened(key: &str) {
    tab_opened_in(key, None);
}

pub fn tab_opened_in(key: &str, container: Option<String>) {
    let Some(runtime) = runtime() else {
        return;
    };
    let tab = {
        let mut state = runtime.state.lock().unwrap();
        if state.tabs.contains_key(key) {
            return;
        }
        let id = state.next_tab;
        state.next_tab += 1;
        let info = TabInfo { id, container, ..TabInfo::default() };
        state.tabs.insert(key.to_string(), info.clone());
        let index = state.tabs.len().saturating_sub(1);
        Runtime::tab_json(&info, false, index)
    };
    runtime.fire_all("tabs.onCreated", json!([tab]));
}

pub fn tab_closed(key: &str) {
    let Some(runtime) = runtime() else {
        return;
    };
    let removed = {
        let mut state = runtime.state.lock().unwrap();
        let removed = state.tabs.remove(key);
        if let Some(info) = &removed {
            let id = info.id;
            state.frames.retain(|(owner, _), _| *owner != id);
            let gone: Vec<String> = state.contexts.iter().filter(|(_, ctx)| ctx.kind == Kind::Content && ctx.tab == id).map(|(name, _)| name.clone()).collect();
            for name in &gone {
                state.contexts.remove(name);
            }
            Runtime::close_ports_of(&mut state, &gone);
            for action in state.actions.values_mut() {
                action.badge.remove(&id);
                action.title.remove(&id);
                action.popup.remove(&id);
                action.icon.remove(&id);
                action.disabled.remove(&id);
            }
        }
        removed
    };
    if let Some(info) = removed {
        runtime.fire_all("tabs.onRemoved", json!([info.id, { "windowId": 1, "isWindowClosing": false }]));
    }
}

pub fn tab_activated(key: &str) {
    let Some(runtime) = runtime() else {
        return;
    };
    let id = {
        let mut state = runtime.state.lock().unwrap();
        if state.active.as_deref() == Some(key) {
            return;
        }
        let Some(id) = state.tabs.get(key).map(|info| info.id) else {
            return;
        };
        state.active = Some(key.to_string());
        id
    };
    runtime.fire_all("tabs.onActivated", json!([{ "tabId": id, "windowId": 1 }]));
}

pub fn tab_updated(key: &str, url: Option<&str>, title: Option<&str>, loading: Option<bool>) {
    let Some(runtime) = runtime() else {
        return;
    };
    let (id, change, tab, navigated) = {
        let mut state = runtime.state.lock().unwrap();
        let active = state.active.clone();
        let Some(info) = state.tabs.get_mut(key) else {
            return;
        };
        let mut change = serde_json::Map::new();
        let mut navigated = None;
        if let Some(url) = url.filter(|url| *url != info.url) {
            info.url = url.to_string();
            change.insert("url".into(), json!(url));
            navigated = Some(url.to_string());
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
        let id = info.id;
        let snapshot = info.clone();
        let index = Runtime::tabs_sorted(&state).iter().position(|(_, known)| known.id == id).unwrap_or(0);
        (id, change, Runtime::tab_json(&snapshot, active.as_deref() == Some(key), index), navigated)
    };
    if let Some(url) = navigated {
        let details = json!({ "tabId": id, "frameId": 0, "parentFrameId": -1, "url": url, "timeStamp": now_ms(), "documentLifecycle": "active", "frameType": "outermost_frame" });
        runtime.fire_all("webNavigation.onBeforeNavigate", json!([details]));
    }
    if change.get("status").and_then(Value::as_str) == Some("complete") {
        let url = tab.get("url").cloned().unwrap_or(Value::Null);
        let details = json!({ "tabId": id, "frameId": 0, "parentFrameId": -1, "url": url, "timeStamp": now_ms(), "documentLifecycle": "active", "frameType": "outermost_frame" });
        runtime.fire_all("webNavigation.onDOMContentLoaded", json!([details.clone()]));
        runtime.fire_all("webNavigation.onCompleted", json!([details]));
    }
    runtime.fire_all("tabs.onUpdated", json!([id, Value::Object(change), tab]));
}

pub fn tab_container(key: &str, container: Option<String>) {
    if let Some(runtime) = runtime() {
        if let Some(info) = runtime.state.lock().unwrap().tabs.get_mut(key) {
            info.container = container;
        }
    }
}

pub fn identities_changed(name: &str, container: &crate::containers::Container) {
    if let Some(runtime) = runtime() {
        runtime.fire_all(&format!("contextualIdentities.{name}"), json!([{ "contextualIdentity": crate::containers::identity_json(container) }]));
    }
}

pub fn tab_id(key: &str) -> Option<i64> {
    let runtime = runtime()?;
    let state = runtime.state.lock().unwrap();
    state.tabs.get(key).map(|info| info.id)
}

pub fn tab_key(id: i64) -> Option<String> {
    let runtime = runtime()?;
    let state = runtime.state.lock().unwrap();
    Runtime::tab_key_of(&state, id)
}

pub fn action_clicked(host: &str, tab_key: Option<&str>) {
    let Some(runtime) = runtime() else {
        return;
    };
    let tab = {
        let state = runtime.state.lock().unwrap();
        tab_key.and_then(|key| state.tabs.get(key)).map(|info| info.id).and_then(|id| Runtime::tab_value(&state, id))
    };
    let tab = tab.unwrap_or(Value::Null);
    for name in ["action.onClicked", "browserAction.onClicked", "pageAction.onClicked"] {
        runtime.fire(host, name, json!([tab.clone(), {}]), &[Kind::Background, Kind::Page]);
    }
}

pub fn menu_clicked(host: &str, item: &str, info: Value, tab_key: Option<&str>) {
    let Some(runtime) = runtime() else {
        return;
    };
    let tab = {
        let state = runtime.state.lock().unwrap();
        tab_key.and_then(|key| state.tabs.get(key)).map(|info| info.id).and_then(|id| Runtime::tab_value(&state, id))
    };
    let mut info = info;
    info["menuItemId"] = json!(item);
    {
        let mut state = runtime.state.lock().unwrap();
        let kind = state.menus.iter().find(|menu| menu.ext == host && menu.id == item).map(|menu| (menu.kind.clone(), menu.parent.clone()));
        if let Some((kind, parent)) = kind {
            if kind == "checkbox" {
                if let Some(menu) = state.menus.iter_mut().find(|menu| menu.ext == host && menu.id == item) {
                    menu.checked = !menu.checked;
                }
            } else if kind == "radio" {
                for menu in state.menus.iter_mut().filter(|menu| menu.ext == host && menu.parent == parent && menu.kind == "radio") {
                    menu.checked = menu.id == item;
                }
            }
        }
    }
    for name in ["contextMenus.onClicked", "menus.onClicked"] {
        runtime.fire(host, name, json!([info.clone(), tab.clone().unwrap_or(Value::Null)]), &[Kind::Background, Kind::Page]);
    }
}

pub fn command(host: &str, name: &str, tab_key: Option<&str>) {
    let Some(runtime) = runtime() else {
        return;
    };
    let tab = {
        let state = runtime.state.lock().unwrap();
        tab_key.and_then(|key| state.tabs.get(key)).map(|info| info.id).and_then(|id| Runtime::tab_value(&state, id))
    };
    runtime.fire(host, "commands.onCommand", json!([name, tab.unwrap_or(Value::Null)]), &[Kind::Background, Kind::Page]);
}

pub fn notification_clicked(host: &str, id: &str) {
    if let Some(runtime) = runtime() {
        runtime.fire(host, "notifications.onClicked", json!([id]), &[Kind::Background, Kind::Page]);
    }
}

pub fn shutdown() {
    let Some(runtime) = runtime() else {
        return;
    };
    let pending: Vec<Pending> = {
        let mut state = runtime.state.lock().unwrap();
        for (_, ctx) in state.contexts.drain() {
            ctx.notify.notify_waiters();
            ctx.notify.notify_one();
        }
        state.bg_issued.clear();
        state.pending.drain().map(|(_, pending)| pending).collect()
    };
    for pending in pending {
        Runtime::finish(pending.waiter, Value::Null);
    }
}

pub mod api;
