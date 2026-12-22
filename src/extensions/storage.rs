// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{Map, Value, json};

static CACHE: Mutex<Option<HashMap<(String, String), Map<String, Value>>>> = Mutex::new(None);

fn path(data: &std::path::Path, host: &str, area: &str) -> PathBuf {
    data.join("storage").join(host).join(format!("{area}.json"))
}

fn with_area<T>(data: &std::path::Path, host: &str, area: &str, work: impl FnOnce(&mut Map<String, Value>) -> T) -> T {
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    let key = (host.to_string(), area.to_string());
    let entry = cache.entry(key).or_insert_with(|| {
        std::fs::read_to_string(path(data, host, area)).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|value| value.as_object().cloned()).unwrap_or_default()
    });
    work(entry)
}

fn persist(data: &std::path::Path, host: &str, area: &str, map: &Map<String, Value>) -> Result<(), String> {
    let file = path(data, host, area);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let temp = file.with_extension(format!("json.{:x}.tmp", rand::random::<u64>()));
    std::fs::write(&temp, Value::Object(map.clone()).to_string()).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &file).map_err(|error| error.to_string())
}

pub fn forget(host: &str) {
    if let Some(cache) = CACHE.lock().unwrap().as_mut() {
        cache.retain(|(known, _), _| known != host);
    }
}

pub fn get(map: &Map<String, Value>, keys: &Value) -> Value {
    let mut out = Map::new();
    match keys {
        Value::Null => out = map.clone(),
        Value::String(key) => {
            if let Some(value) = map.get(key) {
                out.insert(key.clone(), value.clone());
            }
        },
        Value::Array(list) => {
            for key in list.iter().filter_map(Value::as_str) {
                if let Some(value) = map.get(key) {
                    out.insert(key.to_string(), value.clone());
                }
            }
        },
        Value::Object(defaults) => {
            for (key, fallback) in defaults {
                out.insert(key.clone(), map.get(key).cloned().unwrap_or_else(|| fallback.clone()));
            }
        },
        _ => {},
    }
    Value::Object(out)
}

pub fn set(map: &mut Map<String, Value>, items: &Value) -> Value {
    let mut changes = Map::new();
    for (key, value) in items.as_object().into_iter().flatten() {
        let old = map.insert(key.clone(), value.clone());
        if old.as_ref() != Some(value) {
            let mut change = json!({ "newValue": value });
            if let Some(old) = old {
                change["oldValue"] = old;
            }
            changes.insert(key.clone(), change);
        }
    }
    Value::Object(changes)
}

pub fn remove(map: &mut Map<String, Value>, keys: &Value) -> Value {
    let list: Vec<String> = match keys {
        Value::String(key) => vec![key.clone()],
        Value::Array(items) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    };
    let mut changes = Map::new();
    for key in list {
        if let Some(old) = map.remove(&key) {
            changes.insert(key, json!({ "oldValue": old }));
        }
    }
    Value::Object(changes)
}

pub fn clear(map: &mut Map<String, Value>) -> Value {
    let changes: Map<String, Value> = map.iter().map(|(key, old)| (key.clone(), json!({ "oldValue": old }))).collect();
    map.clear();
    Value::Object(changes)
}

pub fn bytes(map: &Map<String, Value>, keys: &Value) -> u64 {
    let selected = get(map, keys);
    selected.as_object().map(|items| items.iter().map(|(key, value)| (key.len() + value.to_string().len()) as u64).sum()).unwrap_or(0)
}

pub fn disk(data: &std::path::Path, host: &str, area: &str, op: &str, arg: &Value) -> Result<(Value, Value), String> {
    let (result, changes, dirty) = with_area(data, host, area, |map| match op {
        "get" => (get(map, arg), Value::Null, None),
        "keys" => (Value::Array(map.keys().map(|key| json!(key)).collect()), Value::Null, None),
        "bytes" => (json!(bytes(map, arg)), Value::Null, None),
        "set" => {
            let changes = set(map, arg);
            (Value::Null, changes, Some(map.clone()))
        },
        "remove" => {
            let changes = remove(map, arg);
            (Value::Null, changes, Some(map.clone()))
        },
        "clear" => {
            let changes = clear(map);
            (Value::Null, changes, Some(map.clone()))
        },
        _ => (Value::Null, Value::Null, None),
    });
    if let Some(map) = dirty {
        if changes.as_object().is_some_and(|items| !items.is_empty()) {
            persist(data, host, area, &map)?;
        }
    }
    Ok((result, changes))
}
