// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;

use url::Url;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Startup {
    Home,
    Blank,
    Restore,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NewTab {
    Blank,
    Home,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

pub const ENGINES: [(&str, &str); 7] = [
    ("DuckDuckGo", "https://duckduckgo.com/?q=%s"),
    ("Startpage", "https://www.startpage.com/do/search?q=%s"),
    ("Brave Search", "https://search.brave.com/search?q=%s"),
    ("Mojeek", "https://www.mojeek.com/search?q=%s"),
    ("Google", "https://www.google.com/search?q=%s"),
    ("Bing", "https://www.bing.com/search?q=%s"),
    ("Custom", ""),
];

#[derive(Clone)]
pub struct Settings {
    pub home: String,
    pub startup: Startup,
    pub new_tab: NewTab,
    pub engine: String,
    pub custom_search: String,
    pub theme: Theme,
    pub scale: f32,
    pub menu_bar: bool,
    pub bookmarks_bar: bool,
    pub tabs_below: bool,
    pub show_back_forward: bool,
    pub show_reload: bool,
    pub show_home: bool,
    pub show_star: bool,
    pub download_dir: String,
    pub ask_downloads: bool,
    pub tab_width: usize,
    pub indent: String,
    pub autocomplete: bool,
    pub indent_guides: bool,
    pub autosave: u64,
    pub autosave_leave: bool,
    pub remember_files: bool,
    pub workspace: String,
    pub folder_panel: bool,
    pub auto_close: bool,
    pub minimap: bool,
    pub auto_update: bool,
    pub max_downloads: usize,
    pub download_segments: usize,
    pub download_limit_kb: u64,
    pub sort_downloads: bool,
    pub download_categories: Vec<crate::downloads::Category>,
    pub skip_version: String,
    pub servo_devtools: bool,
    pub torrents_enabled: bool,
    pub seed_after_finish: bool,
    pub force_dark: bool,
    pub block_ads: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            home: "https://duckduckgo.com/".into(),
            startup: Startup::Home,
            new_tab: NewTab::Blank,
            engine: "DuckDuckGo".into(),
            custom_search: String::new(),
            theme: Theme::System,
            scale: 1.0,
            menu_bar: true,
            bookmarks_bar: false,
            tabs_below: false,
            show_back_forward: true,
            show_reload: true,
            show_home: true,
            show_star: true,
            download_dir: String::new(),
            ask_downloads: false,
            tab_width: 4,
            indent: "auto".into(),
            autocomplete: true,
            indent_guides: true,
            autosave: 0,
            autosave_leave: false,
            remember_files: true,
            workspace: String::new(),
            folder_panel: true,
            auto_close: true,
            minimap: false,
            auto_update: true,
            max_downloads: 3,
            download_segments: 8,
            download_limit_kb: 0,
            sort_downloads: false,
            download_categories: crate::downloads::default_categories(),
            skip_version: String::new(),
            servo_devtools: false,
            torrents_enabled: false,
            seed_after_finish: false,
            force_dark: false,
            block_ads: false,
        }
    }
}

