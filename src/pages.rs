// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;

use egui::{Align2, Color32, Context, CornerRadius, FontId, Galley, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};

use crate::browser::{self, Browser};
use crate::downloads;
use crate::history;
use crate::settingsui::{self as kit, Icon, Pal, bold, bold_font, paint_icon};
use crate::ui::{Action, BookmarkChange, BookmarkDrag, ClearRequest, UiState};

enum Row {
    Day(String, usize),
    Entry(history::Entry, bool, bool),
}

pub struct ClearDialog {
    range: usize,
    history: bool,
    cookies: bool,
    cache: bool,
    downloads: bool,
}

#[derive(Clone)]
struct Site {
    url: String,
    title: String,
}

#[derive(Default)]
pub struct Pages {
    history_search: String,
    history_seen: Option<(u64, String)>,
    history_rows: Vec<Row>,
    history_count: usize,
    bookmark_search: String,
    editing: Option<(usize, String, String)>,
    edit_error: Option<String>,
    pub clear: Option<ClearDialog>,
    pub bookmark_all: bool,
    pub new_folder: Option<String>,
    folder_view: Option<String>,
    renaming: Option<(String, String)>,
    confirm_folder_delete: Option<String>,
    pub print_offer: bool,
    pub devtools_offer: bool,
    start_text: String,
    start_seen: Option<(u64, usize)>,
    start_sites: Vec<Site>,
    start_height: f32,
    shortcut_search: String,
}

impl Pages {
    pub fn open_clear(&mut self) {
        self.clear = Some(ClearDialog { range: 0, history: true, cookies: false, cache: false, downloads: true });
    }
}

const RANGES: [&str; 3] = ["Last hour", "Today", "Everything"];

fn matches(terms: &[String], url: &str, title: &str) -> bool {
    let hay = format!("{} {}", url.to_lowercase(), title.to_lowercase());
    terms.iter().all(|term| hay.contains(term.as_str()))
}

fn terms(search: &str) -> Vec<String> {
    search.to_lowercase().split_whitespace().map(str::to_string).collect()
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn one_line(painter: &egui::Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.replace(['\n', '\r', '\t'], " "), egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping { max_width: width.max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    painter.layout_job(job)
}

fn text_at(painter: &egui::Painter, at: Pos2, align: Align2, text: &str, font: FontId, color: Color32, width: f32) -> Rect {
    let galley = one_line(painter, text, font, color, width);
    let rect = align.anchor_size(at, galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

fn segment_radius(first: bool, last: bool, radius: u8) -> CornerRadius {
    CornerRadius { nw: if first { radius } else { 0 }, ne: if first { radius } else { 0 }, sw: if last { radius } else { 0 }, se: if last { radius } else { 0 } }
}

fn paint_segment(ui: &egui::Ui, pal: &Pal, rect: Rect, first: bool, last: bool) {
    let painter = ui.painter();
    painter.rect_filled(rect, segment_radius(first, last, 16), pal.card);
    let outline = Rect::from_min_max(pos2(rect.min.x, if first { rect.min.y } else { rect.min.y - 20.0 }), pos2(rect.max.x, if last { rect.max.y } else { rect.max.y + 20.0 }));
    painter.with_clip_rect(rect.expand2(vec2(1.0, 0.0)).intersect(painter.clip_rect())).rect_stroke(outline, CornerRadius::same(16), Stroke::new(1.0, pal.stroke), StrokeKind::Inside);
}

fn fill_background(ui: &egui::Ui, pal: &Pal) -> Rect {
    let full = ui.available_rect_before_wrap();
    ui.painter().rect_filled(full, 0.0, pal.page);
    full
}

fn open_url(text: &str) -> Option<String> {
    url::Url::parse(text).ok().map(|url| url.to_string())
}

pub fn new_tab_showing(browser: &Browser) -> bool {
    match browser.active() {
        Some(webview) => webview.url().is_none_or(|url| url.as_str() == "about:blank") && !webview.can_go_back() && !browser::is_loading(&webview),
        None => false,
    }
}

fn weight(age: u64) -> f64 {
    match age / 86_400 {
        0..4 => 100.0,
        4..14 => 70.0,
        14..31 => 50.0,
        31..90 => 30.0,
        _ => 10.0,
    }
}

fn top_sites(bookmarks: &crate::bookmarks::Bookmarks, wanted: usize) -> Vec<Site> {
    let now = history::now();
    let mut by_host: Vec<(String, f64, usize, Site)> = Vec::new();
    for entry in history::entries() {
        let Ok(url) = url::Url::parse(&entry.url) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") {
            continue;
        }
        let host = kit::site_name(&entry.url);
        let score: f64 = entry.visits.iter().rev().take(30).map(|time| weight(now.saturating_sub(*time))).sum();
        let visits = entry.visits.len();
        let site = Site { url: entry.url.clone(), title: entry.title.trim().to_string() };
        match by_host.iter_mut().find(|(known, ..)| *known == host) {
            Some(found) => {
                found.1 += score;
                if visits > found.2 || (visits == found.2 && url.path() == "/") {
                    found.2 = visits;
                    found.3 = site;
                }
            },
            None => by_host.push((host, score, visits, site)),
        }
    }
    by_host.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut sites: Vec<Site> = by_host.into_iter().map(|(_, _, _, site)| site).take(wanted).collect();
    for (title, url) in &bookmarks.items {
        if sites.len() >= wanted {
            break;
        }
        let host = kit::site_name(url.as_str());
        if matches!(url.scheme(), "http" | "https") && !sites.iter().any(|site| kit::site_name(&site.url) == host) {
            sites.push(Site { url: url.to_string(), title: title.clone() });
        }
    }
    sites
}

fn short_title(site: &Site) -> String {
    let host = kit::site_name(&site.url);
    if site.title.is_empty() {
        return host;
    }
    let cut = site.title.split([' ', '|', '·']).filter(|part| !part.is_empty() && *part != "-" && *part != "–").take(3).collect::<Vec<_>>().join(" ").trim_end_matches([',', ':', ';', '-', '–']).to_string();
    if site.title.chars().count() <= 22 { site.title.clone() } else if cut.chars().count() <= 22 { cut } else { host }
}

fn site_tile(ui: &mut egui::Ui, pal: &Pal, size: Vec2, site: &Site, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_text(format!("{}\n{}", if site.title.is_empty() { kit::site_name(&site.url) } else { site.title.clone() }, site.url));
    let hovered = response.hovered() || response.has_focus();
    let lift = ui.ctx().animate_bool_with_time(response.id, hovered, 0.12);
    let card = rect.translate(vec2(0.0, -2.0 * lift));
    let painter = ui.painter();
    if lift > 0.0 {
        painter.rect_filled(card.translate(vec2(0.0, 4.0)).shrink(4.0), CornerRadius::same(16), Color32::from_black_alpha((if pal.dark { 60.0 } else { 18.0 } * lift) as u8));
    }
    painter.rect_filled(card, CornerRadius::same(16), kit::shade(pal.card, pal.hover, lift));
    painter.rect_stroke(card, CornerRadius::same(16), Stroke::new(1.0, kit::shade(pal.stroke, pal.hero_stroke, lift)), StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(card.center().x, card.min.y + 14.0 + 19.0), Vec2::splat(38.0));
    kit::letter_tile(painter, pal, icon, &site.url, 13.0);
    text_at(painter, pos2(card.center().x, icon.max.y + 8.0), Align2::CENTER_TOP, &short_title(site), FontId::proportional(13.5), pal.text, card.width() - 20.0);
    text_at(painter, pos2(card.center().x, icon.max.y + 26.0), Align2::CENTER_TOP, &kit::site_name(&site.url), FontId::proportional(11.5), pal.muted, card.width() - 20.0);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        actions.push(Action::Go(site.url.clone()));
    }
    if response.middle_clicked() {
        actions.push(Action::GoNewTab(site.url.clone()));
    }
    response.context_menu(|ui| link_menu(ui, &site.url, actions));
}

fn link_menu(ui: &mut egui::Ui, url: &str, actions: &mut Vec<Action>) {
    if ui.button("Open").clicked() {
        actions.push(Action::Go(url.to_string()));
        ui.close();
    }
    if ui.button("Open in New Tab").clicked() {
        actions.push(Action::GoNewTab(url.to_string()));
        ui.close();
    }
    if ui.button("Copy Link").clicked() {
        ui.ctx().copy_text(url.to_string());
        ui.close();
    }
}

fn link_row(ui: &mut egui::Ui, pal: &Pal, url: &str, title: &str, note: &str, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let response = response.on_hover_text(url);
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(10), pal.hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let tile = Rect::from_center_size(pos2(rect.min.x + 22.0, rect.center().y), Vec2::splat(24.0));
    kit::letter_tile(painter, pal, tile, url, 7.0);
    let label = if title.trim().is_empty() { kit::site_name(url) } else { title.to_string() };
    let note_width = if note.is_empty() { 0.0 } else { (rect.width() * 0.32).min(150.0) };
    if !note.is_empty() {
        text_at(painter, pos2(rect.max.x - 10.0, rect.center().y), Align2::RIGHT_CENTER, note, FontId::proportional(12.0), pal.muted, note_width);
    }
    text_at(painter, pos2(tile.max.x + 12.0, rect.center().y), Align2::LEFT_CENTER, &label, FontId::proportional(14.0), pal.text, rect.width() - 70.0 - note_width);
    if response.clicked() {
        actions.push(Action::Go(url.to_string()));
    }
    if response.middle_clicked() {
        actions.push(Action::GoNewTab(url.to_string()));
    }
    response.context_menu(|ui| link_menu(ui, url, actions));
}

fn ago(time: u64) -> String {
    let seconds = history::now().saturating_sub(time);
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => plural((seconds / 3600) as usize, "hour ago", "hours ago"),
        _ => {
            let label = history::day_label(history::day_of(time));
            if label == "Yesterday" { label } else { label.split(',').next().unwrap_or_default().to_string() }
        },
    }
}

fn greeting() -> &'static str {
    let local = history::clock(history::now());
    let hour: u32 = local.split(':').next().and_then(|hour| hour.parse().ok()).unwrap_or(12);
    match hour {
        5..12 => "Good morning",
        12..18 => "Good afternoon",
        _ => "Good evening",
    }
}

