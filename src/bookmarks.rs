// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;

use url::Url;

#[derive(Default)]
pub struct Bookmarks {
    pub items: Vec<(String, Url)>,
    path: Option<PathBuf>,
}

pub fn data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("Mimir"));
    }
    if let Some(base) = std::env::var_os("XDG_DATA_HOME").filter(|base| !base.is_empty()) {
        return Some(PathBuf::from(base).join("mimir"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share/mimir"))
}

impl Bookmarks {
    pub fn load() -> Self {
        let path = data_dir().map(|dir| dir.join("bookmarks.tsv"));
        let items = path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| {
                text.lines()
                    .filter_map(|line| {
                        let (title, address) = line.split_once('\t')?;
                        Some((title.to_string(), Url::parse(address.trim()).ok()?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self { items, path }
    }

    pub fn contains(&self, url: &Url) -> bool {
        self.items.iter().any(|(_, saved)| saved == url)
    }

    pub fn toggle(&mut self, title: String, url: Url) -> Result<bool, String> {
        let added = if self.contains(&url) {
            self.items.retain(|(_, saved)| saved != &url);
            false
        } else {
            let title = if title.trim().is_empty() { url.to_string() } else { title.replace(['\t', '\n', '\r'], " ") };
            self.items.push((title, url));
            true
        };
        self.save()?;
        Ok(added)
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Err("no folder for bookmarks was found".into());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }
        let text: String = self.items.iter().map(|(title, url)| format!("{title}\t{url}\n")).collect();
        let temporary = path.with_extension("tsv.tmp");
        std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, path).map_err(|error| error.to_string())
    }
}
