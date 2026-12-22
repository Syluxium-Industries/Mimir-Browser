// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

#[derive(Clone)]
pub struct Ext {
    pub id: String,
    pub host: String,
    pub dir: PathBuf,
    pub manifest: Value,
    pub firefox: bool,
    pub enabled: bool,
    pub installed: u64,
    pub name: String,
    pub version: String,
    pub description: String,
    pub source: String,
    pub warnings: Vec<String>,
    pub granted: Vec<String>,
    pub pinned: bool,
    messages: HashMap<String, Value>,
    lang: String,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

pub fn host_for(id: &str) -> String {
    use sha2::Digest;
    let is_chromium = id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte));
    if is_chromium {
        return id.to_string();
    }
    let digest = sha2::Sha256::digest(id.as_bytes());
    digest.iter().take(16).flat_map(|byte| [byte >> 4, byte & 15]).map(|nibble| (b'a' + nibble) as char).collect()
}

pub fn ui_lang() -> String {
    let raw = std::env::var("LC_ALL").ok().filter(|value| !value.is_empty()).or_else(|| std::env::var("LC_MESSAGES").ok().filter(|value| !value.is_empty())).or_else(|| std::env::var("LANG").ok()).unwrap_or_else(|| "en_US".into());
    let lang = raw.split(['.', '@']).next().unwrap_or("en_US").to_string();
    if lang.is_empty() || lang == "C" || lang == "POSIX" { "en_US".into() } else { lang }
}

fn load_messages(dir: &Path, default_locale: Option<&str>, lang: &str) -> HashMap<String, Value> {
    let mut out = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    if let Some(default) = default_locale {
        order.push(default.to_string());
    }
    let base = lang.split(['_', '-']).next().unwrap_or("en").to_string();
    order.push(base);
    order.push(lang.replace('-', "_"));
    for locale in order {
        let path = dir.join("_locales").join(&locale).join("messages.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
            continue;
        };
        for (key, value) in map {
            out.insert(key.to_lowercase(), value);
        }
    }
    out
}

fn message(messages: &HashMap<String, Value>, name: &str, id: &str, lang: &str) -> Option<String> {
    match name.to_lowercase().as_str() {
        "@@extension_id" => return Some(id.to_string()),
        "@@ui_locale" => return Some(lang.to_string()),
        "@@bidi_dir" => return Some("ltr".into()),
        "@@bidi_reversed_dir" => return Some("rtl".into()),
        "@@bidi_start_edge" => return Some("left".into()),
        "@@bidi_end_edge" => return Some("right".into()),
        _ => {},
    }
    let entry = messages.get(&name.to_lowercase())?;
    let mut text = entry.get("message").and_then(Value::as_str)?.to_string();
    if let Some(placeholders) = entry.get("placeholders").and_then(Value::as_object) {
        for (key, holder) in placeholders {
            let content = holder.get("content").and_then(Value::as_str).unwrap_or_default();
            let pattern = format!("${key}$");
            let lower = text.to_lowercase();
            if let Some(at) = lower.find(&pattern.to_lowercase()) {
                text.replace_range(at..at + pattern.len(), content);
            }
        }
    }
    Some(text.replace("$$", "$"))
}

fn resolve_value(value: &mut Value, messages: &HashMap<String, Value>, id: &str, lang: &str) {
    match value {
        Value::String(text) => {
            if let Some(inner) = text.strip_prefix("__MSG_").and_then(|rest| rest.strip_suffix("__")) {
                if let Some(found) = message(messages, inner, id, lang) {
                    *text = found;
                }
            }
        },
        Value::Array(items) => items.iter_mut().for_each(|item| resolve_value(item, messages, id, lang)),
        Value::Object(map) => map.values_mut().for_each(|item| resolve_value(item, messages, id, lang)),
        _ => {},
    }
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    let mut in_string = false;
    while index < chars.len() {
        let character = chars[index];
        if in_string {
            out.push(character);
            if character == '\\' && index + 1 < chars.len() {
                out.push(chars[index + 1]);
                index += 2;
                continue;
            }
            if character == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if character == '"' {
            in_string = true;
            out.push(character);
            index += 1;
            continue;
        }
        if character == '/' && chars.get(index + 1) == Some(&'/') {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if character == '/' && chars.get(index + 1) == Some(&'*') {
            index += 2;
            while index + 1 < chars.len() && !(chars[index] == '*' && chars[index + 1] == '/') {
                index += 1;
            }
            index += 2;
            continue;
        }
        out.push(character);
        index += 1;
    }
    out
}

pub fn read_manifest(dir: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).map_err(|_| "This is not an extension: it has no manifest.json.".to_string())?;
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).or_else(|_| serde_json::from_str(&strip_comments(text))).map_err(|error| format!("The extension's manifest.json could not be read: {error}"))
}

