// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::{Ext, HostRequest, Kind, MenuItem, Pending, Port, Runtime, Waiter, storage};

pub fn matches_pattern(pattern: &str, url: &str) -> bool {
    webext::matchpattern::MatchPattern::parse(pattern).is_ok_and(|parsed| parsed.matches_str(url))
}

pub fn matches_any(patterns: &[String], url: &str) -> bool {
    patterns.iter().any(|pattern| matches_pattern(pattern, url))
}

pub fn glob(pattern: &str, text: &str) -> bool {
    webext::matchpattern::glob_match(pattern, text)
}

fn arg(args: &Value, index: usize) -> Value {
    args.get(index).cloned().unwrap_or(Value::Null)
}

fn tab_allowed(ext: &Ext, url: &str) -> bool {
    matches_any(&ext.host_patterns(), url) || ext.has_permission("activeTab") || ext.has_permission("tabs")
}

impl Runtime {
    fn storage_changed(&self, host: &str, area: &str, changes: Value) {
        if changes.as_object().is_none_or(|items| items.is_empty()) {
            return;
        }
        let mut state = self.state.lock().unwrap();
        let targets: Vec<String> = state.contexts.iter().filter(|(_, ctx)| ctx.ext == host).map(|(name, _)| name.clone()).collect();
        for ctx in targets {
            Self::push(&mut state, &ctx, json!({ "t": "storage", "area": area, "changes": changes }));
        }
    }

    async fn gather(self: &Arc<Self>, targets: Vec<String>, event: impl Fn(u64) -> Value, timeout: Duration) -> Value {
        if targets.is_empty() {
            return json!({ "none": true });
        }
        let id = self.id();
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self.state.lock().unwrap();
            state.pending.insert(id, Pending { waiter: Waiter::Gather { left: targets.len(), done: Some(sender) }, deadline: Instant::now() + timeout });
            for target in &targets {
                Self::push(&mut state, target, event(id));
            }
        }
        receiver.await.unwrap_or(json!({ "none": true }))
    }

    async fn collect(self: &Arc<Self>, targets: Vec<String>, event: impl Fn(u64) -> Value, timeout: Duration) -> Value {
        if targets.is_empty() {
            return Value::Array(Vec::new());
        }
        let id = self.id();
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self.state.lock().unwrap();
            state.pending.insert(id, Pending { waiter: Waiter::Collect { left: targets.len(), results: Vec::new(), done: Some(sender) }, deadline: Instant::now() + timeout });
            for target in &targets {
                Self::push(&mut state, target, event(id));
            }
        }
        receiver.await.unwrap_or(Value::Array(Vec::new()))
    }

    fn frame_targets(&self, host: &str, tab: i64, frame: Option<i64>, all: bool) -> Vec<String> {
        let state = self.state.lock().unwrap();
        state
            .contexts
            .iter()
            .filter(|(_, ctx)| ctx.ext == host && ctx.kind == Kind::Content && ctx.tab == tab && (all || ctx.frame == frame.unwrap_or(0)))
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn request(&self, request: HostRequest) {
        self.state.lock().unwrap().requests.push(request);
        self.wake();
    }

    fn resolve_url(ext: &Ext, url: &str) -> String {
        if url.is_empty() {
            return "about:blank".into();
        }
        if url.contains("://") || url.starts_with("about:") || url.starts_with("data:") || url.starts_with("javascript:") {
            return url.to_string();
        }
        super::ext_url(&ext.host, url)
    }
}

fn query_matches(query: &Value, tab: &Value, ext: &Ext) -> bool {
    let bool_field = |name: &str| query.get(name).and_then(Value::as_bool);
    for name in ["active", "highlighted", "pinned", "audible", "discarded", "muted"] {
        if let Some(wanted) = bool_field(name) {
            let have = match name {
                "muted" => tab.pointer("/mutedInfo/muted").and_then(Value::as_bool).unwrap_or(false),
                _ => tab.get(name).and_then(Value::as_bool).unwrap_or(false),
            };
            if have != wanted {
                return false;
            }
        }
    }
    if let Some(status) = query.get("status").and_then(Value::as_str) {
        if tab.get("status").and_then(Value::as_str) != Some(status) {
            return false;
        }
    }
    if let Some(index) = query.get("index").and_then(Value::as_i64) {
        if tab.get("index").and_then(Value::as_i64) != Some(index) {
            return false;
        }
    }
    let url = tab.get("url").and_then(Value::as_str).unwrap_or_default();
    let patterns: Vec<String> = match query.get("url") {
        Some(Value::String(pattern)) => vec![pattern.clone()],
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    };
    if !patterns.is_empty() && !matches_any(&patterns, url) {
        return false;
    }
    if let Some(store) = query.get("cookieStoreId").and_then(Value::as_str) {
        if tab.get("cookieStoreId").and_then(Value::as_str) != Some(store) {
            return false;
        }
    }
    if let Some(title) = query.get("title").and_then(Value::as_str) {
        if !glob(title, tab.get("title").and_then(Value::as_str).unwrap_or_default()) {
            return false;
        }
    }
    let _ = ext;
    true
}

fn redact(tab: Value, ext: &Ext) -> Value {
    let url = tab.get("url").and_then(Value::as_str).unwrap_or_default().to_string();
    let active = tab.get("active").and_then(Value::as_bool).unwrap_or(false);
    if ext.has_permission("tabs") || matches_any(&ext.host_patterns(), &url) || (active && ext.has_permission("activeTab")) {
        return tab;
    }
    let mut tab = tab;
    if let Some(map) = tab.as_object_mut() {
        map.remove("url");
        map.remove("title");
        map.remove("favIconUrl");
        map.remove("pendingUrl");
    }
    tab
}

fn script_code(ext: &Ext, details: &Value) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    if let Some(code) = details.get("code").and_then(Value::as_str) {
        out.push(json!({ "code": code }));
    }
    let files: Vec<String> = match details.get("files").or_else(|| details.get("file")) {
        Some(Value::String(file)) => vec![file.clone()],
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    };
    for file in files {
        let code = std::fs::read_to_string(ext.dir.join(file.trim_start_matches('/'))).map_err(|_| format!("Could not load file: '{file}'."))?;
        out.push(json!({ "code": code, "file": file }));
    }
    if let Some(func) = details.get("func").and_then(Value::as_str) {
        out.push(json!({ "func": func, "args": details.get("args").cloned().unwrap_or(json!([])) }));
    }
    Ok(out)
}