pub fn new_tab_page(ui: &mut egui::Ui, state: &mut UiState, actions: &mut Vec<Action>) {
    let pal = kit::pal(ui);
    kit::style_page(ui, &pal);
    let full = fill_background(ui, &pal);
    let private = crate::instance::private();
    let UiState { pages, bookmarks, settings, .. } = state;
    let key = (history::generation(), bookmarks.items.len());
    if pages.start_seen != Some(key) {
        pages.start_sites = if private { Vec::new() } else { top_sites(bookmarks, 8) };
        pages.start_seen = Some(key);
    }
    let engine = if settings.engine == "Custom" && !settings.custom_search.contains("%s") { "DuckDuckGo".to_string() } else { settings.engine.clone() };
    let hint = if engine == "Custom" { "Search the web or enter an address".to_string() } else { format!("Search with {engine} or enter an address") };
    let glow = Rect::from_min_max(full.min, pos2(full.max.x, full.min.y + 260.0));
    let top_tint = kit::shade(pal.page, pal.accent, if pal.dark { 0.07 } else { 0.06 });
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(glow.left_top(), top_tint);
    mesh.colored_vertex(glow.right_top(), top_tint);
    mesh.colored_vertex(glow.left_bottom(), pal.page);
    mesh.colored_vertex(glow.right_bottom(), pal.page);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
    egui::ScrollArea::vertical().id_salt("mimir-start-page").auto_shrink([false, false]).show(ui, |ui| {
        let space = (full.height() - pages.start_height).max(0.0);
        let top = (space * 0.36).clamp(52.0, 160.0);
        let started = ui.cursor().min.y;
        ui.add_space(top);
        kit::centered(ui, 760.0, |ui| {
            let width = ui.available_width();
            let title = if private { "Private window" } else { greeting() };
            let title_width = ui.painter().layout_no_wrap(title.to_string(), bold_font(24.0), pal.text).size().x;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.add_space(((width - title_width - 48.0 - 14.0) / 2.0).max(0.0));
                kit::logo(ui, 48.0);
                ui.label(bold(title, 24.0).color(pal.text));
            });
            ui.add_space(20.0);
            let box_width = width;
            ui.horizontal(|ui| {
                ui.add_space((width - box_width) / 2.0);
                let frame = egui::Frame::new().fill(pal.field).stroke(Stroke::new(1.0, pal.tile_stroke)).corner_radius(CornerRadius::same(26)).inner_margin(Margin { left: 18, right: 10, top: 9, bottom: 9 });
                let shown = frame.show(ui, |ui| {
                    ui.set_width(box_width - 28.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        kit::icon(ui, Icon::Search, 18.0, pal.muted);
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut pages.start_text)
                                .id(egui::Id::unique("mimir-start-search"))
                                .frame(egui::Frame::NONE)
                                .hint_text(RichText::new(&hint).color(pal.muted).size(15.5))
                                .font(FontId::proportional(15.5))
                                .text_color(pal.text)
                                .desired_width(ui.available_width() - 36.0)
                                .margin(Margin::symmetric(0, 6)),
                        );
                        let enter = edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        let go = !pages.start_text.trim().is_empty() && kit::icon_button_sized(ui, &pal, Icon::ChevronRight, "Go", 30.0, false).clicked();
                        if (enter || go) && !pages.start_text.trim().is_empty() {
                            actions.push(Action::Go(pages.start_text.trim().to_string()));
                            pages.start_text.clear();
                        }
                        edit.has_focus()
                    })
                    .inner
                });
                let focused = shown.inner;
                let rect = shown.response.rect;
                if focused {
                    ui.painter().rect_stroke(rect, CornerRadius::same(26), Stroke::new(2.0, pal.accent), StrokeKind::Inside);
                }
            });
            ui.add_space(26.0);
            if private {
                kit::hero_frame(&pal).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
                        ui.painter().rect_filled(rect, CornerRadius::same(15), pal.badge);
                        paint_icon(ui.painter(), rect.shrink(13.0), Icon::Mask, pal.accent_ink, 2.0);
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.label(bold("Nothing from this window goes into your history", 17.0).color(pal.text));
                            ui.add(egui::Label::new(RichText::new("Pages you visit here are not added to your history. Bookmarks you add are kept.").size(13.5).color(pal.muted)).wrap());
                        });
                    });
                });
                ui.add_space(28.0);
            }
            let sites = pages.start_sites.clone();
            if !sites.is_empty() {
                ui.horizontal(|ui| {
                    kit::section_label(ui, &pal, if private { "Bookmarked sites" } else { "Top sites" });
                });
                ui.add_space(8.0);
                let gap = 12.0;
                let fit = (((width + gap) / (118.0 + gap)).floor() as usize).max(2);
                let columns = if fit >= 8 && sites.len() > 4 { 8 } else if fit >= 4 { 4 } else { fit };
                let tile_width = ((width - gap * (columns as f32 - 1.0)) / columns as f32).min(200.0);
                let used = tile_width * columns as f32 + gap * (columns as f32 - 1.0);
                for chunk in sites.chunks(columns).take(2) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.add_space(((width - used) / 2.0).max(0.0));
                        for site in chunk {
                            site_tile(ui, &pal, vec2(tile_width, 102.0), site, actions);
                        }
                    });
                    ui.add_space(gap);
                }
                ui.add_space(14.0);
            }
            let recent_marks: Vec<(String, url::Url)> = bookmarks.items.iter().rev().take(4).cloned().collect();
            let recent_pages: Vec<history::Entry> = if private { Vec::new() } else { history::recent(4) };
            let two = width >= 700.0 && !recent_marks.is_empty() && !recent_pages.is_empty();
            let card_width = if two { (width - 16.0) / 2.0 } else { width };
            let mut show_marks = |ui: &mut egui::Ui| {
                kit::panel(&pal).inner_margin(Margin { left: 12, right: 12, top: 14, bottom: 10 }).show(ui, |ui| ui.vertical(|ui| {
                    ui.set_width(card_width - 24.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        kit::icon(ui, Icon::Star, 16.0, pal.accent_ink);
                        ui.label(bold("Recent bookmarks", 15.0).color(pal.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("All bookmarks").size(13.0).color(pal.accent_ink)).frame(false)).clicked() {
                                actions.push(Action::OpenInternal(browser::Internal::Bookmarks));
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (title, url) in &recent_marks {
                        link_row(ui, &pal, url.as_str(), title, &kit::site_name(url.as_str()), actions);
                    }
                }));
            };
            let show_pages = |ui: &mut egui::Ui, actions: &mut Vec<Action>| {
                kit::panel(&pal).inner_margin(Margin { left: 12, right: 12, top: 14, bottom: 10 }).show(ui, |ui| ui.vertical(|ui| {
                    ui.set_width(card_width - 24.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        kit::icon(ui, Icon::Clock, 16.0, pal.accent_ink);
                        ui.label(bold("Recently visited", 15.0).color(pal.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("All history").size(13.0).color(pal.accent_ink)).frame(false)).clicked() {
                                actions.push(Action::OpenInternal(browser::Internal::History));
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for entry in &recent_pages {
                        link_row(ui, &pal, &entry.url, &entry.title, &ago(entry.last()), actions);
                    }
                }));
            };
            if two {
                let mut later = Vec::new();
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    show_marks(ui);
                    show_pages(ui, &mut later);
                });
                actions.extend(later);
            } else {
                if !recent_marks.is_empty() {
                    show_marks(ui);
                    ui.add_space(16.0);
                }
                if !recent_pages.is_empty() {
                    let mut later = Vec::new();
                    show_pages(ui, &mut later);
                    actions.extend(later);
                }
            }
            ui.add_space(24.0);
        });
        pages.start_height = ui.cursor().min.y - started - top;
    });
    let corner = Rect::from_min_size(pos2(full.max.x - 4.0 * 40.0 - 14.0, full.min.y + 12.0), vec2(4.0 * 40.0, 36.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(corner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 4.0;
    let links: [(Icon, &str, Action); 4] = [
        (Icon::Clock, "History", Action::OpenInternal(browser::Internal::History)),
        (Icon::Star, "Bookmarks", Action::OpenInternal(browser::Internal::Bookmarks)),
        (Icon::Download, "Downloads", Action::OpenDownloads),
        (Icon::Gear, "Settings", Action::OpenSettings),
    ];
    for (icon, label, action) in links {
        if kit::icon_button_sized(&mut child, &pal, icon, label, 36.0, false).clicked() {
            actions.push(action);
        }
    }
}

fn header_actions<R>(ui: &mut egui::Ui, pal: &Pal, eyebrow: &str, title: &str, subtitle: &str, actions: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let width = ui.available_width();
    if width >= 720.0 {
        let left = ui.cursor().min.x;
        let title_rect = ui
            .vertical(|ui| {
                ui.set_width(width * 0.58);
                kit::page_title(ui, pal, eyebrow, title, subtitle);
            })
            .response
            .rect;
        let area = Rect::from_min_max(pos2(left + width * 0.4, title_rect.min.y + 18.0), pos2(left + width, title_rect.min.y + 58.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::right_to_left(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = 8.0;
        actions(&mut child)
    } else {
        kit::page_title(ui, pal, eyebrow, title, subtitle);
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            actions(ui)
        })
        .inner
    }
}

pub fn history_page(ui: &mut egui::Ui, state: &mut UiState, actions: &mut Vec<Action>) {
    let pal = kit::pal(ui);
    kit::style_page(ui, &pal);
    let full = fill_background(ui, &pal);
    let pages = &mut state.pages;
    let generation = history::generation();
    let seen = (generation, pages.history_search.clone());
    if pages.history_seen.as_ref() != Some(&seen) {
        let wanted = terms(&pages.history_search);
        let entries: Vec<history::Entry> = history::entries().into_iter().filter(|entry| matches(&wanted, &entry.url, &entry.title)).collect();
        pages.history_count = entries.len();
        let mut rows = Vec::new();
        let mut day = None;
        let mut header = 0;
        for entry in entries {
            let this = history::day_of(entry.last());
            if day != Some(this) {
                if let Some(Row::Entry(_, _, last)) = rows.last_mut() {
                    *last = true;
                }
                day = Some(this);
                header = rows.len();
                rows.push(Row::Day(history::day_label(this), 0));
                rows.push(Row::Entry(entry, true, false));
            } else {
                rows.push(Row::Entry(entry, false, false));
            }
            if let Some(Row::Day(_, count)) = rows.get_mut(header) {
                *count += 1;
            }
        }
        if let Some(Row::Entry(_, _, last)) = rows.last_mut() {
            *last = true;
        }
        pages.history_rows = rows;
        pages.history_seen = Some(seen);
    }
    let private = crate::instance::private();
    let mut open_clear = false;
    kit::centered(ui, 980.0, |ui| {
        ui.add_space(if ui.available_width() < 720.0 { 22.0 } else { 34.0 });
        let total = if pages.history_search.trim().is_empty() { "".to_string() } else { plural(pages.history_count, "page matches", "pages match") };
        let subtitle = if private { "Private windows do not keep history.".to_string() } else { "Pages you visited, newest first. Click one to open it in a new tab.".to_string() };
        header_actions(ui, &pal, "Library", "History", &subtitle, |ui| {
            if kit::tool_button(ui, &pal, Some(Icon::Broom), "Clear browsing data…", false, true).clicked() {
                open_clear = true;
            }
        });
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            let width = ui.available_width().min(460.0);
            kit::search_box(ui, &pal, &mut pages.history_search, "Search history", width);
            ui.add_space(8.0);
            ui.label(RichText::new(total).size(13.0).color(pal.muted));
        });
        ui.add_space(10.0);
    });
    if open_clear {
        pages.open_clear();
    }
    if pages.history_rows.is_empty() {
        kit::centered(ui, 980.0, |ui| {
            if !pages.history_search.trim().is_empty() {
                kit::empty_state(ui, &pal, Icon::Search, "Nothing matches", "Try other words, or part of the address.");
            } else if private {
                kit::empty_state(ui, &pal, Icon::Mask, "No history in private windows", "Pages you visit in this window are not remembered.");
            } else {
                kit::empty_state(ui, &pal, Icon::Clock, "No history yet", "Pages you visit will show up here, grouped by day.");
            }
        });
        return;
    }
    let mut delete: Vec<String> = Vec::new();
    let row_height = 54.0;
    egui::ScrollArea::vertical().id_salt("mimir-history-rows").auto_shrink([false, false]).show_rows(ui, row_height, pages.history_rows.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let area = Rect::from_min_max(pos2(full.min.x, ui.max_rect().min.y), pos2(full.max.x - 12.0, ui.max_rect().max.y));
        let (left, width) = kit::column(Rect::from_min_max(pos2(full.min.x, area.min.y), pos2(full.max.x, area.max.y)), 980.0);
        for index in range {
            let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::hover());
            let rect = Rect::from_min_max(pos2(left, whole.min.y), pos2((left + width).min(area.max.x), whole.max.y));
            match &pages.history_rows[index] {
                Row::Day(label, count) => {
                    let painter = ui.painter();
                    let base = rect.max.y - 14.0;
                    let drawn = text_at(painter, pos2(rect.min.x + 4.0, base), Align2::LEFT_BOTTOM, label, bold_font(16.0), pal.text, rect.width() * 0.6);
                    text_at(painter, pos2(drawn.max.x + 10.0, base - 1.0), Align2::LEFT_BOTTOM, &plural(*count, "page", "pages"), FontId::proportional(12.5), pal.muted, 120.0);
                },
                Row::Entry(entry, first, last) => {
                    paint_segment(ui, &pal, rect, *first, *last);
                    let id = egui::Id::unique(("mimir-history-row", &entry.url));
                    let response = ui.interact(rect.shrink2(vec2(1.0, 0.0)), id, Sense::click());
                    let hovered = ui.rect_contains_pointer(rect);
                    let painter = ui.painter();
                    if hovered {
                        painter.rect_filled(rect.shrink(4.0), CornerRadius::same(12), pal.hover);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if !first {
                        painter.rect_filled(Rect::from_min_size(pos2(rect.min.x + 76.0, rect.min.y), vec2(rect.width() - 92.0, 1.0)), 0.0, kit::shade(pal.stroke, pal.card, 0.35));
                    }
                    let narrow = rect.width() < 560.0;
                    let mut x = rect.min.x + 18.0;
                    if !narrow {
                        text_at(painter, pos2(x, rect.center().y), Align2::LEFT_CENTER, &history::clock(entry.last()), FontId::proportional(13.0), pal.muted, 50.0);
                        x += 56.0;
                    }
                    let tile = Rect::from_center_size(pos2(x + 16.0, rect.center().y), Vec2::splat(32.0));
                    kit::letter_tile(painter, &pal, tile, &entry.url, 9.0);
                    let text_left = tile.max.x + 14.0;
                    let right_room = if hovered { 92.0 } else { 20.0 };
                    let text_width = rect.max.x - text_left - right_room;
                    text_at(painter, pos2(text_left, rect.center().y - 9.0), Align2::LEFT_CENTER, entry.label(), FontId::proportional(14.5), pal.text, text_width);
                    let visits = entry.visits.len();
                    let mut detail = kit::site_name(&entry.url);
                    if narrow {
                        detail = format!("{} · {detail}", history::clock(entry.last()));
                    }
                    if visits > 1 {
                        detail.push_str(&format!("  ·  {visits} visits"));
                    }
                    text_at(painter, pos2(text_left, rect.center().y + 10.0), Align2::LEFT_CENTER, &detail, FontId::proportional(12.5), pal.muted, text_width);
                    if hovered {
                        let trash = Rect::from_center_size(pos2(rect.max.x - 30.0, rect.center().y), Vec2::splat(32.0));
                        let copy = trash.translate(vec2(-38.0, 0.0));
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(copy.union(trash)).layout(egui::Layout::left_to_right(egui::Align::Center)));
                        child.spacing_mut().item_spacing.x = 6.0;
                        if kit::icon_button(&mut child, &pal, Icon::Copy, "Copy link").clicked() {
                            ui.ctx().copy_text(entry.url.clone());
                        }
                        if kit::icon_button_sized(&mut child, &pal, Icon::Trash, "Remove from history", 32.0, true).clicked() {
                            delete.push(entry.url.clone());
                        }
                    }
                    let response = response.on_hover_text(&entry.url);
                    if response.clicked() || response.middle_clicked() {
                        if let Some(url) = open_url(&entry.url) {
                            actions.push(Action::GoNewTab(url));
                        }
                    }
                    let host = kit::site_name(&entry.url);
                    response.context_menu(|ui| {
                        if ui.button("Open in New Tab").clicked() {
                            if let Some(url) = open_url(&entry.url) {
                                actions.push(Action::GoNewTab(url));
                            }
                            ui.close();
                        }
                        if ui.button("Copy Link").clicked() {
                            ui.ctx().copy_text(entry.url.clone());
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Remove from History").clicked() {
                            delete.push(entry.url.clone());
                            ui.close();
                        }
                        if ui.button(format!("Remove Everything From {host}")).clicked() {
                            delete.extend(history::entries().into_iter().filter(|other| kit::site_name(&other.url) == host).map(|other| other.url));
                            ui.close();
                        }
                    });
                },
            }
        }
        ui.add_space(30.0);
    });
    for url in delete {
        history::delete(&url);
    }
}

