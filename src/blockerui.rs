// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::RichText;
use serde_json::{Value, json};

use crate::settings::Settings;
use crate::settingsui::{self, Pal};

const GROUPS: [(&str, &str); 11] = [
    ("default", "Built-in"),
    ("ads", "Ads"),
    ("privacy", "Privacy"),
    ("malware", "Malware protection and security"),
    ("multipurpose", "Multipurpose"),
    ("cookies", "Cookie notices"),
    ("social", "Social widgets"),
    ("annoyances", "Annoyances"),
    ("regions", "Regions and languages"),
    ("unknown", "Other"),
    ("custom", "Custom"),
];

const OPTIONS: [(&str, &str, &str); 7] = [
    ("collapseBlocked", "Hide the empty space left by blocked elements", "Pages close up around removed ads"),
    ("noCosmeticFiltering", "Block only network requests", "Leaves page elements that the lists would hide visible"),
    ("ignoreGenericCosmeticFilters", "Ignore generic element-hiding filters", "Faster; a few more ads may show"),
    ("noRemoteFonts", "Block web fonts", "Pages use your system's fonts"),
    ("noScripting", "Turn off JavaScript on all sites", "Many sites stop working without it"),
    ("suspendUntilListsAreLoaded", "Hold back requests until the lists are loaded", "The first page after starting Mimir loads a little later"),
    ("cnameUncloakEnabled", "Look through disguised tracker addresses", "CNAME uncloaking"),
];

#[derive(Clone)]
struct List {
    key: String,
    title: String,
    group: String,
    parent: Option<String>,
    on: bool,
    used: Option<u64>,
    total: Option<u64>,
    updated: Option<f64>,
    obsolete: bool,
    failed: bool,
}

#[derive(Default)]
struct Lists {
    entries: Vec<List>,
    net: u64,
    cosmetic: u64,
    updating: bool,
    auto_update: bool,
}

struct SiteState {
    trusted: bool,
    tab: bool,
}

#[derive(Default)]
struct State {
    pass: Option<u64>,
    seen_ready: bool,
    lists: Option<Lists>,
    selection: HashMap<String, bool>,
    filters: Option<String>,
    filters_text: String,
    filters_meta: (bool, bool),
    trusted: Option<Vec<String>>,
    trusted_default: Vec<String>,
    trusted_text: String,
    trusted_add: String,
    options: Option<serde_json::Map<String, Value>>,
    media_size: String,
    blocked: Option<u64>,
    pending: HashSet<&'static str>,
    poll_until: Option<Instant>,
    poll_at: Option<Instant>,
    sites: HashMap<String, SiteState>,
    site_pending: HashSet<String>,
    reload: bool,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);
static CTX: OnceLock<egui::Context> = OnceLock::new();

