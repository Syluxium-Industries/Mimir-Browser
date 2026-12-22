// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use egui::{Color32, CornerRadius, RichText, Stroke, vec2};

use crate::settingsui::{self, Pal};

#[derive(Default)]
struct Search {
    query: String,
    searched: String,
    running: bool,
    results: Vec<crate::extensions::search::Found>,
    problems: Vec<String>,
    store: u8,
    focus: bool,
}

static SEARCH: Mutex<Option<Search>> = Mutex::new(None);
static REMOTE_ICONS: Mutex<Option<HashMap<String, Option<egui::TextureHandle>>>> = Mutex::new(None);
static ICON_BYTES: Mutex<Vec<(String, Option<Vec<u8>>)>> = Mutex::new(Vec::new());

pub fn focus_search() {
    SEARCH.lock().unwrap().get_or_insert_with(Search::default).focus = true;
}

fn run_search(query: String) {
    {
        let mut slot = SEARCH.lock().unwrap();
        let search = slot.get_or_insert_with(Search::default);
        search.running = true;
        search.searched = query.clone();
    }
    std::thread::spawn(move || {
        let (results, problems) = crate::extensions::search::both(&query);
        let icons: Vec<String> = results.iter().map(|found| found.icon.clone()).collect();
        {
            let mut slot = SEARCH.lock().unwrap();
            let search = slot.get_or_insert_with(Search::default);
            if search.searched == query {
                search.results = results;
                search.problems = problems;
                search.running = false;
            }
        }
        repaint();
        for url in icons {
            let known = REMOTE_ICONS.lock().unwrap().as_ref().is_some_and(|map| map.contains_key(&url));
            if known || url.is_empty() {
                continue;
            }
            let bytes = crate::extensions::search::fetch_icon(&url);
            ICON_BYTES.lock().unwrap().push((url, bytes));
            repaint();
        }
    });
}

fn remote_icon(ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
    let arrived: Vec<(String, Option<Vec<u8>>)> = std::mem::take(&mut *ICON_BYTES.lock().unwrap());
    let mut cache = REMOTE_ICONS.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    for (key, bytes) in arrived {
        let texture = bytes.as_deref().and_then(decode_icon).map(|image| ctx.load_texture(format!("mimir-store-icon-{key}"), image, egui::TextureOptions::LINEAR));
        cache.insert(key, texture);
    }
    cache.get(url).cloned().flatten()
}

fn short_count(value: u64) -> String {
    match value {
        0..=999 => value.to_string(),
        1_000..=999_999 => format!("{:.0}K", value as f64 / 1_000.0),
        _ => format!("{:.1}M", value as f64 / 1_000_000.0).replace(".0M", "M"),
    }
}

fn search_card(ui: &mut egui::Ui, pal: &Pal, busy: bool) -> Option<String> {
    let mut slot = SEARCH.lock().unwrap();
    let search = slot.get_or_insert_with(Search::default);
    let mut install = None;
    let installed: Vec<String> = crate::extensions::list().iter().map(|ext| ext.id.clone()).collect();
    settingsui::card(ui, pal, "Find extensions", Some("Search the Chrome Web Store and Firefox Add-ons together. Either kind works in Mimir."), |ui| {
        let mut go = false;
        ui.horizontal(|ui| {
            let field = ui.add_sized([(ui.available_width() - 110.0).max(160.0), 34.0], egui::TextEdit::singleline(&mut search.query).hint_text("Search for extensions, for example: dark mode, password, ad blocker"));
            if search.focus {
                field.request_focus();
                search.focus = false;
            }
            if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            if settingsui::primary_button(ui, pal, "Search", !search.query.trim().is_empty() && !search.running) {
                go = true;
            }
        });
        if go && !search.query.trim().is_empty() && !search.running {
            let query = search.query.trim().to_string();
            drop_and_run(query);
            return;
        }
        if search.running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(settingsui::small(pal, format!("Searching both stores for \u{201c}{}\u{201d}…", search.searched)));
            });
            return;
        }
        for problem in &search.problems {
            ui.label(settingsui::danger_text(pal, &format!("Could not search {problem}")));
        }
        if search.results.is_empty() {
            if !search.searched.is_empty() && search.problems.is_empty() {
                ui.label(settingsui::small(pal, "Nothing found."));
            }
            return;
        }
        ui.horizontal(|ui| {
            let chrome = search.results.iter().filter(|found| found.store == crate::extensions::search::Store::Chrome).count();
            let firefox = search.results.len() - chrome;
            ui.selectable_value(&mut search.store, 0, format!("All ({})", search.results.len()));
            ui.selectable_value(&mut search.store, 1, format!("Chrome Web Store ({chrome})"));
            ui.selectable_value(&mut search.store, 2, format!("Firefox Add-ons ({firefox})"));
        });
        let wanted = search.store;
        let mut first = true;
        for found in search.results.iter().filter(|found| match wanted {
            1 => found.store == crate::extensions::search::Store::Chrome,
            2 => found.store == crate::extensions::search::Store::Firefox,
            _ => true,
        }) {
            if !first {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
                ui.painter().rect_filled(line, 0.0, pal.stroke);
            }
            first = false;
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(vec2(36.0, 36.0), egui::Sense::hover());
                match remote_icon(ui.ctx(), &found.icon) {
                    Some(texture) => {
                        ui.painter().image(texture.id(), icon_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    },
                    None => {
                        ui.painter().rect_filled(icon_rect, CornerRadius::same(8), pal.tile);
                    },
                }
                let text_width = (ui.available_width() - 110.0).max(160.0);
                ui.vertical(|ui| {
                    ui.set_width(text_width);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.label(settingsui::bold(&found.name, 15.0).color(pal.text));
                        settingsui::badge(ui, pal, if found.store == crate::extensions::search::Store::Chrome { "Chrome" } else { "Firefox" });
                    });
                    if !found.summary.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&found.summary).size(13.0).color(pal.soft)).wrap());
                    }
                    let mut facts = Vec::new();
                    if found.users > 0 {
                        facts.push(format!("{} users", short_count(found.users)));
                    }
                    if found.ratings > 0 {
                        facts.push(format!("rated {:.1} ({} reviews)", found.rating, short_count(found.ratings)));
                    }
                    facts.push(found.store.label().to_string());
                    ui.label(settingsui::small(pal, facts.join(" · ")));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if installed.iter().any(|id| *id == found.id) {
                        settingsui::badge(ui, pal, "Installed");
                    } else if settingsui::secondary_button(ui, pal, "Install", !busy) {
                        install = Some(found.link.clone());
                    }
                });
            });
        }
    });
    install
}