fn drop_line(ui: &egui::Ui, pal: &Pal, rect: Rect, before: bool) {
    let y = if before { rect.top() } else { rect.bottom() };
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mimir-bookmark-drop")));
    painter.line_segment([pos2(rect.left() + 10.0, y), pos2(rect.right() - 10.0, y)], Stroke::new(3.0, pal.accent));
    painter.circle_filled(pos2(rect.left() + 10.0, y), 4.5, pal.accent);
}

fn item_drop(ui: &egui::Ui, pal: &Pal, response: &egui::Response, index: usize, changes: &mut Vec<BookmarkChange>) {
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let before = pointer.is_some_and(|pos| pos.y < response.rect.center().y);
    if let Some(payload) = response.dnd_hover_payload::<BookmarkDrag>() {
        if !matches!(&*payload, BookmarkDrag::Item(dragged) if *dragged == index) {
            drop_line(ui, pal, response.rect, before);
        }
    }
    if let Some(payload) = response.dnd_release_payload::<BookmarkDrag>() {
        let payload = (*payload).clone();
        if !matches!(&payload, BookmarkDrag::Item(dragged) if *dragged == index) {
            changes.push(if before { BookmarkChange::Before(payload, index) } else { BookmarkChange::After(payload, index) });
        }
    }
}

fn folder_drop(ui: &egui::Ui, pal: &Pal, response: &egui::Response, folder: &str, changes: &mut Vec<BookmarkChange>) {
    if let Some(payload) = response.dnd_hover_payload::<BookmarkDrag>() {
        if !matches!(&*payload, BookmarkDrag::Folder(path) if path == folder) {
            ui.painter().rect_filled(response.rect, CornerRadius::same(10), pal.accent.gamma_multiply(0.14));
            ui.painter().rect_stroke(response.rect, CornerRadius::same(10), Stroke::new(2.0, pal.accent), StrokeKind::Inside);
        }
    }
    if let Some(payload) = response.dnd_release_payload::<BookmarkDrag>() {
        let payload = (*payload).clone();
        if !matches!(&payload, BookmarkDrag::Folder(path) if path == folder || folder.starts_with(&format!("{path}/"))) {
            changes.push(BookmarkChange::Into(payload, folder.to_string()));
        }
    }
}

fn drag_ghost(ctx: &Context, pal: &Pal, bookmarks: &crate::bookmarks::Bookmarks) {
    let Some(payload) = egui::DragAndDrop::payload::<BookmarkDrag>(ctx) else {
        return;
    };
    let Some(pointer) = ctx.pointer_latest_pos() else {
        return;
    };
    let label = match &*payload {
        BookmarkDrag::Item(index) => bookmarks.items.get(*index).map(|(title, _)| title.clone()).unwrap_or_default(),
        BookmarkDrag::Folder(path) => crate::bookmarks::name_of(path).to_string(),
    };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("mimir-bookmark-ghost")));
    let galley = one_line(&painter, &label, FontId::proportional(13.5), pal.text, 260.0);
    let rect = Rect::from_min_size(pointer + vec2(14.0, 10.0), galley.size() + vec2(44.0, 16.0));
    painter.rect_filled(rect.translate(vec2(0.0, 4.0)), CornerRadius::same(10), Color32::from_black_alpha(if pal.dark { 90 } else { 30 }));
    painter.rect_filled(rect, CornerRadius::same(10), pal.card);
    painter.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.5, pal.accent), StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(rect.min.x + 17.0, rect.center().y), Vec2::splat(16.0));
    paint_icon(&painter, icon, if matches!(&*payload, BookmarkDrag::Folder(_)) { Icon::Folder } else { Icon::Star }, pal.accent_ink, 1.7);
    painter.galley(pos2(rect.min.x + 32.0, rect.center().y - galley.size().y / 2.0), galley, pal.text);
}

fn folder_label(folder: &str) -> String {
    if folder.is_empty() { "Bookmarks bar".into() } else { crate::bookmarks::name_of(folder).to_string() }
}

fn folder_row(ui: &mut egui::Ui, pal: &Pal, icon: Icon, label: &str, count: usize, depth: usize, chosen: bool, drag: Option<&str>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), if drag.is_some() { Sense::click_and_drag() } else { Sense::click() });
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, chosen, label));
    let painter = ui.painter();
    if chosen {
        painter.rect_filled(rect, CornerRadius::same(10), pal.chosen);
        painter.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, rect.height() - 16.0)), CornerRadius::same(2), pal.accent);
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(10), pal.hover);
    }
    let x = rect.min.x + 12.0 + depth as f32 * 16.0;
    paint_icon(painter, Rect::from_center_size(pos2(x + 8.0, rect.center().y), Vec2::splat(17.0)), icon, if chosen { pal.accent_ink } else { pal.muted }, 1.7);
    let badge = kit::count_badge(painter, pal, pos2(rect.max.x - 8.0, rect.center().y), &count.to_string(), chosen);
    text_at(painter, pos2(x + 26.0, rect.center().y), Align2::LEFT_CENTER, label, if chosen { bold_font(14.0) } else { FontId::proportional(14.0) }, if chosen { pal.text } else { pal.soft }, badge.min.x - x - 34.0);
    if let Some(path) = drag {
        if response.drag_started() {
            response.dnd_set_drag_payload(BookmarkDrag::Folder(path.to_string()));
        }
    }
    response
}

fn folder_pill(ui: &mut egui::Ui, pal: &Pal, label: &str, chosen: bool) -> egui::Response {
    let text = if chosen { bold(label, 13.5).color(pal.text) } else { RichText::new(label).size(13.5).color(pal.soft) };
    ui.add(egui::Button::new(text).fill(if chosen { pal.chosen } else { pal.tile }).stroke(if chosen { Stroke::new(1.5, pal.accent) } else { Stroke::new(1.0, pal.tile_stroke) }).corner_radius(CornerRadius::same(16)).min_size(vec2(0.0, 32.0)))
}

pub fn bookmarks_page(ui: &mut egui::Ui, state: &mut UiState, actions: &mut Vec<Action>) {
    let pal = kit::pal(ui);
    kit::style_page(ui, &pal);
    let full = fill_background(ui, &pal);
    let UiState { pages, bookmarks, notice, .. } = state;
    let mut changes: Vec<BookmarkChange> = Vec::new();
    let folders = bookmarks.all_folders();
    if let Some(view) = pages.folder_view.clone() {
        if !view.is_empty() && !folders.contains(&view) {
            pages.folder_view = None;
        }
    }
    let wide = full.width() >= 820.0;
    kit::centered(ui, 1180.0, |ui| {
        ui.add_space(if ui.available_width() < 720.0 { 22.0 } else { 34.0 });
        let subtitle = format!("{} in {}. Drag the grip to reorder, or drop onto a folder.", plural(bookmarks.items.len(), "bookmark", "bookmarks"), plural(folders.len() + 1, "folder", "folders"));
        header_actions(ui, &pal, "Library", "Bookmarks", &subtitle, |ui| {
            if kit::tool_button(ui, &pal, Some(Icon::Plus), "New folder", true, true).clicked() {
                pages.new_folder = Some(String::new());
            }
            if kit::tool_button(ui, &pal, Some(Icon::Export), "Export…", false, !bookmarks.items.is_empty()).on_hover_text("Save as an HTML file that Firefox and Chrome can import, with folders").clicked() {
                if let Some(path) = rfd::FileDialog::new().set_title("Export Bookmarks").set_file_name("bookmarks.html").add_filter("Bookmarks file", &["html", "htm"]).save_file() {
                    *notice = Some(match std::fs::write(&path, bookmarks.export_html()) {
                        Ok(()) => format!("{} exported to {}.", plural(bookmarks.items.len(), "bookmark", "bookmarks"), path.display()),
                        Err(error) => format!("Could not export bookmarks: {error}"),
                    });
                }
            }
            if kit::tool_button(ui, &pal, Some(Icon::Import), "Import…", false, true).on_hover_text("Read a bookmarks HTML file exported from Firefox, Chrome or another browser, with its folders").clicked() {
                if let Some(path) = rfd::FileDialog::new().set_title("Import Bookmarks").add_filter("Bookmarks file", &["html", "htm"]).pick_file() {
                    *notice = Some(match std::fs::read(&path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()) {
                        Ok(text) => match bookmarks.import_html(&text) {
                            Ok(added) => format!("{} imported.", plural(added, "new bookmark", "new bookmarks")),
                            Err(error) => format!("Could not import bookmarks: {error}"),
                        },
                        Err(error) => format!("Could not read {}: {error}", path.display()),
                    });
                }
            }
        });
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            let width = ui.available_width().min(460.0);
            kit::search_box(ui, &pal, &mut pages.bookmark_search, "Search all bookmarks", width);
        });
        ui.add_space(16.0);
        let height = (full.max.y - ui.cursor().min.y - 20.0).max(240.0);
        if wide {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                ui.allocate_ui_with_layout(vec2(268.0, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    folder_pane(ui, &pal, pages, bookmarks, notice, &folders, &mut changes, height);
                });
                ui.allocate_ui_with_layout(vec2(ui.available_width(), height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(ui.available_width());
                    list_pane(ui, &pal, pages, bookmarks, notice, &folders, actions, &mut changes);
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let all = folder_pill(ui, &pal, &format!("All  {}", bookmarks.items.len()), pages.folder_view.is_none());
                if all.clicked() {
                    pages.folder_view = None;
                }
                let bar = folder_pill(ui, &pal, &format!("Bookmarks bar  {}", bookmarks.items_in("").len()), pages.folder_view.as_deref() == Some(""));
                if bar.clicked() {
                    pages.folder_view = Some(String::new());
                }
                folder_drop(ui, &pal, &bar, "", &mut changes);
                for folder in &folders {
                    let pill = folder_pill(ui, &pal, &format!("{}  {}", crate::bookmarks::name_of(folder), bookmarks.count_in(folder)), pages.folder_view.as_deref() == Some(folder.as_str()));
                    if pill.clicked() {
                        pages.folder_view = Some(folder.clone());
                    }
                    folder_drop(ui, &pal, &pill, folder, &mut changes);
                }
            });
            ui.add_space(12.0);
            if pages.new_folder.is_some() {
                new_folder_box(ui, &pal, pages, bookmarks, notice);
                ui.add_space(12.0);
            }
            list_pane(ui, &pal, pages, bookmarks, notice, &folders, actions, &mut changes);
        }
    });
    drag_ghost(ui.ctx(), &pal, bookmarks);
    crate::ui::apply_bookmark_changes(bookmarks, changes, notice);
}