fn repaint() {
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

fn send(channel: &str, msg: Value, done: impl FnOnce(Value) + Send + 'static) -> bool {
    crate::ubo::request(
        channel,
        msg,
        Box::new(move |reply| {
            done(reply);
            repaint();
        }),
    )
}

fn dashboard(tag: &'static str, msg: Value, done: impl FnOnce(Value) + Send + 'static) {
    STATE.lock().unwrap().pending.insert(tag);
    let sent = send("dashboard", msg, move |reply| {
        STATE.lock().unwrap().pending.remove(tag);
        done(reply);
    });
    if !sent {
        STATE.lock().unwrap().pending.remove(tag);
    }
}

fn clean_title(title: &str) -> String {
    let stripped: String = title.chars().filter(|c| !('\u{1F1E6}'..='\u{1F1FF}').contains(c)).collect();
    let stripped = stripped.trim().to_string();
    match stripped.split_once(": ") {
        Some((codes, rest)) if codes.split_whitespace().all(|code| code.len() <= 3 && code.chars().all(|c| c.is_ascii_lowercase())) => {
            format!("{}: {rest}", codes.to_uppercase())
        },
        _ => stripped,
    }
}

fn parse_lists(reply: &Value) -> Option<Lists> {
    let available = reply.get("available")?.as_object()?;
    let cache = reply.get("cache").and_then(Value::as_object);
    let mut entries = Vec::new();
    for (key, details) in available {
        if details.get("content").and_then(Value::as_str).is_some_and(|content| content != "filters") {
            continue;
        }
        let group = details.get("group2").and_then(Value::as_str).or_else(|| details.get("group").and_then(Value::as_str)).unwrap_or("unknown").to_string();
        let asset = cache.and_then(|cache| cache.get(key));
        let title = details.get("title").and_then(Value::as_str).filter(|title| !title.is_empty()).unwrap_or(key);
        entries.push(List {
            key: key.clone(),
            title: clean_title(title),
            group,
            parent: details.get("parent").and_then(Value::as_str).map(clean_title),
            on: details.get("off").and_then(Value::as_bool) != Some(true),
            used: details.get("entryUsedCount").and_then(Value::as_u64),
            total: details.get("entryCount").and_then(Value::as_u64),
            updated: asset.and_then(|asset| asset.get("writeTime")).and_then(Value::as_f64).filter(|time| *time > 0.0),
            obsolete: asset.and_then(|asset| asset.get("obsolete")).and_then(Value::as_bool) == Some(true),
            failed: asset.is_some_and(|asset| asset.get("error").is_some_and(|error| !error.is_null())),
        });
    }
    entries.sort_by(|a, b| {
        let a_key = a.parent.clone().unwrap_or_else(|| a.title.clone()).to_lowercase();
        let b_key = b.parent.clone().unwrap_or_else(|| b.title.clone()).to_lowercase();
        a_key.cmp(&b_key).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    Some(Lists {
        entries,
        net: reply.get("netFilterCount").and_then(Value::as_u64).unwrap_or(0),
        cosmetic: reply.get("cosmeticFilterCount").and_then(Value::as_u64).unwrap_or(0),
        updating: reply.get("isUpdating").and_then(Value::as_bool).unwrap_or(false),
        auto_update: reply.get("autoUpdate").and_then(Value::as_bool).unwrap_or(true),
    })
}

fn fetch_lists() {
    dashboard("lists", json!({ "what": "getLists" }), |reply| {
        if let Some(lists) = parse_lists(&reply) {
            let mut state = STATE.lock().unwrap();
            state.selection = lists.entries.iter().map(|list| (list.key.clone(), list.on)).collect();
            state.lists = Some(lists);
        }
    });
}

fn fetch_filters() {
    dashboard("filters", json!({ "what": "readUserFilters" }), |reply| {
        if let Some(content) = reply.get("content").and_then(Value::as_str) {
            let mut state = STATE.lock().unwrap();
            let content = content.trim().to_string();
            state.filters_text = content.clone();
            state.filters = Some(content);
            state.filters_meta = (reply.get("enabled").and_then(Value::as_bool).unwrap_or(true), reply.get("trusted").and_then(Value::as_bool).unwrap_or(false));
        }
    });
}

fn fetch_trusted() {
    dashboard("trusted", json!({ "what": "getWhitelist" }), |reply| {
        let lines = |name: &str| -> Vec<String> {
            reply.get(name).and_then(Value::as_array).map(|lines| lines.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
        };
        if reply.get("whitelist").is_none() {
            return;
        }
        let defaults: HashSet<String> = lines("whitelistDefault").into_iter().collect();
        let all = lines("whitelist");
        let mut state = STATE.lock().unwrap();
        let user: Vec<String> = all.iter().filter(|line| !defaults.contains(*line) && !line.trim().is_empty()).cloned().collect();
        state.trusted_default = all.into_iter().filter(|line| defaults.contains(line)).collect();
        state.trusted_text = user.join("\n");
        state.trusted = Some(user);
    });
}

fn fetch_options() {
    dashboard("options", json!({ "what": "userSettings" }), |reply| {
        if let Value::Object(map) = reply {
            let mut state = STATE.lock().unwrap();
            state.media_size = map.get("largeMediaSize").and_then(Value::as_u64).unwrap_or(50).to_string();
            state.options = Some(map);
        }
    });
}

fn fetch_stats() {
    let _ = send("popupPanel", json!({ "what": "getPopupData", "tabId": -1 }), |reply| {
        if let Some(count) = reply.get("globalBlockedRequestCount").and_then(Value::as_u64) {
            STATE.lock().unwrap().blocked = Some(count);
        }
    });
}

fn fetch_all() {
    fetch_lists();
    fetch_filters();
    fetch_trusted();
    fetch_options();
    fetch_stats();
}

fn set_option(name: &str, value: Value) {
    let reload = name == "ignoreGenericCosmeticFilters";
    if let Some(options) = STATE.lock().unwrap().options.as_mut() {
        options.insert(name.to_string(), value.clone());
    }
    let _ = send("dashboard", json!({ "what": "userSettings", "name": name, "value": value }), move |_| {
        if reload {
            let _ = send("dashboard", json!({ "what": "reloadAllFilters" }), |_| fetch_lists());
        }
    });
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs_f64() * 1000.0).unwrap_or_default()
}

fn ago(time: f64) -> String {
    let seconds = ((now_ms() - time) / 1000.0).max(0.0) as u64;
    let (amount, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86400 => (seconds / 3600, "hour"),
        _ => (seconds / 86400, "day"),
    };
    format!("{amount} {unit}{} ago", if amount == 1 { "" } else { "s" })
}

fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub fn page(ui: &mut egui::Ui, pal: &Pal, settings: &mut Settings) -> bool {
    let _ = CTX.set(ui.ctx().clone());
    let mut changed = false;
    let available = crate::ubo::available();
    let ready = available && settings.block_ads && crate::ubo::ready();
    if !settings.block_ads {
        STATE.lock().unwrap().pass = None;
    }
    let pass = ui.ctx().cumulative_pass_nr();
    let refresh = {
        let mut state = STATE.lock().unwrap();
        let shown = state.pass.is_none_or(|last| pass > last + 2);
        if settings.block_ads {
            state.pass = Some(pass);
        }
        let became_ready = ready && !state.seen_ready;
        state.seen_ready = ready;
        ready && (shown || became_ready)
    };
    if refresh {
        fetch_all();
    }
    if ready {
        poll(ui.ctx());
    }
    let (net, cosmetic, blocked, newest) = {
        let state = STATE.lock().unwrap();
        let lists = state.lists.as_ref();
        (
            lists.map(|lists| lists.net),
            lists.map(|lists| lists.cosmetic),
            state.blocked,
            lists.and_then(|lists| lists.entries.iter().filter(|list| list.on).filter_map(|list| list.updated).fold(None, |best: Option<f64>, time| Some(best.map_or(time, |best| best.max(time))))),
        )
    };
    let status = if !available {
        "The blocking engine is missing from this copy of Mimir.".to_string()
    } else if !settings.block_ads {
        "Turn it on to block ads and trackers on every site.".to_string()
    } else if !ready {
        "Starting and loading the filter lists…".to_string()
    } else {
        match newest {
            Some(time) => format!("Ready. Lists updated {}.", ago(time)),
            None => "Ready.".to_string(),
        }
    };
    settingsui::hero_frame(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            settingsui::hero_icon(ui, pal, settings.block_ads && available);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(settingsui::bold(if settings.block_ads { "Blocking is on" } else { "Blocking is off" }, 22.0).color(pal.text));
                ui.horizontal(|ui| {
                    if settings.block_ads && available && !ready {
                        ui.spinner();
                    }
                    ui.label(RichText::new(&status).size(14.0).color(pal.chosen_text));
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if available && settingsui::big_switch(ui, pal, &mut settings.block_ads, "Block ads and trackers") {
                    changed = true;
                }
            });
        });
        if ready {
            ui.add_space(18.0);
            let gap = 14.0;
            let width = ((ui.available_width() - gap * 2.0) / 3.0).max(120.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                settingsui::stat_tile(ui, pal, width, &blocked.map(number).unwrap_or_else(|| "…".into()), "requests blocked so far");
                settingsui::stat_tile(ui, pal, width, &net.map(number).unwrap_or_else(|| "…".into()), "network filters");
                settingsui::stat_tile(ui, pal, width, &cosmetic.map(number).unwrap_or_else(|| "…".into()), "element-hiding filters");
            });
        }
    });
    ui.add_space(20.0);
    if !ready {
        if settings.block_ads && available {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        return changed;
    }
    lists_card(ui, pal);
    let gap = 18.0;
    let half = ((ui.available_width() - gap) / 2.0).max(300.0);
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(egui::vec2(half, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(half);
            filters_card(ui, pal);
        });
        ui.allocate_ui_with_layout(egui::vec2(half, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(half);
            trusted_card(ui, pal);
        });
    });
    options_card(ui, pal);
    changed
}