pub async fn call(runtime: &Arc<Runtime>, ext: &Ext, ctx: &str, kind: Kind, method: &str, args: &Value) -> Result<Value, String> {
    let host = ext.host.as_str();
    match method {
        "storage" => {
            let area = arg(args, 0).as_str().unwrap_or("local").to_string();
            let op = arg(args, 1).as_str().unwrap_or("get").to_string();
            let value = arg(args, 2);
            if area == "managed" {
                return Ok(if op == "get" { json!({}) } else { Value::Null });
            }
            if area == "session" {
                let (result, changes) = {
                    let mut state = runtime.state.lock().unwrap();
                    let map = state.session.entry(host.to_string()).or_default();
                    match op.as_str() {
                        "get" => (storage::get(map, &value), Value::Null),
                        "keys" => (Value::Array(map.keys().map(|key| json!(key)).collect()), Value::Null),
                        "bytes" => (json!(storage::bytes(map, &value)), Value::Null),
                        "set" => (Value::Null, storage::set(map, &value)),
                        "remove" => (Value::Null, storage::remove(map, &value)),
                        "clear" => (Value::Null, storage::clear(map)),
                        _ => (Value::Null, Value::Null),
                    }
                };
                runtime.storage_changed(host, &area, changes);
                return Ok(result);
            }
            let area = if area == "sync" { "sync" } else { "local" };
            let (result, changes) = storage::disk(&runtime.data, host, area, &op, &value)?;
            runtime.storage_changed(host, area, changes);
            Ok(result)
        },
        "webRequest.listen" => {
            let event = arg(args, 0).as_str().unwrap_or_default().to_string();
            let filter = arg(args, 1);
            let extra: Vec<String> = arg(args, 2).as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            let strings = |key: &str| -> Vec<String> { filter.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() };
            let blocking = extra.iter().any(|item| item == "blocking") && (ext.has_permission("webRequestBlocking") || ext.firefox);
            let headers = extra.iter().any(|item| item == "requestHeaders" || item == "responseHeaders");
            let listener = super::Listener { event, urls: strings("urls"), types: strings("types"), tab: filter.get("tabId").and_then(Value::as_i64), blocking, headers, removed: false };
            if kind == Kind::Background {
                runtime.state.lock().unwrap().listeners.entry(host.to_string()).or_default().push(listener);
            }
            Ok(Value::Null)
        },
        "webRequest.unlisten" => {
            let event = arg(args, 0).as_str().unwrap_or_default().to_string();
            let index = arg(args, 1).as_u64().unwrap_or(u64::MAX) as usize;
            let mut state = runtime.state.lock().unwrap();
            if let Some(list) = state.listeners.get_mut(host) {
                if let Some(listener) = list.iter_mut().filter(|listener| listener.event == event).nth(index) {
                    listener.removed = true;
                }
            }
            Ok(Value::Null)
        },
        "side.set" => {
            let options = arg(args, 0);
            let mut state = runtime.state.lock().unwrap();
            let side = state.side.entry(host.to_string()).or_insert_with(|| super::SidePanel { enabled: true, ..Default::default() });
            if let Some(path) = options.get("path").and_then(Value::as_str) {
                match options.get("tabId").and_then(Value::as_i64) {
                    Some(tab) => drop(side.tab_paths.insert(tab, path.to_string())),
                    None => side.path = Some(path.to_string()),
                }
            }
            if let Some(path) = options.get("panel").and_then(Value::as_str) {
                side.path = Some(path.to_string());
            }
            if let Some(enabled) = options.get("enabled").and_then(Value::as_bool) {
                side.enabled = enabled;
            }
            if let Some(open) = options.get("openPanelOnActionClick").and_then(Value::as_bool) {
                side.open_on_click = open;
            }
            Ok(Value::Null)
        },
        "side.get" => {
            let tab = arg(args, 0).get("tabId").and_then(Value::as_i64);
            let enabled = runtime.state.lock().unwrap().side.get(host).is_none_or(|side| side.enabled);
            let path = super::side_panel_url(host, tab).map(|url| url.trim_start_matches(&format!("{}://{host}/", super::SCHEME)).to_string());
            let open = super::opens_side_panel_on_click(host);
            Ok(json!({ "path": path, "enabled": enabled, "openPanelOnActionClick": open, "panel": super::side_panel_url(host, tab) }))
        },
        "side.open" => {
            super::open_side_panel(host);
            Ok(Value::Null)
        },
        "offscreen.create" => {
            let options = arg(args, 0);
            let url = options.get("url").and_then(Value::as_str).ok_or("A URL is required.")?;
            let url = Runtime::resolve_url(ext, url);
            {
                let mut state = runtime.state.lock().unwrap();
                if state.offscreen.contains_key(host) {
                    return Err("Only a single offscreen document may be created.".into());
                }
                state.offscreen.insert(host.to_string(), url.clone());
                state.requests.push(HostRequest::StartOffscreen(host.to_string(), url));
            }
            runtime.wake();
            tokio::time::sleep(Duration::from_millis(400)).await;
            Ok(Value::Null)
        },
        "offscreen.close" => {
            let mut state = runtime.state.lock().unwrap();
            if state.offscreen.remove(host).is_none() {
                return Err("No current offscreen document.".into());
            }
            state.requests.push(HostRequest::StopOffscreen(host.to_string()));
            drop(state);
            runtime.wake();
            Ok(Value::Null)
        },
        "offscreen.has" => Ok(json!(runtime.state.lock().unwrap().offscreen.contains_key(host))),
        name if name.starts_with("cookies.") => {
            if !ext.has_permission("cookies") {
                return Err("The cookies permission is required.".into());
            }
            let details = arg(args, 0);
            if let Some(url) = details.get("url").and_then(Value::as_str) {
                if !matches_any(&ext.host_patterns(), url) {
                    return Err(format!("No host permissions for cookies at url: \"{url}\"."));
                }
            }
            let id = runtime.id();
            let (sender, receiver) = oneshot::channel();
            {
                let mut state = runtime.state.lock().unwrap();
                state.pending.insert(id, Pending { waiter: Waiter::Value(sender), deadline: Instant::now() + Duration::from_secs(10) });
                state.requests.push(HostRequest::Cookies(id, name["cookies.".len()..].to_string(), details));
            }
            runtime.wake();
            let value = receiver.await.unwrap_or(Value::Null);
            if let Some(error) = value.get("error").and_then(Value::as_str) {
                return Err(error.to_string());
            }
            Ok(value.get("r").cloned().unwrap_or(Value::Null))
        },
        "tabs.capture" => {
            if !(ext.has_permission("activeTab") || ext.has_permission("<all_urls>") || !ext.host_patterns().is_empty()) {
                return Err("Either the '<all_urls>' or 'activeTab' permission is required.".into());
            }
            let options = arg(args, 1);
            let format = options.get("format").and_then(Value::as_str).unwrap_or("jpeg").to_string();
            let quality = options.get("quality").and_then(Value::as_u64).unwrap_or(92).clamp(1, 100) as u8;
            let id = runtime.id();
            let (sender, receiver) = oneshot::channel();
            {
                let mut state = runtime.state.lock().unwrap();
                state.pending.insert(id, Pending { waiter: Waiter::Value(sender), deadline: Instant::now() + Duration::from_secs(5) });
                state.requests.push(HostRequest::Capture(id, format, quality));
            }
            runtime.wake();
            let value = receiver.await.unwrap_or(Value::Null);
            if let Some(error) = value.get("error").and_then(Value::as_str) {
                return Err(error.to_string());
            }
            Ok(value.get("r").cloned().unwrap_or(Value::Null))
        },
        "identities.query" => {
            let filter = arg(args, 0);
            let name = filter.get("name").and_then(Value::as_str);
            Ok(Value::Array(crate::containers::list().iter().filter(|container| name.is_none_or(|name| container.name == name)).map(crate::containers::identity_json).collect()))
        },
        "identities.get" => {
            let id = arg(args, 0).as_str().unwrap_or_default().to_string();
            crate::containers::get(&id).map(|container| crate::containers::identity_json(&container)).ok_or_else(|| format!("Invalid contextual identity: {id}"))
        },
        "identities.create" => {
            let details = arg(args, 0);
            let container = crate::containers::create(details.get("name").and_then(Value::as_str).unwrap_or("Container"), details.get("color").and_then(Value::as_str).unwrap_or("blue"), details.get("icon").and_then(Value::as_str).unwrap_or("circle"));
            super::identities_changed("onCreated", &container);
            Ok(crate::containers::identity_json(&container))
        },
        "identities.update" => {
            let id = arg(args, 0).as_str().unwrap_or_default().to_string();
            let details = arg(args, 1);
            let container = crate::containers::update(&id, details.get("name").and_then(Value::as_str), details.get("color").and_then(Value::as_str), details.get("icon").and_then(Value::as_str)).ok_or_else(|| format!("Invalid contextual identity: {id}"))?;
            super::identities_changed("onUpdated", &container);
            Ok(crate::containers::identity_json(&container))
        },
        "identities.remove" => {
            let id = arg(args, 0).as_str().unwrap_or_default().to_string();
            let container = crate::containers::remove(&id).ok_or_else(|| format!("Invalid contextual identity: {id}"))?;
            super::identities_changed("onRemoved", &container);
            Ok(crate::containers::identity_json(&container))
        },
        "identities.move" => {
            let ids: Vec<String> = match arg(args, 0) {
                Value::String(id) => vec![id],
                Value::Array(items) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => Vec::new(),
            };
            let position = arg(args, 1).as_i64().unwrap_or(-1);
            for (offset, id) in ids.iter().enumerate() {
                let to = if position < 0 { usize::MAX } else { position as usize + offset };
                crate::containers::move_container(id, to);
            }
            Ok(Value::Null)
        },
        "history.search" => {
            let query = arg(args, 0);
            if !ext.has_permission("history") {
                return Err("The history permission is required.".into());
            }
            let text = query.get("text").and_then(Value::as_str).unwrap_or_default().to_lowercase();
            let start = query.get("startTime").and_then(Value::as_f64).map(|ms| (ms / 1000.0) as u64).unwrap_or_else(|| crate::history::now().saturating_sub(86400));
            let end = query.get("endTime").and_then(Value::as_f64).map(|ms| (ms / 1000.0) as u64).unwrap_or(u64::MAX);
            let limit = query.get("maxResults").and_then(Value::as_u64).unwrap_or(100) as usize;
            let mut entries: Vec<crate::history::Entry> = crate::history::entries().into_iter().filter(|entry| {
                let last = entry.last();
                last >= start && last <= end && (text.is_empty() || entry.url.to_lowercase().contains(&text) || entry.title.to_lowercase().contains(&text))
            }).collect();
            entries.sort_by_key(|entry| std::cmp::Reverse(entry.last()));
            entries.truncate(if limit == 0 { usize::MAX } else { limit });
            Ok(Value::Array(entries.iter().map(history_item).collect()))
        },
        "history.getVisits" => {
            let url = arg(args, 0).get("url").and_then(Value::as_str).unwrap_or_default().to_string();
            let entry = crate::history::entries().into_iter().find(|entry| entry.url == url);
            Ok(Value::Array(entry.map(|entry| entry.visits.iter().enumerate().map(|(index, time)| json!({ "id": format!("{index}"), "visitId": format!("{index}"), "visitTime": *time as f64 * 1000.0, "referringVisitId": "0", "transition": "link", "isLocal": true })).collect()).unwrap_or_default()))
        },
        "history.addUrl" => {
            if let Some(url) = arg(args, 0).get("url").and_then(Value::as_str).and_then(|url| url::Url::parse(url).ok()) {
                crate::history::visit(&url, arg(args, 0).get("title").and_then(Value::as_str));
            }
            Ok(Value::Null)
        },
        "history.deleteUrl" => {
            if let Some(url) = arg(args, 0).get("url").and_then(Value::as_str) {
                crate::history::delete(url);
                runtime.fire_all("history.onVisitRemoved", json!([{ "allHistory": false, "urls": [url] }]));
            }
            Ok(Value::Null)
        },
        "history.deleteRange" => {
            let start = arg(args, 0).get("startTime").and_then(Value::as_f64).unwrap_or(0.0) / 1000.0;
            let end = arg(args, 0).get("endTime").and_then(Value::as_f64).unwrap_or(f64::MAX) / 1000.0;
            let urls: Vec<String> = crate::history::entries().into_iter().filter(|entry| entry.visits.iter().any(|time| (*time as f64) >= start && (*time as f64) <= end)).map(|entry| entry.url).collect();
            for url in &urls {
                crate::history::delete(url);
            }
            Ok(Value::Null)
        },
        "history.deleteAll" => {
            crate::history::clear(0);
            runtime.fire_all("history.onVisitRemoved", json!([{ "allHistory": true, "urls": [] }]));
            Ok(Value::Null)
        },
        "topSites.get" => {
            let mut entries = crate::history::entries();
            entries.sort_by_key(|entry| std::cmp::Reverse(entry.visits.len()));
            Ok(Value::Array(entries.iter().take(12).map(|entry| json!({ "url": entry.url, "title": entry.label() })).collect()))
        },
        name if name.starts_with("bookmarks.") => {
            if !ext.has_permission("bookmarks") {
                return Err("The bookmarks permission is required.".into());
            }
            bookmarks_call(runtime, &name["bookmarks.".len()..], args)
        },
        "pageInfo" => {
            let url = arg(args, 0).as_str().unwrap_or_default().to_string();
            if super::host_of_url(&url).as_deref() == Some(host) {
                if let Some(me) = runtime.state.lock().unwrap().contexts.get_mut(ctx) {
                    me.url = url;
                }
            }
            Ok(Value::Null)
        },
        "reply" => {
            let id = arg(args, 0).as_u64().unwrap_or(0);
            runtime.resolve(id, arg(args, 1), arg(args, 2).as_bool().unwrap_or(true));
            Ok(Value::Null)
        },
        "runtime.sendMessage" => {
            let (targets, sender) = {
                let state = runtime.state.lock().unwrap();
                let Some(me) = state.contexts.get(ctx) else {
                    return Err("This extension context is no longer valid.".into());
                };
                let sender = Runtime::sender_of(&state, me, ext);
                let targets: Vec<String> = state.contexts.iter().filter(|(name, other)| other.ext == host && name.as_str() != ctx && other.kind != Kind::Content).map(|(name, _)| name.clone()).collect();
                (targets, sender)
            };
            let message = arg(args, 0);
            Ok(runtime.gather(targets, |id| json!({ "t": "msg", "id": id, "msg": message, "sender": sender }), Duration::from_secs(300)).await)
        },
        "tabs.sendMessage" => {
            let tab = arg(args, 0).as_i64().unwrap_or(-1);
            let frame = arg(args, 2).get("frameId").and_then(Value::as_i64);
            let targets = runtime.frame_targets(host, tab, frame, frame.is_none());
            if targets.is_empty() {
                return Err("Could not establish connection. Receiving end does not exist.".into());
            }
            let sender = {
                let state = runtime.state.lock().unwrap();
                state.contexts.get(ctx).map(|me| Runtime::sender_of(&state, me, ext)).unwrap_or(json!({ "id": ext.id }))
            };
            let message = arg(args, 1);
            Ok(runtime.gather(targets, |id| json!({ "t": "msg", "id": id, "msg": message, "sender": sender }), Duration::from_secs(300)).await)
        },
        "port.open" => {
            let name = arg(args, 0);
            let target = arg(args, 1);
            let id = runtime.id();
            let mut state = runtime.state.lock().unwrap();
            let Some(me) = state.contexts.get(ctx) else {
                return Err("This extension context is no longer valid.".into());
            };
            let sender = Runtime::sender_of(&state, me, ext);
            let targets: Vec<String> = match target.get("tabId").and_then(Value::as_i64) {
                Some(tab) => {
                    let frame = target.get("frameId").and_then(Value::as_i64);
                    state.contexts.iter().filter(|(_, other)| other.ext == host && other.kind == Kind::Content && other.tab == tab && frame.is_none_or(|frame| other.frame == frame)).map(|(name, _)| name.clone()).collect()
                },
                None => state.contexts.iter().filter(|(name, other)| other.ext == host && name.as_str() != ctx && other.kind != Kind::Content).map(|(name, _)| name.clone()).collect(),
            };
            let mut ends = vec![(ctx.to_string(), "opener".to_string())];
            ends.extend(targets.iter().map(|name| (name.clone(), "receiver".to_string())));
            state.ports.insert(id, Port { ext: host.to_string(), ends });
            for target in &targets {
                Runtime::push(&mut state, target, json!({ "t": "portOpen", "port": id, "name": name, "sender": sender }));
            }
            Ok(json!({ "port": id, "count": targets.len() }))
        },
        "native.connect" => {
            if !ext.has_permission("nativeMessaging") {
                return Err("Access to native messaging requires the nativeMessaging permission.".into());
            }
            let name = arg(args, 0).as_str().unwrap_or_default().to_string();
            let id = runtime.id();
            {
                let mut state = runtime.state.lock().unwrap();
                state.ports.insert(id, Port { ext: host.to_string(), ends: vec![(ctx.to_string(), "opener".to_string()), (format!("native:{id}"), "receiver".to_string())] });
            }
            let weak = Arc::downgrade(runtime);
            let me = ctx.to_string();
            let result = super::native::connect(ext, &name, id, move |message| {
                let Some(runtime) = weak.upgrade() else {
                    return;
                };
                let mut state = runtime.state.lock().unwrap();
                match message {
                    Some(message) => Runtime::push(&mut state, &me, json!({ "t": "portMsg", "port": id, "msg": message })),
                    None => {
                        if state.ports.remove(&id).is_some() {
                            Runtime::push(&mut state, &me, json!({ "t": "portClose", "port": id, "error": "Native host has exited." }));
                        }
                    },
                }
                drop(state);
                runtime.wake();
            });
            if let Err(error) = result {
                runtime.state.lock().unwrap().ports.remove(&id);
                return Err(error);
            }
            Ok(json!({ "port": id, "count": 1 }))
        },
        "native.send" => {
            if !ext.has_permission("nativeMessaging") {
                return Err("Access to native messaging requires the nativeMessaging permission.".into());
            }
            let name = arg(args, 0).as_str().unwrap_or_default().to_string();
            let message = arg(args, 1);
            let ext = ext.clone();
            tokio::task::spawn_blocking(move || super::native::send_once(&ext, &name, &message)).await.map_err(|error| error.to_string())?
        },
        "port.post" => {
            let id = arg(args, 0).as_u64().unwrap_or(0);
            let message = arg(args, 1);
            if runtime.state.lock().unwrap().ports.get(&id).is_some_and(|port| port.ends.iter().any(|(name, _)| name.starts_with("native:"))) {
                super::native::post(id, &message);
                return Ok(Value::Null);
            }
            let mut state = runtime.state.lock().unwrap();
            let Some(port) = state.ports.get(&id) else {
                return Err("Attempting to use a disconnected port object".into());
            };
            let others: Vec<String> = port.ends.iter().filter(|(name, _)| name != ctx).map(|(name, _)| name.clone()).collect();
            for other in others {
                Runtime::push(&mut state, &other, json!({ "t": "portMsg", "port": id, "msg": message }));
            }
            Ok(Value::Null)
        },
        "port.close" => {
            let id = arg(args, 0).as_u64().unwrap_or(0);
            if runtime.state.lock().unwrap().ports.get(&id).is_some_and(|port| port.ends.iter().any(|(name, _)| name.starts_with("native:"))) {
                runtime.state.lock().unwrap().ports.remove(&id);
                super::native::close(id);
                return Ok(Value::Null);
            }
            let mut state = runtime.state.lock().unwrap();
            if let Some(port) = state.ports.get_mut(&id) {
                port.ends.retain(|(name, _)| name != ctx);
                let left: Vec<String> = port.ends.iter().map(|(name, _)| name.clone()).collect();
                let opener_gone = !port.ends.iter().any(|(_, role)| role == "opener");
                if opener_gone || left.len() <= 1 {
                    state.ports.remove(&id);
                    for other in left {
                        Runtime::push(&mut state, &other, json!({ "t": "portClose", "port": id }));
                    }
                }
            }
            Ok(Value::Null)
        },
        "tabs.query" => {
            let query = arg(args, 0);
            let state = runtime.state.lock().unwrap();
            let tabs = Runtime::tabs_sorted(&state);
            let list: Vec<Value> = tabs
                .iter()
                .enumerate()
                .map(|(index, (key, info))| Runtime::tab_json(info, state.active.as_deref() == Some(key.as_str()), index))
                .filter(|tab| query_matches(&query, tab, ext))
                .map(|tab| redact(tab, ext))
                .collect();
            Ok(Value::Array(list))
        },
        "tabs.get" => {
            let id = arg(args, 0).as_i64().unwrap_or(-1);
            let state = runtime.state.lock().unwrap();
            Runtime::tab_value(&state, id).map(|tab| redact(tab, ext)).ok_or_else(|| format!("No tab with id: {id}."))
        },
        "tabs.getCurrent" => {
            let state = runtime.state.lock().unwrap();
            let tab = state.contexts.get(ctx).map(|me| me.tab).unwrap_or(-1);
            Ok(Runtime::tab_value(&state, tab).map(|tab| redact(tab, ext)).unwrap_or(Value::Null))
        },
        "tabs.create" => {
            let props = arg(args, 0);
            let url = Runtime::resolve_url(ext, props.get("url").and_then(Value::as_str).unwrap_or("about:blank"));
            let active = props.get("active").and_then(Value::as_bool).unwrap_or(true);
            let before = runtime.state.lock().unwrap().tabs.values().map(|info| info.id).max().unwrap_or(0);
            let store = props.get("cookieStoreId").and_then(Value::as_str).filter(|id| *id != crate::containers::DEFAULT_STORE).map(str::to_string);
            if let Some(store) = &store {
                if crate::containers::get(store).is_none() {
                    return Err(format!("No cookie store exists with ID {store}."));
                }
            }
            runtime.request(HostRequest::OpenTabIn(url.clone(), active, store));
            for _ in 0..60 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let state = runtime.state.lock().unwrap();
                if let Some(id) = state.tabs.values().map(|info| info.id).filter(|id| *id > before).max() {
                    if let Some(mut tab) = Runtime::tab_value(&state, id) {
                        if tab.get("url").and_then(Value::as_str).is_none_or(str::is_empty) {
                            tab["url"] = json!(url);
                        }
                        tab["pendingUrl"] = json!(url);
                        return Ok(redact(tab, ext));
                    }
                }
            }
            Ok(json!({ "id": -1, "index": 0, "windowId": 1, "active": active, "url": url, "pendingUrl": url, "status": "loading", "incognito": false, "pinned": false, "highlighted": active }))
        },
        "tabs.update" => {
            let (id, props) = match arg(args, 0) {
                Value::Object(_) => (None, arg(args, 0)),
                other => (other.as_i64(), arg(args, 1)),
            };
            let id = match id {
                Some(id) => id,
                None => {
                    let state = runtime.state.lock().unwrap();
                    state.active.as_ref().and_then(|key| state.tabs.get(key)).map(|info| info.id).unwrap_or(-1)
                },
            };
            if let Some(url) = props.get("url").and_then(Value::as_str) {
                runtime.request(HostRequest::Navigate(id, Runtime::resolve_url(ext, url)));
            }
            if props.get("active").and_then(Value::as_bool) == Some(true) || props.get("highlighted").and_then(Value::as_bool) == Some(true) {
                runtime.request(HostRequest::Activate(id));
            }
            let state = runtime.state.lock().unwrap();
            Ok(Runtime::tab_value(&state, id).map(|tab| redact(tab, ext)).unwrap_or(Value::Null))
        },
        "tabs.remove" => {
            let ids: Vec<i64> = match arg(args, 0) {
                Value::Array(ids) => ids.iter().filter_map(Value::as_i64).collect(),
                other => other.as_i64().into_iter().collect(),
            };
            for id in ids {
                runtime.request(HostRequest::Close(id));
            }
            Ok(Value::Null)
        },
        "tabs.reload" => {
            let id = match arg(args, 0).as_i64() {
                Some(id) => id,
                None => {
                    let state = runtime.state.lock().unwrap();
                    state.active.as_ref().and_then(|key| state.tabs.get(key)).map(|info| info.id).unwrap_or(-1)
                },
            };
            runtime.request(HostRequest::Reload(id));
            Ok(Value::Null)
        },
        "exec" => {
            let tab = match arg(args, 0).as_i64() {
                Some(id) => id,
                None => {
                    let state = runtime.state.lock().unwrap();
                    state.active.as_ref().and_then(|key| state.tabs.get(key)).map(|info| info.id).unwrap_or(-1)
                },
            };
            let details = arg(args, 1);
            let url = {
                let state = runtime.state.lock().unwrap();
                Runtime::tab_value(&state, tab).and_then(|value| value.get("url").and_then(Value::as_str).map(str::to_string)).unwrap_or_default()
            };
            if !tab_allowed(ext, &url) {
                return Err(format!("Cannot access contents of url \"{url}\". Extension manifest must request permission to access this host."));
            }
            let frames: Option<Vec<i64>> = details.get("frameIds").and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_i64).collect());
            let all = details.get("allFrames").and_then(Value::as_bool).unwrap_or(false);
            let frame = details.get("frameId").and_then(Value::as_i64);
            let mut targets = match &frames {
                Some(list) => list.iter().flat_map(|frame| runtime.frame_targets(host, tab, Some(*frame), false)).collect(),
                None => runtime.frame_targets(host, tab, frame, all),
            };
            targets.dedup();
            if targets.is_empty() {
                return Err("Cannot access a page that the extension's scripts are not running in yet. Reload the page and try again.".into());
            }
            let pieces = script_code(ext, &details)?;
            let world = details.get("world").and_then(Value::as_str).unwrap_or("ISOLATED").to_string();
            Ok(runtime.collect(targets, |id| json!({ "t": "exec", "id": id, "pieces": pieces, "world": world }), Duration::from_secs(10)).await)
        },
        "css" => {
            let tab = match arg(args, 0).as_i64() {
                Some(id) => id,
                None => {
                    let state = runtime.state.lock().unwrap();
                    state.active.as_ref().and_then(|key| state.tabs.get(key)).map(|info| info.id).unwrap_or(-1)
                },
            };
            let details = arg(args, 1);
            let remove = details.get("op").and_then(Value::as_str) == Some("remove");
            let frames: Option<Vec<i64>> = details.get("frameIds").and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_i64).collect());
            let all = details.get("allFrames").and_then(Value::as_bool).unwrap_or(false);
            let frame = details.get("frameId").and_then(Value::as_i64);
            let targets: Vec<String> = match &frames {
                Some(list) => list.iter().flat_map(|frame| runtime.frame_targets(host, tab, Some(*frame), false)).collect(),
                None => runtime.frame_targets(host, tab, frame, all),
            };
            let codes: Vec<String> = script_code(ext, &details)?.iter().filter_map(|piece| piece.get("code").and_then(Value::as_str).map(str::to_string)).collect();
            let mut state = runtime.state.lock().unwrap();
            for target in targets {
                Runtime::push(&mut state, &target, json!({ "t": "css", if remove { "remove" } else { "add" }: codes }));
            }
            Ok(Value::Null)
        },
        "scripting.register" => {
            let scripts = arg(args, 0);
            let mut state = runtime.state.lock().unwrap();
            let list = state.registered.entry(host.to_string()).or_default();
            for script in scripts.as_array().into_iter().flatten() {
                let id = script.get("id").and_then(Value::as_str).unwrap_or_default();
                if list.iter().any(|known| known.get("id").and_then(Value::as_str) == Some(id)) {
                    return Err(format!("Duplicate script ID '{id}'"));
                }
                list.push(script.clone());
            }
            drop(state);
            save_registered(runtime, host);
            Ok(Value::Null)
        },
        "scripting.update" => {
            let scripts = arg(args, 0);
            let mut state = runtime.state.lock().unwrap();
            let list = state.registered.entry(host.to_string()).or_default();
            for script in scripts.as_array().into_iter().flatten() {
                let id = script.get("id").and_then(Value::as_str).unwrap_or_default();
                if let Some(known) = list.iter_mut().find(|known| known.get("id").and_then(Value::as_str) == Some(id)) {
                    if let (Some(target), Some(changes)) = (known.as_object_mut(), script.as_object()) {
                        for (key, value) in changes {
                            target.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
            drop(state);
            save_registered(runtime, host);
            Ok(Value::Null)
        },
        "scripting.getRegistered" => {
            let filter: Option<Vec<String>> = arg(args, 0).get("ids").and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect());
            let state = runtime.state.lock().unwrap();
            let list = state.registered.get(host).cloned().unwrap_or_default();
            Ok(Value::Array(list.into_iter().filter(|script| filter.as_ref().is_none_or(|ids| ids.iter().any(|id| script.get("id").and_then(Value::as_str) == Some(id)))).collect()))
        },
        "scripting.unregister" => {
            let filter: Option<Vec<String>> = arg(args, 0).get("ids").and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect());
            let mut state = runtime.state.lock().unwrap();
            if let Some(list) = state.registered.get_mut(host) {
                list.retain(|script| filter.as_ref().is_some_and(|ids| !ids.iter().any(|id| script.get("id").and_then(Value::as_str) == Some(id))));
            }
            drop(state);
            save_registered(runtime, host);
            Ok(Value::Null)
        },
        "action.set" => {
            let field = arg(args, 0).as_str().unwrap_or_default().to_string();
            let details = arg(args, 1);
            let tab = details.get("tabId").and_then(Value::as_i64);
            let mut state = runtime.state.lock().unwrap();
            let action = state.actions.entry(host.to_string()).or_default();
            match field.as_str() {
                "badgeText" => {
                    let text = details.get("text").and_then(Value::as_str).unwrap_or_default().to_string();
                    match tab {
                        Some(tab) => drop(action.badge.insert(tab, text)),
                        None => action.badge_all = text,
                    }
                },
                "badgeColor" => action.color = color_text(details.get("color")),
                "badgeTextColor" => action.text_color = color_text(details.get("color")),
                "title" => {
                    let text = details.get("title").and_then(Value::as_str).unwrap_or_default().to_string();
                    match tab {
                        Some(tab) => drop(action.title.insert(tab, text)),
                        None => action.title_all = Some(text),
                    }
                },
                "popup" => {
                    let text = details.get("popup").and_then(Value::as_str).unwrap_or_default().to_string();
                    match tab {
                        Some(tab) => drop(action.popup.insert(tab, text)),
                        None => action.popup_all = Some(text),
                    }
                },
                "icon" => {
                    let icon = icon_value(&details);
                    if let Some(icon) = icon {
                        match tab {
                            Some(tab) => drop(action.icon.insert(tab, icon)),
                            None => action.icon_all = Some(icon),
                        }
                    }
                },
                "enable" => match tab {
                    Some(tab) => drop(action.disabled.remove(&tab)),
                    None => action.disabled_all = false,
                },
                "disable" => match tab {
                    Some(tab) => drop(action.disabled.insert(tab)),
                    None => action.disabled_all = true,
                },
                _ => {},
            }
            drop(state);
            runtime.wake();
            Ok(Value::Null)
        },
        "action.get" => {
            let field = arg(args, 0).as_str().unwrap_or_default().to_string();
            let tab = arg(args, 1).get("tabId").and_then(Value::as_i64);
            let state = runtime.state.lock().unwrap();
            let action = state.actions.get(host).cloned().unwrap_or_default();
            Ok(match field.as_str() {
                "badgeText" => json!(tab.and_then(|tab| action.badge.get(&tab).cloned()).unwrap_or(action.badge_all)),
                "badgeColor" => parse_color(&action.color),
                "badgeTextColor" => parse_color(&action.text_color),
                "title" => json!(tab.and_then(|tab| action.title.get(&tab).cloned()).or(action.title_all).unwrap_or_else(|| ext.name.clone())),
                "popup" => {
                    let popup = tab.and_then(|tab| action.popup.get(&tab).cloned()).or(action.popup_all).or_else(|| ext.action_popup()).unwrap_or_default();
                    json!(if popup.is_empty() { String::new() } else { super::ext_url(host, &popup) })
                },
                "enabled" => json!(!(action.disabled_all || tab.is_some_and(|tab| action.disabled.contains(&tab)))),
                _ => Value::Null,
            })
        },
        "action.openPopup" => {
            runtime.request(HostRequest::OpenPopup(host.to_string()));
            Ok(Value::Null)
        },
        "menus.create" => {
            let props = arg(args, 0);
            let id = props.get("id").map(|value| value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string())).unwrap_or_else(|| runtime.id().to_string());
            let mut state = runtime.state.lock().unwrap();
            state.menus.retain(|item| !(item.ext == host && item.id == id));
            state.menus.push(menu_item(host, &id, &props, None));
            Ok(json!(id))
        },
        "menus.update" => {
            let id = arg(args, 0).as_str().map(str::to_string).unwrap_or_else(|| arg(args, 0).to_string());
            let props = arg(args, 1);
            let mut state = runtime.state.lock().unwrap();
            let Some(item) = state.menus.iter_mut().find(|item| item.ext == host && item.id == id) else {
                return Err(format!("Cannot find menu item with id {id}"));
            };
            *item = menu_item(host, &id, &props, Some(item.clone()));
            Ok(Value::Null)
        },
        "menus.remove" => {
            let id = arg(args, 0).as_str().map(str::to_string).unwrap_or_else(|| arg(args, 0).to_string());
            let mut state = runtime.state.lock().unwrap();
            state.menus.retain(|item| !(item.ext == host && (item.id == id || item.parent.as_deref() == Some(id.as_str()))));
            Ok(Value::Null)
        },
        "menus.removeAll" => {
            runtime.state.lock().unwrap().menus.retain(|item| item.ext != host);
            Ok(Value::Null)
        },
        "notifications.create" => {
            let id = arg(args, 0).as_str().filter(|id| !id.is_empty()).map(str::to_string).unwrap_or_else(|| format!("mimir-{}", runtime.id()));
            let options = arg(args, 1);
            let title = options.get("title").and_then(Value::as_str).unwrap_or(&ext.name).to_string();
            let message = options.get("message").and_then(Value::as_str).unwrap_or_default().to_string();
            runtime.state.lock().unwrap().notifications.entry(host.to_string()).or_default().push(id.clone());
            runtime.request(HostRequest::Notify(host.to_string(), id.clone(), title, message));
            Ok(json!(id))
        },
        "notifications.clear" => {
            let id = arg(args, 0).as_str().unwrap_or_default().to_string();
            let mut state = runtime.state.lock().unwrap();
            let list = state.notifications.entry(host.to_string()).or_default();
            let had = list.contains(&id);
            list.retain(|known| known != &id);
            Ok(json!(had))
        },
        "notifications.getAll" => {
            let state = runtime.state.lock().unwrap();
            let list = state.notifications.get(host).cloned().unwrap_or_default();
            Ok(Value::Object(list.into_iter().map(|id| (id, json!(true))).collect()))
        },
        "permissions.getAll" => {
            let perms: Vec<String> = ext.permissions().into_iter().filter(|item| !item.contains("://") && item != "<all_urls>").collect();
            let mut result = json!({ "permissions": perms, "origins": ext.host_patterns() });
            if ext.firefox {
                result["data_collection"] = json!(ext.data_collection());
            }
            Ok(result)
        },
        "permissions.contains" => {
            let wanted = arg(args, 0);
            let have = ext.permissions();
            let perms_ok = wanted.get("permissions").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).all(|item| have.iter().any(|known| known == item));
            let origins_ok = wanted.get("origins").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).all(|origin| {
                let probe = origin.replace("*.", "x.").replace("://*/", "://x.example/").replace('*', "x");
                ext.host_patterns().iter().any(|known| known == origin || matches_pattern(known, &probe))
            });
            let data = ext.data_collection();
            let data_ok = wanted.get("data_collection").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).all(|item| data.iter().any(|known| known == item));
            Ok(json!(perms_ok && origins_ok && data_ok))
        },
        "permissions.request" => {
            let optional = ext.optional_permissions();
            let wanted = arg(args, 0);
            let data_wanted: Vec<String> = wanted.get("data_collection").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            if !data_wanted.is_empty() {
                let allowed = ext.optional_data_collection();
                let have = ext.data_collection();
                if let Some(item) = data_wanted.iter().find(|item| !allowed.contains(item) && !have.contains(item)) {
                    return Err(format!("Cannot request data collection permission {item} not declared in the manifest."));
                }
                let added: Vec<String> = data_wanted.iter().filter(|item| !have.contains(item)).cloned().collect();
                if !added.is_empty() {
                    {
                        let mut exts = runtime.exts.lock().unwrap();
                        if let Some(known) = exts.iter_mut().find(|known| known.host == host) {
                            for item in &added {
                                let entry = format!("data:{item}");
                                if !known.granted.contains(&entry) {
                                    known.granted.push(entry);
                                }
                            }
                        }
                        let _ = super::registry::save(&runtime.data, &exts);
                    }
                    runtime.fire(host, "permissions.onAdded", json!([{ "permissions": [], "origins": [], "data_collection": added }]), &[Kind::Background, Kind::Page]);
                }
                let rest_empty = wanted.get("permissions").and_then(Value::as_array).is_none_or(|list| list.is_empty()) && wanted.get("origins").and_then(Value::as_array).is_none_or(|list| list.is_empty());
                if rest_empty {
                    return Ok(json!(true));
                }
            }
            let all: Vec<String> = ["permissions", "origins"].iter().flat_map(|key| wanted.get(*key).and_then(Value::as_array).cloned().unwrap_or_default()).filter_map(|value| value.as_str().map(str::to_string)).collect();
            let have = ext.permissions();
            let missing: Vec<String> = all.iter().filter(|item| !have.contains(item)).cloned().collect();
            if missing.is_empty() {
                return Ok(json!(true));
            }
            if let Some(item) = missing.iter().find(|item| !optional.contains(item) && !optional.iter().any(|known| known.contains("://") && item.contains("://") && (known == "<all_urls>" || matches_pattern(known, &item.replace("*.", "x.").replace("/*", "/x"))))) {
                return Err(format!("Only permissions specified in the manifest may be requested ({item})."));
            }
            let id = runtime.id();
            let (sender, receiver) = oneshot::channel();
            {
                let mut state = runtime.state.lock().unwrap();
                state.pending.insert(id, Pending { waiter: Waiter::Value(sender), deadline: Instant::now() + Duration::from_secs(600) });
                state.prompts.push(super::PermissionPrompt { id, host: host.to_string(), name: ext.name.clone(), items: missing });
            }
            runtime.wake();
            Ok(json!(receiver.await.ok().and_then(|value| value.as_bool()).unwrap_or(false)))
        },
        "permissions.remove" => {
            let wanted = arg(args, 0);
            let mut all: Vec<String> = ["permissions", "origins"].iter().flat_map(|key| wanted.get(*key).and_then(Value::as_array).cloned().unwrap_or_default()).filter_map(|value| value.as_str().map(str::to_string)).collect();
            let data_removed: Vec<String> = wanted.get("data_collection").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            all.extend(data_removed.iter().map(|item| format!("data:{item}")));
            if !data_removed.is_empty() {
                runtime.fire(host, "permissions.onRemoved", json!([{ "permissions": [], "origins": [], "data_collection": data_removed }]), &[Kind::Background, Kind::Page]);
            }
            let mut exts = runtime.exts.lock().unwrap();
            if let Some(known) = exts.iter_mut().find(|known| known.host == host) {
                known.granted.retain(|item| !all.contains(item));
            }
            let _ = super::registry::save(&runtime.data, &exts);
            Ok(json!(true))
        },
        "windows.create" => {
            let props = arg(args, 0);
            let urls: Vec<String> = match props.get("url") {
                Some(Value::String(url)) => vec![url.clone()],
                Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => vec!["about:blank".into()],
            };
            let popup = props.get("type").and_then(Value::as_str) == Some("popup");
            for url in &urls {
                let resolved = Runtime::resolve_url(ext, url);
                if popup && resolved.starts_with(super::SCHEME) {
                    runtime.request(HostRequest::OpenPopup(format!("{host}|{resolved}")));
                } else {
                    runtime.request(HostRequest::OpenTab(resolved, true));
                }
            }
            Ok(json!({ "id": 1, "focused": true, "type": if popup { "popup" } else { "normal" }, "state": "normal", "incognito": false, "alwaysOnTop": false, "tabs": [] }))
        },
        "runtime.openOptionsPage" => {
            let page = ext.options_page().ok_or("Could not create an options page.")?;
            runtime.request(HostRequest::OpenTab(super::ext_url(host, &page), true));
            Ok(Value::Null)
        },
        "runtime.reload" => {
            let mut state = runtime.state.lock().unwrap();
            Runtime::drop_contexts(&mut state, host);
            state.requests.push(HostRequest::StopBackground(host.to_string()));
            state.requests.push(HostRequest::StartBackground(host.to_string()));
            drop(state);
            runtime.wake();
            Ok(Value::Null)
        },
        "downloads.download" => {
            let options = arg(args, 0);
            let url = options.get("url").and_then(Value::as_str).ok_or("Invalid URL")?.to_string();
            let name = options.get("filename").and_then(Value::as_str).map(str::to_string);
            runtime.request(HostRequest::Download(url, name));
            Ok(json!(runtime.id()))
        },
        "nav.getFrame" => {
            let query = arg(args, 0);
            let tab = query.get("tabId").and_then(Value::as_i64).unwrap_or(-1);
            let frame = query.get("frameId").and_then(Value::as_i64).unwrap_or(0);
            let state = runtime.state.lock().unwrap();
            let found = state.frames.iter().find(|((owner, _), (id, _))| *owner == tab && *id == frame).map(|(_, (id, url))| json!({ "frameId": id, "parentFrameId": if *id == 0 { -1 } else { 0 }, "url": url, "errorOccurred": false, "documentLifecycle": "active", "frameType": if *id == 0 { "outermost_frame" } else { "sub_frame" } }));
            let found = found.or_else(|| (frame == 0).then(|| Runtime::tab_value(&state, tab).map(|info| json!({ "frameId": 0, "parentFrameId": -1, "url": info.get("url").cloned().unwrap_or(Value::Null), "errorOccurred": false }))).flatten());
            Ok(found.unwrap_or(Value::Null))
        },
        "nav.getAllFrames" => {
            let tab = arg(args, 0).get("tabId").and_then(Value::as_i64).unwrap_or(-1);
            let state = runtime.state.lock().unwrap();
            let mut frames: Vec<Value> = state.frames.iter().filter(|((owner, _), _)| *owner == tab).map(|(_, (id, url))| json!({ "frameId": id, "parentFrameId": if *id == 0 { -1 } else { 0 }, "url": url, "errorOccurred": false })).collect();
            if frames.is_empty() {
                if let Some(info) = Runtime::tab_value(&state, tab) {
                    frames.push(json!({ "frameId": 0, "parentFrameId": -1, "url": info.get("url").cloned().unwrap_or(Value::Null), "errorOccurred": false }));
                }
            }
            Ok(Value::Array(frames))
        },
        "management.getAll" => {
            let all: Vec<Value> = runtime.exts.lock().unwrap().iter().map(|other| json!({ "id": other.id, "name": other.name, "version": other.version, "enabled": other.enabled, "type": "extension", "installType": "normal", "description": other.description, "mayDisable": true })).collect();
            Ok(Value::Array(all))
        },
        name if name.starts_with("dnr.") => super::rules::call(ext, &name["dnr.".len()..], args),
        _ => {
            let _ = kind;
            Err(format!("{method} is not supported in Mimir yet."))
        },
    }
}