pub fn config_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(dir) = crate::profiles::config_override() {
        return Some(dir);
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("Mimir"));
    }
    if let Some(base) = std::env::var_os("XDG_CONFIG_HOME").filter(|base| !base.is_empty()) {
        return Some(PathBuf::from(base).join("mimir"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/mimir"))
}

pub fn write_atomic(path: &std::path::Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

impl Settings {
    pub fn load() -> Self {
        let mut settings = Settings::default();
        let mut categories_read = false;
        let Some(text) = config_dir().and_then(|dir| std::fs::read_to_string(dir.join("settings.conf")).ok()) else {
            return settings;
        };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let flag = value == "true";
            match key.trim() {
                "home" if !value.is_empty() => settings.home = value.to_string(),
                "startup" => {
                    settings.startup = match value {
                        "blank" => Startup::Blank,
                        "restore" => Startup::Restore,
                        _ => Startup::Home,
                    }
                },
                "new_tab" => settings.new_tab = if value == "home" { NewTab::Home } else { NewTab::Blank },
                "search_engine" if ENGINES.iter().any(|(name, _)| *name == value) => settings.engine = value.to_string(),
                "custom_search" => settings.custom_search = value.to_string(),
                "theme" => {
                    settings.theme = match value {
                        "light" => Theme::Light,
                        "dark" => Theme::Dark,
                        _ => Theme::System,
                    }
                },
                "scale" => {
                    if let Ok(scale) = value.parse::<f32>() {
                        settings.scale = scale.clamp(0.75, 2.0);
                    }
                },
                "menu_bar" => settings.menu_bar = flag,
                "bookmarks_bar" => settings.bookmarks_bar = flag,
                "tabs_below" => settings.tabs_below = flag,
                "show_back_forward" => settings.show_back_forward = flag,
                "show_reload" => settings.show_reload = flag,
                "show_home" => settings.show_home = flag,
                "show_star" => settings.show_star = flag,
                "download_dir" => settings.download_dir = value.to_string(),
                "ask_downloads" => settings.ask_downloads = flag,
                "tab_width" => {
                    if let Ok(width) = value.parse::<usize>() {
                        settings.tab_width = width.clamp(1, 16);
                    }
                },
                "indent" if matches!(value, "auto" | "spaces" | "tabs") => settings.indent = value.to_string(),
                "autocomplete" => settings.autocomplete = flag,
                "indent_guides" => settings.indent_guides = flag,
                "autosave" => settings.autosave = value.parse().unwrap_or(0),
                "autosave_leave" => settings.autosave_leave = flag,
                "remember_files" => settings.remember_files = flag,
                "workspace" => settings.workspace = value.to_string(),
                "folder_panel" => settings.folder_panel = flag,
                "auto_close" => settings.auto_close = flag,
                "minimap" => settings.minimap = flag,
                "auto_update" => settings.auto_update = flag,
                "max_downloads" => settings.max_downloads = value.parse::<usize>().unwrap_or(3).clamp(1, 10),
                "download_segments" => settings.download_segments = value.parse::<usize>().unwrap_or(8).clamp(1, 16),
                "download_limit_kb" => settings.download_limit_kb = value.parse().unwrap_or(0),
                "sort_downloads" => settings.sort_downloads = flag,
                "download_category" => {
                    let mut parts = value.splitn(3, '|');
                    if let (Some(name), Some(folder), Some(extensions)) = (parts.next(), parts.next(), parts.next()) {
                        if !categories_read {
                            settings.download_categories.clear();
                            categories_read = true;
                        }
                        settings.download_categories.push(crate::downloads::Category { name: name.trim().into(), folder: folder.trim().into(), extensions: extensions.trim().into() });
                    }
                },
                "skip_version" => settings.skip_version = value.to_string(),
                "servo_devtools" => settings.servo_devtools = flag,
                "torrents_enabled" => settings.torrents_enabled = flag,
                "seed_after_finish" => settings.seed_after_finish = flag,
                "force_dark" => settings.force_dark = flag,
                "block_ads" => settings.block_ads = flag,
                _ => {},
            }
        }
        settings
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = config_dir().ok_or("no folder for settings was found")?;
        let startup = match self.startup {
            Startup::Home => "home",
            Startup::Blank => "blank",
            Startup::Restore => "restore",
        };
        let theme = match self.theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        };
        let text = format!(
            "home = {}\nstartup = {}\nnew_tab = {}\nsearch_engine = {}\ncustom_search = {}\ntheme = {}\nscale = {:.2}\n\
             menu_bar = {}\nbookmarks_bar = {}\ntabs_below = {}\nshow_back_forward = {}\nshow_reload = {}\nshow_home = {}\nshow_star = {}\ndownload_dir = {}\nask_downloads = {}\ntab_width = {}\nindent = {}\nautocomplete = {}\nindent_guides = {}\nautosave = {}\nautosave_leave = {}\nremember_files = {}\nworkspace = {}\nfolder_panel = {}\nauto_close = {}\nminimap = {}\nauto_update = {}\nskip_version = {}\nservo_devtools = {}\ntorrents_enabled = {}\nseed_after_finish = {}\n",
            self.home.trim(),
            startup,
            if self.new_tab == NewTab::Home { "home" } else { "blank" },
            self.engine,
            self.custom_search.trim(),
            theme,
            self.scale,
            self.menu_bar,
            self.bookmarks_bar,
            self.tabs_below,
            self.show_back_forward,
            self.show_reload,
            self.show_home,
            self.show_star,
            self.download_dir.trim(),
            self.ask_downloads,
            self.tab_width,
            self.indent,
            self.autocomplete,
            self.indent_guides,
            self.autosave,
            self.autosave_leave,
            self.remember_files,
            self.workspace.trim(),
            self.folder_panel,
            self.auto_close,
            self.minimap,
            self.auto_update,
            self.skip_version.trim(),
            self.servo_devtools,
            self.torrents_enabled,
            self.seed_after_finish,
        );
        let mut text = text;
        text.push_str(&format!("force_dark = {}\nblock_ads = {}\n", self.force_dark, self.block_ads));
        text.push_str(&format!(
            "max_downloads = {}\ndownload_segments = {}\ndownload_limit_kb = {}\nsort_downloads = {}\n",
            self.max_downloads, self.download_segments, self.download_limit_kb, self.sort_downloads
        ));
        for category in &self.download_categories {
            text.push_str(&format!(
                "download_category = {}|{}|{}\n",
                category.name.replace(['|', '\n'], " "),
                category.folder.replace(['|', '\n'], " "),
                category.extensions.replace(['|', '\n'], " ")
            ));
        }
        write_atomic(&dir.join("settings.conf"), &text)
    }

    pub fn home_url(&self) -> Url {
        crate::browser::address_to_url(&self.home, &self.search_template())
            .unwrap_or_else(|| Url::parse("https://duckduckgo.com/").expect("valid address"))
    }

    pub fn search_template(&self) -> String {
        if self.engine == "Custom" && self.custom_search.contains("%s") {
            return self.custom_search.trim().to_string();
        }
        ENGINES
            .iter()
            .find(|(name, template)| *name == self.engine && !template.is_empty())
            .map(|(_, template)| template.to_string())
            .unwrap_or_else(|| ENGINES[0].1.to_string())
    }
}

pub fn stamp() -> Option<std::time::SystemTime> {
    config_dir().and_then(|dir| std::fs::metadata(dir.join("settings.conf")).ok()).and_then(|meta| meta.modified().ok())
}

pub fn save_session(urls: &[Url], active: usize) {
    if crate::instance::private() {
        return;
    }
    if let Some(dir) = crate::bookmarks::data_dir() {
        let mut text: String = urls.iter().map(|url| format!("{url}\n")).collect();
        if active > 0 && active < urls.len() {
            text.push_str(&format!("#active={active}\n"));
        }
        let _ = write_atomic(&dir.join("session.txt"), &text);
    }
}

pub fn append_session(urls: &[Url]) {
    if crate::instance::private() || urls.is_empty() {
        return;
    }
    let (mut saved, active) = load_session();
    saved.extend(urls.iter().cloned());
    save_session(&saved, active);
}

pub fn load_session() -> (Vec<Url>, usize) {
    let text = crate::bookmarks::data_dir().and_then(|dir| std::fs::read_to_string(dir.join("session.txt")).ok()).unwrap_or_default();
    let urls: Vec<Url> = text.lines().filter_map(|line| Url::parse(line.trim()).ok()).collect();
    let active = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("#active=").and_then(|value| value.parse::<usize>().ok()))
        .filter(|active| *active < urls.len())
        .unwrap_or(0);
    (urls, active)
}
