// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use url::Url;

const CAP: usize = 50_000;

#[derive(Clone)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub visits: Vec<u64>,
}

impl Entry {
    pub fn last(&self) -> u64 {
        self.visits.last().copied().unwrap_or(0)
    }

    pub fn label(&self) -> &str {
        if self.title.trim().is_empty() { &self.url } else { &self.title }
    }

    fn frecency(&self, now: u64) -> f64 {
        self.visits
            .iter()
            .rev()
            .take(20)
            .map(|time| {
                let days = now.saturating_sub(*time) / 86_400;
                match days {
                    0..4 => 100.0,
                    4..14 => 70.0,
                    14..31 => 50.0,
                    31..90 => 30.0,
                    _ => 10.0,
                }
            })
            .sum()
    }
}

pub struct Suggestion {
    pub url: Url,
    pub title: String,
    pub bookmark: bool,
}

#[derive(Default)]
struct Store {
    entries: HashMap<String, Entry>,
    loaded: bool,
    known: u64,
    lines: usize,
    generation: u64,
    last_visit: Option<(String, u64)>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(Store::default()));

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

fn path() -> Option<PathBuf> {
    if crate::instance::private() {
        return None;
    }
    crate::bookmarks::data_dir().map(|dir| dir.join("history.tsv"))
}

fn store() -> MutexGuard<'static, Store> {
    let mut store = STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !store.loaded {
        store.loaded = true;
        sync(&mut store);
        if store.lines > CAP + CAP / 2 && crate::instance::primary() {
            compact(&mut store);
        }
    } else {
        sync(&mut store);
    }
    store
}

fn sync(store: &mut Store) {
    let Some(path) = path() else {
        return;
    };
    let Ok(mut file) = std::fs::File::open(&path) else {
        return;
    };
    let length = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if length == store.known {
        return;
    }
    if length < store.known {
        store.entries.clear();
        store.known = 0;
        store.lines = 0;
    }
    if file.seek(SeekFrom::Start(store.known)).is_err() {
        return;
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return;
    }
    let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') else {
        return;
    };
    let text = String::from_utf8_lossy(&bytes[..=end]).into_owned();
    for line in text.lines() {
        apply(store, line);
        store.lines += 1;
    }
    store.known += end as u64 + 1;
    store.generation += 1;
}

fn apply(store: &mut Store, line: &str) {
    let mut fields = line.split('\t');
    match fields.next() {
        Some("v") => {
            let (Some(time), Some(url)) = (fields.next().and_then(|time| time.parse::<u64>().ok()), fields.next()) else {
                return;
            };
            let title = fields.next().unwrap_or("");
            let entry = store.entries.entry(url.to_string()).or_insert_with(|| Entry {
                url: url.to_string(),
                title: String::new(),
                visits: Vec::new(),
            });
            if entry.visits.last().is_some_and(|last| *last > time) {
                let at = entry.visits.partition_point(|visit| *visit <= time);
                entry.visits.insert(at, time);
            } else {
                entry.visits.push(time);
            }
            if !title.is_empty() {
                entry.title = title.to_string();
            }
        },
        Some("t") => {
            let (Some(url), Some(title)) = (fields.next(), fields.next()) else {
                return;
            };
            if let Some(entry) = store.entries.get_mut(url) {
                entry.title = title.to_string();
            }
        },
        Some("d") => {
            if let Some(url) = fields.next() {
                store.entries.remove(url);
            }
        },
        Some("c") => {
            let (Some(from), Some(to)) = (
                fields.next().and_then(|time| time.parse::<u64>().ok()),
                fields.next().and_then(|time| time.parse::<u64>().ok()),
            ) else {
                return;
            };
            store.entries.retain(|_, entry| {
                entry.visits.retain(|time| *time < from || *time > to);
                !entry.visits.is_empty()
            });
        },
        _ => {},
    }
}

fn compact(store: &mut Store) {
    let Some(path) = path() else {
        return;
    };
    let mut visits: Vec<(u64, &Entry)> = store.entries.values().flat_map(|entry| entry.visits.iter().map(move |time| (*time, entry))).collect();
    visits.sort_by_key(|(time, _)| *time);
    let skip = visits.len().saturating_sub(CAP);
    let mut lines = Vec::new();
    let mut titled = std::collections::HashSet::new();
    for (time, entry) in visits.iter().skip(skip).rev() {
        let title = if titled.insert(entry.url.clone()) { clean(&entry.title) } else { String::new() };
        lines.push(format!("v\t{time}\t{}\t{title}\n", entry.url));
    }
    lines.reverse();
    let text = lines.concat();
    let temporary = path.with_extension("tsv.tmp");
    if std::fs::write(&temporary, &text).is_ok() && std::fs::rename(&temporary, &path).is_ok() {
        store.entries.clear();
        store.known = 0;
        store.lines = 0;
        sync(store);
    }
}

fn clean(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

fn append(store: &mut Store, line: String) {
    let written = path().is_some_and(|path| {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut file| file.write_all(line.as_bytes()))
            .is_ok()
    });
    if written {
        sync(store);
    } else if !crate::instance::private() {
        apply(store, line.trim_end_matches('\n'));
        store.generation += 1;
    }
    if store.lines > CAP * 2 && crate::instance::primary() {
        compact(store);
    }
}

pub fn recordable(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "file")
}