fn new_folder_box(ui: &mut egui::Ui, pal: &Pal, pages: &mut Pages, bookmarks: &mut crate::bookmarks::Bookmarks, notice: &mut Option<String>) {
    let Some(name) = pages.new_folder.as_mut() else {
        return;
    };
    let parent = pages.folder_view.clone().unwrap_or_default();
    let mut close = false;
    egui::Frame::new().fill(pal.hero).stroke(Stroke::new(1.0, pal.hero_stroke)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(bold(if parent.is_empty() { "New folder".to_string() } else { format!("New folder in {}", crate::bookmarks::name_of(&parent)) }, 13.0).color(pal.text));
        ui.add_space(4.0);
        let field = kit::input(ui, pal, name, ui.available_width() - 24.0, "Folder name");
        let enter = (field.has_focus() || field.lost_focus()) && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if !enter {
            field.request_focus();
        }
        close = ui.input(|input| input.key_pressed(egui::Key::Escape));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if (kit::tool_button(ui, pal, None, "Create", true, !name.trim().is_empty()).clicked() || enter) && !name.trim().is_empty() {
                let path = if parent.is_empty() { name.trim().replace('/', "-") } else { format!("{parent}/{}", name.trim().replace('/', "-")) };
                match bookmarks.create_folder(&path) {
                    Ok(path) => pages.folder_view = Some(path),
                    Err(error) => *notice = Some(format!("Could not create the folder: {error}")),
                }
                close = true;
            }
            if kit::tool_button(ui, pal, None, "Cancel", false, true).clicked() {
                close = true;
            }
        });
    });
    if close {
        pages.new_folder = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn folder_pane(ui: &mut egui::Ui, pal: &Pal, pages: &mut Pages, bookmarks: &mut crate::bookmarks::Bookmarks, notice: &mut Option<String>, folders: &[String], changes: &mut Vec<BookmarkChange>, height: f32) {
    kit::panel(pal).inner_margin(Margin::same(10)).show(ui, |ui| {
        ui.set_width(248.0);
        ui.set_min_height((height - 22.0).min(520.0));
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            kit::section_label(ui, pal, "Folders");
        });
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        if folder_row(ui, pal, Icon::Grid, "All bookmarks", bookmarks.items.len(), 0, pages.folder_view.is_none(), None).clicked() {
            pages.folder_view = None;
        }
        let bar = folder_row(ui, pal, Icon::Star, "Bookmarks bar", bookmarks.items_in("").len(), 0, pages.folder_view.as_deref() == Some(""), None);
        if bar.clicked() {
            pages.folder_view = Some(String::new());
        }
        folder_drop(ui, pal, &bar, "", changes);
        egui::ScrollArea::vertical().id_salt("mimir-folder-list").max_height((height - 170.0).max(120.0)).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for folder in folders {
                let depth = folder.matches('/').count() + 1;
                let response = folder_row(ui, pal, Icon::Folder, crate::bookmarks::name_of(folder), bookmarks.count_in(folder), depth, pages.folder_view.as_deref() == Some(folder.as_str()), Some(folder));
                let response = response.on_hover_text("Drag onto another folder to move it");
                if response.clicked() {
                    pages.folder_view = Some(folder.clone());
                }
                folder_drop(ui, pal, &response, folder, changes);
            }
        });
        if pages.new_folder.is_some() {
            ui.add_space(8.0);
            new_folder_box(ui, pal, pages, bookmarks, notice);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn list_pane(ui: &mut egui::Ui, pal: &Pal, pages: &mut Pages, bookmarks: &mut crate::bookmarks::Bookmarks, notice: &mut Option<String>, folders: &[String], actions: &mut Vec<Action>, changes: &mut Vec<BookmarkChange>) {
    let wanted = terms(&pages.bookmark_search);
    let searching = !wanted.is_empty();
    let view = pages.folder_view.clone();
    let title = if searching {
        "Search results".to_string()
    } else {
        match &view {
            None => "All bookmarks".to_string(),
            Some(folder) => folder_label(folder),
        }
    };
    let shown: Vec<usize> = if searching {
        (0..bookmarks.items.len())
            .filter(|index| {
                let (title, url) = &bookmarks.items[*index];
                matches(&wanted, url.as_str(), title)
            })
            .collect()
    } else {
        match &view {
            None => (0..bookmarks.items.len()).collect(),
            Some(folder) => bookmarks.items_in(folder),
        }
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let renaming = view.as_ref().is_some_and(|view| pages.renaming.as_ref().is_some_and(|(path, _)| path == view));
        if renaming && !searching {
            let mut done = false;
            if let Some((path, name)) = pages.renaming.as_mut() {
                let field = kit::input(ui, pal, name, 260.0, "Folder name");
                let enter = (field.has_focus() || field.lost_focus()) && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if !enter {
                    field.request_focus();
                }
                if kit::tool_button(ui, pal, None, "Rename", true, !name.trim().is_empty()).clicked() || enter {
                    match bookmarks.rename_folder(path, name) {
                        Ok(renamed) => pages.folder_view = Some(renamed),
                        Err(error) => *notice = Some(format!("Could not rename the folder: {error}")),
                    }
                    done = true;
                }
                if kit::tool_button(ui, pal, None, "Cancel", false, true).clicked() || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    done = true;
                }
            }
            if done {
                pages.renaming = None;
            }
        } else {
            if let Some(folder) = view.as_ref().filter(|folder| !folder.is_empty() && !searching) {
                let parent = crate::bookmarks::parent_of(folder);
                if !parent.is_empty() {
                    ui.label(RichText::new(format!("{} ›", parent.replace('/', " › "))).size(15.0).color(pal.muted));
                }
            }
            ui.label(bold(&title, 19.0).color(pal.text));
            ui.label(RichText::new(plural(shown.len(), "bookmark", "bookmarks")).size(13.0).color(pal.muted));
        }
        if !renaming && !searching {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if let Some(folder) = view.clone() {
                    if !folder.is_empty() {
                        if kit::icon_button_sized(ui, pal, Icon::Trash, "Delete folder", 34.0, true).clicked() {
                            pages.confirm_folder_delete = Some(folder.clone());
                        }
                        if kit::icon_button_sized(ui, pal, Icon::Pencil, "Rename folder", 34.0, false).clicked() {
                            pages.renaming = Some((folder.clone(), crate::bookmarks::name_of(&folder).to_string()));
                        }
                    }
                    let inside = bookmarks.items_in(&folder);
                    if !inside.is_empty() && kit::tool_button(ui, pal, Some(Icon::External), "Open all", false, true).on_hover_text("Open every bookmark in this folder in new tabs").clicked() {
                        for index in inside {
                            actions.push(Action::GoNewTab(bookmarks.items[index].1.to_string()));
                        }
                    }
                }
            });
        }
    });
    if let Some(view) = view.as_ref().filter(|view| pages.confirm_folder_delete.as_deref() == Some(view.as_str())) {
        ui.add_space(8.0);
        egui::Frame::new().fill(kit::shade(pal.card, pal.danger, 0.08)).stroke(Stroke::new(1.0, kit::shade(pal.stroke, pal.danger, 0.4))).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(bold(format!("Delete \u{201c}{}\u{201d}?", crate::bookmarks::name_of(view)), 15.0).color(pal.text));
            ui.label(RichText::new(format!("It holds {}. You can keep them by moving them to the folder above.", plural(bookmarks.count_in(view), "bookmark", "bookmarks"))).size(13.0).color(pal.muted));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if kit::tool_button(ui, pal, None, "Keep its bookmarks", true, true).on_hover_text("Moves its bookmarks to the folder above").clicked() {
                    if let Err(error) = bookmarks.delete_folder(view, true) {
                        *notice = Some(format!("Could not delete the folder: {error}"));
                    }
                    pages.confirm_folder_delete = None;
                    pages.folder_view = Some(crate::bookmarks::parent_of(view));
                }
                if kit::danger_button(ui, pal, "Delete everything") {
                    if let Err(error) = bookmarks.delete_folder(view, false) {
                        *notice = Some(format!("Could not delete the folder: {error}"));
                    }
                    pages.confirm_folder_delete = None;
                    pages.folder_view = Some(crate::bookmarks::parent_of(view));
                }
                if kit::tool_button(ui, pal, None, "Cancel", false, true).clicked() {
                    pages.confirm_folder_delete = None;
                }
            });
        });
    }
    ui.add_space(10.0);
    if bookmarks.items.is_empty() {
        kit::panel(pal).show(ui, |ui| {
            ui.set_width(ui.available_width());
            kit::empty_state(ui, pal, Icon::Star, "No bookmarks yet", "Add one with the star in the address bar or Ctrl+D, or import a file from another browser.");
        });
        return;
    }
    if shown.is_empty() {
        let frame = kit::panel(pal).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if searching {
                kit::empty_state(ui, pal, Icon::Search, "No bookmarks match", "Try other words, or part of the address.");
            } else {
                kit::empty_state(ui, pal, Icon::Folder, "This folder is empty", "Drag bookmarks here, or onto the folder in the list.");
            }
        });
        if let Some(folder) = view.as_ref().filter(|_| !searching) {
            folder_drop(ui, pal, &frame.response.interact(Sense::hover()), folder, changes);
        }
        return;
    }
    let mut edit_result: Option<Result<(), String>> = None;
    let count = shown.len();
    egui::ScrollArea::vertical().id_salt("mimir-bookmark-rows").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (position, index) in shown.into_iter().enumerate() {
            let (title, url) = bookmarks.items[index].clone();
            let folder = bookmarks.folder_of(index).to_string();
            let first = position == 0;
            let last = position + 1 == count;
            let editing = pages.editing.as_ref().is_some_and(|(at, _, _)| *at == index);
            let width = ui.available_width() - 4.0;
            if editing {
                let top = ui.cursor().min;
                let background = ui.painter().add(egui::Shape::Noop);
                let shown = egui::Frame::new().inner_margin(Margin { left: 18, right: 18, top: 14, bottom: 14 }).show(ui, |ui| {
                    ui.set_width(width - 36.0);
                    if let Some((_, name, address)) = pages.editing.as_mut() {
                        let field_width = (ui.available_width() - 100.0).max(160.0);
                        ui.horizontal(|ui| {
                            ui.add_sized([80.0, 34.0], egui::Label::new(RichText::new("Name").size(13.5).color(pal.soft)));
                            kit::input(ui, pal, name, field_width, "Name");
                        });
                        ui.horizontal(|ui| {
                            ui.add_sized([80.0, 34.0], egui::Label::new(RichText::new("Address").size(13.5).color(pal.soft)));
                            let field = kit::input(ui, pal, address, field_width, "https://");
                            if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                                edit_result = Some(bookmarks.update(index, &name.clone(), &address.clone()));
                            }
                        });
                        if let Some(error) = &pages.edit_error {
                            ui.label(kit::danger_text(pal, error));
                        }
                        let mut cancel = false;
                        ui.horizontal(|ui| {
                            ui.add_space(88.0);
                            if kit::tool_button(ui, pal, None, "Save", true, true).clicked() {
                                edit_result = Some(bookmarks.update(index, &name.clone(), &address.clone()));
                            }
                            if kit::tool_button(ui, pal, None, "Cancel", false, true).clicked() || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                                cancel = true;
                            }
                        });
                        if cancel {
                            pages.editing = None;
                            pages.edit_error = None;
                        }
                    }
                });
                let rect = Rect::from_min_size(top, vec2(width, shown.response.rect.height()));
                ui.painter().set(background, egui::Shape::rect_filled(rect, segment_radius(first, last, 16), pal.card));
                ui.painter().rect_stroke(rect.shrink(3.0), CornerRadius::same(12), Stroke::new(1.5, pal.accent), StrokeKind::Inside);
                continue;
            }
            let (rect, _) = ui.allocate_exact_size(vec2(width, 58.0), Sense::hover());
            paint_segment(ui, pal, rect, first, last);
            let row = ui.interact(rect, egui::Id::unique(("mimir-bookmark-row", index)), Sense::click());
            let hovered = ui.rect_contains_pointer(rect);
            let painter = ui.painter();
            if hovered {
                painter.rect_filled(rect.shrink(4.0), CornerRadius::same(12), pal.hover);
            }
            if !first {
                painter.rect_filled(Rect::from_min_size(pos2(rect.min.x + 84.0, rect.min.y), vec2(rect.width() - 100.0, 1.0)), 0.0, kit::shade(pal.stroke, pal.card, 0.35));
            }
            let grip_rect = Rect::from_center_size(pos2(rect.min.x + 20.0, rect.center().y), vec2(20.0, 34.0));
            let grip = ui.interact(grip_rect, egui::Id::unique(("mimir-bookmark-grip", index)), Sense::drag());
            let dot = if grip.hovered() || grip.dragged() { pal.accent_ink } else if hovered { pal.muted } else { kit::shade(pal.muted, pal.card, 0.45) };
            for line in 0..3 {
                for column in 0..2 {
                    ui.painter().circle_filled(grip_rect.center() + vec2(column as f32 * 6.0 - 3.0, line as f32 * 6.0 - 6.0), 1.6, dot);
                }
            }
            let grip = grip.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text("Drag to reorder or move into a folder");
            if grip.drag_started() {
                grip.dnd_set_drag_payload(BookmarkDrag::Item(index));
            }
            if grip.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            let painter = ui.painter();
            let tile = Rect::from_center_size(pos2(rect.min.x + 56.0, rect.center().y), Vec2::splat(32.0));
            kit::letter_tile(painter, pal, tile, url.as_str(), 9.0);
            let combo_width = if width >= 640.0 { 160.0 } else { 0.0 };
            let buttons = if hovered { 80.0 } else { 0.0 };
            let text_left = tile.max.x + 14.0;
            let text_width = rect.max.x - text_left - combo_width - buttons - 24.0;
            text_at(painter, pos2(text_left, rect.center().y - 9.0), Align2::LEFT_CENTER, &title, FontId::proportional(14.5), pal.text, text_width);
            let place = if folder.is_empty() || pages.folder_view.as_deref() == Some(folder.as_str()) { String::new() } else { format!("{}  ·  ", folder.replace('/', " › ")) };
            text_at(painter, pos2(text_left, rect.center().y + 10.0), Align2::LEFT_CENTER, &format!("{place}{}", browser::display_url(&url)), FontId::proportional(12.5), pal.muted, text_width);
            let right = Rect::from_min_max(pos2(rect.max.x - combo_width - buttons - 14.0, rect.min.y), pos2(rect.max.x - 12.0, rect.max.y));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::right_to_left(egui::Align::Center)));
            child.spacing_mut().item_spacing.x = 6.0;
            if hovered {
                if kit::icon_button_sized(&mut child, pal, Icon::Trash, "Delete", 32.0, true).clicked() {
                    changes.push(BookmarkChange::Remove(index));
                }
                if kit::icon_button(&mut child, pal, Icon::Pencil, "Edit").clicked() {
                    pages.editing = Some((index, title.clone(), url.to_string()));
                    pages.edit_error = None;
                }
            }
            if combo_width > 0.0 {
                egui::ComboBox::from_id_salt(("mimir-bookmark-folder", index)).width(combo_width - 12.0).selected_text(RichText::new(folder_label(&folder)).size(13.0).color(pal.soft)).show_ui(&mut child, |ui| {
                    if ui.selectable_label(folder.is_empty(), "Bookmarks bar").clicked() && !folder.is_empty() {
                        changes.push(BookmarkChange::Into(BookmarkDrag::Item(index), String::new()));
                    }
                    for option in folders {
                        let depth = option.matches('/').count();
                        let label = format!("{}{}", "    ".repeat(depth), crate::bookmarks::name_of(option));
                        if ui.selectable_label(folder == *option, label).clicked() && folder != *option {
                            changes.push(BookmarkChange::Into(BookmarkDrag::Item(index), option.clone()));
                        }
                    }
                });
            }
            let row = row.on_hover_text(url.as_str());
            if row.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if row.clicked() || row.middle_clicked() {
                actions.push(Action::GoNewTab(url.to_string()));
            }
            row.context_menu(|ui| {
                if ui.button("Open in New Tab").clicked() {
                    actions.push(Action::GoNewTab(url.to_string()));
                    ui.close();
                }
                if ui.button("Copy Address").clicked() {
                    ui.ctx().copy_text(url.to_string());
                    ui.close();
                }
                ui.separator();
                if ui.button("Edit").clicked() {
                    pages.editing = Some((index, title.clone(), url.to_string()));
                    pages.edit_error = None;
                    ui.close();
                }
                if ui.button("Delete").clicked() {
                    changes.push(BookmarkChange::Remove(index));
                    ui.close();
                }
            });
            item_drop(ui, pal, &row, index, changes);
        }
        ui.add_space(24.0);
    });
    if let Some(result) = edit_result {
        match result {
            Ok(()) => {
                pages.editing = None;
                pages.edit_error = None;
            },
            Err(error) => pages.edit_error = Some(error),
        }
    }
}

