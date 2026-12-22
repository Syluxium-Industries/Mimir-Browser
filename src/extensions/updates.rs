// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Duration;

use serde_json::Value;

use super::Ext;

static RUNNING: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let parts = |text: &str| -> Vec<u64> { text.split(['.', '-']).map(|part| part.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect() };
    let (left, right) = (parts(a), parts(b));
    for index in 0..left.len().max(right.len()) {
        let order = left.get(index).copied().unwrap_or(0).cmp(&right.get(index).copied().unwrap_or(0));
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(60))).build().new_agent()
}

fn get_text(url: &str) -> Option<String> {
    let mut response = agent().get(url).header("User-Agent", concat!("Mimir/", env!("CARGO_PKG_VERSION"))).call().ok()?;
    if response.status().as_u16() >= 400 {
        return None;
    }
    response.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string().ok()
}

fn attribute(xml: &str, tag: &str, name: &str) -> Option<String> {
    let at = xml.find(&format!("<{tag}"))?;
    let rest = &xml[at..];
    let end = rest.find('>')?;
    let element = &rest[..end];
    let key = format!("{name}=\"");
    let start = element.find(&key)? + key.len();
    let stop = element[start..].find('"')? + start;
    Some(element[start..stop].replace("&amp;", "&"))
}

enum Store {
    Chrome,
    Edge,
    Firefox,
    Opera(String),
}

fn store_of(ext: &Ext) -> Option<Store> {
    let source = ext.source.to_ascii_lowercase();
    if source.contains("microsoftedge") {
        return Some(Store::Edge);
    }
    if source.contains("addons.mozilla") || ext.firefox && !source.starts_with("folder:") && source.contains("mozilla") {
        return Some(Store::Firefox);
    }
    if source.contains("addons.opera.com") {
        return Some(Store::Opera(ext.source.clone()));
    }
    if source.contains("chromewebstore") || source.contains("chrome.google.com") || source.contains("clients2.google.com") {
        return Some(Store::Chrome);
    }
    let update = ext.manifest.get("update_url").and_then(Value::as_str).unwrap_or_default();
    if update.contains("clients2.google.com") {
        return Some(Store::Chrome);
    }
    if update.contains("edge.microsoft.com") {
        return Some(Store::Edge);
    }
    if ext.firefox && ext.manifest.pointer("/browser_specific_settings/gecko/id").is_some() && !source.starts_with("folder:") && !source.ends_with(".xpi") {
        return Some(Store::Firefox);
    }
    None
}

pub fn has_store(ext: &Ext) -> bool {
    store_of(ext).is_some()
}

fn newer_download(ext: &Ext) -> Result<Option<(String, String)>, String> {
    let Some(store) = store_of(ext) else {
        return Ok(None);
    };
    match store {
        Store::Chrome | Store::Edge => {
            let base = if matches!(store, Store::Edge) { "https://edge.microsoft.com/extensionwebstorebase/v1/crx" } else { "https://clients2.google.com/service/update2/crx" };
            let url = format!("{base}?response=updatecheck&prodversion={}&acceptformat=crx2,crx3&x=id%3D{}%26v%3D{}%26uc", webext::package::CHROME_PRODVERSION, ext.id, ext.version);
            let xml = get_text(&url).ok_or("The store could not be reached.")?;
            let status = attribute(&xml, "updatecheck", "status").unwrap_or_default();
            if status != "ok" {
                return Ok(None);
            }
            let version = attribute(&xml, "updatecheck", "version").unwrap_or_default();
            let link = attribute(&xml, "updatecheck", "codebase").ok_or("The store gave no download link.")?;
            Ok((compare_versions(&version, &ext.version) == Ordering::Greater).then_some((version, link)))
        },
        Store::Firefox => {
            let url = format!("https://addons.mozilla.org/api/v5/addons/addon/{}/", urlencode(&ext.id));
            let text = get_text(&url).ok_or("Firefox Add-ons could not be reached.")?;
            let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
            let version = value.pointer("/current_version/version").and_then(Value::as_str).unwrap_or_default().to_string();
            let link = value.pointer("/current_version/file/url").and_then(Value::as_str).unwrap_or_default().to_string();
            Ok((!link.is_empty() && compare_versions(&version, &ext.version) == Ordering::Greater).then_some((version, link)))
        },
        Store::Opera(source) => {
            let link = webext::package::resolve_download_url(&source)?;
            Ok(Some((String::new(), link)))
        },
    }
}

fn urlencode(text: &str) -> String {
    text.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-._~@".contains(&byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect()
}

pub struct Report {
    pub updated: Vec<String>,
    pub failed: Vec<String>,
    pub checked: usize,
}

pub fn check_now() -> Report {
    let mut report = Report { updated: Vec::new(), failed: Vec::new(), checked: 0 };
    if RUNNING.swap(true, AtomicOrdering::SeqCst) {
        return report;
    }
    for ext in super::list() {
        if !has_store(&ext) {
            continue;
        }
        report.checked += 1;
        match newer_download(&ext) {
            Ok(Some((version, link))) => match webext::package::download(&link) {
                Ok(bytes) => {
                    let hint = if ext.firefox { "update.xpi".to_string() } else { "update.crx".to_string() };
                    let before = ext.version.clone();
                    match super::install_bytes_from(&bytes, &hint, &ext.source) {
                        Ok(new) if compare_versions(&new.version, &before) == Ordering::Greater => report.updated.push(format!("{} {}", new.name, new.version)),
                        Ok(_) => {},
                        Err(error) => report.failed.push(format!("{}: {error}", ext.name)),
                    }
                    let _ = version;
                },
                Err(error) => report.failed.push(format!("{}: {error}", ext.name)),
            },
            Ok(None) => {},
            Err(error) => report.failed.push(format!("{}: {error}", ext.name)),
        }
    }
    RUNNING.store(false, AtomicOrdering::SeqCst);
    report
}

pub fn start_schedule() {
    if STARTED.swap(true, AtomicOrdering::SeqCst) || std::env::var_os("MIMIR_TEST").is_some() {
        return;
    }
    let _ = std::thread::Builder::new().name("mimir-extension-updates".into()).spawn(|| {
        std::thread::sleep(Duration::from_secs(90));
        loop {
            let report = check_now();
            for line in &report.updated {
                eprintln!("mimir extensions: updated {line}");
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
}