fn save_registered(runtime: &Arc<Runtime>, host: &str) {
    let list: Vec<Value> = runtime.state.lock().unwrap().registered.get(host).cloned().unwrap_or_default().into_iter().filter(|script| script.get("persistAcrossSessions").and_then(Value::as_bool) != Some(false)).collect();
    let path = runtime.data.join("storage").join(host);
    let _ = std::fs::create_dir_all(&path);
    let _ = std::fs::write(path.join("registered-scripts.json"), Value::Array(list).to_string());
}

fn history_item(entry: &crate::history::Entry) -> Value {
    json!({ "id": format!("{:x}", entry.url.len() as u64 * 131 + entry.visits.first().copied().unwrap_or(0)), "url": entry.url, "title": entry.title, "lastVisitTime": entry.last() as f64 * 1000.0, "visitCount": entry.visits.len(), "typedCount": 0 })
}

fn bookmark_node(index: usize, title: &str, url: &url::Url) -> Value {
    json!({ "id": format!("b{index}"), "parentId": "1", "index": index, "title": title, "url": url.as_str(), "dateAdded": 0, "syncing": false })
}

fn bookmark_tree() -> Value {
    let store = crate::bookmarks::Bookmarks::load();
    let children: Vec<Value> = store.items.iter().enumerate().map(|(index, (title, url))| bookmark_node(index, title, url)).collect();
    json!([{ "id": "0", "title": "", "children": [
        { "id": "1", "parentId": "0", "index": 0, "title": "Bookmarks bar", "children": children, "folderType": "bookmarks-bar", "syncing": false },
        { "id": "2", "parentId": "0", "index": 1, "title": "Other bookmarks", "children": [], "folderType": "other", "syncing": false },
    ] }])
}