fn poll(ctx: &egui::Context) {
    let now = Instant::now();
    let due = {
        let mut state = STATE.lock().unwrap();
        let updating = state.lists.as_ref().is_some_and(|lists| lists.updating);
        let active = updating || state.poll_until.is_some_and(|until| now < until);
        if !active {
            state.poll_at = None;
            return;
        }
        let due = state.poll_at.is_none_or(|at| now >= at) && !state.pending.contains("lists");
        if due {
            state.poll_at = Some(now + Duration::from_secs(2));
        }
        due
    };
    if due {
        fetch_lists();
        fetch_stats();
    }
    ctx.request_repaint_after(Duration::from_millis(500));
}

fn lists_card(ui: &mut egui::Ui, pal: &Pal) {
    let mut state = STATE.lock().unwrap();
    let Some(lists) = state.lists.take() else {
        let reading = state.pending.contains("lists");
        drop(state);
        settingsui::card(ui, pal, "Filter lists", None, |ui| {
            if reading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(settingsui::small(pal, "Reading the filter lists…"));
                });
            } else {
                ui.label(settingsui::danger_text(pal, "The filter lists could not be read."));
            }
        });
        return;
    };
    let mut by_group: BTreeMap<usize, Vec<List>> = BTreeMap::new();
    for list in lists.entries.iter().filter(|list| list.group != "user") {
        let index = GROUPS.iter().position(|(key, _)| *key == list.group).unwrap_or(GROUPS.len() - 2);
        by_group.entry(index).or_default().push(list.clone());
    }
    let dirty = lists.entries.iter().any(|list| state.selection.get(&list.key).copied().unwrap_or(list.on) != list.on);
    let busy = state.pending.contains("apply") || lists.updating;
    let updating = lists.updating || state.poll_until.is_some_and(|until| Instant::now() < until);
    let mut selection = state.selection.clone();
    state.lists = Some(lists);
    drop(state);
    let mut apply = false;
    let mut update = false;
    settingsui::card(ui, pal, "", None, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(settingsui::bold("Filter lists", 19.0).color(pal.text));
                ui.label(settingsui::small(pal, "Pick what gets blocked. More lists block more, and use more memory."));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if settingsui::secondary_button(ui, pal, "Update now", !busy && !updating) {
                    update = true;
                }
                if busy || updating {
                    ui.spinner();
                }
            });
        });
        egui::Frame::new().fill(pal.tile).corner_radius(egui::CornerRadius::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, entries) in &by_group {
                let (key, label) = GROUPS[*index];
                let open_id = egui::Id::new(("mimir-blocker-group", key));
                let mut open = ui.data_mut(|data| data.get_temp::<bool>(open_id)).unwrap_or(key == "default");
                let on = entries.iter().filter(|list| selection.get(&list.key).copied().unwrap_or(list.on)).count();
                let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 50.0), egui::Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, true, label));
                if response.clicked() {
                    open = !open;
                    ui.data_mut(|data| data.insert_temp(open_id, open));
                }
                let painter = ui.painter();
                if response.hovered() {
                    painter.rect_filled(rect, 0.0, pal.chosen.gamma_multiply(0.5));
                }
                settingsui::paint_icon(painter, egui::Rect::from_min_size(rect.min + egui::vec2(16.0, 18.0), egui::vec2(14.0, 14.0)), if open { settingsui::Icon::ChevronDown } else { settingsui::Icon::ChevronRight }, pal.muted, 2.0);
                painter.text(egui::pos2(rect.min.x + 42.0, rect.center().y), egui::Align2::LEFT_CENTER, label, settingsui::bold_font(15.0), pal.text);
                let badge_text = format!("{on} of {} on", entries.len());
                let badge_width = 14.0 + badge_text.len() as f32 * 6.4;
                let badge = egui::Rect::from_min_size(egui::pos2(rect.max.x - 16.0 - badge_width, rect.center().y - 11.0), egui::vec2(badge_width, 22.0));
                painter.rect_filled(badge, egui::CornerRadius::same(11), if on > 0 { pal.badge } else { pal.card });
                painter.text(badge.center(), egui::Align2::CENTER_CENTER, badge_text, egui::FontId::proportional(12.0), if on > 0 { pal.badge_text } else { pal.muted });
                painter.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.min.x, rect.max.y - 1.0), egui::vec2(rect.width(), 1.0)), 0.0, pal.stroke);
                if !open {
                    continue;
                }
                let mut parent: Option<&str> = None;
                for list in entries {
                    if list.parent.as_deref() != parent {
                        parent = list.parent.as_deref();
                        if let Some(name) = parent {
                            ui.horizontal(|ui| {
                                ui.add_space(42.0);
                                ui.label(settingsui::bold(name, 12.0).color(pal.muted));
                            });
                        }
                    }
                    let mut details = Vec::new();
                    if list.on {
                        if let (Some(used), Some(total)) = (list.used, list.total) {
                            details.push(format!("{} of {} rules used", number(used), number(total)));
                        }
                    } else if let Some(total) = list.total {
                        details.push(format!("{} rules", number(total)));
                    }
                    if let Some(time) = list.updated {
                        details.push(format!("updated {}", ago(time)));
                    }
                    if list.failed {
                        details.push("download failed".into());
                    } else if list.obsolete && list.on {
                        details.push("update due".into());
                    }
                    let detail = details.join(" · ");
                    let mut value = selection.get(&list.key).copied().unwrap_or(list.on);
                    egui::Frame::new().inner_margin(egui::Margin { left: 42, right: 16, top: 8, bottom: 8 }).show(ui, |ui| {
                        if settingsui::switch_row(ui, pal, &list.title, (!detail.is_empty()).then_some(detail.as_str()), &mut value, true) {
                            selection.insert(list.key.clone(), value);
                        }
                    });
                    ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(ui.min_rect().min.x, ui.cursor().min.y - 1.0), egui::vec2(ui.available_width(), 1.0)), 0.0, pal.stroke);
                }
            }
        });
        if dirty {
            ui.horizontal(|ui| {
                if settingsui::primary_button(ui, pal, "Apply changes", !busy) {
                    apply = true;
                }
                ui.label(settingsui::small(pal, "Your list choices take effect when you apply them."));
            });
        }
    });
    let selected: Vec<String> = {
        let mut state = STATE.lock().unwrap();
        state.selection = selection;
        let state = &*state;
        state.lists.as_ref().map(|lists| lists.entries.iter().filter(|list| state.selection.get(&list.key).copied().unwrap_or(list.on)).map(|list| list.key.clone()).collect()).unwrap_or_default()
    };
    if apply {
        apply_lists(selected.clone(), false);
    }
    if update {
        if dirty {
            apply_lists(selected, true);
        } else {
            update_now(selected);
        }
    }
}

