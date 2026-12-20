// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;

use url::Url;

use crate::engine::site_of;
use crate::settings::{config_dir, write_atomic};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SiteTheme {
    Light,
    Dark,
    ForceDark,
}

impl SiteTheme {
    fn word(self) -> &'static str {
        match self {
            SiteTheme::Light => "light",
            SiteTheme::Dark => "dark",
            SiteTheme::ForceDark => "force-dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SiteTheme::Light => "Always light",
            SiteTheme::Dark => "Always dark",
            SiteTheme::ForceDark => "Force dark",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Look {
    pub dark: bool,
    pub force: bool,
}

#[derive(Default)]
pub struct SiteThemes {
    pub rules: BTreeMap<String, SiteTheme>,
}

impl SiteThemes {
    pub fn load() -> Self {
        let mut themes = SiteThemes::default();
        let Some(text) = config_dir().and_then(|dir| std::fs::read_to_string(dir.join("site-themes.conf")).ok()) else {
            return themes;
        };
        for line in text.lines() {
            let Some((theme, site)) = line.trim().split_once(' ') else {
                continue;
            };
            let theme = match theme {
                "light" => SiteTheme::Light,
                "dark" => SiteTheme::Dark,
                "force-dark" => SiteTheme::ForceDark,
                _ => continue,
            };
            let site = site.trim().to_lowercase();
            if !site.is_empty() {
                themes.rules.insert(site, theme);
            }
        }
        themes
    }

    fn save(&self) -> Result<(), String> {
        let dir = config_dir().ok_or("no folder for settings was found")?;
        let text: String = self.rules.iter().map(|(site, theme)| format!("{} {site}\n", theme.word())).collect();
        write_atomic(&dir.join("site-themes.conf"), &text)
    }

    pub fn rule(&self, url: &Url) -> Option<SiteTheme> {
        let host = url.host_str()?.to_lowercase();
        self.rules
            .iter()
            .filter(|(site, _)| host == **site || host.ends_with(&format!(".{site}")))
            .max_by_key(|(site, _)| site.len())
            .map(|(_, theme)| *theme)
    }

    pub fn set(&mut self, url: &Url, theme: Option<SiteTheme>) -> Result<(), String> {
        let Some(site) = site_of(url) else {
            return Ok(());
        };
        let host = url.host_str().unwrap_or_default().to_lowercase();
        self.rules.retain(|rule, _| !(host == *rule || host.ends_with(&format!(".{rule}"))));
        if let Some(theme) = theme {
            self.rules.insert(site, theme);
        }
        self.save()
    }

    pub fn remove(&mut self, site: &str) -> Result<(), String> {
        self.rules.remove(site);
        self.save()
    }

    pub fn look(&self, url: Option<&Url>, dark: bool, force_all: bool) -> Look {
        match url.and_then(|url| self.rule(url)) {
            Some(SiteTheme::Light) => Look { dark: false, force: false },
            Some(SiteTheme::Dark) => Look { dark: true, force: false },
            Some(SiteTheme::ForceDark) => Look { dark: true, force: true },
            None => Look { dark, force: dark && force_all },
        }
    }
}

pub fn force_script(force: bool) -> String {
    format!(
        r#"(function(){{var id="__mimir_force_dark";var old=document.getElementById(id);if(!{force}){{if(old)old.remove();return;}}if(old)return;
function paint(e){{while(e){{var m=getComputedStyle(e).backgroundColor.match(/[\d.]+/g);if(m&&(m.length<4||+m[3]>0.1))return m;e=e.parentElement;}}return null;}}
var m=paint(document.body)||paint(document.documentElement);var light=m?(0.2126*m[0]+0.7152*m[1]+0.0722*m[2])/255:1;if(light<0.5)return;
var s=document.createElement("style");s.id=id;s.textContent="html{{filter:invert(0.92) hue-rotate(180deg)!important;background:#fff!important}}img,video,picture,canvas,iframe,embed,object,svg image{{filter:invert(1) hue-rotate(180deg)!important}}";
(document.head||document.documentElement).appendChild(s);}})()"#
    )
}