fn gecko_id(manifest: &Value) -> Option<String> {
    manifest.pointer("/browser_specific_settings/gecko/id").or_else(|| manifest.pointer("/applications/gecko/id")).and_then(Value::as_str).map(str::to_string)
}

fn id_from_key(key: &str) -> Option<String> {
    use base64::Engine;
    use sha2::Digest;
    let bytes = base64::engine::general_purpose::STANDARD.decode(key.split_whitespace().collect::<String>()).ok()?;
    let digest = sha2::Sha256::digest(&bytes);
    Some(digest.iter().take(16).flat_map(|byte| [byte >> 4, byte & 15]).map(|nibble| (b'a' + nibble) as char).collect())
}

impl Ext {
    pub fn open(dir: PathBuf, id: String, enabled: bool, installed: u64, source: String, firefox_hint: Option<bool>) -> Result<Ext, String> {
        let raw = read_manifest(&dir)?;
        let lang = ui_lang();
        let default_locale = raw.get("default_locale").and_then(Value::as_str).map(str::to_string);
        let messages = load_messages(&dir, default_locale.as_deref(), &lang);
        let mut manifest = raw.clone();
        resolve_value(&mut manifest, &messages, &id, &lang);
        let firefox = firefox_hint.unwrap_or_else(|| gecko_id(&raw).is_some() || raw.pointer("/background/scripts").is_some() && raw.get("manifest_version").and_then(Value::as_u64) == Some(3));
        let text = |key: &str| manifest.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        Ok(Ext {
            host: host_for(&id),
            id,
            dir,
            name: text("name"),
            version: text("version"),
            description: text("description"),
            firefox,
            enabled,
            installed,
            source,
            warnings: Vec::new(),
            granted: Vec::new(),
            pinned: true,
            messages,
            lang,
            manifest,
        })
    }

    pub fn messages(&self) -> Value {
        Value::Object(self.messages.iter().map(|(key, value)| (key.clone(), value.clone())).collect())
    }

    pub fn ui_lang(&self) -> String {
        self.lang.clone()
    }

    pub fn icon_path(&self, size: u32) -> Option<PathBuf> {
        let pick = |value: &Value| -> Option<String> {
            match value {
                Value::String(path) => Some(path.clone()),
                Value::Object(map) => {
                    let mut sizes: Vec<(u32, String)> = map.iter().filter_map(|(key, path)| Some((key.parse::<u32>().ok()?, path.as_str()?.to_string()))).collect();
                    sizes.sort_by_key(|(known, _)| *known);
                    sizes.iter().find(|(known, _)| *known >= size).or(sizes.last()).map(|(_, path)| path.clone())
                },
                _ => None,
            }
        };
        let candidates = ["/action/default_icon", "/browser_action/default_icon", "/page_action/default_icon", "/icons"];
        candidates
            .iter()
            .filter_map(|pointer| self.manifest.pointer(pointer))
            .filter_map(pick)
            .map(|path| self.dir.join(path.trim_start_matches('/')))
            .find(|path| path.is_file())
    }

    pub fn action_popup(&self) -> Option<String> {
        ["/action/default_popup", "/browser_action/default_popup", "/page_action/default_popup"].iter().find_map(|pointer| self.manifest.pointer(pointer).and_then(Value::as_str)).filter(|path| !path.is_empty()).map(str::to_string)
    }

    pub fn has_action(&self) -> bool {
        ["action", "browser_action", "page_action"].iter().any(|key| self.manifest.get(*key).is_some())
    }

    pub fn options_page(&self) -> Option<String> {
        self.manifest.pointer("/options_ui/page").or_else(|| self.manifest.get("options_page")).and_then(Value::as_str).map(str::to_string)
    }

