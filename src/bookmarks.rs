// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;

use url::Url;

#[derive(Default)]
pub struct Bookmarks {
    pub items: Vec<(String, Url)>,
    pub folders: Vec<String>,
    pub empty_folders: Vec<String>,
    path: Option<PathBuf>,
}

pub fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(dir) = crate::profiles::data_override() {
        return Some(dir);
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("Mimir"));
    }
    if let Some(base) = std::env::var_os("XDG_DATA_HOME").filter(|base| !base.is_empty()) {
        return Some(PathBuf::from(base).join("mimir"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share/mimir"))
}

pub fn clean_folder(path: &str) -> String {
    path.split('/').map(|part| part.replace(['\t', '\n', '\r'], " ").trim().to_string()).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("/")
}

pub fn parent_of(path: &str) -> String {
    path.rsplit_once('/').map(|(parent, _)| parent.to_string()).unwrap_or_default()
}

pub fn name_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, name)| name).unwrap_or(path)
}

fn clean_title(title: &str, url: &Url) -> String {
    let title = title.replace(['\t', '\n', '\r'], " ");
    if title.trim().is_empty() { url.to_string() } else { title.trim().to_string() }
}

impl Bookmarks {
    pub fn load() -> Self {
        let path = data_dir().map(|dir| dir.join("bookmarks.tsv"));
        let mut store = Self { path: path.clone(), ..Self::default() };
        let Some(text) = path.as_ref().and_then(|path| std::fs::read_to_string(path).ok()) else {
            return store;
        };
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(first), Some(second)) = (parts.next(), parts.next()) else {
                continue;
            };
            let third = parts.next().unwrap_or_default();
            if first == "#folder" {
                let folder = clean_folder(second);
                if !folder.is_empty() && !store.empty_folders.contains(&folder) {
                    store.empty_folders.push(folder);
                }
                continue;
            }
            if let Ok(url) = Url::parse(second.trim()) {
                store.items.push((first.to_string(), url));
                store.folders.push(clean_folder(third));
            }
        }
        store
    }

    pub fn contains(&self, url: &Url) -> bool {
        self.items.iter().any(|(_, saved)| saved == url)
    }

    pub fn folder_of(&self, index: usize) -> &str {
        self.folders.get(index).map(String::as_str).unwrap_or("")
    }

    pub fn all_folders(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |path: &str| {
            let mut current = String::new();
            for part in path.split('/').filter(|part| !part.is_empty()) {
                if !current.is_empty() {
                    current.push('/');
                }
                current.push_str(part);
                if !out.contains(&current) {
                    out.push(current.clone());
                }
            }
        };
        for folder in self.folders.iter().chain(self.empty_folders.iter()) {
            add(folder);
        }
        out.sort_by_key(|folder| folder.to_lowercase());
        out
    }

    pub fn subfolders(&self, parent: &str) -> Vec<String> {
        let mut out: Vec<String> = self.all_folders().into_iter().filter(|folder| parent_of(folder) == parent).collect();
        let order: Vec<String> = self.folders.iter().chain(self.empty_folders.iter()).cloned().collect();
        out.sort_by_key(|folder| order.iter().position(|known| known == folder || known.starts_with(&format!("{folder}/"))).unwrap_or(usize::MAX));
        out
    }

    pub fn items_in(&self, folder: &str) -> Vec<usize> {
        (0..self.items.len()).filter(|index| self.folder_of(*index) == folder).collect()
    }

    pub fn count_in(&self, folder: &str) -> usize {
        let prefix = format!("{folder}/");
        (0..self.items.len()).filter(|index| {
            let known = self.folder_of(*index);
            known == folder || known.starts_with(&prefix)
        }).count()
    }

    pub fn toggle(&mut self, title: String, url: Url) -> Result<bool, String> {
        let added = if self.contains(&url) {
            self.retain_where(|_, saved, _| saved != &url);
            false
        } else {
            let title = clean_title(&title, &url);
            self.items.push((title, url));
            self.folders.push(String::new());
            true
        };
        self.save()?;
        Ok(added)
    }

    fn retain_where(&mut self, keep: impl Fn(&str, &Url, &str) -> bool) {
        let mut items = Vec::new();
        let mut folders = Vec::new();
        for (index, (title, url)) in self.items.drain(..).enumerate() {
            let folder = self.folders.get(index).cloned().unwrap_or_default();
            if keep(&title, &url, &folder) {
                items.push((title, url));
                folders.push(folder);
            }
        }
        self.items = items;
        self.folders = folders;
    }

    pub fn add_many(&mut self, items: Vec<(String, Url)>) -> Result<usize, String> {
        self.add_many_into(items.into_iter().map(|(title, url)| (title, url, String::new())).collect())
    }

    pub fn add_many_into(&mut self, items: Vec<(String, Url, String)>) -> Result<usize, String> {
        let mut added = 0;
        let mut filed = 0;
        for (title, url, folder) in items {
            if let Some(index) = self.items.iter().position(|(_, saved)| saved == &url) {
                let folder = clean_folder(&folder);
                if !folder.is_empty() && self.folders.get(index).is_some_and(String::is_empty) {
                    self.folders[index] = folder;
                    filed += 1;
                }
                continue;
            }
            self.items.push((clean_title(&title, &url), url));
            self.folders.push(clean_folder(&folder));
            added += 1;
        }
        if added > 0 || filed > 0 {
            self.save()?;
        }
        Ok(added)
    }

    pub fn update(&mut self, index: usize, title: &str, address: &str) -> Result<(), String> {
        let url = Url::parse(address.trim()).map_err(|_| format!("\u{201c}{}\u{201d} is not a valid address", address.trim()))?;
        let Some(item) = self.items.get_mut(index) else {
            return Ok(());
        };
        item.0 = clean_title(title, &url);
        item.1 = url;
        self.save()
    }

    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        if index < self.items.len() {
            self.items.remove(index);
            if index < self.folders.len() {
                self.folders.remove(index);
            }
            self.save()?;
        }
        Ok(())
    }

    pub fn shift(&mut self, index: usize, to: usize) -> Result<(), String> {
        if index < self.items.len() && to < self.items.len() && index != to {
            let item = self.items.remove(index);
            let folder = self.folders.remove(index);
            self.items.insert(to, item);
            self.folders.insert(to, folder);
            self.save()?;
        }
        Ok(())
    }

    pub fn move_before(&mut self, index: usize, target: usize) -> Result<(), String> {
        if index >= self.items.len() || target >= self.items.len() || index == target {
            return Ok(());
        }
        let folder = self.folders[target].clone();
        let item = self.items.remove(index);
        self.folders.remove(index);
        let at = if index < target { target - 1 } else { target };
        self.items.insert(at, item);
        self.folders.insert(at, folder);
        self.save()
    }

    pub fn move_after(&mut self, index: usize, target: usize) -> Result<(), String> {
        if index >= self.items.len() || target >= self.items.len() || index == target {
            return Ok(());
        }
        let folder = self.folders[target].clone();
        let item = self.items.remove(index);
        self.folders.remove(index);
        let at = if index < target { target } else { target + 1 };
        self.items.insert(at, item);
        self.folders.insert(at, folder);
        self.save()
    }

    pub fn set_folder(&mut self, index: usize, folder: &str) -> Result<(), String> {
        if index >= self.items.len() {
            return Ok(());
        }
        let folder = clean_folder(folder);
        let item = self.items.remove(index);
        self.folders.remove(index);
        let at = (0..self.items.len()).rev().find(|known| self.folders[*known] == folder).map(|known| known + 1).unwrap_or(self.items.len());
        self.items.insert(at, item);
        self.folders.insert(at, folder.clone());
        self.empty_folders.retain(|known| *known != folder);
        self.save()
    }

    pub fn create_folder(&mut self, path: &str) -> Result<String, String> {
        let path = clean_folder(path);
        if path.is_empty() {
            return Err("a folder needs a name".into());
        }
        if !self.all_folders().contains(&path) {
            self.empty_folders.push(path.clone());
            self.save()?;
        }
        Ok(path)
    }

    pub fn rename_folder(&mut self, path: &str, name: &str) -> Result<String, String> {
        let name = name.replace('/', "-").trim().to_string();
        if name.is_empty() {
            return Err("a folder needs a name".into());
        }
        let parent = parent_of(path);
        let renamed = if parent.is_empty() { name } else { format!("{parent}/{name}") };
        let prefix = format!("{path}/");
        let swap = |known: &str| -> String {
            if known == path {
                renamed.clone()
            } else if let Some(rest) = known.strip_prefix(&prefix) {
                format!("{renamed}/{rest}")
            } else {
                known.to_string()
            }
        };
        self.folders = self.folders.iter().map(|known| swap(known)).collect();
        self.empty_folders = self.empty_folders.iter().map(|known| swap(known)).collect();
        self.save()?;
        Ok(renamed)
    }

    pub fn move_folder(&mut self, path: &str, into: &str) -> Result<(), String> {
        let into = clean_folder(into);
        if into == path || into.starts_with(&format!("{path}/")) || parent_of(path) == into {
            return Ok(());
        }
        let name = name_of(path).to_string();
        let moved = if into.is_empty() { name } else { format!("{into}/{name}") };
        let prefix = format!("{path}/");
        let swap = |known: &str| -> String {
            if known == path {
                moved.clone()
            } else if let Some(rest) = known.strip_prefix(&prefix) {
                format!("{moved}/{rest}")
            } else {
                known.to_string()
            }
        };
        self.folders = self.folders.iter().map(|known| swap(known)).collect();
        self.empty_folders = self.empty_folders.iter().map(|known| swap(known)).collect();
        self.save()
    }

    pub fn delete_folder(&mut self, path: &str, keep_bookmarks: bool) -> Result<(), String> {
        let parent = parent_of(path);
        let prefix = format!("{path}/");
        let inside = |known: &str| known == path || known.starts_with(&prefix);
        if keep_bookmarks {
            self.folders = self.folders.iter().map(|known| if inside(known) { parent.clone() } else { known.clone() }).collect();
        } else {
            let path = path.to_string();
            let prefix = prefix.clone();
            self.retain_where(move |_, _, folder| !(folder == path || folder.starts_with(&prefix)));
        }
        self.empty_folders.retain(|known| !inside(known));
        self.save()
    }

    pub fn reload(&mut self) {
        *self = Self::load();
    }

    pub fn import_html(&mut self, text: &str) -> Result<usize, String> {
        let found = parse_netscape_folders(text);
        if found.is_empty() {
            return Err("no bookmarks were found in that file".into());
        }
        self.add_many_into(found)
    }

    pub fn export_html(&self) -> String {
        let mut out = String::from(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
        );
        self.export_folder("", 1, &mut out);
        out.push_str("</DL><p>\n");
        out
    }

    fn export_folder(&self, folder: &str, depth: usize, out: &mut String) {
        let pad = "    ".repeat(depth);
        for sub in self.subfolders(folder) {
            out.push_str(&format!("{pad}<DT><H3>{}</H3>\n{pad}<DL><p>\n", escape(name_of(&sub))));
            self.export_folder(&sub, depth + 1, out);
            out.push_str(&format!("{pad}</DL><p>\n"));
        }
        for index in self.items_in(folder) {
            let (title, url) = &self.items[index];
            out.push_str(&format!("{pad}<DT><A HREF=\"{}\">{}</A>\n", escape(url.as_str()), escape(title)));
        }
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Err("no folder for bookmarks was found".into());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }
        let mut text = String::new();
        for folder in &self.empty_folders {
            text.push_str(&format!("#folder\t{folder}\n"));
        }
        for (index, (title, url)) in self.items.iter().enumerate() {
            let folder = self.folder_of(index);
            if folder.is_empty() {
                text.push_str(&format!("{title}\t{url}\n"));
            } else {
                text.push_str(&format!("{title}\t{url}\t{folder}\n"));
            }
        }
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

