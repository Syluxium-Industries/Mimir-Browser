// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default, PartialEq)]
pub struct Query {
    pub text: String,
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

impl Query {
    pub fn build(&self) -> Result<regex::Regex, String> {
        if self.text.is_empty() {
            return Err("Enter something to find".into());
        }
        let mut pattern = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        if self.whole_word {
            pattern = format!(r"\b(?:{pattern})\b");
        }
        regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.match_case)
            .multi_line(true)
            .size_limit(50 * 1024 * 1024)
            .build()
            .map_err(|error| format!("The regular expression is not valid: {}", error.to_string().lines().last().unwrap_or("")))
    }
}

#[derive(Clone)]
pub enum Source {
    Tab(u64, String),
    File(PathBuf),
}

#[derive(Clone)]
pub struct Hit {
    pub source: Source,
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub text: String,
}

pub struct Results {
    pub title: String,
    pub hits: Vec<Hit>,
    pub running: bool,
    pub searched: usize,
    cancel: Arc<AtomicBool>,
}

static RESULTS: Mutex<Option<Results>> = Mutex::new(None);
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn with<R>(read: impl FnOnce(Option<&Results>) -> R) -> R {
    let guard = RESULTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    read(guard.as_ref())
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

pub fn hit(index: usize) -> Option<Hit> {
    with(|results| results.and_then(|results| results.hits.get(index).cloned()))
}

pub fn clear() {
    if let Some(results) = RESULTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
        results.cancel.store(true, Ordering::SeqCst);
    }
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

pub fn stop() {
    if let Some(results) = RESULTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        results.cancel.store(true, Ordering::SeqCst);
    }
}

fn line_hits(regex: &regex::Regex, text: &str, mut push: impl FnMut(usize, usize, usize, String)) {
    for (index, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        for found in regex.find_iter(line).take(1000) {
            if found.start() == found.end() {
                continue;
            }
            let col = line[..found.start()].chars().count();
            let len = found.as_str().chars().count();
            let shown: String = line.trim().chars().take(240).collect();
            push(index, col, len, shown);
        }
    }
}

pub fn set_tab_results(query: &Query, documents: Vec<(u64, String, String)>) -> Result<usize, String> {
    let regex = query.build()?;
    let mut hits = Vec::new();
    for (id, title, text) in &documents {
        line_hits(&regex, text, |line, col, len, shown| {
            if hits.len() < 100_000 {
                hits.push(Hit { source: Source::Tab(*id, title.clone()), line, col, len, text: shown });
            }
        });
    }
    let count = hits.len();
    let mut guard = RESULTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(old) = guard.take() {
        old.cancel.store(true, Ordering::SeqCst);
    }
    *guard = Some(Results {
        title: format!("\u{201c}{}\u{201d} in {} open file{}", query.text, documents.len(), if documents.len() == 1 { "" } else { "s" }),
        hits,
        running: false,
        searched: documents.len(),
        cancel: Arc::new(AtomicBool::new(false)),
    });
    GENERATION.fetch_add(1, Ordering::SeqCst);
    Ok(count)
}

fn matches_filters(name: &str, filters: &[String]) -> bool {
    if filters.is_empty() {
        return true;
    }
    let lower = name.to_lowercase();
    filters.iter().any(|filter| wildcard(filter, &lower))
}

fn wildcard(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if let Some(position) = star {
            p = position + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

pub struct FilesSearch {
    pub query: Query,
    pub dir: PathBuf,
    pub filters: String,
    pub subfolders: bool,
    pub hidden: bool,
}

pub fn find_in_files(search: FilesSearch, wake: Arc<dyn Fn() + Send + Sync>) -> Result<(), String> {
    let regex = search.query.build()?;
    if !search.dir.is_dir() {
        return Err(format!("{} is not a folder", search.dir.display()));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = RESULTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(old) = guard.take() {
            old.cancel.store(true, Ordering::SeqCst);
        }
        *guard = Some(Results {
            title: format!("\u{201c}{}\u{201d} in {}", search.query.text, search.dir.display()),
            hits: Vec::new(),
            running: true,
            searched: 0,
                cancel: cancel.clone(),
        });
    }
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let filters: Vec<String> = search
        .filters
        .split([' ', ';', ','])
        .map(|filter| filter.trim().to_lowercase())
        .filter(|filter| !filter.is_empty() && filter != "*.*" && filter != "*")
        .collect();
    let _ = std::thread::Builder::new().name("mimir-find-files".into()).spawn(move || {
        let mut pending: Vec<PathBuf> = vec![search.dir.clone()];
        let mut batch: Vec<Hit> = Vec::new();
        let mut searched = 0usize;
        let mut last_flush = std::time::Instant::now();
        let flush = |batch: &mut Vec<Hit>, searched: usize, done: bool| {
            let mut guard = RESULTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(results) = guard.as_mut().filter(|results| Arc::ptr_eq(&results.cancel, &cancel)) {
                let room = 100_000usize.saturating_sub(results.hits.len());
                results.hits.extend(batch.drain(..).take(room));
                results.searched = searched;
                if done {
                    results.running = false;
                }
            }
            batch.clear();
            GENERATION.fetch_add(1, Ordering::SeqCst);
            wake();
        };
        while let Some(dir) = pending.pop() {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !search.hidden && name.starts_with('.') {
                    continue;
                }
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() {
                    if search.subfolders && !matches!(name.as_str(), ".git" | "node_modules" | "target") {
                        pending.push(path);
                    }
                    continue;
                }
                if !kind.is_file() || !matches_filters(&name, &filters) {
                    continue;
                }
                if let Some(text) = read_text(&path) {
                    searched += 1;
                    line_hits(&regex, &text, |line, col, len, shown| {
                        batch.push(Hit { source: Source::File(path.clone()), line, col, len, text: shown });
                    });
                }
                if last_flush.elapsed() > std::time::Duration::from_millis(200) {
                    flush(&mut batch, searched, false);
                    last_flush = std::time::Instant::now();
                }
                if cancel.load(Ordering::SeqCst) {
                    break;
                }
            }
            pending.sort();
            pending.reverse();
        }
        flush(&mut batch, searched, true);
    });
    Ok(())
}

fn read_text(path: &Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > 32 * 1024 * 1024 {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.read_to_end(&mut bytes).ok()?;
    if bytes.iter().take(8192).any(|byte| *byte == 0) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