fn drop_and_run(query: String) {
    std::thread::spawn(move || run_search(query));
}

#[derive(Default)]
struct State {
    link: String,
    busy: Option<String>,
    message: Option<(String, bool)>,
    confirm_remove: Option<String>,
    dragging: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static CTX: OnceLock<egui::Context> = OnceLock::new();
static ICONS: Mutex<Option<HashMap<String, Option<egui::TextureHandle>>>> = Mutex::new(None);
static RECTS: Mutex<Option<HashMap<String, egui::Rect>>> = Mutex::new(None);
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static EXPANDED: Mutex<Option<String>> = Mutex::new(None);
static LAST_EDIT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn looks_like_link(text: &str) -> bool {
    text.contains("://") || text.starts_with("chromewebstore.") || text.starts_with("addons.mozilla.org") || text.starts_with("microsoftedge.") || text.starts_with("addons.opera.com") || (text.len() == 32 && text.bytes().all(|byte| (b'a'..=b'p').contains(&byte)))
}

fn bubble_results(ui: &mut egui::Ui, typed: &str, busy: bool) -> Option<String> {
    let (running, searched, results, problems) = {
        let slot = SEARCH.lock().unwrap();
        match slot.as_ref() {
            Some(search) => (search.running, search.searched.clone(), search.results.clone(), search.problems.clone()),
            None => (false, String::new(), Vec::new(), Vec::new()),
        }
    };
    if searched != typed && !running {
        return None;
    }
    let mut install = None;
    ui.add_space(2.0);
    if running {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Searching both stores…").small());
        });
        return None;
    }
    for problem in &problems {
        ui.label(RichText::new(format!("Could not search {problem}")).small().color(Color32::from_rgb(0xE0, 0x55, 0x45)));
    }
    if results.is_empty() {
        ui.label(RichText::new("Nothing found.").small().weak());
        return None;
    }
    let installed: Vec<String> = crate::extensions::list().iter().map(|ext| ext.id.clone()).collect();
    egui::ScrollArea::vertical().id_salt("mimir-bubble-results").max_height(300.0).show(ui, |ui| {
        for found in results.iter().take(20) {
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover());
                match remote_icon(ui.ctx(), &found.icon) {
                    Some(texture) => {
                        ui.painter().image(texture.id(), icon_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    },
                    None => {
                        ui.painter().rect_filled(icon_rect, 4.0, ui.style().visuals.faint_bg_color);
                    },
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if installed.iter().any(|id| *id == found.id) {
                        ui.label(RichText::new("Installed").small().weak());
                    } else if ui.add_enabled(!busy, egui::Button::new("Install")).clicked() {
                        install = Some(found.link.clone());
                    }
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add(egui::Label::new(RichText::new(&found.name)).truncate());
                        let mut facts = vec![if found.store == crate::extensions::search::Store::Chrome { "Chrome".to_string() } else { "Firefox".to_string() }];
                        if found.users > 0 {
                            facts.push(format!("{} users", short_count(found.users)));
                        }
                        if found.ratings > 0 {
                            facts.push(format!("rated {:.1}", found.rating));
                        }
                        ui.add(egui::Label::new(RichText::new(facts.join(" · ")).small().weak()).truncate());
                    })
                    .response
                    .on_hover_text(&found.summary);
                });
            });
        }
    });
    install
}
static CONFIRM_REMOVE: Mutex<Option<String>> = Mutex::new(None);