pub fn parse_netscape_folders(text: &str) -> Vec<(String, Url, String)> {
    let mut found = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut stack: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    let mut at = 0;
    while let Some(open) = lower[at..].find('<').map(|offset| offset + at) {
        let Some(end) = lower[open..].find('>').map(|offset| offset + open) else {
            break;
        };
        let tag = &lower[open + 1..end];
        let name = tag.split(|c: char| c.is_whitespace() || c == '/').find(|part| !part.is_empty()).unwrap_or("");
        let closing = tag.starts_with('/');
        match (name, closing) {
            ("h3", false) => {
                let close = lower[end..].find("</h3>").map(|offset| offset + end).unwrap_or(end);
                pending = Some(unescape(text[end + 1..close].trim()).replace('/', "-"));
                at = close.max(end + 1);
                continue;
            },
            ("dl", false) => {
                stack.push(pending.take().unwrap_or_default());
            },
            ("dl", true) => {
                stack.pop();
            },
            ("a", false) => {
                let original = &text[open..end];
                let href = tag.find("href=").and_then(|offset| {
                    let value = &original[offset + 6..];
                    let quote = value.chars().next()?;
                    if quote == '"' || quote == '\'' {
                        let inner = &value[1..];
                        inner.find(quote).map(|stop| inner[..stop].to_string())
                    } else {
                        Some(value.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("").to_string())
                    }
                });
                let close = lower[end..].find("</a>").map(|offset| offset + end).unwrap_or(end);
                let title = unescape(text[end + 1..close].trim());
                if let Some(url) = href.and_then(|href| Url::parse(&unescape(&href)).ok()) {
                    if matches!(url.scheme(), "http" | "https" | "file" | "ftp") {
                        let folder: Vec<String> = stack.iter().skip(1).filter(|part| !part.is_empty()).cloned().collect();
                        let folder = folder.into_iter().filter(|part| !is_toolbar_root(part)).collect::<Vec<_>>().join("/");
                        found.push((title, url, folder));
                    }
                }
                at = close.max(end + 1);
                continue;
            },
            _ => {},
        }
        at = end + 1;
    }
    if found.is_empty() {
        return parse_netscape(text).into_iter().map(|(title, url)| (title, url, String::new())).collect();
    }
    found
}

pub fn is_toolbar_root(name: &str) -> bool {
    matches!(name.to_lowercase().as_str(), "bookmarks toolbar" | "bookmarks bar" | "favorites bar" | "toolbar" | "personal toolbar folder")
}