pub fn visit(url: &Url, title: Option<&str>) {
    if crate::instance::private() || !recordable(url) {
        return;
    }
    let key = url.to_string();
    let time = now();
    let mut store = store();
    if store.last_visit.as_ref().is_some_and(|(last, when)| *last == key && time.saturating_sub(*when) < 3) {
        return;
    }
    store.last_visit = Some((key.clone(), time));
    let title = title.map(clean).unwrap_or_default();
    append(&mut store, format!("v\t{time}\t{key}\t{title}\n"));
}

pub fn title(url: &Url, title: &str) {
    if crate::instance::private() || !recordable(url) || title.trim().is_empty() {
        return;
    }
    let key = url.to_string();
    let title = clean(title);
    let mut store = store();
    if store.entries.get(&key).is_some_and(|entry| entry.title != title) {
        append(&mut store, format!("t\t{key}\t{title}\n"));
    }
}

pub fn delete(url: &str) {
    let mut store = store();
    append(&mut store, format!("d\t{url}\n"));
    store.entries.remove(url);
    store.generation += 1;
}

pub fn clear(since: u64) {
    let mut store = store();
    append(&mut store, format!("c\t{since}\t{}\n", u64::MAX));
    apply(&mut store, &format!("c\t{since}\t{}", u64::MAX));
    store.generation += 1;
}

pub fn generation() -> u64 {
    store().generation
}

pub fn entries() -> Vec<Entry> {
    let mut entries: Vec<Entry> = store().entries.values().cloned().collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.last()));
    entries
}

pub fn recent(count: usize) -> Vec<Entry> {
    let store = store();
    let mut entries: Vec<&Entry> = store.entries.values().collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.last()));
    entries.into_iter().take(count).cloned().collect()
}

pub fn origins_since(since: u64) -> Vec<String> {
    let store = store();
    let mut origins: Vec<String> = store
        .entries
        .values()
        .filter(|entry| entry.last() >= since)
        .filter_map(|entry| Url::parse(&entry.url).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .map(|url| url.origin().ascii_serialization())
        .collect();
    origins.sort();
    origins.dedup();
    origins.truncate(5000);
    origins
}

fn bare(url: &str) -> String {
    let lower = url.to_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://")).unwrap_or(&lower);
    rest.strip_prefix("www.").unwrap_or(rest).to_string()
}

pub fn suggest(query: &str, bookmarks: &[(String, Url)], limit: usize) -> Vec<Suggestion> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let terms: Vec<&str> = query.split_whitespace().collect();
    let typed = bare(&query);
    let time = now();
    let mut scored: HashMap<String, (f64, String, bool)> = HashMap::new();
    let score = |url: &str, title: &str| -> Option<f64> {
        let address = bare(url);
        let hay = format!("{address} {}", title.to_lowercase());
        if !terms.iter().all(|term| hay.contains(term)) {
            return None;
        }
        let mut bonus = 0.0;
        if !query.contains(' ') && address.starts_with(&typed) {
            bonus += 400.0;
            if address.trim_end_matches('/') == typed.trim_end_matches('/') {
                bonus += 100.0;
            }
        } else if address.split(['.', '/']).any(|part| part.starts_with(terms[0])) {
            bonus += 60.0;
        }
        if title.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|word| word.starts_with(terms[0])) {
            bonus += 60.0;
        }
        Some(bonus)
    };
    {
        let store = store();
        for entry in store.entries.values() {
            if let Some(bonus) = score(&entry.url, &entry.title) {
                scored.insert(entry.url.clone(), (bonus + entry.frecency(time), entry.title.clone(), false));
            }
        }
    }
    for (title, url) in bookmarks {
        let key = url.to_string();
        if let Some(bonus) = score(&key, title) {
            let slot = scored.entry(key).or_insert((bonus, title.clone(), false));
            slot.0 += 150.0;
            slot.2 = true;
            if !title.trim().is_empty() {
                slot.1 = title.clone();
            }
        }
    }
    let mut list: Vec<(String, (f64, String, bool))> = scored.into_iter().collect();
    list.sort_by(|a, b| b.1.0.partial_cmp(&a.1.0).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.len().cmp(&b.0.len())));
    list.into_iter()
        .filter_map(|(url, (_, title, bookmark))| Some(Suggestion { url: Url::parse(&url).ok()?, title, bookmark }))
        .take(limit)
        .collect()
}

fn local_offset(time: u64) -> i64 {
    #[cfg(target_os = "linux")]
    {
        let stamp = time as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { !libc::localtime_r(&stamp, &mut tm).is_null() } {
            return tm.tm_gmtoff as i64;
        }
    }
    let _ = time;
    0
}

pub fn day_of(time: u64) -> i64 {
    (time as i64 + local_offset(time)).div_euclid(86_400)
}

pub fn clock(time: u64) -> String {
    let local = time as i64 + local_offset(time);
    let seconds = local.rem_euclid(86_400);
    format!("{:02}:{:02}", seconds / 3600, (seconds % 3600) / 60)
}

pub fn start_of_today() -> u64 {
    let time = now();
    let offset = local_offset(time);
    ((day_of(time) * 86_400) - offset).max(0) as u64
}

pub fn day_label(day: i64) -> String {
    let today = day_of(now());
    if day == today {
        return "Today".into();
    }
    if day == today - 1 {
        return "Yesterday".into();
    }
    let (year, month, date) = civil(day);
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
    ];
    let weekday = DAYS[(day + 4).rem_euclid(7) as usize];
    format!("{weekday}, {date} {} {year}", MONTHS[(month - 1) as usize])
}

fn civil(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let date = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, date)
}