fn toggle_expanded(host: &str) {
    let mut expanded = EXPANDED.lock().unwrap();
    *expanded = if expanded.as_deref() == Some(host) { None } else { Some(host.to_string()) };
    *CONFIRM_REMOVE.lock().unwrap() = None;
}

pub fn button_rect(host: &str) -> Option<egui::Rect> {
    RECTS.lock().unwrap().as_ref().and_then(|map| map.get(host).copied())
}

pub fn queue_click(host: &str) {
    PENDING.lock().unwrap().push(host.to_string());
}

pub fn take_clicks() -> Vec<String> {
    std::mem::take(&mut *PENDING.lock().unwrap())
}

fn key_name(key: &winit::keyboard::Key) -> Option<String> {
    use winit::keyboard::{Key, NamedKey};
    Some(match key {
        Key::Character(text) => match text.as_str() {
            "," => "Comma".into(),
            "." => "Period".into(),
            " " => "Space".into(),
            other => other.to_uppercase(),
        },
        Key::Named(named) => match named {
            NamedKey::Space => "Space".into(),
            NamedKey::Home => "Home".into(),
            NamedKey::End => "End".into(),
            NamedKey::PageUp => "PageUp".into(),
            NamedKey::PageDown => "PageDown".into(),
            NamedKey::Insert => "Insert".into(),
            NamedKey::Delete => "Delete".into(),
            NamedKey::ArrowUp => "Up".into(),
            NamedKey::ArrowDown => "Down".into(),
            NamedKey::ArrowLeft => "Left".into(),
            NamedKey::ArrowRight => "Right".into(),
            NamedKey::MediaTrackNext => "MediaNextTrack".into(),
            NamedKey::MediaTrackPrevious => "MediaPrevTrack".into(),
            NamedKey::MediaPlayPause => "MediaPlayPause".into(),
            NamedKey::MediaStop => "MediaStop".into(),
            NamedKey::F1 => "F1".into(), NamedKey::F2 => "F2".into(), NamedKey::F3 => "F3".into(), NamedKey::F4 => "F4".into(),
            NamedKey::F5 => "F5".into(), NamedKey::F6 => "F6".into(), NamedKey::F7 => "F7".into(), NamedKey::F8 => "F8".into(),
            NamedKey::F9 => "F9".into(), NamedKey::F10 => "F10".into(), NamedKey::F11 => "F11".into(), NamedKey::F12 => "F12".into(),
            _ => return None,
        },
        _ => return None,
    })
}

pub fn shortcut_for(ext: &crate::extensions::Ext, name: &str) -> Option<String> {
    let entry = ext.manifest.pointer(&format!("/commands/{}", name.replace('~', "~0").replace('/', "~1")))?;
    let key = entry.get("suggested_key")?;
    match key {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Object(map) => map.get("linux").or_else(|| map.get("default")).and_then(|value| value.as_str()).map(str::to_string),
        _ => None,
    }
}

pub fn match_shortcut(key: &winit::keyboard::Key, modifiers: winit::keyboard::ModifiersState) -> Option<(String, String)> {
    let name = key_name(key)?;
    if !(modifiers.control_key() || modifiers.alt_key()) && !name.starts_with('F') && !name.starts_with("Media") {
        return None;
    }
    for ext in crate::extensions::enabled_list() {
        let Some(commands) = ext.manifest.get("commands").and_then(|value| value.as_object()) else {
            continue;
        };
        for command in commands.keys() {
            let Some(shortcut) = shortcut_for(&ext, command) else {
                continue;
            };
            let parts: Vec<String> = shortcut.split('+').map(|part| part.trim().to_string()).collect();
            let Some(last) = parts.last() else {
                continue;
            };
            let want = |label: &str| parts.iter().any(|part| part.eq_ignore_ascii_case(label));
            let ctrl = want("Ctrl") || want("Command") || want("MacCtrl");
            if ctrl == modifiers.control_key() && want("Alt") == modifiers.alt_key() && want("Shift") == modifiers.shift_key() && last.eq_ignore_ascii_case(&name) {
                return Some((ext.host.clone(), command.clone()));
            }
        }
    }
    None
}

fn with_state<T>(work: impl FnOnce(&mut State) -> T) -> T {
    let mut slot = STATE.lock().unwrap();
    work(slot.get_or_insert_with(State::default))
}

