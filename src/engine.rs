// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use url::Url;

const LEARNED_DAYS: u64 = 30;

pub const BUILT_IN: &[(&str, &str)] = &[
    ("youtube.com", "YouTube needs Media Source Extensions for video"),
    ("youtu.be", "YouTube needs Media Source Extensions for video"),
    ("youtube-nocookie.com", "YouTube needs Media Source Extensions for video"),
    ("google.com", "Google's pages need features Servo lacks"),
    ("gmail.com", "Gmail needs features Servo lacks"),
    ("netflix.com", "video streaming needs Media Source Extensions"),
    ("primevideo.com", "video streaming needs Media Source Extensions"),
    ("disneyplus.com", "video streaming needs Media Source Extensions"),
    ("hulu.com", "video streaming needs Media Source Extensions"),
    ("max.com", "video streaming needs Media Source Extensions"),
    ("twitch.tv", "live video needs Media Source Extensions"),
    ("kick.com", "live video needs Media Source Extensions"),
    ("vimeo.com", "video needs Media Source Extensions"),
    ("dailymotion.com", "video needs Media Source Extensions"),
    ("rumble.com", "video needs Media Source Extensions"),
    ("spotify.com", "music streaming needs Media Source Extensions"),
    ("soundcloud.com", "audio streaming needs Media Source Extensions"),
    ("discord.com", "Discord needs WebRTC and other features Servo lacks"),
    ("meet.google.com", "video calls need WebRTC"),
    ("zoom.us", "video calls need WebRTC"),
    ("teams.microsoft.com", "video calls need WebRTC"),
    ("teams.live.com", "video calls need WebRTC"),
    ("whereby.com", "video calls need WebRTC"),
    ("figma.com", "Figma needs WebGL 2 and WebAssembly features Servo lacks"),
    ("canva.com", "Canva needs features Servo lacks"),
    ("office.com", "Microsoft 365 needs features Servo lacks"),
    ("live.com", "Outlook needs features Servo lacks"),
    ("sharepoint.com", "Microsoft 365 needs features Servo lacks"),
    ("onedrive.live.com", "OneDrive needs features Servo lacks"),
    ("notion.so", "Notion needs features Servo lacks"),
    ("slack.com", "Slack needs features Servo lacks"),
    ("facebook.com", "Facebook needs features Servo lacks"),
    ("messenger.com", "Messenger needs features Servo lacks"),
    ("instagram.com", "Instagram needs features Servo lacks"),
    ("whatsapp.com", "WhatsApp Web needs features Servo lacks"),
    ("x.com", "X needs features Servo lacks"),
    ("twitter.com", "X needs features Servo lacks"),
    ("tiktok.com", "TikTok needs Media Source Extensions"),
    ("linkedin.com", "LinkedIn needs features Servo lacks"),
    ("photopea.com", "Photopea needs features Servo lacks"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    Servo,
    Chromium,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Why {
    Default,
    User,
    BuiltIn(String),
    Learned(String),
}

#[derive(Clone)]
pub struct Learned {
    pub site: String,
    pub when: u64,
    pub reason: String,
}

pub struct SiteEngines {
    pub user: Vec<(String, Engine)>,
    pub learned: Vec<Learned>,
    pub automatic: bool,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

fn config_dir() -> Option<PathBuf> {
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

pub fn site_of(url: &Url) -> Option<String> {
    let host = url.host_str()?.to_lowercase();
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

fn covers(rule: &str, host: &str) -> bool {
    host == rule || host.ends_with(&format!(".{rule}"))
}

impl SiteEngines {
    pub fn load() -> Self {
        let mut engines = SiteEngines { user: Vec::new(), learned: Vec::new(), automatic: true };
        let dir = config_dir();
        let text = dir.as_ref().and_then(|dir| std::fs::read_to_string(dir.join("site-engines.conf")).ok());
        match text {
            Some(text) => {
                for line in text.lines() {
                    let mut parts = line.splitn(4, ' ');
                    match (parts.next(), parts.next(), parts.next(), parts.next()) {
                        (Some("automatic"), Some(value), _, _) => engines.automatic = value != "off",
                        (Some("user"), Some(engine), Some(site), _) => {
                            let engine = if engine == "servo" { Engine::Servo } else { Engine::Chromium };
                            engines.user.push((site.to_string(), engine));
                        },
                        (Some("learned"), Some(when), Some(site), reason) => {
                            if let Ok(when) = when.parse::<u64>() {
                                if now().saturating_sub(when) < LEARNED_DAYS * 86400 {
                                    engines.learned.push(Learned { site: site.to_string(), when, reason: reason.unwrap_or("").to_string() });
                                }
                            }
                        },
                        _ => {},
                    }
                }
            },
            None => {
                let old = dir.as_ref().and_then(|dir| std::fs::read_to_string(dir.join("chromium-sites.txt")).ok());
                if let Some(old) = old {
                    for site in old.lines().map(|line| line.trim().to_lowercase()).filter(|line| !line.is_empty()) {
                        if !BUILT_IN.iter().any(|(rule, _)| *rule == site) {
                            engines.user.push((site, Engine::Chromium));
                        }
                    }
                }
            },
        }
        engines
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = config_dir().ok_or("no folder for settings was found")?;
        let mut text = format!("automatic {}\n", if self.automatic { "on" } else { "off" });
        for (site, engine) in &self.user {
            text.push_str(&format!("user {} {site}\n", if *engine == Engine::Servo { "servo" } else { "chromium" }));
        }
        for learned in &self.learned {
            text.push_str(&format!("learned {} {} {}\n", learned.when, learned.site, learned.reason.replace('\n', " ")));
        }
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let path = dir.join("site-engines.conf");
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &path).map_err(|error| error.to_string())
    }

    pub fn choose(&self, url: &Url) -> (Engine, Why) {
        if !matches!(url.scheme(), "http" | "https") {
            return (Engine::Servo, Why::Default);
        }
        let Some(host) = url.host_str().map(str::to_lowercase) else {
            return (Engine::Servo, Why::Default);
        };
        if let Some((_, engine)) = self.user.iter().filter(|(site, _)| covers(site, &host)).max_by_key(|(site, _)| site.len()) {
            return (*engine, Why::User);
        }
        if let Some(learned) = self.learned.iter().find(|learned| covers(&learned.site, &host)) {
            return (Engine::Chromium, Why::Learned(learned.reason.clone()));
        }
        if let Some((_, reason)) = BUILT_IN.iter().find(|(site, _)| covers(site, &host)) {
            return (Engine::Chromium, Why::BuiltIn(reason.to_string()));
        }
        (Engine::Servo, Why::Default)
    }

    pub fn wants_chromium(&self, url: &Url) -> bool {
        self.choose(url).0 == Engine::Chromium
    }

    pub fn may_learn(&self, url: &Url) -> bool {
        self.automatic && matches!(url.scheme(), "http" | "https") && matches!(self.choose(url), (Engine::Servo, Why::Default))
    }

    pub fn set(&mut self, url: &Url, chromium: bool) -> Result<(), String> {
        let Some(site) = site_of(url) else {
            return Ok(());
        };
        self.user.retain(|(existing, _)| *existing != site);
        self.learned.retain(|learned| !covers(&learned.site, &site));
        self.user.push((site, if chromium { Engine::Chromium } else { Engine::Servo }));
        self.save()
    }

    pub fn reset(&mut self, site: &str) -> Result<(), String> {
        self.user.retain(|(existing, _)| existing != site);
        self.learned.retain(|learned| learned.site != site);
        self.save()
    }

    pub fn learn(&mut self, url: &Url, reason: &str) -> Result<(), String> {
        let Some(site) = site_of(url) else {
            return Ok(());
        };
        self.learned.retain(|learned| learned.site != site);
        self.learned.push(Learned { site, when: now(), reason: reason.to_string() });
        self.save()
    }

    pub fn set_automatic(&mut self, automatic: bool) -> Result<(), String> {
        self.automatic = automatic;
        self.save()
    }
}

pub const PROBE_SCRIPT: &str = r#"(() => {
  const body = document.body;
  const text = ((body && body.innerText) || "").trim();
  const low = text.slice(0, 6000).toLowerCase();
  const unsupported = /(browser (is|isn't|is not) (not )?supported|unsupported browser|update your browser|upgrade your browser|use a supported browser|switch to a supported browser|browser is out of date|browser is too old|requires a (newer|modern|more recent) browser|not supported (by|in|on) (this|your) browser|your browser (doesn't|does not|can't|cannot) (support|play)|browser can't play this video|please use (chrome|firefox|edge|a different browser))/.test(low);
  const visual = document.querySelectorAll("img,canvas,svg,video,iframe,picture,input:not([type=hidden]),textarea,select,button").length;
  const scripts = document.scripts.length;
  const state = window.__mimirState || { errors: 0, messages: [] };
  const nodes = document.getElementsByTagName("*").length;
  return [text.length, unsupported ? 1 : 0, visual, scripts, state.errors, nodes, state.messages.slice(-12).join("\u0002")].join("\u0001");
})()"#;

pub struct Probe {
    pub text: usize,
    pub unsupported: bool,
    pub visual: usize,
    pub scripts: usize,
    pub errors: usize,
    pub nodes: usize,
    pub messages: Vec<String>,
}

impl Probe {
    pub fn parse(raw: &str) -> Option<Probe> {
        let parts: Vec<&str> = raw.split('\u{1}').collect();
        if parts.len() < 7 {
            return None;
        }
        Some(Probe {
            text: parts[0].parse().ok()?,
            unsupported: parts[1] == "1",
            visual: parts[2].parse().ok()?,
            scripts: parts[3].parse().ok()?,
            errors: parts[4].parse().ok()?,
            nodes: parts[5].parse().ok()?,
            messages: parts[6].split('\u{2}').filter(|message| !message.is_empty()).map(str::to_string).collect(),
        })
    }

    pub fn verdict(&self, final_check: bool) -> Option<String> {
        const MISSING: &[(&str, &str)] = &[
            ("MediaSource", "Media Source Extensions for video"),
            ("RTCPeerConnection", "WebRTC"),
            ("requestMediaKeySystemAccess", "protected video playback"),
            ("SharedWorker", "shared workers"),
            ("OffscreenCanvas", "offscreen canvas"),
            ("showOpenFilePicker", "the file system access API"),
            ("BroadcastChannel", "broadcast channels"),
            ("WebAssembly.Memory", "WebAssembly features"),
            ("CompressionStream", "compression streams"),
        ];
        for message in &self.messages {
            for (needle, feature) in MISSING {
                if message.contains(needle) {
                    return Some(format!("the site needs {feature}, which Servo doesn't have yet"));
                }
            }
        }
        if self.unsupported && self.text < 4000 {
            return Some("the site said this browser isn't supported".into());
        }
        if final_check && self.text < 40 && self.visual < 2 && self.scripts >= 3 {
            return Some("the page stayed blank in Servo".into());
        }
        if final_check && self.errors >= 4 && self.text < 300 {
            return Some("the page stopped with script errors in Servo".into());
        }
        let _ = self.nodes;
        None
    }
}
