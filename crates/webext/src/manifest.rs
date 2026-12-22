// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::matchpattern::{Flavor, MatchPattern, MatchSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
}

impl Family {
    pub fn flavor(self) -> Flavor {
        match self {
            Family::Chromium => Flavor::Chromium,
            Family::Firefox => Flavor::Firefox,
        }
    }

    pub fn promise_api(self) -> bool {
        self == Family::Firefox
    }

    pub fn api_namespace(self) -> &'static str {
        match self {
            Family::Chromium => "chrome",
            Family::Firefox => "browser",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IconSet {
    pub single: Option<String>,
    pub sizes: BTreeMap<u32, String>,
}

impl IconSet {
    pub fn is_empty(&self) -> bool {
        self.single.is_none() && self.sizes.is_empty()
    }

    pub fn best(&self, size: u32) -> Option<&str> {
        if let Some((_, path)) = self.sizes.range(size..).next() {
            return Some(path);
        }
        if let Some((_, path)) = self.sizes.iter().next_back() {
            return Some(path);
        }
        self.single.as_deref()
    }

    pub fn paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = self.sizes.values().map(String::as_str).collect();
        if let Some(single) = &self.single {
            paths.push(single);
        }
        paths
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Background {
    pub scripts: Vec<String>,
    pub page: Option<String>,
    pub service_worker: Option<String>,
    pub module: bool,
    pub persistent: Option<bool>,
    pub preferred_environment: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunAt {
    DocumentStart,
    DocumentEnd,
    #[default]
    DocumentIdle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum World {
    #[default]
    Isolated,
    Main,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentScript {
    pub matches: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub js: Vec<String>,
    pub css: Vec<String>,
    pub run_at: RunAt,
    pub all_frames: bool,
    pub match_about_blank: bool,
    pub match_origin_as_fallback: bool,
    pub world: World,
}

impl ContentScript {
    pub fn match_set(&self, family: Family) -> (MatchSet, Vec<String>) {
        MatchSet::parse(&self.matches, &self.exclude_matches, &self.include_globs, &self.exclude_globs, family.flavor())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Action,
    BrowserAction,
    PageAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub kind: ActionKind,
    pub default_popup: Option<String>,
    pub default_icon: IconSet,
    pub default_title: Option<String>,
    pub show_matches: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptionsPage {
    pub page: String,
    pub open_in_tab: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebAccessibleResource {
    pub resources: Vec<String>,
    pub matches: Vec<String>,
    pub extension_ids: Vec<String>,
    pub use_dynamic_url: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Command {
    pub description: Option<String>,
    pub suggested_key: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleResource {
    pub id: String,
    pub enabled: bool,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentSecurityPolicy {
    pub extension_pages: Option<String>,
    pub sandbox: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarKind {
    SidebarAction,
    SidePanel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sidebar {
    pub kind: SidebarKind,
    pub path: Option<String>,
    pub icon: IconSet,
    pub title: Option<String>,
    pub open_at_install: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeckoSettings {
    pub id: Option<String>,
    pub strict_min_version: Option<String>,
    pub strict_max_version: Option<String>,
    pub update_url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternallyConnectable {
    pub matches: Vec<String>,
    pub ids: Vec<String>,
    pub accepts_tls_channel_id: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Manifest {
    pub manifest_version: u32,
    pub name: String,
    pub short_name: Option<String>,
    pub version: String,
    pub version_name: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    pub homepage_url: Option<String>,
    pub default_locale: Option<String>,
    pub icons: IconSet,
    pub background: Option<Background>,
    pub content_scripts: Vec<ContentScript>,
    pub action: Option<Action>,
    pub page_action: Option<Action>,
    pub options: Option<OptionsPage>,
    pub permissions: Vec<String>,
    pub optional_permissions: Vec<String>,
    pub host_permissions: Vec<String>,
    pub optional_host_permissions: Vec<String>,
    pub web_accessible_resources: Vec<WebAccessibleResource>,
    pub commands: BTreeMap<String, Command>,
    pub rule_resources: Vec<RuleResource>,
    pub content_security_policy: ContentSecurityPolicy,
    pub chrome_url_overrides: BTreeMap<String, String>,
    pub devtools_page: Option<String>,
    pub sidebar: Option<Sidebar>,
    pub incognito: Option<String>,
    pub gecko: Option<GeckoSettings>,
    pub minimum_chrome_version: Option<String>,
    pub key: Option<String>,
    pub update_url: Option<String>,
    pub externally_connectable: Option<ExternallyConnectable>,
    pub raw: Value,
    pub warnings: Vec<String>,
}

const SUPPORTED_KEYS: &[&str] = &[
    "manifest_version",
    "name",
    "short_name",
    "version",
    "version_name",
    "description",
    "author",
    "developer",
    "homepage_url",
    "default_locale",
    "icons",
    "background",
    "content_scripts",
    "action",
    "browser_action",
    "page_action",
    "options_ui",
    "options_page",
    "permissions",
    "optional_permissions",
    "host_permissions",
    "optional_host_permissions",
    "web_accessible_resources",
    "commands",
    "declarative_net_request",
    "content_security_policy",
    "chrome_url_overrides",
    "devtools_page",
    "sidebar_action",
    "side_panel",
    "incognito",
    "browser_specific_settings",
    "applications",
    "minimum_chrome_version",
    "key",
    "update_url",
    "externally_connectable",
    "offline_enabled",
    "storage",
    "sandbox",
    "current_locale",
    "differential_fingerprint",
    "converted_from_user_script",
    "minimum_opera_version",
];

const UNSUPPORTED_KEYS: &[&str] = &[
    "omnibox",
    "oauth2",
    "tts_engine",
    "chrome_settings_overrides",
    "theme",
    "theme_experiment",
    "protocol_handlers",
    "file_browser_handlers",
    "file_system_provider_capabilities",
    "input_components",
    "nacl_modules",
    "requirements",
    "import",
    "export",
    "event_rules",
    "user_scripts",
    "dictionaries",
    "automation",
    "content_capabilities",
    "file_handlers",
    "action_handlers",
    "developer_tools",
    "trial_tokens",
    "cross_origin_embedder_policy",
    "cross_origin_opener_policy",
    "replacement_web_app",
    "short_cut",
    "hidden",
    "speech_recognition",
];

impl Manifest {
    pub fn parse_str(text: &str) -> Result<Manifest, String> {
        Self::from_value(parse_lenient_json(text)?)
    }

    pub fn from_value(value: Value) -> Result<Manifest, String> {
        Self::from_value_localized(value, None, "en", None)
    }

    pub fn from_value_localized(mut value: Value, locales: Option<&Locales>, ui_locale: &str, extension_id: Option<&str>) -> Result<Manifest, String> {
        let mut warnings = Vec::new();
        if !value.is_object() {
            return Err("manifest.json is not a JSON object".into());
        }
        if let Some(locales) = locales {
            let mut missing = Vec::new();
            localize_value(&mut value, locales, ui_locale, extension_id, &mut missing);
            for name in missing {
                warnings.push(format!("message \"{name}\" used in manifest.json is missing from _locales"));
            }
        }
        let object = value.as_object().cloned().unwrap_or_default();
        let manifest_version = match object.get("manifest_version") {
            Some(Value::Number(number)) => number.as_u64().unwrap_or(0) as u32,
            Some(Value::String(text)) => text.trim().parse().unwrap_or(0),
            Some(_) => 0,
            None => return Err("manifest.json has no manifest_version".into()),
        };
        if manifest_version != 2 && manifest_version != 3 {
            return Err(format!("manifest_version {manifest_version} is not supported (2 and 3 are)"));
        }
        let name = string(&object, "name").ok_or("manifest.json has no name")?;
        if name.trim().is_empty() {
            return Err("manifest.json has an empty name".into());
        }
        let version = match object.get("version") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Number(number)) => number.to_string(),
            _ => return Err("manifest.json has no version".into()),
        };
        let mut manifest = Manifest {
            manifest_version,
            name,
            short_name: string(&object, "short_name"),
            version,
            version_name: string(&object, "version_name"),
            description: string(&object, "description"),
            author: parse_author(&object),
            homepage_url: string(&object, "homepage_url"),
            default_locale: string(&object, "default_locale"),
            icons: parse_icons(object.get("icons"), "icons", &mut warnings),
            key: string(&object, "key"),
            update_url: string(&object, "update_url"),
            minimum_chrome_version: string(&object, "minimum_chrome_version"),
            devtools_page: string(&object, "devtools_page"),
            incognito: string(&object, "incognito"),
            ..Default::default()
        };
        if let Some(incognito) = &manifest.incognito {
            if !matches!(incognito.as_str(), "spanning" | "split" | "not_allowed") {
                warnings.push(format!("incognito value \"{incognito}\" is not recognised"));
            }
        }
        if manifest.author.is_none() {
            if let Some(Value::Object(developer)) = object.get("developer") {
                manifest.author = developer.get("name").and_then(Value::as_str).map(str::to_string);
                if manifest.homepage_url.is_none() {
                    manifest.homepage_url = developer.get("url").and_then(Value::as_str).map(str::to_string);
                }
            }
        }
        manifest.background = parse_background(object.get("background"), manifest_version, &mut warnings);
        if let Some(scripts) = object.get("content_scripts") {
            match scripts {
                Value::Array(list) => {
                    for (index, entry) in list.iter().enumerate() {
                        match parse_content_script(entry, index, &mut warnings) {
                            Some(script) => manifest.content_scripts.push(script),
                            None => warnings.push(format!("content_scripts[{index}] was skipped")),
                        }
                    }
                }
                _ => warnings.push("content_scripts is not a list".into()),
            }
        }
        let action = object.get("action").map(|v| (ActionKind::Action, v));
        let browser_action = object.get("browser_action").map(|v| (ActionKind::BrowserAction, v));
        if manifest_version == 3 && browser_action.is_some() {
            warnings.push("browser_action is a Manifest V2 key; treated as action".into());
        }
        if manifest_version == 2 && action.is_some() {
            warnings.push("action is a Manifest V3 key; treated as browser_action".into());
        }
        if let Some((kind, value)) = action.or(browser_action) {
            manifest.action = Some(parse_action(kind, value, &mut warnings));
        }
        if let Some(value) = object.get("page_action") {
            manifest.page_action = Some(parse_action(ActionKind::PageAction, value, &mut warnings));
        }
        manifest.options = parse_options(&object, &mut warnings);
        let mut permissions = Vec::new();
        let mut hosts = Vec::new();
        split_permissions(object.get("permissions"), "permissions", manifest_version, &mut permissions, &mut hosts, &mut warnings);
        let mut host_permissions = strings(object.get("host_permissions"), "host_permissions", &mut warnings);
        if manifest_version == 2 && !host_permissions.is_empty() {
            warnings.push("host_permissions is a Manifest V3 key; used anyway".into());
        }
        push_unique(&mut hosts, host_permissions.drain(..));
        manifest.permissions = permissions;
        manifest.host_permissions = hosts;
        let mut optional = Vec::new();
        let mut optional_hosts = Vec::new();
        split_permissions(object.get("optional_permissions"), "optional_permissions", manifest_version, &mut optional, &mut optional_hosts, &mut warnings);
        let explicit = strings(object.get("optional_host_permissions"), "optional_host_permissions", &mut warnings);
        push_unique(&mut optional_hosts, explicit.into_iter());
        manifest.optional_permissions = optional;
        manifest.optional_host_permissions = optional_hosts;
        manifest.web_accessible_resources = parse_war(object.get("web_accessible_resources"), manifest_version, &mut warnings);
        manifest.commands = parse_commands(object.get("commands"), &mut warnings);
        manifest.rule_resources = parse_rule_resources(object.get("declarative_net_request"), &mut warnings);
        manifest.content_security_policy = parse_csp(object.get("content_security_policy"), manifest_version, &mut warnings);
        if let Some(Value::Object(overrides)) = object.get("chrome_url_overrides") {
            for (page, target) in overrides {
                match target.as_str() {
                    Some(path) if matches!(page.as_str(), "newtab" | "history" | "bookmarks") => {
                        manifest.chrome_url_overrides.insert(page.clone(), path.to_string());
                    }
                    Some(_) => warnings.push(format!("chrome_url_overrides.{page} is not supported")),
                    None => warnings.push(format!("chrome_url_overrides.{page} is not a string")),
                }
            }
        }
        manifest.sidebar = parse_sidebar(&object, &mut warnings);
        manifest.gecko = parse_gecko(&object, &mut warnings);
        if let Some(value) = object.get("externally_connectable") {
            if let Value::Object(map) = value {
                manifest.externally_connectable = Some(ExternallyConnectable {
                    matches: strings(map.get("matches"), "externally_connectable.matches", &mut warnings),
                    ids: strings(map.get("ids"), "externally_connectable.ids", &mut warnings),
                    accepts_tls_channel_id: map.get("accepts_tls_channel_id").and_then(Value::as_bool).unwrap_or(false),
                });
            } else {
                warnings.push("externally_connectable is not an object".into());
            }
        }
        for key in object.keys() {
            if SUPPORTED_KEYS.contains(&key.as_str()) {
                continue;
            }
            if UNSUPPORTED_KEYS.contains(&key.as_str()) {
                warnings.push(format!("manifest key \"{key}\" is not supported"));
            } else {
                warnings.push(format!("unknown manifest key \"{key}\""));
            }
        }
        manifest.raw = value;
        manifest.warnings = warnings;
        Ok(manifest)
    }

    pub fn load_dir(dir: &Path, ui_locale: &str, extension_id: Option<&str>) -> Result<Manifest, String> {
        let raw = read_manifest_value(dir)?;
        let default_locale = raw.get("default_locale").and_then(Value::as_str).map(str::to_string);
        let locales = Locales::load(dir, default_locale.as_deref());
        let mut manifest = Self::from_value_localized(raw, Some(&locales), ui_locale, extension_id)?;
        if let Some(default) = &default_locale {
            if !locales.has_locale(default) {
                manifest.warnings.push(format!("default_locale \"{default}\" has no _locales/{default}/messages.json"));
            }
        } else if !locales.available().is_empty() {
            manifest.warnings.push("_locales exists but default_locale is not set".into());
        }
        Ok(manifest)
    }

    pub fn family(&self) -> Family {
        if self.gecko.is_some() {
            return Family::Firefox;
        }
        if matches!(self.sidebar, Some(Sidebar { kind: SidebarKind::SidebarAction, .. })) {
            return Family::Firefox;
        }
        if self.manifest_version == 3 {
            if let Some(background) = &self.background {
                if background.service_worker.is_none() && (!background.scripts.is_empty() || background.page.is_some()) {
                    return Family::Firefox;
                }
            }
        }
        Family::Chromium
    }

    pub fn display_name(&self) -> &str {
        self.short_name.as_deref().filter(|s| !s.is_empty()).unwrap_or(&self.name)
    }

    pub fn host_patterns(&self) -> Vec<MatchPattern> {
        let flavor = self.family().flavor();
        self.host_permissions.iter().filter_map(|p| MatchPattern::parse_for(p, flavor).ok()).collect()
    }

    pub fn has_permission(&self, name: &str) -> bool {
        self.permissions.iter().any(|p| p == name)
    }

    pub fn referenced_files(&self) -> Vec<String> {
        let mut files = Vec::new();
        files.extend(self.icons.paths().into_iter().map(str::to_string));
        if let Some(background) = &self.background {
            files.extend(background.scripts.iter().cloned());
            files.extend(background.page.iter().cloned());
            files.extend(background.service_worker.iter().cloned());
        }
        for script in &self.content_scripts {
            files.extend(script.js.iter().cloned());
            files.extend(script.css.iter().cloned());
        }
        for action in self.action.iter().chain(self.page_action.iter()) {
            files.extend(action.default_popup.iter().cloned());
            files.extend(action.default_icon.paths().into_iter().map(str::to_string));
        }
        files.extend(self.options.iter().map(|o| o.page.clone()));
        files.extend(self.rule_resources.iter().map(|r| r.path.clone()));
        files.extend(self.devtools_page.iter().cloned());
        files.extend(self.chrome_url_overrides.values().cloned());
        if let Some(sidebar) = &self.sidebar {
            files.extend(sidebar.path.iter().cloned());
        }
        files.retain(|f| !f.is_empty() && !f.contains("://"));
        files.sort();
        files.dedup();
        files
    }
}

pub fn read_manifest_value(dir: &Path) -> Result<Value, String> {
    let path = dir.join("manifest.json");
    let bytes = std::fs::read(&path).map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    parse_lenient_json(&text).map_err(|error| format!("manifest.json: {error}"))
}

pub fn parse_lenient_json(text: &str) -> Result<Value, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let cleaned = strip_json_extras(text);
    let mut stream = serde_json::Deserializer::from_str(&cleaned).into_iter::<Value>();
    match stream.next() {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(error.to_string()),
        None => Err("empty document".into()),
    }
}

fn strip_json_extras(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
            out.push(' ');
        } else if c == ',' {
            let mut j = i + 1;
            loop {
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if chars.get(j) == Some(&'/') && chars.get(j + 1) == Some(&'/') {
                    while j < chars.len() && chars[j] != '\n' {
                        j += 1;
                    }
                    continue;
                }
                if chars.get(j) == Some(&'/') && chars.get(j + 1) == Some(&'*') {
                    j += 2;
                    while j < chars.len() && !(chars[j] == '*' && chars.get(j + 1) == Some(&'/')) {
                        j += 1;
                    }
                    j += 2;
                    continue;
                }
                break;
            }
            if !matches!(chars.get(j), Some('}') | Some(']')) {
                out.push(',');
            }
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

fn string(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_string)
}

fn strings(value: Option<&Value>, what: &str, warnings: &mut Vec<String>) -> Vec<String> {
    match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(text)) => vec![text.clone()],
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text.clone()),
                other => {
                    warnings.push(format!("{what} contains a non-string entry {other}"));
                    None
                }
            })
            .collect(),
        Some(other) => {
            warnings.push(format!("{what} should be a list, found {other}"));
            Vec::new()
        }
    }
}

fn boolean(object: &Map<String, Value>, key: &str) -> Option<bool> {
    match object.get(key) {
        Some(Value::Bool(value)) => Some(*value),
        Some(Value::String(text)) => match text.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn push_unique(target: &mut Vec<String>, items: impl Iterator<Item = String>) {
    for item in items {
        if !target.contains(&item) {
            target.push(item);
        }
    }
}

fn parse_author(object: &Map<String, Value>) -> Option<String> {
    match object.get("author") {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Object(map)) => map.get("email").or_else(|| map.get("name")).and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

fn parse_icons(value: Option<&Value>, what: &str, warnings: &mut Vec<String>) -> IconSet {
    let mut set = IconSet::default();
    match value {
        None | Some(Value::Null) => {}
        Some(Value::String(path)) => set.single = Some(path.clone()),
        Some(Value::Object(map)) => {
            for (size, path) in map {
                match (size.trim().parse::<u32>(), path.as_str()) {
                    (Ok(size), Some(path)) => {
                        set.sizes.insert(size, path.to_string());
                    }
                    (Err(_), _) => warnings.push(format!("{what} has a non-numeric size \"{size}\"")),
                    (_, None) => warnings.push(format!("{what}.{size} is not a string")),
                }
            }
        }
        Some(_) => warnings.push(format!("{what} should be a string or an object")),
    }
    set
}

fn parse_background(value: Option<&Value>, manifest_version: u32, warnings: &mut Vec<String>) -> Option<Background> {
    let map = match value? {
        Value::Object(map) => map,
        _ => {
            warnings.push("background is not an object".into());
            return None;
        }
    };
    let background = Background {
        scripts: strings(map.get("scripts"), "background.scripts", warnings),
        page: string(map, "page"),
        service_worker: string(map, "service_worker"),
        module: map.get("type").and_then(Value::as_str) == Some("module"),
        persistent: boolean(map, "persistent"),
        preferred_environment: strings(map.get("preferred_environment"), "background.preferred_environment", warnings),
    };
    if manifest_version == 2 && background.service_worker.is_some() {
        warnings.push("background.service_worker needs Manifest V3".into());
    }
    if manifest_version == 3 && background.persistent == Some(true) {
        warnings.push("background.persistent is ignored in Manifest V3".into());
    }
    if background.page.is_some() && !background.scripts.is_empty() {
        warnings.push("background has both page and scripts; page wins".into());
    }
    if background.scripts.is_empty() && background.page.is_none() && background.service_worker.is_none() {
        warnings.push("background has no scripts, page or service_worker".into());
        return None;
    }
    Some(background)
}

fn parse_content_script(value: &Value, index: usize, warnings: &mut Vec<String>) -> Option<ContentScript> {
    let map = value.as_object()?;
    let what = format!("content_scripts[{index}]");
    let matches = strings(map.get("matches"), &format!("{what}.matches"), warnings);
    if matches.is_empty() {
        warnings.push(format!("{what} has no matches"));
        return None;
    }
    let run_at = match map.get("run_at").and_then(Value::as_str) {
        None | Some("document_idle") => RunAt::DocumentIdle,
        Some("document_start") => RunAt::DocumentStart,
        Some("document_end") => RunAt::DocumentEnd,
        Some(other) => {
            warnings.push(format!("{what}.run_at \"{other}\" is not recognised"));
            RunAt::DocumentIdle
        }
    };
    let world = match map.get("world").and_then(Value::as_str) {
        None => World::Isolated,
        Some(world) if world.eq_ignore_ascii_case("ISOLATED") => World::Isolated,
        Some(world) if world.eq_ignore_ascii_case("MAIN") => World::Main,
        Some(other) => {
            warnings.push(format!("{what}.world \"{other}\" is not recognised"));
            World::Isolated
        }
    };
    let script = ContentScript {
        matches,
        exclude_matches: strings(map.get("exclude_matches"), &format!("{what}.exclude_matches"), warnings),
        include_globs: strings(map.get("include_globs"), &format!("{what}.include_globs"), warnings),
        exclude_globs: strings(map.get("exclude_globs"), &format!("{what}.exclude_globs"), warnings),
        js: strings(map.get("js"), &format!("{what}.js"), warnings),
        css: strings(map.get("css"), &format!("{what}.css"), warnings),
        run_at,
        all_frames: boolean(map, "all_frames").unwrap_or(false),
        match_about_blank: boolean(map, "match_about_blank").unwrap_or(false),
        match_origin_as_fallback: boolean(map, "match_origin_as_fallback").unwrap_or(false),
        world,
    };
    if script.js.is_empty() && script.css.is_empty() {
        warnings.push(format!("{what} has neither js nor css"));
        return None;
    }
    Some(script)
}

fn parse_action(kind: ActionKind, value: &Value, warnings: &mut Vec<String>) -> Action {
    let empty = Map::new();
    let map = value.as_object().unwrap_or(&empty);
    let name = match kind {
        ActionKind::Action => "action",
        ActionKind::BrowserAction => "browser_action",
        ActionKind::PageAction => "page_action",
    };
    Action {
        kind,
        default_popup: string(map, "default_popup").filter(|p| !p.is_empty()),
        default_icon: parse_icons(map.get("default_icon"), &format!("{name}.default_icon"), warnings),
        default_title: string(map, "default_title"),
        show_matches: strings(map.get("show_matches"), &format!("{name}.show_matches"), warnings),
    }
}

fn parse_options(object: &Map<String, Value>, warnings: &mut Vec<String>) -> Option<OptionsPage> {
    if let Some(value) = object.get("options_ui") {
        if let Some(map) = value.as_object() {
            if let Some(page) = string(map, "page") {
                let open_in_tab = boolean(map, "open_in_tab").unwrap_or(false);
                return Some(OptionsPage { page, open_in_tab });
            }
        }
        warnings.push("options_ui has no page".into());
    }
    string(object, "options_page").map(|page| OptionsPage { page, open_in_tab: true })
}

pub fn is_host_permission(permission: &str) -> bool {
    permission == "<all_urls>" || permission.contains("://")
}

fn split_permissions(value: Option<&Value>, what: &str, manifest_version: u32, apis: &mut Vec<String>, hosts: &mut Vec<String>, warnings: &mut Vec<String>) {
    for entry in strings(value, what, warnings) {
        if is_host_permission(&entry) {
            if manifest_version == 3 {
                warnings.push(format!("{what} contains host pattern \"{entry}\"; moved to host permissions"));
            }
            push_unique(hosts, std::iter::once(entry));
        } else {
            push_unique(apis, std::iter::once(entry));
        }
    }
}

fn parse_war(value: Option<&Value>, manifest_version: u32, warnings: &mut Vec<String>) -> Vec<WebAccessibleResource> {
    let Some(Value::Array(list)) = value else {
        if value.is_some() {
            warnings.push("web_accessible_resources is not a list".into());
        }
        return Vec::new();
    };
    let mut legacy = Vec::new();
    let mut out = Vec::new();
    for entry in list {
        match entry {
            Value::String(path) => legacy.push(path.clone()),
            Value::Object(map) => {
                let resources = strings(map.get("resources"), "web_accessible_resources.resources", warnings);
                let matches = strings(map.get("matches"), "web_accessible_resources.matches", warnings);
                let extension_ids = strings(map.get("extension_ids"), "web_accessible_resources.extension_ids", warnings);
                if matches.is_empty() && extension_ids.is_empty() {
                    warnings.push("web_accessible_resources entry has neither matches nor extension_ids".into());
                }
                out.push(WebAccessibleResource { resources, matches, extension_ids, use_dynamic_url: boolean(map, "use_dynamic_url").unwrap_or(false) });
            }
            other => warnings.push(format!("web_accessible_resources entry {other} is not recognised")),
        }
    }
    if !legacy.is_empty() {
        if manifest_version == 3 {
            warnings.push("web_accessible_resources uses the Manifest V2 list form".into());
        }
        out.insert(0, WebAccessibleResource { resources: legacy, matches: vec!["<all_urls>".into()], extension_ids: vec!["*".into()], use_dynamic_url: false });
    }
    out
}

fn parse_commands(value: Option<&Value>, warnings: &mut Vec<String>) -> BTreeMap<String, Command> {
    let mut commands = BTreeMap::new();
    let Some(value) = value else { return commands };
    let Some(map) = value.as_object() else {
        warnings.push("commands is not an object".into());
        return commands;
    };
    for (name, entry) in map {
        let mut command = Command::default();
        if let Some(entry) = entry.as_object() {
            command.description = string(entry, "description");
            match entry.get("suggested_key") {
                Some(Value::String(key)) => {
                    command.suggested_key.insert("default".into(), key.clone());
                }
                Some(Value::Object(keys)) => {
                    for (platform, key) in keys {
                        if let Some(key) = key.as_str() {
                            command.suggested_key.insert(platform.clone(), key.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
        commands.insert(name.clone(), command);
    }
    commands
}

fn parse_rule_resources(value: Option<&Value>, warnings: &mut Vec<String>) -> Vec<RuleResource> {
    let Some(value) = value else { return Vec::new() };
    let Some(list) = value.get("rule_resources").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let map = entry.as_object()?;
            let id = string(map, "id");
            let path = string(map, "path");
            match (id, path) {
                (Some(id), Some(path)) => Some(RuleResource { id, enabled: boolean(map, "enabled").unwrap_or(false), path }),
                _ => {
                    warnings.push("declarative_net_request.rule_resources entry needs id and path".into());
                    None
                }
            }
        })
        .collect()
}

fn parse_csp(value: Option<&Value>, manifest_version: u32, warnings: &mut Vec<String>) -> ContentSecurityPolicy {
    match value {
        None => ContentSecurityPolicy::default(),
        Some(Value::String(policy)) => {
            if manifest_version == 3 {
                warnings.push("content_security_policy uses the Manifest V2 string form".into());
            }
            ContentSecurityPolicy { extension_pages: Some(policy.clone()), sandbox: None }
        }
        Some(Value::Object(map)) => ContentSecurityPolicy { extension_pages: string(map, "extension_pages"), sandbox: string(map, "sandbox") },
        Some(_) => {
            warnings.push("content_security_policy is neither a string nor an object".into());
            ContentSecurityPolicy::default()
        }
    }
}

fn parse_sidebar(object: &Map<String, Value>, warnings: &mut Vec<String>) -> Option<Sidebar> {
    if let Some(Value::Object(map)) = object.get("sidebar_action") {
        return Some(Sidebar {
            kind: SidebarKind::SidebarAction,
            path: string(map, "default_panel"),
            icon: parse_icons(map.get("default_icon"), "sidebar_action.default_icon", warnings),
            title: string(map, "default_title"),
            open_at_install: boolean(map, "open_at_install"),
        });
    }
    if let Some(Value::Object(map)) = object.get("side_panel") {
        return Some(Sidebar { kind: SidebarKind::SidePanel, path: string(map, "default_path"), icon: IconSet::default(), title: None, open_at_install: None });
    }
    None
}

fn parse_gecko(object: &Map<String, Value>, warnings: &mut Vec<String>) -> Option<GeckoSettings> {
    let settings = object.get("browser_specific_settings").or_else(|| object.get("applications"))?;
    if object.contains_key("applications") && object.contains_key("browser_specific_settings") {
        warnings.push("both applications and browser_specific_settings are present; browser_specific_settings wins".into());
    }
    let gecko = settings.get("gecko")?.as_object()?;
    Some(GeckoSettings {
        id: string(gecko, "id"),
        strict_min_version: string(gecko, "strict_min_version"),
        strict_max_version: string(gecko, "strict_max_version"),
        update_url: string(gecko, "update_url"),
    })
}

#[derive(Debug, Clone, Default)]
pub struct Message {
    pub message: String,
    pub description: Option<String>,
    pub placeholders: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct Locales {
    pub default_locale: Option<String>,
    catalogs: BTreeMap<String, BTreeMap<String, Message>>,
    names: BTreeMap<String, String>,
    pub errors: Vec<String>,
}

impl Locales {
    pub fn load(extension_dir: &Path, default_locale: Option<&str>) -> Locales {
        let mut locales = Locales { default_locale: default_locale.map(normalize_locale), ..Default::default() };
        let root: PathBuf = extension_dir.join("_locales");
        let Ok(entries) = std::fs::read_dir(&root) else { return locales };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if !kind.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let file = entry.path().join("messages.json");
            let Ok(bytes) = std::fs::read(&file) else { continue };
            match parse_lenient_json(&String::from_utf8_lossy(&bytes)) {
                Ok(value) => locales.insert_catalog(&name, &value),
                Err(error) => locales.errors.push(format!("_locales/{name}/messages.json: {error}")),
            }
        }
        locales
    }

    pub fn from_values(default_locale: Option<&str>, catalogs: &[(&str, Value)]) -> Locales {
        let mut locales = Locales { default_locale: default_locale.map(normalize_locale), ..Default::default() };
        for (name, value) in catalogs {
            locales.insert_catalog(name, value);
        }
        locales
    }

    fn insert_catalog(&mut self, name: &str, value: &Value) {
        let key = normalize_locale(name).to_ascii_lowercase();
        let mut catalog = BTreeMap::new();
        if let Some(map) = value.as_object() {
            for (message_name, entry) in map {
                let Some(entry) = entry.as_object() else { continue };
                let Some(text) = entry.get("message").and_then(Value::as_str) else { continue };
                let mut placeholders = BTreeMap::new();
                if let Some(Value::Object(list)) = entry.get("placeholders") {
                    for (placeholder, content) in list {
                        if let Some(content) = content.get("content").and_then(Value::as_str) {
                            placeholders.insert(placeholder.to_ascii_lowercase(), content.to_string());
                        }
                    }
                }
                catalog.insert(message_name.to_ascii_lowercase(), Message { message: text.to_string(), description: string(entry, "description"), placeholders });
            }
        }
        self.names.insert(key.clone(), normalize_locale(name));
        self.catalogs.insert(key, catalog);
    }

    pub fn available(&self) -> Vec<String> {
        self.names.values().cloned().collect()
    }

    pub fn has_locale(&self, locale: &str) -> bool {
        self.catalogs.contains_key(&normalize_locale(locale).to_ascii_lowercase())
    }

    pub fn fallback_chain(&self, ui_locale: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let normalized = normalize_locale(ui_locale);
        let mut push = |locale: String| {
            let key = locale.to_ascii_lowercase();
            if self.catalogs.contains_key(&key) && !chain.contains(&key) {
                chain.push(key);
            }
        };
        if !normalized.is_empty() {
            push(normalized.clone());
            if let Some((language, _)) = normalized.split_once('_') {
                push(language.to_string());
            }
        }
        if let Some(default) = &self.default_locale {
            push(default.clone());
            if let Some((language, _)) = default.split_once('_') {
                push(language.to_string());
            }
        }
        chain
    }

    pub fn current_locale(&self, ui_locale: &str) -> Option<String> {
        self.fallback_chain(ui_locale).first().and_then(|key| self.names.get(key).cloned())
    }

    pub fn get_message(&self, ui_locale: &str, name: &str, substitutions: &[String]) -> Option<String> {
        self.get_message_for(ui_locale, name, substitutions, None)
    }

    pub fn get_message_for(&self, ui_locale: &str, name: &str, substitutions: &[String], extension_id: Option<&str>) -> Option<String> {
        if let Some(predefined) = predefined_message(name, ui_locale, extension_id) {
            return Some(predefined);
        }
        let key = name.to_ascii_lowercase();
        for locale in self.fallback_chain(ui_locale) {
            if let Some(message) = self.catalogs.get(&locale).and_then(|catalog| catalog.get(&key)) {
                return Some(format_message(message, substitutions));
            }
        }
        None
    }

    pub fn localize(&self, text: &str, ui_locale: &str, extension_id: Option<&str>) -> String {
        let mut missing = Vec::new();
        localize_string(text, self, ui_locale, extension_id, &mut missing)
    }
}

fn predefined_message(name: &str, ui_locale: &str, extension_id: Option<&str>) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let rtl = bidi_dir(ui_locale) == "rtl";
    Some(match lower.as_str() {
        "@@extension_id" => extension_id?.to_string(),
        "@@ui_locale" => normalize_locale(ui_locale),
        "@@bidi_dir" => if rtl { "rtl" } else { "ltr" }.into(),
        "@@bidi_reversed_dir" => if rtl { "ltr" } else { "rtl" }.into(),
        "@@bidi_start_edge" => if rtl { "right" } else { "left" }.into(),
        "@@bidi_end_edge" => if rtl { "left" } else { "right" }.into(),
        _ => return None,
    })
}

fn format_message(message: &Message, substitutions: &[String]) -> String {
    let text = &message.message;
    let mut expanded = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(start) = rest.find('$') {
        expanded.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let name_len = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '@')).unwrap_or(after.len());
        if name_len > 0 && after[name_len..].starts_with('$') {
            let name = after[..name_len].to_ascii_lowercase();
            if let Some(content) = message.placeholders.get(&name) {
                expanded.push_str(content);
                rest = &after[name_len + 1..];
                continue;
            }
        }
        expanded.push('$');
        rest = after;
    }
    expanded.push_str(rest);
    let chars: Vec<char> = expanded.chars().collect();
    let mut out = String::with_capacity(expanded.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' {
            match chars.get(i + 1) {
                Some('$') => {
                    out.push('$');
                    i += 2;
                    continue;
                }
                Some(digit @ '1'..='9') => {
                    let index = (*digit as u8 - b'1') as usize;
                    if let Some(value) = substitutions.get(index) {
                        out.push_str(value);
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn localize_value(value: &mut Value, locales: &Locales, ui_locale: &str, extension_id: Option<&str>, missing: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            if text.contains("__MSG_") {
                *text = localize_string(text, locales, ui_locale, extension_id, missing);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|item| localize_value(item, locales, ui_locale, extension_id, missing)),
        Value::Object(map) => map.values_mut().for_each(|item| localize_value(item, locales, ui_locale, extension_id, missing)),
        _ => {}
    }
}

fn localize_string(text: &str, locales: &Locales, ui_locale: &str, extension_id: Option<&str>, missing: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("__MSG_") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 6..];
        match after.find("__") {
            Some(end) if end > 0 && after[..end].chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '@') => {
                let name = &after[..end];
                match locales.get_message_for(ui_locale, name, &[], extension_id) {
                    Some(message) => out.push_str(&message),
                    None => {
                        if !missing.iter().any(|m| m.eq_ignore_ascii_case(name)) {
                            missing.push(name.to_string());
                        }
                    }
                }
                rest = &after[end + 2..];
            }
            _ => {
                out.push_str("__MSG_");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn normalize_locale(locale: &str) -> String {
    let locale = locale.trim().split(['.', '@']).next().unwrap_or("").replace('-', "_");
    let mut parts = locale.split('_');
    let language = parts.next().unwrap_or("").to_ascii_lowercase();
    let rest: Vec<String> = parts
        .map(|part| match part.len() {
            2 => part.to_ascii_uppercase(),
            4 => {
                let mut title = part[..1].to_ascii_uppercase();
                title.push_str(&part[1..].to_ascii_lowercase());
                title
            }
            _ => part.to_string(),
        })
        .collect();
    if rest.is_empty() { language } else { format!("{language}_{}", rest.join("_")) }
}

pub fn ui_locale_from_env() -> String {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(value) = std::env::var(key) {
            let first = value.split(':').next().unwrap_or("");
            if !first.is_empty() && first != "C" && first != "POSIX" {
                return normalize_locale(first);
            }
        }
    }
    "en_US".into()
}

pub fn ui_language_tag(ui_locale: &str) -> String {
    normalize_locale(ui_locale).replace('_', "-")
}

pub fn accept_languages(ui_locale: &str) -> Vec<String> {
    let tag = ui_language_tag(ui_locale);
    let mut list = vec![tag.clone()];
    if let Some((language, _)) = tag.split_once('-') {
        list.push(language.to_string());
    }
    if !list.iter().any(|l| l == "en") {
        list.push("en-US".into());
        list.push("en".into());
    }
    list.dedup();
    list
}

pub fn bidi_dir(ui_locale: &str) -> &'static str {
    let language = normalize_locale(ui_locale);
    let language = language.split('_').next().unwrap_or("");
    if matches!(language, "ar" | "he" | "iw" | "fa" | "ur" | "ps" | "sd" | "ug" | "yi" | "dv" | "ckb") { "rtl" } else { "ltr" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lenient_json() {
        let text = "\u{feff}{\n // comment\n \"a\": \"x // not a comment\", /* block */ \"b\": [1, 2,],\n}\n trailing junk";
        let value = parse_lenient_json(text).unwrap();
        assert_eq!(value["a"], "x // not a comment");
        assert_eq!(value["b"], json!([1, 2]));
        let value = parse_lenient_json("{\"a\": \"q\\\"uote,}\", \"c\": 1, // x\n}").unwrap();
        assert_eq!(value["a"], "q\"uote,}");
    }

    #[test]
    fn minimal_and_errors() {
        let m = Manifest::from_value(json!({"manifest_version": 3, "name": "X", "version": "1.0"})).unwrap();
        assert_eq!(m.name, "X");
        assert_eq!(m.family(), Family::Chromium);
        assert!(m.warnings.is_empty());
        assert!(Manifest::from_value(json!({"name": "X", "version": "1"})).is_err());
        assert!(Manifest::from_value(json!({"manifest_version": 4, "name": "X", "version": "1"})).is_err());
        assert!(Manifest::from_value(json!({"manifest_version": 2, "version": "1"})).is_err());
        assert!(Manifest::from_value(json!({"manifest_version": 2, "name": "X"})).is_err());
        assert!(Manifest::from_value(json!([])).is_err());
    }

    #[test]
    fn mv2_full() {
        let m = Manifest::from_value(json!({
            "manifest_version": 2,
            "name": "Old",
            "version": "2.1",
            "author": "Someone",
            "icons": {"16": "i16.png", "128": "i128.png"},
            "background": {"scripts": ["a.js", "b.js"], "persistent": false},
            "browser_action": {"default_popup": "popup.html", "default_icon": "icon.png", "default_title": "Hi"},
            "page_action": {"default_icon": {"19": "p19.png"}},
            "options_page": "options.html",
            "permissions": ["storage", "tabs", "<all_urls>", "*://*.example.com/*", "webRequest"],
            "optional_permissions": ["https://optional.com/*", "downloads"],
            "web_accessible_resources": ["img/*.png", "page.html"],
            "content_security_policy": "script-src 'self'; object-src 'self'",
            "commands": {"_execute_browser_action": {"suggested_key": {"default": "Ctrl+Shift+Y", "mac": "Command+Shift+Y"}}},
            "chrome_url_overrides": {"newtab": "tab.html"},
            "incognito": "split",
            "omnibox": {"keyword": "x"},
            "some_future_key": true
        }))
        .unwrap();
        assert_eq!(m.permissions, vec!["storage", "tabs", "webRequest"]);
        assert_eq!(m.host_permissions, vec!["<all_urls>", "*://*.example.com/*"]);
        assert_eq!(m.optional_permissions, vec!["downloads"]);
        assert_eq!(m.optional_host_permissions, vec!["https://optional.com/*"]);
        let action = m.action.as_ref().unwrap();
        assert_eq!(action.kind, ActionKind::BrowserAction);
        assert_eq!(action.default_icon.single.as_deref(), Some("icon.png"));
        assert_eq!(action.default_popup.as_deref(), Some("popup.html"));
        assert_eq!(m.page_action.as_ref().unwrap().default_icon.best(16), Some("p19.png"));
        assert_eq!(m.icons.best(32), Some("i128.png"));
        assert_eq!(m.icons.best(200), Some("i128.png"));
        assert_eq!(m.icons.best(16), Some("i16.png"));
        assert_eq!(m.background.as_ref().unwrap().persistent, Some(false));
        assert_eq!(m.options, Some(OptionsPage { page: "options.html".into(), open_in_tab: true }));
        assert_eq!(m.web_accessible_resources[0].matches, vec!["<all_urls>"]);
        assert_eq!(m.content_security_policy.extension_pages.as_deref(), Some("script-src 'self'; object-src 'self'"));
        assert_eq!(m.commands["_execute_browser_action"].suggested_key["mac"], "Command+Shift+Y");
        assert_eq!(m.chrome_url_overrides["newtab"], "tab.html");
        assert!(m.warnings.iter().any(|w| w.contains("omnibox")));
        assert!(m.warnings.iter().any(|w| w.contains("some_future_key")));
        assert!(m.has_permission("tabs"));
        assert!(m.referenced_files().contains(&"tab.html".to_string()));
    }

    #[test]
    fn mv3_full() {
        let m = Manifest::from_value(json!({
            "manifest_version": 3,
            "name": "New",
            "short_name": "N",
            "version": "3.0.0.1",
            "version_name": "3.0 beta",
            "author": {"email": "dev@example.com"},
            "background": {"service_worker": "sw.js", "type": "module"},
            "action": {"default_icon": {"16": "a16.png", "32": "a32.png"}},
            "options_ui": {"page": "opts.html", "open_in_tab": false},
            "permissions": ["declarativeNetRequest", "https://wrong.place/*"],
            "host_permissions": ["https://*/*"],
            "optional_host_permissions": ["http://*/*"],
            "content_scripts": [
                {"matches": ["https://*/*"], "js": ["cs.js"], "run_at": "document_start", "all_frames": true, "world": "MAIN", "match_origin_as_fallback": true},
                {"matches": [], "js": ["never.js"]},
                {"matches": ["<all_urls>"], "css": ["a.css"], "exclude_matches": ["https://x.com/*"], "include_globs": ["*a*"], "exclude_globs": ["*b*"], "match_about_blank": true}
            ],
            "web_accessible_resources": [{"resources": ["x.js"], "matches": ["https://a.com/*"], "use_dynamic_url": true}, {"resources": ["y.js"], "extension_ids": ["abc"]}],
            "declarative_net_request": {"rule_resources": [{"id": "r1", "enabled": true, "path": "rules/1.json"}, {"id": "r2", "enabled": false, "path": "rules/2.json"}]},
            "content_security_policy": {"extension_pages": "script-src 'self'", "sandbox": "sandbox allow-scripts"},
            "side_panel": {"default_path": "panel.html"},
            "devtools_page": "devtools.html",
            "minimum_chrome_version": "110",
            "key": "MIIB",
            "update_url": "https://example.com/update.xml",
            "externally_connectable": {"matches": ["https://*.example.com/*"], "ids": ["*"]}
        }))
        .unwrap();
        assert_eq!(m.display_name(), "N");
        assert_eq!(m.author.as_deref(), Some("dev@example.com"));
        let background = m.background.as_ref().unwrap();
        assert!(background.module);
        assert_eq!(background.service_worker.as_deref(), Some("sw.js"));
        assert_eq!(m.permissions, vec!["declarativeNetRequest"]);
        assert_eq!(m.host_permissions, vec!["https://wrong.place/*", "https://*/*"]);
        assert!(m.warnings.iter().any(|w| w.contains("moved to host permissions")));
        assert_eq!(m.optional_host_permissions, vec!["http://*/*"]);
        assert_eq!(m.content_scripts.len(), 2);
        let cs = &m.content_scripts[0];
        assert_eq!(cs.run_at, RunAt::DocumentStart);
        assert_eq!(cs.world, World::Main);
        assert!(cs.all_frames && cs.match_origin_as_fallback);
        let cs = &m.content_scripts[1];
        assert_eq!(cs.run_at, RunAt::DocumentIdle);
        let (set, warnings) = cs.match_set(Family::Chromium);
        assert!(warnings.is_empty());
        assert!(set.matches_str("https://a.com/"));
        assert!(!set.matches_str("https://x.com/a"));
        assert!(!set.matches_str("https://ab.com/"));
        assert_eq!(m.web_accessible_resources.len(), 2);
        assert!(m.web_accessible_resources[0].use_dynamic_url);
        assert_eq!(m.web_accessible_resources[1].extension_ids, vec!["abc"]);
        assert_eq!(m.rule_resources.len(), 2);
        assert!(m.rule_resources[0].enabled && !m.rule_resources[1].enabled);
        assert_eq!(m.content_security_policy.sandbox.as_deref(), Some("sandbox allow-scripts"));
        assert_eq!(m.sidebar.as_ref().unwrap().kind, SidebarKind::SidePanel);
        assert_eq!(m.options, Some(OptionsPage { page: "opts.html".into(), open_in_tab: false }));
        assert_eq!(m.externally_connectable.as_ref().unwrap().ids, vec!["*"]);
        assert_eq!(m.host_patterns().len(), 2);
    }

    #[test]
    fn firefox_family() {
        let m = Manifest::from_value(json!({
            "manifest_version": 2, "name": "F", "version": "1",
            "applications": {"gecko": {"id": "f@example.com", "strict_min_version": "91.0"}}
        }))
        .unwrap();
        assert_eq!(m.gecko.as_ref().unwrap().id.as_deref(), Some("f@example.com"));
        assert_eq!(m.family(), Family::Firefox);
        assert_eq!(m.family().api_namespace(), "browser");
        let m = Manifest::from_value(json!({"manifest_version": 3, "name": "F", "version": "1", "background": {"scripts": ["bg.js"]}})).unwrap();
        assert_eq!(m.family(), Family::Firefox);
        let m = Manifest::from_value(json!({"manifest_version": 3, "name": "F", "version": "1", "background": {"scripts": ["bg.js"], "service_worker": "sw.js"}})).unwrap();
        assert_eq!(m.family(), Family::Chromium);
        let m = Manifest::from_value(json!({
            "manifest_version": 2, "name": "S", "version": "1",
            "sidebar_action": {"default_panel": "side.html", "default_icon": "s.svg", "default_title": "Side", "open_at_install": false},
            "browser_specific_settings": {"gecko": {"id": "{12345678-1234-1234-1234-123456789abc}"}}
        }))
        .unwrap();
        let sidebar = m.sidebar.unwrap();
        assert_eq!(sidebar.kind, SidebarKind::SidebarAction);
        assert_eq!(sidebar.path.as_deref(), Some("side.html"));
        assert_eq!(sidebar.open_at_install, Some(false));
    }

    fn sample_locales() -> Locales {
        Locales::from_values(
            Some("en"),
            &[
                ("en", json!({
                    "extName": {"message": "Sample Extension"},
                    "Greeting": {"message": "Hello, $USER$! You have $count$ items. Cost: $$5", "placeholders": {"user": {"content": "$1"}, "COUNT": {"content": "$2", "example": "3"}}},
                    "direct": {"message": "A=$1 B=$2 missing=$3."},
                    "onlyEn": {"message": "English only"}
                })),
                ("en_GB", json!({"extName": {"message": "Sample Extension (UK)"}})),
                ("de", json!({"extName": {"message": "Beispiel"}, "Greeting": {"message": "Hallo $user$", "placeholders": {"user": {"content": "$1"}}}})),
                ("pt_BR", json!({"extName": {"message": "Exemplo"}})),
            ],
        )
    }

    #[test]
    fn messages() {
        let locales = sample_locales();
        let subs = vec!["Ann".to_string(), "3".to_string()];
        assert_eq!(locales.get_message("en_US", "greeting", &subs).unwrap(), "Hello, Ann! You have 3 items. Cost: $5");
        assert_eq!(locales.get_message("de-DE", "GREETING", &subs).unwrap(), "Hallo Ann");
        assert_eq!(locales.get_message("en-GB", "extName", &[]).unwrap(), "Sample Extension (UK)");
        assert_eq!(locales.get_message("en-GB", "onlyEn", &[]).unwrap(), "English only");
        assert_eq!(locales.get_message("fr", "extName", &[]).unwrap(), "Sample Extension");
        assert_eq!(locales.get_message("pt-br", "extName", &[]).unwrap(), "Exemplo");
        assert_eq!(locales.get_message("pt-PT", "extName", &[]).unwrap(), "Sample Extension");
        assert_eq!(locales.get_message("en", "direct", &subs).unwrap(), "A=Ann B=3 missing=.");
        assert!(locales.get_message("en", "nope", &[]).is_none());
        assert_eq!(locales.get_message("ar", "@@bidi_dir", &[]).unwrap(), "rtl");
        assert_eq!(locales.get_message("en", "@@bidi_start_edge", &[]).unwrap(), "left");
        assert_eq!(locales.get_message("en-us", "@@ui_locale", &[]).unwrap(), "en_US");
        assert_eq!(locales.get_message_for("en", "@@extension_id", &[], Some("abcd")).unwrap(), "abcd");
        assert_eq!(locales.current_locale("en-GB").as_deref(), Some("en_GB"));
        assert_eq!(locales.available().len(), 4);
    }

    #[test]
    fn manifest_localization() {
        let locales = sample_locales();
        let m = Manifest::from_value_localized(
            json!({"manifest_version": 3, "name": "__MSG_extName__", "version": "1", "description": "x __MSG_onlyen__ y __MSG_missing__ z", "action": {"default_title": "__MSG_EXTNAME__"}, "default_locale": "en"}),
            Some(&locales),
            "de",
            None,
        )
        .unwrap();
        assert_eq!(m.name, "Beispiel");
        assert_eq!(m.description.as_deref(), Some("x English only y  z"));
        assert_eq!(m.action.unwrap().default_title.as_deref(), Some("Beispiel"));
        assert!(m.warnings.iter().any(|w| w.contains("missing")));
        assert_eq!(locales.localize("__MSG_@@extension_id__/x", "en", Some("id1")), "id1/x");
        assert_eq!(locales.localize("__MSG_ broken", "en", None), "__MSG_ broken");
    }

    #[test]
    fn locale_helpers() {
        assert_eq!(normalize_locale("en-us"), "en_US");
        assert_eq!(normalize_locale("zh-hant-tw"), "zh_Hant_TW");
        assert_eq!(normalize_locale("de_DE.UTF-8"), "de_DE");
        assert_eq!(accept_languages("de_DE"), vec!["de-DE", "de", "en-US", "en"]);
        assert_eq!(accept_languages("en_US"), vec!["en-US", "en"]);
        assert_eq!(bidi_dir("he_IL"), "rtl");
        assert_eq!(bidi_dir("fr"), "ltr");
        assert_eq!(ui_language_tag("pt_BR"), "pt-BR");
    }

    #[test]
    fn load_dir_with_locales() {
        let dir = std::env::temp_dir().join(format!("webext-manifest-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("_locales/en")).unwrap();
        std::fs::create_dir_all(dir.join("_locales/fr")).unwrap();
        std::fs::write(dir.join("manifest.json"), "\u{feff}{\"manifest_version\": 2, // c\n \"name\": \"__MSG_appName__\", \"version\": \"1\", \"default_locale\": \"en\",}").unwrap();
        std::fs::write(dir.join("_locales/en/messages.json"), "{\"appName\": {\"message\": \"App\"}}").unwrap();
        std::fs::write(dir.join("_locales/fr/messages.json"), "{\"appName\": {\"message\": \"Appli\"}}").unwrap();
        let m = Manifest::load_dir(&dir, "fr_FR", None).unwrap();
        assert_eq!(m.name, "Appli");
        let m = Manifest::load_dir(&dir, "ja", None).unwrap();
        assert_eq!(m.name, "App");
        let locales = Locales::load(&dir, Some("en"));
        assert_eq!(locales.available(), vec!["en", "fr"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