fn repaint() {
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

fn finish(result: Result<crate::extensions::Ext, String>) {
    with_state(|state| {
        state.busy = None;
        state.message = Some(match result {
            Ok(ext) => (format!("{} {} is installed and turned on.", ext.name, ext.version), false),
            Err(error) => (error, true),
        });
    });
    repaint();
}

pub fn install_path(path: std::path::PathBuf) {
    with_state(|state| state.busy = Some(format!("Installing {}…", path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default())));
    std::thread::spawn(move || finish(crate::extensions::install_file(&path)));
}

fn install_link(link: String) {
    with_state(|state| state.busy = Some("Downloading the extension…".into()));
    std::thread::spawn(move || finish(crate::extensions::install_url(&link)));
}

fn pick_file() {
    std::thread::spawn(|| {
        let picked = rfd::FileDialog::new().set_title("Install an Extension").add_filter("Extensions", &["crx", "xpi", "zip"]).pick_file();
        if let Some(path) = picked {
            install_path(path);
        }
    });
}

fn pick_folder() {
    std::thread::spawn(|| {
        if let Some(path) = rfd::FileDialog::new().set_title("Load an Unpacked Extension").pick_folder() {
            install_path(path);
        }
    });
}

fn decode_svg(bytes: &[u8]) -> Option<egui::ColorImage> {
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = 64.0 / size.width().max(size.height()).max(1.0);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(64, 64)?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    Some(egui::ColorImage::from_rgba_premultiplied([64, 64], pixmap.data()))
}

fn decode_icon(bytes: &[u8]) -> Option<egui::ColorImage> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    if head.contains("<svg") || head.starts_with("<?xml") {
        return decode_svg(bytes);
    }
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw()))
}

fn icon_texture(ctx: &egui::Context, ext: &crate::extensions::Ext, custom: Option<&str>) -> Option<egui::TextureHandle> {
    let key = format!("{}|{}", ext.dir.display(), custom.unwrap_or(""));
    let mut cache = ICONS.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(found) = cache.get(&key) {
        return found.clone();
    }
    let bytes: Option<Vec<u8>> = match custom {
        Some(text) if text.starts_with("data:") => {
            use base64::Engine;
            let data = text.trim_start_matches("data:");
            data.split_once("base64,").and_then(|(_, encoded)| base64::engine::general_purpose::STANDARD.decode(encoded).ok())
        },
        Some(text) if text.starts_with("path:") => std::fs::read(ext.dir.join(text.trim_start_matches("path:").trim_start_matches('/'))).ok(),
        _ => ext.icon_path(32).and_then(|path| std::fs::read(path).ok()),
    };
    let texture = bytes.as_deref().and_then(decode_icon).map(|image| ctx.load_texture(format!("mimir-ext-{key}"), image, egui::TextureOptions::LINEAR));
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(key, texture.clone());
    texture
}

fn parse_color(text: &str) -> Option<Color32> {
    let hex = text.trim().trim_start_matches('#');
    match hex.len() {
        6 => Some(Color32::from_rgb(u8::from_str_radix(&hex[0..2], 16).ok()?, u8::from_str_radix(&hex[2..4], 16).ok()?, u8::from_str_radix(&hex[4..6], 16).ok()?)),
        3 => {
            let part = |at: usize| u8::from_str_radix(&hex[at..at + 1], 16).ok().map(|value| value * 17);
            Some(Color32::from_rgb(part(0)?, part(1)?, part(2)?))
        },
        _ => None,
    }
}

pub enum ButtonEvent {
    Manage,
    Click(String, egui::Rect),
    Options(String),
    Disable(String),
    Remove(String),
}

pub fn toolbar_count() -> usize {
    crate::extensions::enabled_list().iter().filter(|ext| ext.pinned && (ext.has_action() || ext.icon_path(32).is_some())).count() + 1
}

pub fn toolbar(ui: &mut egui::Ui, tab_key: Option<&str>) -> Vec<ButtonEvent> {
    let _ = CTX.set(ui.ctx().clone());
    let mut events = Vec::new();
    for host in take_clicks() {
        let rect = button_rect(&host).unwrap_or(egui::Rect::from_min_size(egui::pos2(ui.max_rect().right() - 30.0, ui.max_rect().top()), vec2(28.0, 26.0)));
        events.push(ButtonEvent::Click(host, rect));
    }
    let tab = tab_key.and_then(crate::extensions::tab_id);
    let pinned: Vec<crate::extensions::Ext> = crate::extensions::enabled_list().into_iter().filter(|ext| ext.pinned && (ext.has_action() || ext.icon_path(32).is_some())).collect();
    for ext in pinned {
        let action = crate::extensions::action(&ext.host);
        let icon = tab.and_then(|tab| action.icon.get(&tab).cloned()).or(action.icon_all.clone());
        let title = tab.and_then(|tab| action.title.get(&tab).cloned()).or(action.title_all.clone()).unwrap_or_else(|| ext.name.clone());
        let badge = tab.and_then(|tab| action.badge.get(&tab).cloned()).unwrap_or(action.badge_all.clone());
        let disabled = action.disabled_all || tab.is_some_and(|tab| action.disabled.contains(&tab));
        let (rect, response) = ui.allocate_exact_size(vec2(28.0, 26.0), egui::Sense::click());
        let response = response.on_hover_text(&title);
        if response.hovered() || response.is_pointer_button_down_on() {
            ui.painter().rect_filled(rect, 5.0, ui.style().visuals.widgets.hovered.weak_bg_fill);
        }
        let image_rect = egui::Rect::from_center_size(rect.center(), vec2(18.0, 18.0));
        match icon_texture(ui.ctx(), &ext, icon.as_deref()) {
            Some(texture) => {
                let tint = if disabled { Color32::from_white_alpha(110) } else { Color32::WHITE };
                ui.painter().image(texture.id(), image_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), tint);
            },
            None => {
                let letter = ext.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                ui.painter().rect_filled(image_rect, 4.0, ui.style().visuals.selection.bg_fill);
                ui.painter().text(image_rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(12.0), Color32::WHITE);
            },
        }
        if !badge.is_empty() {
            let fill = parse_color(&action.color).unwrap_or(Color32::from_rgb(0x5C, 0x5C, 0x5C));
            let ink = parse_color(&action.text_color).unwrap_or(Color32::WHITE);
            let font = egui::FontId::proportional(9.0);
            let galley = ui.painter().layout_no_wrap(badge.chars().take(4).collect(), font, ink);
            let width = (galley.size().x + 6.0).max(12.0);
            let badge_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - width - 1.0, rect.bottom() - 12.0), vec2(width, 11.0));
            ui.painter().rect_filled(badge_rect, 3.0, fill);
            ui.painter().galley(badge_rect.center() - galley.size() / 2.0, galley, ink);
        }
        RECTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(ext.host.clone(), rect);
        if response.clicked() && !disabled {
            events.push(ButtonEvent::Click(ext.host.clone(), rect));
        }
        response.context_menu(|ui| {
            ui.label(RichText::new(&ext.name).strong());
            ui.separator();
            if ext.options_page().is_some() && ui.button("Options").clicked() {
                events.push(ButtonEvent::Options(ext.host.clone()));
                ui.close();
            }
            if ui.button("Turn Off").clicked() {
                events.push(ButtonEvent::Disable(ext.host.clone()));
                ui.close();
            }
            if ui.button("Remove…").clicked() {
                events.push(ButtonEvent::Remove(ext.host.clone()));
                ui.close();
            }
        });
    }
    puzzle_button(ui, &mut events);
    events
}