    pub fn permissions(&self) -> Vec<String> {
        let mut out = Vec::new();
        for key in ["permissions", "host_permissions"] {
            for item in self.manifest.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                out.push(item.to_string());
            }
        }
        for item in self.granted.iter().filter(|item| !item.starts_with("data:")) {
            if !out.contains(item) {
                out.push(item.clone());
            }
        }
        out
    }

    pub fn data_collection(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .manifest
            .pointer("/browser_specific_settings/gecko/data_collection_permissions/required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|item| *item != "none")
            .map(str::to_string)
            .collect();
        for item in &self.granted {
            if let Some(category) = item.strip_prefix("data:") {
                if !out.iter().any(|known| known == category) {
                    out.push(category.to_string());
                }
            }
        }
        out
    }

    pub fn optional_data_collection(&self) -> Vec<String> {
        self.manifest
            .pointer("/browser_specific_settings/gecko/data_collection_permissions/optional")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    }

    pub fn optional_permissions(&self) -> Vec<String> {
        ["optional_permissions", "optional_host_permissions"].iter().flat_map(|key| self.manifest.get(*key).and_then(Value::as_array).cloned().unwrap_or_default()).filter_map(|value| value.as_str().map(str::to_string)).collect()
    }

    pub fn has_permission(&self, name: &str) -> bool {
        self.permissions().iter().any(|known| known == name)
    }

    pub fn host_patterns(&self) -> Vec<String> {
        self.permissions().into_iter().filter(|item| item.contains("://") || item == "<all_urls>").collect()
    }

    pub fn content_scripts_for(&self, url: &str, top: bool, registered: &[Value]) -> Vec<Value> {
        let mut out = Vec::new();
        let declared = self.manifest.get("content_scripts").and_then(Value::as_array).cloned().unwrap_or_default();
        for entry in declared.iter().chain(registered.iter()) {
            let all_frames = entry.get("all_frames").or_else(|| entry.get("allFrames")).and_then(Value::as_bool).unwrap_or(false);
            if !top && !all_frames {
                continue;
            }
            let list = |key: &str, alt: &str| -> Vec<String> { entry.get(key).or_else(|| entry.get(alt)).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() };
            let matches = list("matches", "matches");
            let excludes = list("exclude_matches", "excludeMatches");
            let include_globs = list("include_globs", "includeGlobs");
            let exclude_globs = list("exclude_globs", "excludeGlobs");
            if !crate::extensions::api::matches_any(&matches, url) || crate::extensions::api::matches_any(&excludes, url) {
                continue;
            }
            if !include_globs.is_empty() && !include_globs.iter().any(|glob| crate::extensions::api::glob(glob, url)) {
                continue;
            }
            if exclude_globs.iter().any(|glob| crate::extensions::api::glob(glob, url)) {
                continue;
            }
            let read = |path: &str| std::fs::read_to_string(self.dir.join(path.trim_start_matches('/'))).ok();
            let pieces = |key: &str| -> Vec<(Option<String>, Option<String>)> {
                entry.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(|item| match item {
                    Value::String(path) => Some((Some(path.clone()), None)),
                    Value::Object(map) => Some((map.get("file").and_then(Value::as_str).map(str::to_string), map.get("code").and_then(Value::as_str).map(str::to_string))),
                    _ => None,
                }).collect()
            };
            let js: Vec<Value> = pieces("js").into_iter().filter_map(|(file, code)| match (file, code) {
                (_, Some(code)) => Some(json!({ "file": "user-script.js", "code": code })),
                (Some(path), None) => read(&path).map(|code| json!({ "file": path, "code": code })),
                _ => None,
            }).collect();
            let css: Vec<String> = pieces("css").into_iter().filter_map(|(file, code)| code.or_else(|| file.and_then(|path| read(&path)))).collect();
            let run_at = entry.get("run_at").or_else(|| entry.get("runAt")).and_then(Value::as_str).unwrap_or("document_idle");
            let world = match entry.get("world").and_then(Value::as_str).unwrap_or("ISOLATED") {
                "MAIN" => "MAIN",
                _ => "ISOLATED",
            };
            out.push(json!({ "js": js, "css": css, "runAt": run_at, "world": world }));
        }
        out
    }

    pub fn web_accessible(&self, path: &str) -> bool {
        let path = path.trim_start_matches('/');
        let glob_match = |pattern: &str| crate::extensions::api::glob(pattern.trim_start_matches('/'), path);
        match self.manifest.get("web_accessible_resources") {
            Some(Value::Array(items)) => items.iter().any(|item| match item {
                Value::String(pattern) => glob_match(pattern),
                Value::Object(entry) => entry.get("resources").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).any(glob_match),
                _ => false,
            }),
            _ => false,
        }
    }
}

pub fn load(data: &Path) -> Vec<Ext> {
    let Ok(text) = std::fs::read_to_string(data.join("registry.json")) else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let folder = item.get("folder")?.as_str()?.to_string();
            let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let installed = item.get("installed").and_then(Value::as_u64).unwrap_or(0);
            let source = item.get("source").and_then(Value::as_str).unwrap_or_default().to_string();
            let firefox = item.get("firefox").and_then(Value::as_bool);
            let granted: Vec<String> = item.get("granted").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            let pinned = item.get("pinned").and_then(Value::as_bool).unwrap_or(true);
            Ext::open(data.join("installed").join(folder), id, enabled, installed, source, firefox).ok().map(|mut ext| {
                ext.granted = granted;
                ext.pinned = pinned;
                ext
            })
        })
        .collect()
}