fn apply_lists(selected: Vec<String>, then_update: bool) {
    let keys = selected.clone();
    dashboard("apply", json!({ "what": "applyFilterListSelection", "toSelect": selected, "toImport": "", "toRemove": [] }), move |_| {
        STATE.lock().unwrap().pending.insert("apply");
        let sent = send("dashboard", json!({ "what": "reloadAllFilters" }), move |_| {
            STATE.lock().unwrap().pending.remove("apply");
            if then_update {
                update_now(keys);
            } else {
                fetch_lists();
            }
            fetch_options();
        });
        if !sent {
            STATE.lock().unwrap().pending.remove("apply");
        }
    });
}

fn update_now(mut keys: Vec<String>) {
    keys.retain(|key| key != "user-filters");
    {
        let mut state = STATE.lock().unwrap();
        state.poll_until = Some(Instant::now() + Duration::from_secs(6));
        state.poll_at = Some(Instant::now() + Duration::from_millis(1500));
    }
    let _ = send("dashboard", json!({ "what": "listsUpdateNow", "assetKeys": keys, "preferOrigin": false }), |_| {});
    repaint();
}

fn filters_card(ui: &mut egui::Ui, pal: &Pal) {
    settingsui::card(ui, pal, "My filters", Some("One rule per line, in uBlock Origin's filter format. Lines starting with ! are notes."), |ui| {
        let mut state = STATE.lock().unwrap();
        let Some(saved) = state.filters.clone() else {
            return;
        };
        egui::Frame::new().fill(pal.field).stroke(egui::Stroke::new(1.0, pal.tile_stroke)).corner_radius(egui::CornerRadius::same(12)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut state.filters_text).code_editor().frame(egui::Frame::NONE).desired_rows(7).desired_width(f32::INFINITY).hint_text("||ads.example.com^\nexample.org##.popup"));
        });
        let dirty = state.filters_text.trim() != saved;
        let busy = state.pending.contains("write-filters");
        let text = state.filters_text.trim().to_string();
        let (_, trusted) = state.filters_meta;
        drop(state);
        ui.horizontal(|ui| {
            if settingsui::primary_button(ui, pal, "Apply", dirty && !busy) {
                dashboard("write-filters", json!({ "what": "writeUserFilters", "content": text, "enabled": true, "trusted": trusted }), |_| {
                    let _ = send("dashboard", json!({ "what": "reloadAllFilters" }), |_| fetch_lists());
                    fetch_filters();
                });
            }
            if settingsui::secondary_button(ui, pal, "Revert", dirty && !busy) {
                STATE.lock().unwrap().filters_text = saved.clone();
            }
        });
    });
}

