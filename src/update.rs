// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_URL: &str = "https://mimir.syluxium.com/update/latest.json";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub notes: Vec<String>,
    pub page: String,
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Available(Release),
    Current,
    Failed(String),
}

struct Shared {
    outcome: Option<(Outcome, bool)>,
    checking: bool,
    last: Option<Instant>,
}

static STATE: Mutex<Shared> = Mutex::new(Shared { outcome: None, checking: false, last: None });

fn url() -> String {
    std::env::var("MIMIR_UPDATE_URL").ok().filter(|url| !url.trim().is_empty()).unwrap_or_else(|| DEFAULT_URL.to_string())
}

fn parse_version(text: &str) -> Vec<u64> {
    text.trim().trim_start_matches('v').split(['.', '-', '+']).map_while(|part| part.parse::<u64>().ok()).collect()
}

pub fn newer(candidate: &str, current: &str) -> bool {
    let a = parse_version(candidate);
    let b = parse_version(current);
    for index in 0..a.len().max(b.len()) {
        let x = a.get(index).copied().unwrap_or(0);
        let y = b.get(index).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn fetch() -> Result<Outcome, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(format!("Mimir/{} ({})", env!("CARGO_PKG_VERSION"), platform()))
        .build()
        .into();
    let mut response = agent.get(&url()).call().map_err(|error| format!("Could not reach the update server: {error}"))?;
    let text = response.body_mut().with_config().limit(256 * 1024).read_to_string().map_err(|error| error.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| format!("The update information could not be read: {error}"))?;
    let version = value.get("version").and_then(|version| version.as_str()).ok_or("The update information has no version")?.to_string();
    if !newer(&version, env!("CARGO_PKG_VERSION")) {
        return Ok(Outcome::Current);
    }
    let notes = match value.get("notes") {
        Some(serde_json::Value::Array(items)) => items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect(),
        Some(serde_json::Value::String(text)) => text.lines().map(str::to_string).filter(|line| !line.trim().is_empty()).collect(),
        _ => Vec::new(),
    };
    let page = value
        .get("downloads")
        .and_then(|downloads| downloads.get(platform()))
        .and_then(|entry| entry.get("page").or_else(|| entry.get("url")))
        .or_else(|| value.get("page"))
        .and_then(|page| page.as_str())
        .unwrap_or("https://mimir.syluxium.com/download/")
        .to_string();
    let date = value.get("date").and_then(|date| date.as_str()).unwrap_or("").to_string();
    Ok(Outcome::Available(Release { version, date, notes, page }))
}

pub fn check(manual: bool, wake: Arc<dyn Fn() + Send + Sync>) {
    {
        let mut state = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.checking {
            return;
        }
        state.checking = true;
        state.last = Some(Instant::now());
    }
    let _ = std::thread::Builder::new().name("mimir-update".into()).spawn(move || {
        let outcome = fetch().unwrap_or_else(Outcome::Failed);
        let mut state = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.checking = false;
        state.outcome = Some((outcome, manual));
        drop(state);
        wake();
    });
}

pub fn due(every: Duration, first_delay: Duration, started: Instant) -> bool {
    let state = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.checking {
        return false;
    }
    match state.last {
        Some(last) => last.elapsed() >= every,
        None => started.elapsed() >= first_delay,
    }
}

pub fn take() -> Option<(Outcome, bool)> {
    STATE.lock().ok().and_then(|mut state| state.outcome.take())
}