pub fn save(data: &Path, exts: &[Ext]) -> Result<(), String> {
    let items: Vec<Value> = exts
        .iter()
        .map(|ext| {
            json!({
                "id": ext.id, "folder": ext.dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
                "enabled": ext.enabled, "installed": ext.installed, "source": ext.source, "firefox": ext.firefox, "granted": ext.granted, "pinned": ext.pinned,
            })
        })
        .collect();
    let path = data.join("registry.json");
    let temp = data.join("registry.json.tmp");
    std::fs::write(&temp, serde_json::to_string_pretty(&Value::Array(items)).unwrap_or_default()).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn finish_install(data: &Path, staged: PathBuf, id: String, firefox: bool, source: String, existing: &[Ext]) -> Result<Ext, String> {
    let host = host_for(&id);
    let installed_root = data.join("installed");
    std::fs::create_dir_all(&installed_root).map_err(|error| error.to_string())?;
    let folder = format!("{host}-{}", now());
    let target = installed_root.join(&folder);
    std::fs::rename(&staged, &target).map_err(|error| format!("The extension could not be installed: {error}"))?;
    let previous = existing.iter().find(|ext| ext.host == host);
    let enabled = previous.map(|ext| ext.enabled).unwrap_or(true);
    let mut ext = Ext::open(target, id, enabled, now(), source, Some(firefox))?;
    ext.pinned = previous.map(|ext| ext.pinned).unwrap_or_else(|| existing.iter().filter(|known| known.pinned).count() < 5);
    ext.granted = previous.map(|ext| ext.granted.clone()).unwrap_or_default();
    if let Some(previous) = previous {
        let _ = std::fs::remove_dir_all(&previous.dir);
    }
    Ok(ext)
}

fn staging(data: &Path) -> Result<PathBuf, String> {
    let dir = data.join("staging").join(format!("{}-{:x}", now(), rand::random::<u32>()));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

pub fn install_file(data: &Path, path: &Path, existing: &[Ext]) -> Result<Ext, String> {
    if path.is_dir() {
        let manifest = read_manifest(path)?;
        let staged = staging(data)?;
        copy_dir(path, &staged)?;
        let firefox = gecko_id(&manifest).is_some();
        let id = gecko_id(&manifest)
            .or_else(|| manifest.get("key").and_then(Value::as_str).and_then(id_from_key))
            .unwrap_or_else(|| host_for(&path.canonicalize().unwrap_or(path.to_path_buf()).to_string_lossy()));
        return finish_install(data, staged, id, firefox, format!("folder:{}", path.display()), existing);
    }
    let bytes = std::fs::read(path).map_err(|error| format!("The file could not be read: {error}"))?;
    install_bytes(data, &bytes, &path.display().to_string(), existing)
}

pub fn install_bytes(data: &Path, bytes: &[u8], source: &str, existing: &[Ext]) -> Result<Ext, String> {
    let root = staging(data)?;
    let lower = source.to_ascii_lowercase();
    let hint = [".xpi", ".crx", ".zip"].iter().find(|ending| lower.ends_with(*ending)).map(|ending| &ending[1..]);
    let installed = match webext::package::install_bytes_with_hint(bytes, hint, &root, &webext::package::InstallOptions::default()) {
        Ok(installed) => installed,
        Err(message) => {
            let _ = std::fs::remove_dir_all(&root);
            return Err(message);
        },
    };
    let firefox = matches!(installed.family, webext::manifest::Family::Firefox);
    let result = finish_install(data, installed.dir.clone(), installed.id.clone(), firefox, source.to_string(), existing);
    let _ = std::fs::remove_dir_all(&root);
    result.map(|mut ext| {
        ext.warnings = installed.warnings;
        ext
    })
}

pub fn store_download_url(link: &str) -> Result<String, String> {
    webext::package::resolve_download_url(link)
}

pub fn download(url: &str) -> Result<Vec<u8>, String> {
    let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(120))).build().new_agent();
    let mut response = agent.get(url).header("User-Agent", concat!("Mimir/", env!("CARGO_PKG_VERSION"))).call().map_err(|error| format!("The extension could not be downloaded: {error}"))?;
    let status = response.status().as_u16();
    if status >= 400 {
        return Err(format!("The extension could not be downloaded (the store answered {status})."));
    }
    response.body_mut().with_config().limit(256 * 1024 * 1024).read_to_vec().map_err(|error| format!("The extension could not be downloaded: {error}"))
}
