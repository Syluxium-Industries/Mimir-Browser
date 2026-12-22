// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

use serde_json::Value;
use webext::dnr::{Engine, ExtensionConfig, RequestDetails, ResourceType, RuleResource, Verdict};

use super::Ext;

static ENGINE: OnceLock<RwLock<Engine>> = OnceLock::new();
static LOADED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);

fn engine() -> &'static RwLock<Engine> {
    ENGINE.get_or_init(|| RwLock::new(Engine::new()))
}

fn wants_rules(ext: &Ext) -> bool {
    ext.has_permission("declarativeNetRequest") || ext.has_permission("declarativeNetRequestWithHostAccess") || ext.manifest.get("declarative_net_request").is_some()
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

pub fn sync(exts: &[Ext], storage: &std::path::Path) {
    let wanted: Vec<&Ext> = exts.iter().filter(|ext| ext.enabled && wants_rules(ext)).collect();
    let wanted_hosts: Vec<String> = wanted.iter().map(|ext| format!("{}|{}", ext.host, ext.dir.display())).collect();
    let mut loaded = LOADED.lock().unwrap();
    if *loaded == wanted_hosts {
        return;
    }
    let mut engine = engine().write().unwrap();
    for id in engine.extension_ids() {
        engine.remove_extension(&id);
    }
    for ext in &wanted {
        let mut config = ExtensionConfig::new(&ext.host, ext.dir.clone());
        config.rule_resources = RuleResource::from_manifest(&ext.manifest);
        config.storage_dir = Some(storage.join(&ext.host));
        config.feedback_permission = ext.has_permission("declarativeNetRequestFeedback");
        config.base_url = Some(format!("{}://{}", super::SCHEME, ext.host));
        if let Err(error) = engine.add_extension(config) {
            eprintln!("mimir extensions: rules for {} could not load: {error}", ext.name);
        }
    }
    let hosts: HashSet<String> = wanted.iter().map(|ext| ext.host.clone()).collect();
    let patterns: Vec<(String, Vec<String>)> = wanted.iter().map(|ext| (ext.host.clone(), ext.host_patterns())).collect();
    engine.set_host_access(Box::new(move |id: &str, url: &url::Url, _initiator: Option<&url::Url>| {
        hosts.contains(id) && patterns.iter().any(|(host, list)| host == id && (list.is_empty() || super::api::matches_any(list, url.as_str())))
    }));
    ACTIVE.store(!wanted.is_empty(), Ordering::SeqCst);
    *loaded = wanted_hosts;
}

pub fn call(ext: &Ext, method: &str, args: &Value) -> Result<Value, String> {
    let first = args.get(0).cloned().unwrap_or(Value::Null);
    let mut engine = engine().write().unwrap();
    if !engine.extension_ids().iter().any(|id| id == &ext.host) {
        let mut config = ExtensionConfig::new(&ext.host, ext.dir.clone());
        config.rule_resources = RuleResource::from_manifest(&ext.manifest);
        if let Some(runtime) = super::runtime() {
            config.storage_dir = Some(runtime.data.join("storage").join(&ext.host));
        }
        config.feedback_permission = ext.has_permission("declarativeNetRequestFeedback");
        config.base_url = Some(format!("{}://{}", super::SCHEME, ext.host));
        engine.add_extension(config)?;
        ACTIVE.store(true, Ordering::SeqCst);
        LOADED.lock().unwrap().push(format!("{}|{}", ext.host, ext.dir.display()));
    }
    engine.call(&ext.host, method, &first)
}

fn resource_type(kind: &str) -> ResourceType {
    match kind {
        "main_frame" => ResourceType::MainFrame,
        "sub_frame" => ResourceType::SubFrame,
        "stylesheet" => ResourceType::Stylesheet,
        "script" => ResourceType::Script,
        "image" => ResourceType::Image,
        "font" => ResourceType::Font,
        "object" => ResourceType::Object,
        "xmlhttprequest" => ResourceType::Xmlhttprequest,
        "ping" => ResourceType::Ping,
        "csp_report" => ResourceType::CspReport,
        "media" => ResourceType::Media,
        "websocket" => ResourceType::Websocket,
        _ => ResourceType::Other,
    }
}

pub fn check(url: &str, kind: &str, method: &str, initiator: Option<&str>, tab: i64) -> Option<crate::ubo::Decision> {
    if !active() {
        return None;
    }
    if kind == "main_frame" {
        if let Ok(mut engine) = engine().write() {
            engine.on_tab_navigated(tab);
        }
    }
    let mut details = RequestDetails::new(url, resource_type(kind)).method(&method.to_ascii_lowercase()).tab(tab);
    if let Some(initiator) = initiator.filter(|text| !text.is_empty()) {
        details = details.initiator(initiator);
    }
    let outcome = engine().read().ok()?.evaluate(&details);
    if std::env::var_os("MIMIR_EXT_LOG").is_some() && outcome.verdict != Verdict::Allow {
        eprintln!("mimir extension rules: {:?} {kind} {url}", outcome.verdict);
    }
    match outcome.verdict {
        Verdict::Allow => None,
        Verdict::Block => Some(crate::ubo::Decision { cancel: true, redirect: None }),
        Verdict::Redirect(target) | Verdict::Upgrade(target) => Some(crate::ubo::Decision { cancel: false, redirect: Some(target) }),
    }
}

fn details_for(url: &str, kind: &str, method: &str, initiator: Option<&str>, tab: i64) -> RequestDetails {
    let mut details = RequestDetails::new(url, resource_type(kind)).method(&method.to_ascii_lowercase()).tab(tab);
    if let Some(initiator) = initiator.filter(|text| !text.is_empty()) {
        details = details.initiator(initiator);
    }
    details
}

pub fn request_headers(url: &str, kind: &str, method: &str, initiator: Option<&str>, tab: i64, headers: &mut Vec<(String, String)>) -> bool {
    if !active() {
        return false;
    }
    let Ok(engine) = engine().read() else {
        return false;
    };
    let outcome = engine.evaluate(&details_for(url, kind, method, initiator, tab));
    if outcome.request_headers.is_empty() {
        return false;
    }
    webext::dnr::apply_request_header_changes(headers, &outcome.request_headers);
    true
}

pub fn response_headers(url: &str, kind: &str, method: &str, initiator: Option<&str>, tab: i64, headers: &mut Vec<(String, String)>) -> bool {
    if !active() {
        return false;
    }
    let Ok(engine) = engine().read() else {
        return false;
    };
    let outcome = engine.evaluate_response_headers(&details_for(url, kind, method, initiator, tab), headers);
    if outcome.response_headers.is_empty() {
        return false;
    }
    webext::dnr::apply_response_header_changes(headers, &outcome.response_headers);
    true
}

pub fn badge(host: &str, tab: i64) -> Option<String> {
    if !active() {
        return None;
    }
    engine().read().ok()?.badge_text(host, tab)
}

pub fn tab_removed(tab: i64) {
    if active() {
        if let Ok(mut engine) = engine().write() {
            engine.on_tab_removed(tab);
        }
    }
}
