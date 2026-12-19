// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use url::Url;

static ZOOMS: LazyLock<Mutex<Option<HashMap<String, f32>>>> = LazyLock::new(|| Mutex::new(None));

fn path() -> Option<PathBuf> {
    crate::bookmarks::data_dir().map(|dir| dir.join("zoom.tsv"))
}

fn site(url: &Url) -> Option<String> {
    let host = url.host_str()?.to_lowercase();
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

fn with<T>(work: impl FnOnce(&mut HashMap<String, f32>) -> T) -> T {
    let mut guard = ZOOMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = guard.get_or_insert_with(|| {
        path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| {
                text.lines()
                    .filter_map(|line| {
                        let (host, factor) = line.split_once('\t')?;
                        Some((host.to_string(), factor.trim().parse::<f32>().ok()?.clamp(0.3, 5.0)))
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    work(map)
}

pub fn get(url: &Url) -> f32 {
    let Some(site) = site(url) else {
        return 1.0;
    };
    with(|map| map.get(&site).copied().unwrap_or(1.0))
}

pub fn set(url: &Url, factor: f32) {
    let Some(site) = site(url) else {
        return;
    };
    let text = with(|map| {
        if (factor - 1.0).abs() < 0.001 {
            map.remove(&site);
        } else {
            map.insert(site, factor);
        }
        let mut lines: Vec<String> = map.iter().map(|(host, factor)| format!("{host}\t{factor:.2}\n")).collect();
        lines.sort();
        lines.concat()
    });
    if crate::instance::private() {
        return;
    }
    if let Some(path) = path() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let temporary = path.with_extension("tsv.tmp");
        if std::fs::write(&temporary, text).is_ok() {
            let _ = std::fs::rename(&temporary, &path);
        }
    }
}
