// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::time::Duration;

use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Found {
    pub store: Store,
    pub id: String,
    pub name: String,
    pub summary: String,
    pub icon: String,
    pub users: u64,
    pub rating: f64,
    pub ratings: u64,
    pub link: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Store {
    Chrome,
    Firefox,
}

impl Store {
    pub fn label(self) -> &'static str {
        match self {
            Store::Chrome => "Chrome Web Store",
            Store::Firefox => "Firefox Add-ons",
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(20))).build().new_agent()
}

fn encode(text: &str) -> String {
    text.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect()
}

fn get(url: &str, browser_agent: bool) -> Result<String, String> {
    let agent_text = if browser_agent { "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36" } else { concat!("Mimir/", env!("CARGO_PKG_VERSION")) };
    let mut response = agent().get(url).header("User-Agent", agent_text).header("Accept-Language", "en-US,en;q=0.8").call().map_err(|error| error.to_string())?;
    if response.status().as_u16() >= 400 {
        return Err(format!("the store answered {}", response.status().as_u16()));
    }
    response.body_mut().with_config().limit(16 * 1024 * 1024).read_to_string().map_err(|error| error.to_string())
}

pub fn firefox(query: &str) -> Result<Vec<Found>, String> {
    let url = format!("https://addons.mozilla.org/api/v5/addons/search/?q={}&type=extension&app=firefox&lang=en-US&page_size=25", encode(query));
    let text = get(&url, false)?;
    let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let pick = |value: Option<&Value>| -> String {
        match value {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Object(map)) => map.get("en-US").or_else(|| map.values().next()).and_then(Value::as_str).unwrap_or_default().to_string(),
            _ => String::new(),
        }
    };
    Ok(value
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let slug = item.get("slug")?.as_str()?.to_string();
            Some(Found {
                store: Store::Firefox,
                id: item.get("guid").and_then(Value::as_str).unwrap_or(&slug).to_string(),
                name: pick(item.get("name")),
                summary: pick(item.get("summary")),
                icon: item.get("icon_url").and_then(Value::as_str).unwrap_or_default().to_string(),
                users: item.get("average_daily_users").and_then(Value::as_u64).unwrap_or(0),
                rating: item.pointer("/ratings/average").and_then(Value::as_f64).unwrap_or(0.0),
                ratings: item.pointer("/ratings/count").and_then(Value::as_u64).unwrap_or(0),
                link: format!("https://addons.mozilla.org/en-US/firefox/addon/{slug}/"),
            })
        })
        .collect())
}

fn is_chrome_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

fn collect_chrome(value: &Value, out: &mut Vec<Found>) {
    let Value::Array(items) = value else {
        return;
    };
    let looks_like_entry = items.len() > 14 && items.first().and_then(Value::as_str).is_some_and(is_chrome_id) && items.get(2).and_then(Value::as_str).is_some();
    if looks_like_entry {
        let id = items[0].as_str().unwrap_or_default().to_string();
        if !out.iter().any(|found| found.id == id) {
            let text = |index: usize| items.get(index).and_then(Value::as_str).unwrap_or_default().to_string();
            let slug: String = text(2).to_lowercase().chars().map(|character| if character.is_ascii_alphanumeric() { character } else { '-' }).collect::<String>().split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
            out.push(Found {
                store: Store::Chrome,
                name: text(2),
                summary: text(6),
                icon: text(1),
                users: items.get(14).and_then(Value::as_u64).unwrap_or(0),
                rating: items.get(3).and_then(Value::as_f64).unwrap_or(0.0),
                ratings: items.get(4).and_then(Value::as_u64).unwrap_or(0),
                link: format!("https://chromewebstore.google.com/detail/{}/{id}", if slug.is_empty() { "extension".to_string() } else { slug }),
                id,
            });
        }
        return;
    }
    for item in items {
        collect_chrome(item, out);
    }
}

pub fn chrome(query: &str) -> Result<Vec<Found>, String> {
    let url = format!("https://chromewebstore.google.com/search/{}?hl=en", encode(query));
    let html = get(&url, true)?;
    let mut out = Vec::new();
    let mut rest = html.as_str();
    while let Some(at) = rest.find("AF_initDataCallback(") {
        rest = &rest[at + "AF_initDataCallback(".len()..];
        let Some(data_at) = rest.find("data:") else {
            break;
        };
        let body = &rest[data_at + 5..];
        let end = body.find(", sideChannel:").unwrap_or(body.len());
        if let Ok(value) = serde_json::from_str::<Value>(&body[..end]) {
            collect_chrome(&value, &mut out);
        }
    }
    Ok(out)
}

pub fn both(query: &str) -> (Vec<Found>, Vec<String>) {
    let (chrome_query, firefox_query) = (query.to_string(), query.to_string());
    let chrome_thread = std::thread::spawn(move || chrome(&chrome_query));
    let firefox_thread = std::thread::spawn(move || firefox(&firefox_query));
    let mut results = Vec::new();
    let mut problems = Vec::new();
    let mut chrome_list = match chrome_thread.join() {
        Ok(Ok(list)) => list,
        Ok(Err(error)) => {
            problems.push(format!("Chrome Web Store: {error}"));
            Vec::new()
        },
        Err(_) => Vec::new(),
    };
    let mut firefox_list = match firefox_thread.join() {
        Ok(Ok(list)) => list,
        Ok(Err(error)) => {
            problems.push(format!("Firefox Add-ons: {error}"));
            Vec::new()
        },
        Err(_) => Vec::new(),
    };
    chrome_list.truncate(25);
    firefox_list.truncate(25);
    let mut chrome_iter = chrome_list.into_iter();
    let mut firefox_iter = firefox_list.into_iter();
    loop {
        let next_chrome = chrome_iter.next();
        let next_firefox = firefox_iter.next();
        if next_chrome.is_none() && next_firefox.is_none() {
            break;
        }
        results.extend(next_chrome);
        results.extend(next_firefox);
    }
    (results, problems)
}

pub fn fetch_icon(url: &str) -> Option<Vec<u8>> {
    if url.is_empty() {
        return None;
    }
    let mut response = agent().get(url).header("User-Agent", concat!("Mimir/", env!("CARGO_PKG_VERSION"))).call().ok()?;
    if response.status().as_u16() >= 400 {
        return None;
    }
    response.body_mut().with_config().limit(2 * 1024 * 1024).read_to_vec().ok()
}