fn bookmark_index(id: &str) -> Option<usize> {
    id.strip_prefix('b')?.parse().ok()
}

fn bookmarks_call(runtime: &Arc<Runtime>, method: &str, args: &Value) -> Result<Value, String> {
    let store = crate::bookmarks::Bookmarks::load();
    let all: Vec<Value> = store.items.iter().enumerate().map(|(index, (title, url))| bookmark_node(index, title, url)).collect();
    let changed = |name: &str, payload: Value| {
        crate::passwordsui::mark_bookmarks_changed();
        runtime.fire_all(&format!("bookmarks.{name}"), payload);
    };
    match method {
        "getTree" => Ok(bookmark_tree()),
        "getSubTree" => {
            let id = arg(args, 0).as_str().unwrap_or("0").to_string();
            let tree = bookmark_tree();
            Ok(match id.as_str() {
                "0" => tree,
                "1" => json!([tree[0]["children"][0]]),
                "2" => json!([tree[0]["children"][1]]),
                other => json!(all.iter().filter(|node| node["id"] == other).cloned().collect::<Vec<_>>()),
            })
        },
        "getChildren" => {
            let id = arg(args, 0).as_str().unwrap_or("0").to_string();
            let tree = bookmark_tree();
            Ok(match id.as_str() {
                "0" => json!([tree[0]["children"][0].clone(), tree[0]["children"][1].clone()]).as_array().map(|items| Value::Array(items.iter().map(|item| { let mut item = item.clone(); item.as_object_mut().map(|map| map.remove("children")); item }).collect())).unwrap_or(json!([])),
                "1" => Value::Array(all.clone()),
                _ => json!([]),
            })
        },
        "get" => {
            let ids: Vec<String> = match arg(args, 0) {
                Value::String(id) => vec![id],
                Value::Array(items) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => Vec::new(),
            };
            let found: Vec<Value> = all.iter().filter(|node| ids.iter().any(|id| node["id"] == id.as_str())).cloned().collect();
            if found.len() != ids.len() {
                return Err("Can't find bookmark for id.".into());
            }
            Ok(Value::Array(found))
        },
        "getRecent" => {
            let count = arg(args, 0).as_u64().unwrap_or(10) as usize;
            Ok(Value::Array(all.iter().rev().take(count).cloned().collect()))
        },
        "search" => {
            let query = arg(args, 0);
            let text = match &query {
                Value::String(text) => text.to_lowercase(),
                other => other.get("query").or_else(|| other.get("url")).or_else(|| other.get("title")).and_then(Value::as_str).unwrap_or_default().to_lowercase(),
            };
            Ok(Value::Array(all.iter().filter(|node| node["title"].as_str().unwrap_or_default().to_lowercase().contains(&text) || node["url"].as_str().unwrap_or_default().to_lowercase().contains(&text)).cloned().collect()))
        },
        "create" => {
            let details = arg(args, 0);
            let Some(url) = details.get("url").and_then(Value::as_str).and_then(|url| url::Url::parse(url).ok()) else {
                return Err("Folders are not supported by Mimir's bookmarks yet.".into());
            };
            let title = details.get("title").and_then(Value::as_str).unwrap_or_default().to_string();
            let mut store = store;
            store.add_many(vec![(title, url.clone())])?;
            let index = store.items.iter().position(|(_, known)| known == &url).unwrap_or(0);
            let node = bookmark_node(index, &store.items[index].0, &url);
            changed("onCreated", json!([node["id"].clone(), node.clone()]));
            Ok(node)
        },
        "update" => {
            let index = arg(args, 0).as_str().and_then(bookmark_index).ok_or("Can't find bookmark for id.")?;
            let changes = arg(args, 1);
            let mut store = store;
            let (old_title, old_url) = store.items.get(index).cloned().ok_or("Can't find bookmark for id.")?;
            let title = changes.get("title").and_then(Value::as_str).map(str::to_string).unwrap_or(old_title);
            let address = changes.get("url").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| old_url.to_string());
            store.update(index, &title, &address)?;
            let node = store.items.get(index).map(|(title, url)| bookmark_node(index, title, url)).unwrap_or(Value::Null);
            changed("onChanged", json!([format!("b{index}"), { "title": title, "url": address }]));
            Ok(node)
        },
        "remove" | "removeTree" => {
            let index = arg(args, 0).as_str().and_then(bookmark_index).ok_or("Can't find bookmark for id.")?;
            let mut store = store;
            let node = store.items.get(index).map(|(title, url)| bookmark_node(index, title, url)).ok_or("Can't find bookmark for id.")?;
            store.remove(index)?;
            changed("onRemoved", json!([format!("b{index}"), { "parentId": "1", "index": index, "node": node }]));
            Ok(Value::Null)
        },
        "move" => {
            let index = arg(args, 0).as_str().and_then(bookmark_index).ok_or("Can't find bookmark for id.")?;
            let to = arg(args, 1).get("index").and_then(Value::as_u64).map(|value| value as usize).unwrap_or(index);
            let mut store = store;
            store.shift(index, to)?;
            changed("onMoved", json!([format!("b{index}"), { "parentId": "1", "index": to, "oldParentId": "1", "oldIndex": index }]));
            Ok(store.items.get(to).map(|(title, url)| bookmark_node(to, title, url)).unwrap_or(Value::Null))
        },
        _ => Err(format!("bookmarks.{method} is not supported in Mimir yet.")),
    }
}