fn trusted_card(ui: &mut egui::Ui, pal: &Pal) {
    settingsui::card(ui, pal, "Trusted sites", Some("Nothing is blocked on these sites."), |ui| {
        let mut state = STATE.lock().unwrap();
        let Some(saved) = state.trusted.clone() else {
            return;
        };
        let defaults = state.trusted_default.clone();
        let busy = state.pending.contains("write-trusted");
        let mut adding = std::mem::take(&mut state.trusted_add);
        drop(state);
        let mut remove = None;
        if saved.is_empty() {
            ui.label(settingsui::small(pal, "No trusted sites yet."));
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            for (index, site) in saved.iter().enumerate() {
                if settingsui::chip(ui, pal, site) {
                    remove = Some(index);
                }
            }
        });
        let mut add = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 90.0).max(120.0);
            let response = settingsui::input(ui, pal, &mut adding, width - 24.0, "Add a site, e.g. example.com");
            if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                add = true;
            }
            if settingsui::secondary_button(ui, pal, "Add", !busy && !adding.trim().is_empty()) {
                add = true;
            }
        });
        ui.label(settingsui::small(pal, "Tools, Block Ads on This Site switches the open site."));
        let mut next: Option<Vec<String>> = None;
        if let Some(index) = remove {
            let mut list = saved.clone();
            list.remove(index);
            next = Some(list);
        }
        if add && !adding.trim().is_empty() {
            let mut list = saved.clone();
            let site = adding.trim().to_string();
            if !list.contains(&site) {
                list.push(site);
            }
            adding.clear();
            next = Some(list);
        }
        STATE.lock().unwrap().trusted_add = adding;
        if let Some(list) = next {
            let mut all = defaults;
            all.extend(list);
            write_trusted(all.join("\n"));
        }
    });
}