fn progress_bar(painter: &egui::Painter, pal: &Pal, rect: Rect, fraction: Option<f32>, color: Color32, time: f64) {
    painter.rect_filled(rect, CornerRadius::same(4), pal.off_track);
    match fraction {
        Some(fraction) => {
            let width = (rect.width() * fraction.clamp(0.0, 1.0)).max(if fraction > 0.0 { rect.height() } else { 0.0 });
            if width > 0.0 {
                painter.rect_filled(Rect::from_min_size(rect.min, vec2(width, rect.height())), CornerRadius::same(4), color);
            }
        },
        None => {
            let span = rect.width() * 0.28;
            let travel = ((time * 0.8).fract() as f32) * (rect.width() + span) - span;
            let bar = Rect::from_min_max(pos2((rect.min.x + travel).max(rect.min.x), rect.min.y), pos2((rect.min.x + travel + span).min(rect.max.x), rect.max.y));
            if bar.width() > 0.0 {
                painter.rect_filled(bar, CornerRadius::same(4), color);
            }
        },
    }
}

fn file_kind(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "zip" | "gz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "tar" | "tgz" => "ZIP",
        "pdf" => "PDF",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" | "bmp" => "IMG",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "VID",
        "mp3" | "flac" | "ogg" | "wav" | "opus" | "m4a" => "AUD",
        "iso" | "img" => "ISO",
        "deb" | "rpm" | "appimage" | "exe" | "msi" | "flatpak" => "APP",
        "txt" | "md" | "doc" | "docx" | "odt" | "rtf" => "DOC",
        "torrent" => "BT",
        _ => "",
    }
}

fn file_tile(painter: &egui::Painter, pal: &Pal, rect: Rect, name: &str, tint: Color32) {
    painter.rect_filled(rect, CornerRadius::same(12), kit::shade(pal.tile, tint, if pal.dark { 0.22 } else { 0.16 }));
    let kind = file_kind(name);
    paint_icon(painter, Rect::from_center_size(rect.center() - vec2(0.0, if kind.is_empty() { 0.0 } else { 4.0 }), Vec2::splat(if kind.is_empty() { 22.0 } else { 20.0 })), Icon::File, tint, 1.7);
    if !kind.is_empty() {
        painter.text(pos2(rect.center().x, rect.max.y - 9.0), Align2::CENTER_CENTER, kind, bold_font(8.5), tint);
    }
}

fn download_more(ui: &mut egui::Ui, pal: &Pal, entry: &downloads::Item) {
    let id = entry.id;
    let button = kit::icon_button(ui, pal, Icon::Dots, "More");
    egui::Popup::menu(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_min_width(250.0);
        if !entry.finished() {
            if ui.button("Start Now").on_hover_text("Start this one next, ahead of the queue").clicked() {
                downloads::start_now(id);
                ui.close();
            }
            if ui.button("Earlier in Queue").clicked() {
                downloads::move_in_queue(id, true);
            }
            if ui.button("Later in Queue").clicked() {
                downloads::move_in_queue(id, false);
            }
            ui.separator();
            ui.label(RichText::new("Speed limit for this file").small().strong());
            let limit_id = egui::Id::unique(("mimir-limit", id));
            let mut kilobytes = ui.data_mut(|data| data.get_temp::<u64>(limit_id)).unwrap_or(entry.limit.map(|limit| limit / 1024).unwrap_or(0));
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut kilobytes).range(0..=1_000_000).suffix(" KB/s").speed(16.0));
                if ui.button("Set").clicked() {
                    downloads::set_limit(id, (kilobytes > 0).then_some(kilobytes * 1024));
                    ui.close();
                }
            });
            ui.label(RichText::new("0 means no limit").small().weak());
            ui.data_mut(|data| data.insert_temp(limit_id, kilobytes));
            ui.separator();
        }
        if !entry.finished() || entry.expired {
            ui.label(RichText::new("Use a new link").small().strong());
            let link_id = egui::Id::unique(("mimir-new-link", id));
            let mut link = ui.data_mut(|data| data.get_temp::<String>(link_id)).unwrap_or_default();
            ui.add(egui::TextEdit::singleline(&mut link).hint_text("Paste the new download link").desired_width(236.0));
            let parsed = url::Url::parse(link.trim()).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
            if ui.add_enabled(parsed.is_some(), egui::Button::new("Continue With This Link")).clicked() {
                if let Some(url) = parsed {
                    downloads::refresh_link(id, url);
                    link.clear();
                    ui.close();
                }
            }
            ui.label(RichText::new("For when the old link expired. The download continues where it stopped.").small().weak());
            ui.data_mut(|data| data.insert_temp(link_id, link));
            ui.separator();
        }
        if ui.button("Copy Link").clicked() {
            ui.ctx().copy_text(entry.url.to_string());
            ui.close();
        }
        if ui.button("Show in Folder").clicked() {
            downloads::show_in_folder(&entry.path);
            ui.close();
        }
    });
}

fn row_frame<R>(ui: &mut egui::Ui, pal: &Pal, first: bool, last: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let background = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().min;
    let width = ui.available_width();
    let inner = egui::Frame::new().inner_margin(Margin { left: 16, right: 14, top: 14, bottom: 14 }).show(ui, |ui| {
        ui.set_width(width - 30.0);
        add(ui)
    });
    let rect = Rect::from_min_size(top, vec2(width, inner.response.rect.height()));
    ui.painter().set(background, egui::Shape::rect_filled(rect, segment_radius(first, last, 16), pal.card));
    let outline = Rect::from_min_max(pos2(rect.min.x, if first { rect.min.y } else { rect.min.y - 20.0 }), pos2(rect.max.x, if last { rect.max.y } else { rect.max.y + 20.0 }));
    ui.painter().with_clip_rect(rect.expand2(vec2(1.0, 0.0))).rect_stroke(outline, CornerRadius::same(16), Stroke::new(1.0, pal.stroke), StrokeKind::Inside);
    if !first {
        ui.painter().rect_filled(Rect::from_min_size(pos2(rect.min.x + 74.0, rect.min.y), vec2(rect.width() - 90.0, 1.0)), 0.0, kit::shade(pal.stroke, pal.card, 0.35));
    }
    inner.inner
}

