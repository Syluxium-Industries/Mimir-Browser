// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::{Value, json};

pub const DEFAULT_STORE: &str = "firefox-default";
pub const COLORS: [&str; 9] = ["blue", "turquoise", "green", "yellow", "orange", "red", "pink", "purple", "toolbar"];
pub const ICONS: [&str; 13] = ["fingerprint", "briefcase", "dollar", "cart", "circle", "gift", "vacation", "food", "fruit", "pet", "tree", "chill", "fence"];

#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub color: String,
    pub icon: String,
}

#[derive(Default)]
struct Store {
    loaded: bool,
    containers: Vec<Container>,
    rules: BTreeMap<String, String>,
    next: u64,
    generation: u64,
}

static REMOVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn take_removed() -> Vec<String> {
    std::mem::take(&mut *REMOVED.lock().unwrap())
}

static STORE: Mutex<Store> = Mutex::new(Store { loaded: false, containers: Vec::new(), rules: BTreeMap::new(), next: 1, generation: 0 });

fn path() -> Option<std::path::PathBuf> {
    crate::bookmarks::data_dir().map(|dir| dir.join("containers.json"))
}

fn with<T>(work: impl FnOnce(&mut Store) -> T) -> T {
    let mut store = STORE.lock().unwrap();
    if !store.loaded {
        store.loaded = true;
        let saved = path().and_then(|path| std::fs::read_to_string(path).ok()).and_then(|text| serde_json::from_str::<Value>(&text).ok());
        match saved {
            Some(value) => {
                store.containers = value
                    .get("containers")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|item| {
                        Some(Container {
                            id: item.get("id")?.as_str()?.to_string(),
                            name: item.get("name")?.as_str()?.to_string(),
                            color: item.get("color").and_then(Value::as_str).unwrap_or("blue").to_string(),
                            icon: item.get("icon").and_then(Value::as_str).unwrap_or("circle").to_string(),
                        })
                    })
                    .collect();
                store.rules = value.get("rules").and_then(Value::as_object).map(|map| map.iter().filter_map(|(site, id)| Some((site.clone(), id.as_str()?.to_string()))).collect()).unwrap_or_default();
                store.next = value.get("next").and_then(Value::as_u64).unwrap_or(1);
            },
            None => {
                for (name, color, icon) in [("Personal", "blue", "fingerprint"), ("Work", "orange", "briefcase"), ("Banking", "green", "dollar"), ("Shopping", "pink", "cart")] {
                    let id = format!("firefox-container-{}", store.next);
                    store.next += 1;
                    store.containers.push(Container { id, name: name.into(), color: color.into(), icon: icon.into() });
                }
            },
        }
    }
    work(&mut store)
}

fn save(store: &mut Store) {
    store.generation += 1;
    let value = json!({
        "containers": store.containers.iter().map(|container| json!({ "id": container.id, "name": container.name, "color": container.color, "icon": container.icon })).collect::<Vec<_>>(),
        "rules": store.rules,
        "next": store.next,
    });
    if let Some(path) = path() {
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, value.to_string()).is_ok() {
            let _ = std::fs::rename(&temp, &path);
        }
    }
}

pub fn list() -> Vec<Container> {
    if crate::instance::private() {
        return Vec::new();
    }
    with(|store| store.containers.clone())
}

pub fn generation() -> u64 {
    with(|store| store.generation)
}

pub fn get(id: &str) -> Option<Container> {
    with(|store| store.containers.iter().find(|container| container.id == id).cloned())
}

pub fn create(name: &str, color: &str, icon: &str) -> Container {
    with(|store| {
        let id = format!("firefox-container-{}", store.next);
        store.next += 1;
        let container = Container { id, name: clean_name(name), color: pick(color, &COLORS, "blue"), icon: pick(icon, &ICONS, "circle") };
        store.containers.push(container.clone());
        save(store);
        container
    })
}

pub fn update(id: &str, name: Option<&str>, color: Option<&str>, icon: Option<&str>) -> Option<Container> {
    with(|store| {
        let container = store.containers.iter_mut().find(|container| container.id == id)?;
        if let Some(name) = name {
            container.name = clean_name(name);
        }
        if let Some(color) = color {
            container.color = pick(color, &COLORS, &container.color.clone());
        }
        if let Some(icon) = icon {
            container.icon = pick(icon, &ICONS, &container.icon.clone());
        }
        let updated = container.clone();
        save(store);
        Some(updated)
    })
}

pub fn remove(id: &str) -> Option<Container> {
    let removed = with(|store| {
        let index = store.containers.iter().position(|container| container.id == id)?;
        let removed = store.containers.remove(index);
        store.rules.retain(|_, rule| rule != id);
        save(store);
        Some(removed)
    });
    if removed.is_some() {
        if let Some(dir) = crate::instance::chromium_dir() {
            let _ = std::fs::remove_dir_all(dir.join("containers").join(id));
        }
        REMOVED.lock().unwrap().push(id.to_string());
    }
    removed
}

pub fn move_container(id: &str, to: usize) {
    with(|store| {
        if let Some(index) = store.containers.iter().position(|container| container.id == id) {
            let container = store.containers.remove(index);
            let to = to.min(store.containers.len());
            store.containers.insert(to, container);
            save(store);
        }
    });
}

pub fn rules() -> Vec<(String, String)> {
    with(|store| store.rules.iter().map(|(site, id)| (site.clone(), id.clone())).collect())
}

pub fn site_of(url: &url::Url) -> Option<String> {
    url.host_str().map(|host| host.trim_start_matches("www.").to_ascii_lowercase())
}

pub fn rule_for(url: &url::Url) -> Option<String> {
    let site = site_of(url)?;
    with(|store| {
        let mut candidate = site.as_str();
        loop {
            if let Some(id) = store.rules.get(candidate) {
                return Some(id.clone());
            }
            let (_, rest) = candidate.split_once('.')?;
            if !rest.contains('.') {
                return None;
            }
            candidate = rest;
        }
    })
}

pub fn set_rule(site: &str, id: Option<&str>) {
    with(|store| {
        match id {
            Some(id) => drop(store.rules.insert(site.trim_start_matches("www.").to_ascii_lowercase(), id.to_string())),
            None => drop(store.rules.remove(site.trim_start_matches("www.").to_ascii_lowercase().as_str())),
        }
        save(store);
    });
}

fn clean_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() { "Container".into() } else { name.chars().take(60).collect() }
}

fn pick(wanted: &str, allowed: &[&str], fallback: &str) -> String {
    if allowed.contains(&wanted) { wanted.to_string() } else { fallback.to_string() }
}

pub fn color_code(color: &str) -> &'static str {
    match color {
        "blue" => "#37adff",
        "turquoise" => "#00c79a",
        "green" => "#51cd00",
        "yellow" => "#ffcb00",
        "orange" => "#ff9f00",
        "red" => "#ff613d",
        "pink" => "#ff4bda",
        "purple" => "#af51f5",
        _ => "#7c7c7d",
    }
}

pub fn color32(color: &str) -> egui::Color32 {
    let hex = color_code(color).trim_start_matches('#');
    let part = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or(128);
    egui::Color32::from_rgb(part(0), part(2), part(4))
}

pub fn identity_json(container: &Container) -> Value {
    json!({
        "cookieStoreId": container.id,
        "name": container.name,
        "color": container.color,
        "colorCode": color_code(&container.color),
        "icon": container.icon,
        "iconUrl": format!("resource://usercontext-content/{}.svg", container.icon),
    })
}