fn write_trusted(text: String) {
    dashboard("write-trusted", json!({ "what": "setWhitelist", "whitelist": text }), |_| {
        STATE.lock().unwrap().sites.clear();
        fetch_trusted();
    });
}

fn options_card(ui: &mut egui::Ui, pal: &Pal) {
    let mut state = STATE.lock().unwrap();
    let Some(options) = state.options.clone() else {
        return;
    };
    let auto_update = state.lists.as_ref().map(|lists| lists.auto_update).or_else(|| options.get("autoUpdate").and_then(Value::as_bool)).unwrap_or(true);
    let mut media_size = std::mem::take(&mut state.media_size);
    drop(state);
    let mut changes: Vec<(String, Value)> = Vec::new();
    settingsui::card(ui, pal, "Options", None, |ui| {
        let mut auto = auto_update;
        if settingsui::switch_row(ui, pal, "Update filter lists by themselves", Some("Checks for new versions of the lists every few days"), &mut auto, true) {
            if let Some(lists) = STATE.lock().unwrap().lists.as_mut() {
                lists.auto_update = auto;
            }
            changes.push(("autoUpdate".into(), Value::Bool(auto)));
        }
        for (name, label, detail) in OPTIONS {
            let Some(mut value) = options.get(name).and_then(Value::as_bool) else {
                continue;
            };
            if settingsui::switch_row(ui, pal, label, Some(detail), &mut value, false) {
                changes.push((name.into(), Value::Bool(value)));
            }
            if name == "noCosmeticFiltering" {
                if let Some(mut large) = options.get("noLargeMedia").and_then(Value::as_bool) {
                    let title = format!("Block media elements larger than {} KB", media_size.trim());
                    if settingsui::switch_row(ui, pal, &title, Some("Each blocked picture or video can be loaded with a click"), &mut large, false) {
                        changes.push(("noLargeMedia".into(), Value::Bool(large)));
                    }
                    ui.horizontal(|ui| {
                        ui.label(settingsui::small(pal, "Size limit"));
                        let response = settingsui::input(ui, pal, &mut media_size, 60.0, "50");
                        ui.label(settingsui::small(pal, "KB"));
                        if response.lost_focus() {
                            let size = media_size.trim().parse::<u64>().unwrap_or(0).min(1_000_000);
                            media_size = size.to_string();
                            if options.get("largeMediaSize").and_then(Value::as_u64) != Some(size) {
                                changes.push(("largeMediaSize".into(), json!(size)));
                            }
                        }
                    });
                }
            }
        }
    });
    STATE.lock().unwrap().media_size = media_size;
    for (name, value) in changes {
        set_option(&name, value);
    }
}