fn status_parts(entry: &downloads::Item) -> (String, Color32Kind) {
    let mut status = entry.status();
    if entry.state == downloads::State::Queued {
        if let Some(position) = downloads::queue_position(entry.id) {
            status = format!("Queued, number {position} · {}", entry.status().trim_start_matches("Queued · "));
        }
    }
    if let Some(host) = entry.url.host_str() {
        status.push_str(&format!(" · {host}"));
    }
    let kind = match &entry.state {
        downloads::State::Failed(_) => Color32Kind::Danger,
        downloads::State::Running | downloads::State::Waiting(_) => Color32Kind::Accent,
        _ => Color32Kind::Muted,
    };
    (status, kind)
}

#[derive(Clone, Copy, PartialEq)]
enum Color32Kind {
    Accent,
    Danger,
    Muted,
}

fn download_entry(ui: &mut egui::Ui, pal: &Pal, entry: &downloads::Item) {
    let missing = entry.state == downloads::State::Done && !entry.path.exists();
    let (status, kind) = status_parts(entry);
    let tint = match kind {
        Color32Kind::Danger => pal.danger,
        Color32Kind::Accent => pal.accent_ink,
        Color32Kind::Muted if entry.state == downloads::State::Done && !missing => pal.accent_ink,
        Color32Kind::Muted => pal.muted,
    };
    ui.horizontal(|ui| {
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
        file_tile(ui.painter(), pal, tile, &entry.name, tint);
        ui.add_space(6.0);
        let buttons = 4.0 * 38.0;
        let text_width = (ui.available_width() - buttons).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(text_width);
            ui.spacing_mut().item_spacing.y = 5.0;
            let name_color = if missing || matches!(entry.state, downloads::State::Cancelled) { pal.muted } else { pal.text };
            let (rect, response) = ui.allocate_exact_size(vec2(text_width, 20.0), Sense::click());
            let shown = text_at(ui.painter(), pos2(rect.min.x, rect.center().y), Align2::LEFT_CENTER, &entry.name, bold_font(14.5), name_color, text_width - 130.0);
            if missing {
                text_at(ui.painter(), pos2(shown.max.x + 8.0, rect.center().y), Align2::LEFT_CENTER, "moved or deleted", FontId::proportional(12.0), pal.danger, 120.0);
            }
            let response = response.on_hover_text(entry.path.display().to_string());
            if response.double_clicked() && entry.state == downloads::State::Done && !missing {
                downloads::open(&entry.path);
            }
            if !entry.finished() {
                let (bar, _) = ui.allocate_exact_size(vec2(text_width, 6.0), Sense::hover());
                let color = if entry.state == downloads::State::Paused || entry.state == downloads::State::Queued { pal.muted } else { pal.accent };
                let indeterminate = entry.active() && entry.fraction().is_none();
                progress_bar(ui.painter(), pal, bar, if indeterminate { None } else { Some(entry.fraction().unwrap_or(0.0)) }, color, ui.input(|input| input.time));
                if indeterminate {
                    ui.ctx().request_repaint();
                }
            }
            let status_color = match kind {
                Color32Kind::Danger => pal.danger,
                _ => pal.muted,
            };
            let (line, _) = ui.allocate_exact_size(vec2(text_width, 16.0), Sense::hover());
            text_at(ui.painter(), pos2(line.min.x, line.center().y), Align2::LEFT_CENTER, &status, FontId::proportional(12.5), status_color, text_width);
            if let Some(note) = &entry.note {
                ui.add(egui::Label::new(RichText::new(note).size(12.5).color(pal.accent_ink)).wrap());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let id = entry.id;
            match &entry.state {
                downloads::State::Done => {
                    if kit::icon_button_sized(ui, pal, Icon::Trash, "Remove from the list", 32.0, true).clicked() {
                        downloads::remove(id);
                    }
                    if kit::icon_button(ui, pal, Icon::Folder, "Show in folder").clicked() {
                        downloads::show_in_folder(&entry.path);
                    }
                    if !missing && kit::icon_button(ui, pal, Icon::External, "Open").clicked() {
                        downloads::open(&entry.path);
                    }
                },
                downloads::State::Failed(_) | downloads::State::Cancelled => {
                    if kit::icon_button_sized(ui, pal, Icon::Trash, "Remove from the list", 32.0, true).clicked() {
                        downloads::remove(id);
                    }
                    if entry.chromium.is_none() {
                        download_more(ui, pal, entry);
                    }
                    let label = if entry.expired || entry.received > 0 && entry.resumable { "Resume" } else { "Retry" };
                    if kit::icon_button(ui, pal, Icon::Refresh, label).clicked() {
                        downloads::pause(id, false);
                    }
                },
                state => {
                    if entry.chromium.is_none() {
                        download_more(ui, pal, entry);
                    }
                    if kit::icon_button_sized(ui, pal, Icon::Close, "Cancel", 32.0, true).clicked() {
                        downloads::cancel(id);
                    }
                    let paused = *state == downloads::State::Paused;
                    if kit::icon_button(ui, pal, if paused { Icon::Play } else { Icon::Pause }, if paused { "Resume" } else { "Pause" }).clicked() {
                        downloads::pause(id, !paused);
                    }
                },
            }
        });
    });
}

fn torrent_entry(ui: &mut egui::Ui, pal: &Pal, torrent: &crate::torrent::TorrentStatus) {
    use crate::torrent::TorrentState;
    let amount = if torrent.total_bytes > 0 { format!("{} of {}", downloads::size(torrent.downloaded_bytes), downloads::size(torrent.total_bytes)) } else { downloads::size(torrent.downloaded_bytes) };
    let status = match &torrent.state {
        TorrentState::Metadata => "Getting the torrent's details".to_string(),
        TorrentState::Checking => format!("Checking existing data · {amount}"),
        TorrentState::Downloading => format!("{amount} · {}/s down · {}/s up · {}", downloads::size(torrent.download_speed), downloads::size(torrent.upload_speed), plural(torrent.peers as usize, "peer", "peers")),
        TorrentState::Seeding => format!("Done, sharing · {}/s up · {} sent", downloads::size(torrent.upload_speed), downloads::size(torrent.uploaded_bytes)),
        TorrentState::Paused => format!("Paused · {amount}"),
        TorrentState::Finished => format!("Done · {}", downloads::size(torrent.total_bytes)),
        TorrentState::Error(text) => format!("Failed · {text}"),
    };
    let failed = matches!(torrent.state, TorrentState::Error(_));
    let tint = if failed { pal.danger } else { pal.accent_ink };
    ui.horizontal(|ui| {
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
        ui.painter().rect_filled(tile, CornerRadius::same(12), kit::shade(pal.tile, tint, if pal.dark { 0.22 } else { 0.16 }));
        paint_icon(ui.painter(), tile.shrink(12.0), Icon::Globe, tint, 1.7);
        ui.add_space(6.0);
        let text_width = (ui.available_width() - 4.0 * 38.0).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(text_width);
            ui.spacing_mut().item_spacing.y = 5.0;
            let (rect, response) = ui.allocate_exact_size(vec2(text_width, 20.0), Sense::hover());
            text_at(ui.painter(), pos2(rect.min.x, rect.center().y), Align2::LEFT_CENTER, &torrent.name, bold_font(14.5), pal.text, text_width);
            response.on_hover_text(torrent.path.display().to_string());
            if !matches!(torrent.state, TorrentState::Finished | TorrentState::Seeding) {
                let (bar, _) = ui.allocate_exact_size(vec2(text_width, 6.0), Sense::hover());
                let color = if matches!(torrent.state, TorrentState::Paused) { pal.muted } else if failed { pal.danger } else { pal.accent };
                progress_bar(ui.painter(), pal, bar, Some(torrent.fraction().unwrap_or(0.0)), color, 0.0);
            }
            let (line, _) = ui.allocate_exact_size(vec2(text_width, 16.0), Sense::hover());
            text_at(ui.painter(), pos2(line.min.x, line.center().y), Align2::LEFT_CENTER, &format!("BitTorrent · {status}"), FontId::proportional(12.5), if failed { pal.danger } else { pal.muted }, text_width);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let id = torrent.id;
            let remove = kit::icon_button_sized(ui, pal, Icon::Trash, "Remove", 32.0, true);
            egui::Popup::menu(&remove).show(|ui| {
                if ui.button("Remove, Keep the Files").clicked() {
                    let _ = crate::torrent::remove(id, false);
                    ui.close();
                }
                if ui.button("Remove and Delete the Files").clicked() {
                    let _ = crate::torrent::remove(id, true);
                    ui.close();
                }
            });
            if kit::icon_button(ui, pal, Icon::Folder, "Show in folder").clicked() {
                downloads::show_in_folder(&torrent.path);
            }
            match torrent.state {
                TorrentState::Paused | TorrentState::Error(_) => {
                    if kit::icon_button(ui, pal, Icon::Play, "Resume").clicked() {
                        let _ = crate::torrent::resume(id);
                    }
                },
                TorrentState::Finished => {
                    if kit::icon_button(ui, pal, Icon::Export, "Share: keep the torrent online so others can download it from you").clicked() {
                        let _ = crate::torrent::resume(id);
                    }
                },
                _ => {
                    if kit::icon_button(ui, pal, Icon::Pause, "Pause").clicked() {
                        let _ = crate::torrent::pause(id);
                    }
                },
            }
        });
    });
}

pub fn downloads_page(ui: &mut egui::Ui) {
    let pal = kit::pal(ui);
    kit::style_page(ui, &pal);
    fill_background(ui, &pal);
    let items = downloads::items();
    let torrents = crate::torrent::list();
    let active = items.iter().filter(|entry| entry.active()).count();
    let queued = items.iter().filter(|entry| entry.state == downloads::State::Queued).count();
    let paused = items.iter().filter(|entry| entry.state == downloads::State::Paused).count();
    let speed: u64 = items.iter().filter(|entry| entry.active()).map(|entry| entry.speed).sum();
    egui::ScrollArea::vertical().id_salt("mimir-downloads-page").auto_shrink([false, false]).show(ui, |ui| {
        kit::centered(ui, 980.0, |ui| {
            ui.add_space(if ui.available_width() < 720.0 { 22.0 } else { 34.0 });
            let folder = downloads::folder();
            header_actions(ui, &pal, "Library", "Downloads", "Files you downloaded, with the ones still on their way first.", |ui| {
                if kit::tool_button(ui, &pal, None, "Clear list", false, items.iter().any(|entry| entry.finished())).on_hover_text("Remove finished, failed and cancelled downloads from the list").clicked() {
                    downloads::clear_finished();
                }
                if kit::tool_button(ui, &pal, Some(Icon::Folder), "Open folder", false, true).clicked() {
                    downloads::open(&folder);
                }
                if paused > 0 && kit::tool_button(ui, &pal, Some(Icon::Play), "Resume all", false, true).clicked() {
                    downloads::pause_all(false);
                }
                if active + queued > 0 && kit::tool_button(ui, &pal, Some(Icon::Pause), "Pause all", false, true).clicked() {
                    downloads::pause_all(true);
                }
            });
            ui.add_space(14.0);
            let shown = folder.display().to_string();
            let busy = active + queued + paused > 0;
            let summary = if busy {
                let mut parts = Vec::new();
                if active > 0 {
                    parts.push(format!("{} downloading · {}/s", active, downloads::size(speed)));
                }
                if queued > 0 {
                    parts.push(format!("{queued} waiting"));
                }
                if paused > 0 {
                    parts.push(format!("{paused} paused"));
                }
                parts.join("  ·  ")
            } else {
                String::new()
            };
            ui.horizontal(|ui| {
                let total = ui.available_width();
                let summary_width = if busy { (total * 0.4).min(320.0) } else { 0.0 };
                let chip_width = (total - summary_width - 12.0).min(620.0).max(200.0);
                let (chip, response) = ui.allocate_exact_size(vec2(chip_width, 34.0), Sense::click());
                let painter = ui.painter();
                painter.rect_filled(chip, CornerRadius::same(10), if response.hovered() { pal.hover } else { pal.tile });
                painter.rect_stroke(chip, CornerRadius::same(10), Stroke::new(1.0, pal.tile_stroke), StrokeKind::Inside);
                paint_icon(painter, Rect::from_center_size(pos2(chip.min.x + 20.0, chip.center().y), Vec2::splat(16.0)), Icon::Folder, pal.accent_ink, 1.7);
                let label = text_at(painter, pos2(chip.min.x + 38.0, chip.center().y), Align2::LEFT_CENTER, "Saved to", FontId::proportional(13.0), pal.muted, 80.0);
                text_at(painter, pos2(label.max.x + 8.0, chip.center().y), Align2::LEFT_CENTER, &shown, FontId::monospace(12.5), pal.text, chip.max.x - label.max.x - 20.0);
                if response.on_hover_text("Open the download folder").clicked() {
                    downloads::open(&folder);
                }
                if busy {
                    let (pill, _) = ui.allocate_exact_size(vec2(summary_width.min(total - chip_width - 12.0).max(120.0), 34.0), Sense::hover());
                    let painter = ui.painter();
                    painter.rect_filled(pill, CornerRadius::same(17), pal.badge);
                    if active > 0 {
                        painter.circle_filled(pos2(pill.min.x + 16.0, pill.center().y), 4.0, pal.accent);
                    }
                    text_at(painter, pos2(pill.min.x + if active > 0 { 28.0 } else { 14.0 }, pill.center().y), Align2::LEFT_CENTER, &summary, bold_font(12.5), pal.badge_text, pill.width() - 36.0);
                }
            });
            ui.add_space(22.0);
            if items.is_empty() && torrents.is_empty() {
                kit::panel(&pal).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    kit::empty_state(ui, &pal, Icon::Download, "Nothing downloaded yet", "Files you download show up here, with their progress.");
                });
                return;
            }
            if !torrents.is_empty() {
                kit::section_label(ui, &pal, "Torrents");
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                for (position, torrent) in torrents.iter().enumerate() {
                    row_frame(ui, &pal, position == 0, position + 1 == torrents.len(), |ui| torrent_entry(ui, &pal, torrent));
                }
                ui.add_space(22.0);
            }
            let mut ordered = items.clone();
            ordered.sort_by_key(|entry| (entry.finished(), if entry.finished() { u64::MAX - entry.finished_at } else { entry.order }));
            let (running, finished): (Vec<&downloads::Item>, Vec<&downloads::Item>) = ordered.iter().partition(|entry| !entry.finished());
            for (label, group) in [("In progress", running), ("Finished", finished)] {
                if group.is_empty() {
                    continue;
                }
                ui.spacing_mut().item_spacing.y = 4.0;
                kit::section_label(ui, &pal, label);
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                for (position, entry) in group.iter().enumerate() {
                    row_frame(ui, &pal, position == 0, position + 1 == group.len(), |ui| download_entry(ui, &pal, entry));
                }
                ui.add_space(22.0);
            }
            ui.add_space(10.0);
        });
    });
}