fn draw_puzzle(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let p = |x: f32, y: f32| center + vec2(x - 12.0, y - 12.0) * 0.72;
    let stroke = Stroke::new(1.6, color);
    let points = vec![p(5.0, 8.0), p(9.5, 8.0), p(9.5, 6.5), p(10.5, 5.0), p(12.5, 5.0), p(13.5, 6.5), p(13.5, 8.0), p(18.0, 8.0), p(18.0, 11.5), p(19.5, 11.5), p(21.0, 12.5), p(21.0, 14.5), p(19.5, 15.5), p(18.0, 15.5), p(18.0, 19.0), p(5.0, 19.0), p(5.0, 8.0)];
    painter.add(egui::Shape::line(points, stroke));
}

fn puzzle_button(ui: &mut egui::Ui, events: &mut Vec<ButtonEvent>) {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 26.0), egui::Sense::click());
    let response = response.on_hover_text("Extensions");
    if response.hovered() || response.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 5.0, ui.style().visuals.widgets.hovered.weak_bg_fill);
    }
    draw_puzzle(ui.painter(), rect.center(), ui.style().visuals.text_color());
    let all = crate::extensions::list();
    egui::Popup::menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_min_width(330.0);
        ui.set_max_width(330.0);
        ui.label(RichText::new("Extensions").strong().size(15.0));
        ui.add_space(4.0);
        if all.is_empty() {
            ui.label(RichText::new("No extensions yet. Paste a store link below to add one.").weak());
        }
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for ext in &all {
                let row = ui.horizontal(|ui| {
                    let (icon_rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
                    match icon_texture(ui.ctx(), ext, None) {
                        Some(texture) => {
                            ui.painter().image(texture.id(), icon_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), if ext.enabled { Color32::WHITE } else { Color32::from_white_alpha(110) });
                        },
                        None => {
                            ui.painter().rect_filled(icon_rect, 4.0, ui.style().visuals.selection.bg_fill);
                        },
                    }
                    let text = ui.style().visuals.text_color();
                    let weak = ui.style().visuals.weak_text_color();
                    let hover = ui.style().visuals.widgets.hovered.weak_bg_fill;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (more_rect, more) = ui.allocate_exact_size(vec2(24.0, 22.0), egui::Sense::click());
                        if more.hovered() {
                            ui.painter().rect_filled(more_rect, 4.0, hover);
                        }
                        for offset in [-4.5, 0.0, 4.5] {
                            ui.painter().circle_filled(more_rect.center() + vec2(0.0, offset), 1.5, text);
                        }
                        if more.on_hover_text("More").clicked() {
                            toggle_expanded(&ext.host);
                        }
                        let (pin_rect, pin) = ui.allocate_exact_size(vec2(24.0, 22.0), egui::Sense::click());
                        if pin.hovered() {
                            ui.painter().rect_filled(pin_rect, 4.0, hover);
                        }
                        let c = pin_rect.center();
                        let color = if ext.pinned { ui.style().visuals.selection.bg_fill } else { weak };
                        ui.painter().circle_filled(c + vec2(0.0, -3.0), 3.6, color);
                        ui.painter().line_segment([c + vec2(0.0, 0.0), c + vec2(0.0, 7.0)], Stroke::new(1.6, color));
                        ui.painter().line_segment([c + vec2(-4.0, 1.0), c + vec2(4.0, 1.0)], Stroke::new(1.6, color));
                        let pin = pin.on_hover_text(if ext.pinned { "Unpin from the toolbar" } else { "Pin to the toolbar" });
                        if pin.clicked() {
                            crate::extensions::set_pinned(&ext.host, !ext.pinned);
                        }
                        let name = if ext.enabled { RichText::new(&ext.name) } else { RichText::new(format!("{} (off)", ext.name)).weak() };
                        let label = ui.allocate_ui_with_layout(vec2(ui.available_width(), 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(name).truncate().sense(egui::Sense::click()))
                        }).inner.on_hover_text(if ext.enabled { "Open" } else { "Turned off" });
                        if label.hovered() && ext.enabled {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if label.clicked() && ext.enabled {
                            events.push(ButtonEvent::Click(ext.host.clone(), response.rect));
                            ui.close();
                        }
                    });
                });
                let row_rect = row.response.rect;
                let right_clicked = ui.input(|input| input.pointer.secondary_clicked() && input.pointer.interact_pos().is_some_and(|pos| row_rect.contains(pos)));
                if right_clicked && EXPANDED.lock().unwrap().as_deref() != Some(ext.host.as_str()) {
                    *EXPANDED.lock().unwrap() = Some(ext.host.clone());
                    *CONFIRM_REMOVE.lock().unwrap() = None;
                }
                if EXPANDED.lock().unwrap().as_deref() == Some(ext.host.as_str()) {
                    egui::Frame::new().fill(ui.style().visuals.faint_bg_color).corner_radius(6).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ext.options_page().is_some() && ui.add_enabled(ext.enabled, egui::Button::new("Options")).clicked() {
                                events.push(ButtonEvent::Options(ext.host.clone()));
                                *EXPANDED.lock().unwrap() = None;
                                ui.close();
                            }
                            if ui.button(if ext.pinned { "Unpin" } else { "Pin to Toolbar" }).clicked() {
                                crate::extensions::set_pinned(&ext.host, !ext.pinned);
                            }
                            if ui.button(if ext.enabled { "Turn Off" } else { "Turn On" }).clicked() {
                                if ext.enabled {
                                    events.push(ButtonEvent::Disable(ext.host.clone()));
                                } else {
                                    let _ = crate::extensions::set_enabled(&ext.host, true);
                                }
                            }
                            let confirming = CONFIRM_REMOVE.lock().unwrap().as_deref() == Some(ext.host.as_str());
                            if confirming {
                                if ui.add(egui::Button::new(RichText::new("Remove It").color(Color32::WHITE)).fill(Color32::from_rgb(0xC0, 0x39, 0x2B))).clicked() {
                                    let _ = crate::extensions::remove(&ext.host);
                                    *CONFIRM_REMOVE.lock().unwrap() = None;
                                    *EXPANDED.lock().unwrap() = None;
                                }
                                if ui.button("Keep").clicked() {
                                    *CONFIRM_REMOVE.lock().unwrap() = None;
                                }
                            } else if ui.button("Remove…").clicked() {
                                *CONFIRM_REMOVE.lock().unwrap() = Some(ext.host.clone());
                            }
                        });
                        if CONFIRM_REMOVE.lock().unwrap().as_deref() == Some(ext.host.as_str()) {
                            ui.label(RichText::new("This also deletes its saved data.").small().weak());
                        }
                    });
                }
            }
        });
        ui.separator();
        let mut slot = STATE.lock().unwrap();
        let state = slot.get_or_insert_with(State::default);
        let busy = state.busy.clone();
        let mut install = None;
        ui.label(RichText::new("Add an extension").strong());
        let typed = state.link.trim().to_string();
        let is_link = looks_like_link(&typed);
        let mut search_now = false;
        ui.horizontal(|ui| {
            let field = ui.add_sized([230.0, 26.0], egui::TextEdit::singleline(&mut state.link).hint_text("Search, or paste a store link"));
            if field.changed() {
                *LAST_EDIT.lock().unwrap() = Some(std::time::Instant::now());
            }
            let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let label = if is_link || typed.is_empty() { "Install" } else { "Search" };
            let pressed = ui.add_enabled(busy.is_none() && !typed.is_empty(), egui::Button::new(label)).clicked() || enter;
            if pressed && !typed.is_empty() {
                if is_link {
                    if busy.is_none() {
                        install = Some(typed.clone());
                    }
                } else {
                    search_now = true;
                }
            }
        });
        ui.label(RichText::new("Searches the Chrome Web Store and Firefox Add-ons").small().weak());
        let due = LAST_EDIT.lock().unwrap().is_some_and(|when| when.elapsed() >= std::time::Duration::from_millis(650));
        if !is_link && typed.chars().count() >= 3 && (search_now || due) {
            *LAST_EDIT.lock().unwrap() = None;
            let fresh = SEARCH.lock().unwrap().as_ref().is_none_or(|search| search.searched != typed);
            if fresh || search_now {
                {
                    let mut slot = SEARCH.lock().unwrap();
                    let search = slot.get_or_insert_with(Search::default);
                    search.query = typed.clone();
                }
                drop_and_run(typed.clone());
            }
        } else if LAST_EDIT.lock().unwrap().is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        if !is_link && !typed.is_empty() {
            if let Some(link) = bubble_results(ui, &typed, busy.is_some()) {
                install = Some(link);
            }
        }
        if let Some(text) = &busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(text).small());
            });
        }
        if let Some((text, error)) = state.message.clone() {
            let rich = if error { RichText::new(text).small().color(Color32::from_rgb(0xE0, 0x55, 0x45)) } else { RichText::new(text).small() };
            ui.add(egui::Label::new(rich).wrap());
        }
        drop(slot);
        let mut pick = false;
        ui.horizontal(|ui| {
            if ui.add_enabled(busy.is_none(), egui::Button::new("From File…")).clicked() {
                pick = true;
            }
            if ui.button("Find Extensions…").clicked() {
                focus_search();
                events.push(ButtonEvent::Manage);
                ui.close();
            }
            if ui.button("Manage").clicked() {
                events.push(ButtonEvent::Manage);
                ui.close();
            }
        });
        if let Some(link) = install {
            install_link(link);
        }
        if pick {
            pick_file();
        }
    });
}

