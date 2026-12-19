// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::RichText;
use serde_json::{Value, json};

use crate::payload;

const WINDOW: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Match {
    Text,
    Hex,
    Regex,
}

impl Match {
    fn key(self) -> &'static str {
        match self {
            Match::Text => "text",
            Match::Hex => "hex",
            Match::Regex => "regex",
        }
    }

    fn from_key(key: &str) -> Match {
        match key {
            "hex" => Match::Hex,
            "regex" => Match::Regex,
            _ => Match::Text,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Match::Text => "Text",
            Match::Hex => "Hex",
            Match::Regex => "Regex",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogAction {
    None,
    Start,
    Stop,
}

impl LogAction {
    fn key(self) -> &'static str {
        match self {
            LogAction::None => "none",
            LogAction::Start => "start",
            LogAction::Stop => "stop",
        }
    }

    fn from_key(key: &str) -> LogAction {
        match key {
            "start" => LogAction::Start,
            "stop" => LogAction::Stop,
            _ => LogAction::None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            LogAction::None => "Logging unchanged",
            LogAction::Start => "Start logging",
            LogAction::Stop => "Stop logging",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Rule {
    pub enabled: bool,
    pub pattern: String,
    pub kind: Match,
    pub reply: String,
    pub reply_hex: bool,
    pub alarm: bool,
    pub log: LogAction,
    pub once: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Self { enabled: true, pattern: String::new(), kind: Match::Text, reply: String::new(), reply_hex: false, alarm: false, log: LogAction::None, once: false }
    }
}

impl Rule {
    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "pattern": self.pattern,
            "kind": self.kind.key(),
            "reply": self.reply,
            "reply_hex": self.reply_hex,
            "alarm": self.alarm,
            "log": self.log.key(),
            "once": self.once,
        })
    }

    pub fn from_json(value: &Value) -> Rule {
        let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let flag = |key: &str, default: bool| value.get(key).and_then(Value::as_bool).unwrap_or(default);
        Rule {
            enabled: flag("enabled", true),
            pattern: text("pattern"),
            kind: Match::from_key(&text("kind")),
            reply: text("reply"),
            reply_hex: flag("reply_hex", false),
            alarm: flag("alarm", false),
            log: LogAction::from_key(&text("log")),
            once: flag("once", false),
        }
    }
}

enum Compiled {
    Bytes(Vec<u8>),
    Regex(regex::bytes::Regex),
    Invalid(String),
}

fn compile(rule: &Rule) -> Compiled {
    if rule.pattern.is_empty() {
        return Compiled::Invalid("Empty pattern.".into());
    }
    match rule.kind {
        Match::Text => match payload::build(&rule.pattern, false, 0) {
            Ok(bytes) => Compiled::Bytes(bytes),
            Err(error) => Compiled::Invalid(error),
        },
        Match::Hex => match payload::parse_hex(&rule.pattern) {
            Ok(bytes) if !bytes.is_empty() => Compiled::Bytes(bytes),
            Ok(_) => Compiled::Invalid("Empty pattern.".into()),
            Err(error) => Compiled::Invalid(error),
        },
        Match::Regex => match regex::bytes::Regex::new(&rule.pattern) {
            Ok(regex) => Compiled::Regex(regex),
            Err(error) => Compiled::Invalid(error.to_string().lines().last().unwrap_or("Invalid pattern.").to_string()),
        },
    }
}

pub struct Fired {
    pub reply: Option<(String, bool)>,
    pub alarm: Option<String>,
    pub log: LogAction,
}

struct Slot {
    key: (String, Match),
    compiled: Compiled,
    next: u64,
    fired: bool,
}

#[derive(Default)]
pub struct Engine {
    window: Vec<u8>,
    start: u64,
    slots: Vec<Slot>,
    pub hits: Vec<u64>,
}

impl Engine {
    fn sync(&mut self, rules: &[Rule]) {
        let end = self.start + self.window.len() as u64;
        self.slots.truncate(rules.len());
        for (index, rule) in rules.iter().enumerate() {
            let key = (rule.pattern.clone(), rule.kind);
            if index >= self.slots.len() {
                self.slots.push(Slot { compiled: compile(rule), key, next: end, fired: false });
            } else if self.slots[index].key != key {
                self.slots[index] = Slot { compiled: compile(rule), key, next: end, fired: false };
            }
        }
        self.hits.resize(rules.len(), 0);
    }

    pub fn error(&self, index: usize) -> Option<&str> {
        match self.slots.get(index).map(|slot| &slot.compiled) {
            Some(Compiled::Invalid(error)) => Some(error),
            _ => None,
        }
    }