const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Tabs and windows",
        &[
            ("Ctrl+T", "New tab"),
            ("Ctrl+N", "New window"),
            ("Ctrl+Shift+P", "New private window"),
            ("Ctrl+W, Ctrl+F4", "Close tab"),
            ("Ctrl+Shift+T", "Reopen closed tab"),
            ("Ctrl+Tab, Ctrl+Page Down", "Next tab"),
            ("Ctrl+Shift+Tab, Ctrl+Page Up", "Previous tab"),
            ("Ctrl+1 to Ctrl+8", "Go to that tab"),
            ("Ctrl+9", "Go to the last tab"),
            ("Ctrl+Q, Ctrl+Shift+W", "Quit"),
            ("F11", "Full screen"),
            ("Alt", "Show the menu bar when it is hidden"),
            ("Ctrl+Shift+B", "Show or hide the bookmarks toolbar"),
        ],
    ),
    (
        "Pages",
        &[
            ("Alt+Left", "Back"),
            ("Alt+Right", "Forward"),
            ("Alt+Home", "Home page"),
            ("F5, Ctrl+R, Ctrl+F5, Ctrl+Shift+R", "Reload"),
            ("Esc", "Stop loading (Chromium tabs), leave a page's full screen"),
            ("Ctrl+F", "Find in page"),
            ("F3, Ctrl+G", "Next match (find bar open)"),
            ("Shift+F3, Ctrl+Shift+G", "Previous match (find bar open)"),
            ("Ctrl+U", "View page source"),
            ("Ctrl+S", "Save page as"),
            ("Ctrl+P", "Print"),
            ("F12", "Developer tools"),
            ("Ctrl++, Ctrl+=", "Zoom in"),
            ("Ctrl+-", "Zoom out"),
            ("Ctrl+0", "Actual size"),
            ("Ctrl+mouse wheel", "Zoom in or out"),
            ("Ctrl+click, middle-click", "Open a link in a background tab"),
        ],
    ),
    (
        "Address bar",
        &[
            ("Ctrl+L, Alt+D, F6, Ctrl+K, Ctrl+E", "Go to the address bar"),
            ("Up, Down", "Choose a suggestion"),
            ("Enter", "Go to the address or the chosen suggestion"),
            ("Ctrl+Enter", "Add www. and .com"),
            ("Shift+Enter", "Add www. and .net"),
            ("Ctrl+Shift+Enter", "Add www. and .org"),
            ("Alt+Enter", "Open in a new tab"),
        ],
    ),
    (
        "History, bookmarks and downloads",
        &[
            ("Ctrl+H", "Show all history (when no text file tab is active)"),
            ("Ctrl+Shift+Delete", "Clear recent history (when no text file tab is active)"),
            ("Ctrl+D", "Bookmark this page, or remove the bookmark"),
            ("Ctrl+Shift+D", "Bookmark all tabs"),
            ("Ctrl+Shift+O", "Manage bookmarks"),
            ("Ctrl+J, Ctrl+Shift+Y", "Downloads"),
        ],
    ),
    (
        "Files",
        &[
            ("Ctrl+O", "Open file"),
            ("Ctrl+Shift+N", "New text file"),
            ("Ctrl+Shift+F", "Find in files"),
            ("Ctrl+Shift+E", "Open a folder, or show and hide the folder panel"),
            ("Ctrl+Alt+O", "Go to a file in the open folder"),
            ("Ctrl+Alt+T", "New terminal with your shell"),
            ("Ctrl+Shift+X", "New file transfer"),
        ],
    ),
    (
        "Text editor",
        &[
            ("Ctrl+S", "Save"),
            ("Ctrl+Shift+S", "Save as"),
            ("Ctrl+F", "Find"),
            ("Ctrl+H", "Replace"),
            ("Ctrl+G", "Go to line"),
            ("F3, Shift+F3", "Find next, find previous"),
            ("Ctrl+/", "Toggle comment"),
            ("Ctrl+D", "Duplicate line or selection"),
            ("Ctrl+Shift+L, Ctrl+Shift+K", "Delete line"),
            ("Alt+Up, Alt+Down", "Move line up or down"),
            ("Ctrl+Shift+U", "UPPERCASE"),
            ("Ctrl+Alt+U", "lowercase"),
            ("Ctrl+Space", "Suggest words"),
            ("Up, Down, Enter, Tab, Esc", "Pick or dismiss a suggested word"),
            ("Ctrl+Shift+[", "Fold block"),
            ("Ctrl+Shift+]", "Unfold block"),
            ("Alt+0", "Fold all"),
            ("Alt+Shift+0", "Unfold all"),
            ("Ctrl+B", "Go to the matching bracket"),
            ("Ctrl+F2", "Bookmark this line, or remove the bookmark"),
            ("F2, Shift+F2", "Next or previous bookmarked line"),
            ("Ctrl+Shift+F2", "Clear the bookmarked lines"),
            ("Alt+F3", "A cursor on every occurrence of the word"),
            ("Ctrl+click", "Add a cursor"),
            ("Ctrl+Alt+Up, Ctrl+Alt+Down", "Add a cursor above or below"),
            ("Alt+drag", "Select a column"),
            ("Ctrl+Shift+R", "Start or stop recording a macro"),
            ("Ctrl+Alt+R", "Play the macro"),
            ("Esc", "Back to one cursor, or close the find or go-to-line bar"),
        ],
    ),
    (
        "Terminal",
        &[
            ("Ctrl+Shift+C, Ctrl+Shift+V", "Copy and paste"),
            ("Shift+Insert", "Paste"),
            ("Shift+Page Up, Shift+Page Down", "Scroll back and forward"),
            ("Shift+Home, Shift+End", "Top or bottom of the scrollback"),
            ("Ctrl++, Ctrl+-, Ctrl+0", "Bigger, smaller or normal text"),
            ("Alt+drag", "Select a block"),
            ("Ctrl+letters", "Go to the program, for example Ctrl+C stops it"),
        ],
    ),
    (
        "Editing text",
        &[
            ("Ctrl+Z", "Undo"),
            ("Ctrl+Y, Ctrl+Shift+Z", "Redo"),
            ("Ctrl+X, Ctrl+C, Ctrl+V", "Cut, copy, paste"),
            ("Ctrl+A", "Select all"),
            ("Shift+Delete", "Cut the line or selection (text editor)"),
            ("Ctrl+Left, Ctrl+Right", "Move by word (text editor)"),
            ("Ctrl+Home, Ctrl+End", "Start or end of the file (text editor)"),
            ("Ctrl+Backspace, Ctrl+Delete", "Delete a word (text editor)"),
            ("Ctrl+Enter", "New line below (text editor)"),
            ("Tab, Shift+Tab", "Indent, unindent (text editor)"),
            ("Shift+arrows", "Extend the selection (text editor)"),
        ],
    ),
];

fn key_groups(keys: &str) -> Vec<Vec<String>> {
    keys.split(", ")
        .map(|alternative| {
            let mut parts = Vec::new();
            for (step, piece) in alternative.split(" to ").enumerate() {
                if step > 0 {
                    parts.push(" to ".to_string());
                }
                let (body, plus) = match piece.strip_suffix("++") {
                    Some(body) => (body, true),
                    None => (piece, false),
                };
                parts.extend(body.split('+').filter(|key| !key.is_empty()).map(str::to_string));
                if plus {
                    parts.push("+".to_string());
                }
            }
            parts
        })
        .collect()
}

fn keycaps_width(painter: &egui::Painter, groups: &[Vec<String>]) -> f32 {
    let mut width = 0.0;
    for (index, group) in groups.iter().enumerate() {
        if index > 0 {
            width += 26.0;
        }
        for (step, key) in group.iter().enumerate() {
            if step > 0 && key != " to " && group[step - 1] != " to " {
                width += 4.0;
            }
            width += if key == " to " { 24.0 } else { painter.layout_no_wrap(key.clone(), bold_font(12.0), Color32::WHITE).size().x.max(10.0) + 16.0 };
        }
    }
    width
}

fn paint_keycaps(painter: &egui::Painter, pal: &Pal, right_center: Pos2, groups: &[Vec<String>]) {
    let total = keycaps_width(painter, groups);
    let mut x = right_center.x - total;
    let face = if pal.dark { kit::shade(pal.tile, pal.text, 0.06) } else { Color32::WHITE };
    let edge = kit::shade(pal.tile_stroke, pal.text, 0.12);
    for (index, group) in groups.iter().enumerate() {
        if index > 0 {
            painter.text(pos2(x + 13.0, right_center.y), Align2::CENTER_CENTER, "or", FontId::proportional(11.5), pal.muted);
            x += 26.0;
        }
        for (step, key) in group.iter().enumerate() {
            if step > 0 && key != " to " && group[step - 1] != " to " {
                x += 4.0;
            }
            if key == " to " {
                painter.text(pos2(x + 12.0, right_center.y), Align2::CENTER_CENTER, "to", FontId::proportional(11.5), pal.muted);
                x += 24.0;
                continue;
            }
            let galley = painter.layout_no_wrap(key.clone(), bold_font(12.0), pal.text);
            let width = galley.size().x.max(10.0) + 16.0;
            let rect = Rect::from_min_size(pos2(x, right_center.y - 12.0), vec2(width, 24.0));
            painter.rect_filled(rect.translate(vec2(0.0, 1.5)), CornerRadius::same(6), edge);
            painter.rect_filled(rect, CornerRadius::same(6), face);
            painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, edge), StrokeKind::Inside);
            painter.galley(rect.center() - galley.size() / 2.0, galley, pal.text);
            x += width;
        }
    }
}