fn color_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => {
            let part = |index: usize| parts.get(index).and_then(Value::as_u64).unwrap_or(0).min(255);
            format!("#{:02x}{:02x}{:02x}", part(0), part(1), part(2))
        },
        _ => String::new(),
    }
}

fn parse_color(text: &str) -> Value {
    let hex = text.trim_start_matches('#');
    if hex.len() == 6 {
        let part = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or(0);
        return json!([part(0), part(2), part(4), 255]);
    }
    json!([0, 0, 0, 0])
}

fn icon_value(details: &Value) -> Option<String> {
    match details.get("path") {
        Some(Value::String(path)) => return Some(format!("path:{path}")),
        Some(Value::Object(map)) => {
            let mut sizes: Vec<(u32, String)> = map.iter().filter_map(|(size, path)| Some((size.parse().ok()?, path.as_str()?.to_string()))).collect();
            sizes.sort_by_key(|(size, _)| *size);
            if let Some((_, path)) = sizes.iter().find(|(size, _)| *size >= 32).or(sizes.last()) {
                return Some(format!("path:{path}"));
            }
        },
        _ => {},
    }
    details.get("dataUrl").and_then(Value::as_str).map(|data| format!("data:{data}"))
}

fn menu_item(host: &str, id: &str, props: &Value, previous: Option<MenuItem>) -> MenuItem {
    let base = previous.unwrap_or(MenuItem {
        ext: host.to_string(),
        id: id.to_string(),
        parent: None,
        title: String::new(),
        contexts: vec!["page".into()],
        kind: "normal".into(),
        checked: false,
        enabled: true,
        visible: true,
        patterns: Vec::new(),
        target_patterns: Vec::new(),
    });
    let strings = |key: &str| -> Option<Vec<String>> { props.get(key).and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect()) };
    MenuItem {
        ext: host.to_string(),
        id: id.to_string(),
        parent: props.get("parentId").map(|value| value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string())).or(base.parent),
        title: props.get("title").and_then(Value::as_str).map(str::to_string).unwrap_or(base.title),
        contexts: strings("contexts").unwrap_or(base.contexts),
        kind: props.get("type").and_then(Value::as_str).map(str::to_string).unwrap_or(base.kind),
        checked: props.get("checked").and_then(Value::as_bool).unwrap_or(base.checked),
        enabled: props.get("enabled").and_then(Value::as_bool).unwrap_or(base.enabled),
        visible: props.get("visible").and_then(Value::as_bool).unwrap_or(base.visible),
        patterns: strings("documentUrlPatterns").unwrap_or(base.patterns),
        target_patterns: strings("targetUrlPatterns").unwrap_or(base.target_patterns),
    }
}
