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

    pub fn add_many(&mut self, items: Vec<(String, Url)>) -> Result<usize, String> {
        let mut added = 0;
        for (title, url) in items {
            if self.contains(&url) {
                continue;
            }
            let title = if title.trim().is_empty() { url.to_string() } else { title.replace(['\t', '\n', '\r'], " ") };
            self.items.push((title, url));
            added += 1;
        }
        if added > 0 {
            self.save()?;
        }
        Ok(added)
    }

    pub fn update(&mut self, index: usize, title: &str, address: &str) -> Result<(), String> {
        let url = Url::parse(address.trim()).map_err(|_| format!("\u{201c}{}\u{201d} is not a valid address", address.trim()))?;
        let Some(item) = self.items.get_mut(index) else {
            return Ok(());
        };
        let title = title.replace(['\t', '\n', '\r'], " ");
        item.0 = if title.trim().is_empty() { url.to_string() } else { title.trim().to_string() };
        item.1 = url;
        self.save()
    }

    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        if index < self.items.len() {
            self.items.remove(index);
            self.save()?;
        }
        Ok(())
    }

    pub fn shift(&mut self, index: usize, to: usize) -> Result<(), String> {
        if index < self.items.len() && to < self.items.len() && index != to {
            let item = self.items.remove(index);
            self.items.insert(to, item);
            self.save()?;
        }
        Ok(())
    }

    pub fn reload(&mut self) {
        *self = Self::load();
    }

    pub fn import_html(&mut self, text: &str) -> Result<usize, String> {
        let found = parse_netscape(text);
        if found.is_empty() {
            return Err("no bookmarks were found in that file".into());
        }
        self.add_many(found)
    }

    pub fn export_html(&self) -> String {
        let mut out = String::from(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
        );
        for (title, url) in &self.items {
            out.push_str(&format!("    <DT><A HREF=\"{}\">{}</A>\n", escape(url.as_str()), escape(title)));
        }
        out.push_str("</DL><p>\n");
        out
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

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|number| number.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(character) => {
                out.push(character);
                rest = &rest[end + 1..];
            },
            None => {
                out.push('&');
                rest = &rest[1..];
            },
        }
    }
    out.push_str(rest);
    out
}

pub fn parse_netscape(text: &str) -> Vec<(String, Url)> {
    let mut found = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(start) = lower[from..].find("<a ").map(|at| at + from) {
        let Some(tag_end) = lower[start..].find('>').map(|at| at + start) else {
            break;
        };
        let Some(close) = lower[tag_end..].find("</a>").map(|at| at + tag_end) else {
            break;
        };
        let tag = &text[start..tag_end];
        let tag_lower = &lower[start..tag_end];
        let href = tag_lower.find("href=").and_then(|at| {
            let value = &tag[at + 5..];
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let inner = &value[1..];
                inner.find(quote).map(|end| inner[..end].to_string())
            } else {
                Some(value.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("").to_string())
            }
        });
        let title = unescape(text[tag_end + 1..close].trim());
        if let Some(url) = href.and_then(|href| Url::parse(&unescape(&href)).ok()) {
            if matches!(url.scheme(), "http" | "https" | "file" | "ftp") {
                found.push((title, url));
            }
        }
        from = close + 4;
    }
    found
}