    pub fn feed(&mut self, rules: &[Rule], bytes: &[u8]) -> Vec<Fired> {
        self.sync(rules);
        self.window.extend_from_slice(bytes);
        if self.window.len() > WINDOW * 2 {
            let cut = self.window.len() - WINDOW;
            self.window.drain(..cut);
            self.start += cut as u64;
        }
        let mut fired = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            let slot = &mut self.slots[index];
            if !rule.enabled || (rule.once && slot.fired) {
                slot.next = self.start + self.window.len() as u64;
                continue;
            }
            loop {
                let from = slot.next.saturating_sub(self.start) as usize;
                let from = from.min(self.window.len());
                let haystack = &self.window[from..];
                let found = match &slot.compiled {
                    Compiled::Bytes(needle) => haystack.windows(needle.len()).position(|window| window == &needle[..]).map(|at| at + needle.len()),
                    Compiled::Regex(regex) => regex.find(haystack).filter(|found| found.end() > 0).map(|found| found.end()),
                    Compiled::Invalid(_) => None,
                };
                let Some(end) = found else {
                    break;
                };
                slot.next = self.start + (from + end) as u64;
                slot.fired = true;
                self.hits[index] += 1;
                fired.push(Fired {
                    reply: (!rule.reply.is_empty()).then(|| (rule.reply.clone(), rule.reply_hex)),
                    alarm: rule.alarm.then(|| format!("Matched \u{201c}{}\u{201d}", rule.pattern)),
                    log: rule.log,
                });
                if rule.once {
                    break;
                }
            }
        }
        fired
    }

    pub fn rearm(&mut self) {
        for slot in &mut self.slots {
            slot.fired = false;
        }
    }
}

pub fn show(ui: &mut egui::Ui, rules: &mut Vec<Rule>, engine: &Engine, telnet: bool) -> bool {
    let mut changed = false;
    ui.label(
        RichText::new(if telnet {
            "When received text matches a pattern, send a reply, raise an alarm or start or stop logging. Use {password} in a reply to send the password you type when it is first needed; it is kept in memory only."
        } else {
            "When received bytes match a pattern, send a reply, raise an alarm or start or stop logging. Use {password} in a reply to send a secret you type when it is first needed; it is kept in memory only."
        })
        .small()
        .weak(),
    );
    ui.add_space(4.0);
    let mut remove = None;
    for (index, rule) in rules.iter_mut().enumerate() {
        egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut rule.enabled, "").on_hover_text("Rule is active").changed();
                egui::ComboBox::from_id_salt(("mimir-rule-kind", index)).selected_text(rule.kind.label()).width(64.0).show_ui(ui, |ui| {
                    for kind in [Match::Text, Match::Hex, Match::Regex] {
                        changed |= ui.selectable_value(&mut rule.kind, kind, kind.label()).changed();
                    }
                });
                changed |= ui.add(egui::TextEdit::singleline(&mut rule.pattern).hint_text("when this arrives, e.g. login:").desired_width(ui.available_width() - 60.0)).changed();
                if ui.small_button("Remove").clicked() {
                    remove = Some(index);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Reply");
                changed |= ui.add(egui::TextEdit::singleline(&mut rule.reply).hint_text("nothing, or e.g. admin\\r").desired_width(ui.available_width() - 60.0)).changed();
                changed |= ui.checkbox(&mut rule.reply_hex, "Hex").changed();
            });
            ui.horizontal_wrapped(|ui| {
                changed |= ui.checkbox(&mut rule.alarm, "Alarm").changed();
                changed |= ui.checkbox(&mut rule.once, "Once per connection").changed();
                egui::ComboBox::from_id_salt(("mimir-rule-log", index)).selected_text(rule.log.label()).width(130.0).show_ui(ui, |ui| {
                    for action in [LogAction::None, LogAction::Start, LogAction::Stop] {
                        changed |= ui.selectable_value(&mut rule.log, action, action.label()).changed();
                    }
                });
                let hits = engine.hits.get(index).copied().unwrap_or(0);
                if hits > 0 {
                    ui.label(RichText::new(format!("{hits} hits")).small().weak());
                }
            });
            if let Some(error) = engine.error(index) {
                if !rule.pattern.is_empty() {
                    ui.label(RichText::new(error).small().color(ui.visuals().error_fg_color));
                }
            }
        });
    }
    if let Some(index) = remove {
        rules.remove(index);
        changed = true;
    }
    ui.horizontal(|ui| {
        if ui.button("Add Rule").clicked() {
            rules.push(Rule::default());
            changed = true;
        }
        if telnet && ui.button("Add Login Script").on_hover_text("Two rules: answer login: with a user name and Password: with your password").clicked() {
            rules.push(Rule { pattern: "login:".into(), reply: "user\\r".into(), once: true, ..Rule::default() });
            rules.push(Rule { pattern: "assword:".into(), reply: "{password}\\r".into(), once: true, ..Rule::default() });
            changed = true;
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_across_chunks() {
        let rules = vec![
            Rule { pattern: "login:".into(), reply: "me\\r".into(), once: true, ..Rule::default() },
            Rule { pattern: "AA 55".into(), kind: Match::Hex, alarm: true, ..Rule::default() },
            Rule { pattern: r"T=(\d+)".into(), kind: Match::Regex, ..Rule::default() },
        ];
        let mut engine = Engine::default();
        assert!(engine.feed(&rules, b"welcome\r\nlog").is_empty());
        let fired = engine.feed(&rules, b"in: ");
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].reply, Some(("me\\r".to_string(), false)));
        assert!(engine.feed(&rules, b"login: ").is_empty());
        let fired = engine.feed(&rules, &[0xAA, 0x55, 0xAA, 0x55]);
        assert_eq!(fired.len(), 2);
        assert!(fired[0].alarm.is_some());
        assert_eq!(engine.feed(&rules, b"T=12 T=13").len(), 2);
        engine.rearm();
        assert_eq!(engine.feed(&rules, b"login:").len(), 1);
    }
}