pub fn ask_remove(host: &str) {
    with_state(|state| state.confirm_remove = Some(host.to_string()));
}

fn family_label(ext: &crate::extensions::Ext) -> &'static str {
    if ext.firefox { "Firefox" } else { "Chromium" }
}

fn source_label(ext: &crate::extensions::Ext) -> String {
    let source = ext.source.to_ascii_lowercase();
    if source.contains("chromewebstore") || source.contains("chrome.google.com") {
        "Chrome Web Store".into()
    } else if source.contains("microsoftedge") {
        "Edge Add-ons".into()
    } else if source.contains("addons.mozilla") {
        "Firefox Add-ons".into()
    } else if source.contains("opera.com") {
        "Opera Add-ons".into()
    } else if source.starts_with("folder:") {
        "Unpacked folder".into()
    } else {
        "File".into()
    }
}

pub fn page(ui: &mut egui::Ui, pal: &Pal, open_options: &mut Option<String>) {
    let _ = CTX.set(ui.ctx().clone());
    let mut slot = STATE.lock().unwrap();
    let state = slot.get_or_insert_with(State::default);
    let busy = state.busy.clone();
    let mut pick = false;
    let mut pick_dir = false;
    let mut check = false;
    let mut install: Option<String> = None;
    drop(slot);
    if let Some(link) = search_card(ui, pal, busy.is_some()) {
        install_link(link);
    }
    let mut slot = STATE.lock().unwrap();
    let state = slot.get_or_insert_with(State::default);
    settingsui::card(ui, pal, "Add an extension", Some("Paste a link from the Chrome Web Store, Firefox Add-ons, Edge Add-ons or Opera Add-ons (Brave uses the Chrome Web Store), or choose a .crx, .xpi or .zip file. You can also drop a file onto this page."), |ui| {
        ui.horizontal(|ui| {
            let field = ui.add_sized([(ui.available_width() - 130.0).max(160.0), 34.0], egui::TextEdit::singleline(&mut state.link).hint_text("https://chromewebstore.google.com/detail/…"));
            let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if (settingsui::primary_button(ui, pal, "Install", busy.is_none() && !state.link.trim().is_empty()) || enter) && busy.is_none() && !state.link.trim().is_empty() {
                install = Some(state.link.trim().to_string());
            }
        });
        ui.horizontal(|ui| {
            if settingsui::secondary_button(ui, pal, "Install from File…", busy.is_none()) {
                pick = true;
            }
            if settingsui::secondary_button(ui, pal, "Load Unpacked Folder…", busy.is_none()) {
                pick_dir = true;
            }
            if settingsui::secondary_button(ui, pal, "Check for Updates", busy.is_none()) {
                check = true;
            }
        });
        if let Some(text) = &busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(settingsui::small(pal, text.clone()));
            });
        }
        if let Some((text, error)) = state.message.clone() {
            ui.horizontal(|ui| {
                let rich = if error { settingsui::danger_text(pal, &text) } else { settingsui::small(pal, text) };
                ui.add(egui::Label::new(rich).wrap());
                if ui.small_button("Dismiss").clicked() {
                    state.message = None;
                }
            });
        }
    });
    let list = crate::extensions::list();
    let mut toggles: Vec<(String, bool)> = Vec::new();
    let mut remove: Option<String> = None;
    settingsui::card(ui, pal, "Installed extensions", Some("Extensions run in both Servo and Chromium tabs. Turning one off stops it everywhere right away."), |ui| {
        if list.is_empty() {
            ui.label(settingsui::small(pal, "No extensions yet."));
        }
        for (index, ext) in list.iter().enumerate() {
            if index > 0 {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
                ui.painter().rect_filled(line, 0.0, pal.stroke);
            }
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(vec2(36.0, 36.0), egui::Sense::hover());
                match icon_texture(ui.ctx(), ext, None) {
                    Some(texture) => {
                        ui.painter().image(texture.id(), icon_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), if ext.enabled { Color32::WHITE } else { Color32::from_white_alpha(120) });
                    },
                    None => {
                        ui.painter().rect_filled(icon_rect, CornerRadius::same(8), pal.tile);
                    },
                }
                let text_width = (ui.available_width() - 70.0).max(160.0);
                ui.vertical(|ui| {
                    ui.set_width(text_width);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| {
                        ui.label(settingsui::bold(&ext.name, 15.0).color(pal.text));
                        ui.label(RichText::new(&ext.version).size(13.0).color(pal.muted));
                        settingsui::badge(ui, pal, family_label(ext));
                    });
                    if !ext.description.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&ext.description).size(13.0).color(pal.soft)).wrap());
                    }
                    ui.label(settingsui::small(pal, format!("From {} · ID {}{}", source_label(ext), ext.id, if crate::extensions::updates::has_store(ext) { " · updates automatically" } else { "" })));
                    let perms: Vec<String> = {
                        let mut seen = Vec::new();
                        for item in ext.permissions() {
                            let text = crate::extensions::describe_permission(&item);
                            if !seen.contains(&text) && !text.starts_with("Store data") && !text.starts_with("Use the ") {
                                seen.push(text);
                            }
                        }
                        seen
                    };
                    if !perms.is_empty() {
                        ui.add(egui::Label::new(settingsui::small(pal, format!("Can: {}", perms.join(" · ")))).wrap());
                    }
                    if !ext.warnings.is_empty() {
                        ui.add(egui::Label::new(settingsui::small(pal, format!("Notes: {}", ext.warnings.join("; ")))).wrap());
                    }
                    ui.horizontal(|ui| {
                        if ext.options_page().is_some() && ui.add_enabled(ext.enabled, egui::Button::new(RichText::new("Options").size(13.0)).corner_radius(CornerRadius::same(8))).clicked() {
                            *open_options = Some(ext.host.clone());
                        }
                        if state.confirm_remove.as_deref() == Some(ext.host.as_str()) {
                            ui.label(settingsui::danger_text(pal, "Remove it and its saved data?"));
                            if ui.add(egui::Button::new(RichText::new("Remove").size(13.0).color(Color32::WHITE)).fill(Color32::from_rgb(0xC0, 0x39, 0x2B)).corner_radius(CornerRadius::same(8))).clicked() {
                                remove = Some(ext.host.clone());
                            }
                            if ui.add(egui::Button::new(RichText::new("Keep").size(13.0)).corner_radius(CornerRadius::same(8))).clicked() {
                                state.confirm_remove = None;
                            }
                        } else if ui.add(egui::Button::new(RichText::new("Remove").size(13.0)).stroke(Stroke::new(1.0, pal.tile_stroke)).corner_radius(CornerRadius::same(8))).clicked() {
                            state.confirm_remove = Some(ext.host.clone());
                        }
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut on = ext.enabled;
                    if settingsui::switch(ui, pal, &mut on, &ext.name).changed() {
                        toggles.push((ext.host.clone(), on));
                    }
                });
            });
        }
    });
    let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|input| input.raw.dropped_files.iter().map(|file| file.path().to_path_buf()).filter(|path| !path.as_os_str().is_empty()).collect());
    state.dragging = ui.ctx().input(|input| !input.raw.hovered_files.is_empty());
    drop(slot);
    for (host, on) in toggles {
        if let Err(error) = crate::extensions::set_enabled(&host, on) {
            with_state(|state| state.message = Some((error, true)));
        }
    }
    if let Some(host) = remove {
        let result = crate::extensions::remove(&host);
        with_state(|state| {
            state.confirm_remove = None;
            state.message = Some(match result {
                Ok(()) => ("The extension was removed.".into(), false),
                Err(error) => (error, true),
            });
        });
    }
    if let Some(link) = install {
        install_link(link);
    }
    if pick {
        pick_file();
    }
    if pick_dir {
        pick_folder();
    }
    if check {
        with_state(|state| state.busy = Some("Checking the stores for newer versions…".into()));
        std::thread::spawn(|| {
            let report = crate::extensions::updates::check_now();
            with_state(|state| {
                state.busy = None;
                state.message = Some(if !report.failed.is_empty() {
                    (format!("Updated: {}. Problems: {}", if report.updated.is_empty() { "none".into() } else { report.updated.join(", ") }, report.failed.join("; ")), true)
                } else if report.updated.is_empty() {
                    (format!("All {} store extensions are up to date. Mimir also checks by itself every few hours.", report.checked), false)
                } else {
                    (format!("Updated {}.", report.updated.join(", ")), false)
                });
            });
            repaint();
        });
    }
    for path in dropped.into_iter().filter(|path| path.is_dir() || path.extension().is_some_and(|ext| matches!(ext.to_string_lossy().to_ascii_lowercase().as_str(), "crx" | "xpi" | "zip"))) {
        install_path(path);
    }
}