fn shortcut_card(ui: &mut egui::Ui, pal: &Pal, section: &str, rows: &[(&str, &str)], width: f32) {
    kit::panel(pal).inner_margin(Margin { left: 20, right: 18, top: 18, bottom: 10 }).show(ui, |ui| {
        ui.set_width(width - 38.0);
        ui.label(bold(section, 16.0).color(pal.text));
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (index, (keys, what)) in rows.iter().enumerate() {
            let groups = key_groups(keys);
            let caps = keycaps_width(ui.painter(), &groups);
            let full = ui.available_width();
            let stacked = caps > full * 0.58;
            let height = if stacked { 64.0 } else { 38.0 };
            let (rect, response) = ui.allocate_exact_size(vec2(full, height), Sense::hover());
            let painter = ui.painter();
            if index > 0 {
                painter.rect_filled(Rect::from_min_size(rect.min, vec2(rect.width(), 1.0)), 0.0, kit::shade(pal.stroke, pal.card, 0.3));
            }
            if response.hovered() {
                painter.rect_filled(rect.shrink2(vec2(0.0, 2.0)).expand2(vec2(8.0, 0.0)), CornerRadius::same(8), pal.hover);
            }
            if stacked {
                text_at(painter, pos2(rect.min.x, rect.min.y + 18.0), Align2::LEFT_CENTER, what, FontId::proportional(14.0), pal.text, full);
                paint_keycaps(painter, pal, pos2(rect.max.x, rect.min.y + 44.0), &groups);
            } else {
                text_at(painter, pos2(rect.min.x, rect.center().y), Align2::LEFT_CENTER, what, FontId::proportional(14.0), pal.text, full - caps - 16.0);
                paint_keycaps(painter, pal, pos2(rect.max.x, rect.center().y), &groups);
            }
        }
    });
}

pub fn shortcuts_page(ui: &mut egui::Ui, state: &mut UiState) {
    let pal = kit::pal(ui);
    kit::style_page(ui, &pal);
    fill_background(ui, &pal);
    let search = &mut state.pages.shortcut_search;
    egui::ScrollArea::vertical().id_salt("mimir-shortcuts").auto_shrink([false, false]).show(ui, |ui| {
        kit::centered(ui, 1120.0, |ui| {
            ui.add_space(if ui.available_width() < 720.0 { 22.0 } else { 34.0 });
            header_actions(ui, &pal, "Help", "Keyboard Shortcuts", "Everything Mimir does from the keyboard.", |_| {});
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                let width = ui.available_width().min(460.0);
                kit::search_box(ui, &pal, search, "Find a shortcut, for example tab or Ctrl+L", width);
            });
            ui.add_space(20.0);
            let wanted = terms(search);
            let sections: Vec<(&str, Vec<(&str, &str)>)> = SHORTCUTS
                .iter()
                .map(|(section, rows)| (*section, rows.iter().copied().filter(|(keys, what)| wanted.is_empty() || matches(&wanted, keys, &format!("{what} {section}"))).collect::<Vec<_>>()))
                .filter(|(_, rows)| !rows.is_empty())
                .collect();
            if sections.is_empty() {
                kit::empty_state(ui, &pal, Icon::Keyboard, "No shortcuts match", "Try another word.");
                return;
            }
            let width = ui.available_width();
            if width >= 900.0 {
                let gap = 18.0;
                let half = (width - gap) / 2.0;
                let mut columns: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
                let mut weight = [0usize; 2];
                for (index, (_, rows)) in sections.iter().enumerate() {
                    let side = if weight[0] <= weight[1] { 0 } else { 1 };
                    columns[side].push(index);
                    weight[side] += rows.len() + 3;
                }
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for column in &columns {
                        ui.allocate_ui_with_layout(vec2(half, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = gap;
                            for index in column {
                                let (section, rows) = &sections[*index];
                                shortcut_card(ui, &pal, section, rows, half);
                            }
                        });
                    }
                });
            } else {
                ui.spacing_mut().item_spacing.y = 16.0;
                for (section, rows) in &sections {
                    shortcut_card(ui, &pal, section, rows, width);
                }
            }
            ui.add_space(if ui.available_width() < 720.0 { 22.0 } else { 34.0 });
        });
    });
}

fn dialog(ctx: &Context, pal: &Pal, id: &str, icon: Icon, title: &str, width: f32, add: impl FnOnce(&mut egui::Ui)) -> bool {
    let shown = egui::Modal::new(egui::Id::unique(("mimir-dialog", id))).frame(kit::dialog_frame(pal)).backdrop_color(Color32::from_black_alpha(if pal.dark { 120 } else { 70 })).show(ctx, |ui| {
        kit::style_page(ui, pal);
        ui.set_width(width);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(12), pal.badge);
            paint_icon(ui.painter(), rect.shrink(10.0), icon, pal.accent_ink, 1.9);
            ui.add_space(4.0);
            ui.label(bold(title, 19.0).color(pal.text));
        });
        ui.add_space(12.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        add(ui);
    });
    shown.should_close()
}

fn dialog_text(ui: &mut egui::Ui, pal: &Pal, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(14.0).color(pal.soft)).wrap());
}

fn dialog_note(ui: &mut egui::Ui, pal: &Pal, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.muted)).wrap());
}

fn dialog_buttons(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(8.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        add(ui);
    });
}

pub fn draw_dialogs(ctx: &Context, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>) -> bool {
    let pal = kit::pal_ctx(ctx);
    let mut settings_changed = false;
    if let Some(clear) = state.pages.clear.as_mut() {
        let mut outcome = None;
        let dismissed = dialog(ctx, &pal, "clear", Icon::Broom, "Clear browsing data", 420.0, |ui| {
            ui.label(RichText::new("Time range").size(13.0).color(pal.muted));
            let mut range = clear.range;
            kit::segmented(ui, &pal, &mut range, &[(0usize, RANGES[0]), (1, RANGES[1]), (2, RANGES[2])]);
            clear.range = range;
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            kit::check_row(ui, &pal, &mut clear.history, "Browsing history", Some("Pages you visited"));
            kit::check_row(ui, &pal, &mut clear.cookies, "Cookies and site data", Some("Signs you out of most sites"));
            kit::check_row(ui, &pal, &mut clear.cache, "Cache", Some("Saved copies of pages and images"));
            kit::check_row(ui, &pal, &mut clear.downloads, "Download list", Some("The files themselves stay"));
            ui.add_space(6.0);
            dialog_note(ui, &pal, "Servo keeps cookies and its cache only while Mimir runs; they are cleared completely. Chromium's cache is also cleared completely, whatever the range.");
            let any = clear.history || clear.cookies || clear.cache || clear.downloads;
            dialog_buttons(ui, |ui| {
                if kit::tool_button(ui, &pal, None, "Clear now", true, any).clicked() {
                    outcome = Some(true);
                }
                if kit::tool_button(ui, &pal, None, "Cancel", false, true).clicked() {
                    outcome = Some(false);
                }
            });
        });
        if dismissed {
            outcome = outcome.or(Some(false));
        }
        if let Some(go) = outcome {
            if go {
                let since = match clear.range {
                    0 => Some(history::now().saturating_sub(3600)),
                    1 => Some(history::start_of_today()),
                    _ => None,
                };
                actions.push(Action::ClearData(ClearRequest { since, history: clear.history, cookies: clear.cookies, cache: clear.cache, downloads: clear.downloads }));
            }
            state.pages.clear = None;
        }
    }
    if state.pages.bookmark_all {
        let count = browser.web_tabs().len();
        let mut outcome = None;
        let dismissed = dialog(ctx, &pal, "bookmark-all", Icon::Star, "Bookmark all tabs", 400.0, |ui| {
            if count == 0 {
                dialog_text(ui, &pal, "No open tab shows a web page.");
            } else {
                dialog_text(ui, &pal, &format!("Bookmark the {}? Pages that are already bookmarked are skipped.", plural(count, "open web page", "open web pages")));
            }
            dialog_buttons(ui, |ui| {
                if count > 0 && kit::tool_button(ui, &pal, None, "Bookmark", true, true).clicked() {
                    outcome = Some(true);
                }
                if kit::tool_button(ui, &pal, None, if count == 0 { "Close" } else { "Cancel" }, false, true).clicked() {
                    outcome = Some(false);
                }
            });
        });
        if dismissed {
            outcome = outcome.or(Some(false));
        }
        if let Some(go) = outcome {
            if go {
                actions.push(Action::BookmarkAll);
            }
            state.pages.bookmark_all = false;
        }
    }
    if state.pages.print_offer {
        let mut outcome = None;
        let dismissed = dialog(ctx, &pal, "print", Icon::Page, "Print", 420.0, |ui| {
            dialog_text(ui, &pal, "Servo cannot print pages. Mimir can open this page in a Chromium tab, turn it into a PDF and open that in your PDF viewer, where you can print it.");
            dialog_buttons(ui, |ui| {
                if kit::tool_button(ui, &pal, None, "Print with Chromium", true, true).clicked() {
                    outcome = Some(true);
                }
                if kit::tool_button(ui, &pal, None, "Cancel", false, true).clicked() {
                    outcome = Some(false);
                }
            });
        });
        if dismissed {
            outcome = outcome.or(Some(false));
        }
        if let Some(go) = outcome {
            if go {
                actions.push(Action::PrintInChromium);
            }
            state.pages.print_offer = false;
        }
    }
    if state.pages.devtools_offer {
        let mut outcome = None;
        let port = browser.devtools.port.get();
        let servo_devtools = state.settings.servo_devtools;
        let dismissed = dialog(ctx, &pal, "devtools", Icon::Code, "Developer tools", 460.0, |ui| {
            match port {
                Some(port) => {
                    dialog_text(ui, &pal, "Servo's developer tools are used from Firefox:");
                    dialog_text(ui, &pal, &format!("1. In Firefox, open about:debugging and choose Setup.\n2. Add localhost:{port} as a network location.\n3. Choose localhost:{port} on the left, press Connect and allow the connection in Mimir.\n4. Pick this tab and press Inspect."));
                    dialog_note(ui, &pal, "Or inspect the page with Chromium's built-in developer tools.");
                },
                None if servo_devtools && browser.devtools.failed.get() => {
                    dialog_text(ui, &pal, &format!("Servo's developer tools could not start because port {} is busy.", crate::instance::devtools_port()));
                    dialog_note(ui, &pal, "You can inspect the page with Chromium instead.");
                },
                None if servo_devtools => {
                    dialog_text(ui, &pal, "Servo's developer tools start the next time Mimir starts.");
                    dialog_note(ui, &pal, "Until then, you can inspect the page with Chromium.");
                },
                None => {
                    dialog_text(ui, &pal, "This tab uses Servo. Servo's developer tools work from Firefox and are turned off.");
                    dialog_note(ui, &pal, "Turn them on to connect from Firefox after restarting Mimir, or inspect the page with Chromium now.");
                },
            }
            dialog_buttons(ui, |ui| {
                if kit::tool_button(ui, &pal, None, "Inspect in Chromium", true, true).clicked() {
                    outcome = Some(1);
                }
                if !servo_devtools && kit::tool_button(ui, &pal, None, "Turn on Servo developer tools", false, true).clicked() {
                    outcome = Some(2);
                }
                if kit::tool_button(ui, &pal, None, "Close", false, true).clicked() {
                    outcome = Some(0);
                }
            });
        });
        if dismissed {
            outcome = outcome.or(Some(0));
        }
        match outcome {
            Some(1) => actions.push(Action::InspectInChromium),
            Some(2) => {
                state.settings.servo_devtools = true;
                settings_changed = true;
            },
            _ => {},
        }
        if outcome.is_some() {
            state.pages.devtools_offer = false;
        }
    }
    let waiting = browser.devtools.requests.borrow().len();
    if waiting > 0 {
        let mut outcome = None;
        let _ = dialog(ctx, &pal, "devtools-connection", Icon::Code, "Developer tools connection", 420.0, |ui| {
            dialog_text(ui, &pal, "A developer tools client (for example Firefox) wants to connect to Servo in Mimir. Allow it to inspect and control your Servo tabs?");
            dialog_buttons(ui, |ui| {
                if kit::tool_button(ui, &pal, None, "Allow", true, true).clicked() {
                    outcome = Some(true);
                }
                if kit::tool_button(ui, &pal, None, "Deny", false, true).clicked() {
                    outcome = Some(false);
                }
            });
        });
        if let Some(allow) = outcome {
            let request = browser.devtools.requests.borrow_mut().remove(0);
            if allow {
                request.allow();
            } else {
                request.deny();
            }
        }
    }
    settings_changed
}