fn site_key(url: &url::Url) -> String {
    let mut url = url.clone();
    url.set_fragment(None);
    url.to_string()
}

fn trusted_by_lines(url: &url::Url, lines: &[String]) -> bool {
    let host = url.host_str().unwrap_or_default();
    let rest = url.as_str().split_once("://").map(|(_, rest)| rest).unwrap_or(url.as_str());
    lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty() && !line.starts_with('#')).any(|line| {
        if line.contains('/') {
            let line = line.split_once("://").map(|(_, rest)| rest).unwrap_or(line);
            rest.starts_with(line)
        } else {
            host == line || host.ends_with(&format!(".{line}"))
        }
    })
}

fn whitelist_lines(reply: &Value) -> Vec<String> {
    reply.get("whitelist").and_then(Value::as_array).map(|lines| lines.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn fetch_site_by_list(key: String, url: url::Url) {
    let sent = send("dashboard", json!({ "what": "getWhitelist" }), move |reply| {
        let mut state = STATE.lock().unwrap();
        state.site_pending.remove(&key);
        if reply.get("whitelist").is_some() {
            let trusted = trusted_by_lines(&url, &whitelist_lines(&reply));
            state.sites.insert(key, SiteState { trusted, tab: false });
        }
    });
    if !sent {
        STATE.lock().unwrap().site_pending.clear();
    }
}

pub fn site_blocking(ctx: &egui::Context, url: &url::Url, tab: Option<i64>) -> Option<bool> {
    let _ = CTX.set(ctx.clone());
    if !crate::ubo::ready() {
        return None;
    }
    let key = site_key(url);
    {
        let mut state = STATE.lock().unwrap();
        if let Some(site) = state.sites.get(&key) {
            return Some(!site.trusted);
        }
        if !state.site_pending.insert(key.clone()) {
            return None;
        }
    }
    let host = url.host_str().unwrap_or_default().to_string();
    let url = url.clone();
    match tab {
        Some(tab) => {
            let sent = send("popupPanel", json!({ "what": "getPopupData", "tabId": tab }), move |reply| {
                let same = reply
                    .get("rawURL")
                    .and_then(Value::as_str)
                    .and_then(|raw| url::Url::parse(raw).ok())
                    .is_some_and(|raw| raw.host_str() == Some(host.as_str()));
                if same && reply.get("pageCounts").is_some() {
                    let trusted = reply.get("isTrustedSite").and_then(Value::as_bool).unwrap_or(false);
                    let mut state = STATE.lock().unwrap();
                    state.site_pending.remove(&key);
                    state.sites.insert(key, SiteState { trusted, tab: true });
                } else {
                    fetch_site_by_list(key, url);
                }
            });
            if !sent {
                STATE.lock().unwrap().site_pending.clear();
            }
        },
        None => fetch_site_by_list(key, url),
    }
    None
}

pub fn set_site_blocking(url: &url::Url, tab: Option<i64>, blocking: bool) {
    let key = site_key(url);
    let via_tab = {
        let mut state = STATE.lock().unwrap();
        let via_tab = state.sites.get(&key).is_some_and(|site| site.tab);
        state.sites.insert(key, SiteState { trusted: !blocking, tab: via_tab });
        state.trusted = None;
        state.pass = None;
        via_tab
    };
    let done = |_: Value| {
        let mut state = STATE.lock().unwrap();
        state.sites.clear();
        state.reload = true;
    };
    if let (true, Some(tab)) = (via_tab, tab) {
        if send("popupPanel", json!({ "what": "toggleTrustedStatus", "url": url.as_str(), "scope": "", "state": !blocking, "tabId": tab }), done) {
            return;
        }
    }
    let url = url.clone();
    let _ = send("dashboard", json!({ "what": "getWhitelist" }), move |reply| {
        let Some(_) = reply.get("whitelist") else {
            return;
        };
        let mut lines = whitelist_lines(&reply);
        if blocking {
            lines.retain(|line| !trusted_by_lines(&url, std::slice::from_ref(line)));
        } else if let Some(host) = url.host_str() {
            lines.push(host.to_string());
        }
        let _ = send("dashboard", json!({ "what": "setWhitelist", "whitelist": lines.join("\n") }), done);
    });
}

pub fn take_reload() -> bool {
    std::mem::take(&mut STATE.lock().unwrap().reload)
}
