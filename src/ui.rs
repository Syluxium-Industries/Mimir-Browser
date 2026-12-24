// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::{Button, Context, Key, KeyboardShortcut, Modifiers, Panel, RichText};

use crate::bookmarks::Bookmarks;
use crate::browser::{self, Browser, Control, PageCommand};
use crate::downloads;
use crate::search;
use crate::codeview;
use crate::languages;
use crate::settings::{Settings, Theme};

pub mod look;
use look::{Glyph, IconButton, Look};

pub enum Action {
    LocationPaste(usize, usize, bool),
    NewTab,
    NewEditor,
    OpenFile,
    CloseTab(usize),
    Save(usize),
    SaveAs(usize),
    SaveAll,
    Dock(usize, browser::Side),
    Undock(browser::Side),
    MoveDock(browser::Side, browser::Side),
    CloseDock(browser::Side),
    SaveDock(browser::Side),
    DockNav(browser::Side, i8),
    MoveTab(usize, usize),
    TabToWindow(usize),
    StartTabDrag(usize),
    ExtensionClick(String, egui::Rect),
    ExtensionOptions(String),
    ExtensionDisable(String),
    ExtensionRemove(String),
    ExtensionMenu(String, String, serde_json::Value),
    NewContainerTab(String),
    ReopenInContainer(usize, Option<String>),
    OpenInContainer(url::Url, String),
    CheckUpdates,
    SaveAndClose(usize),
    OpenInBrowser,
    Activate(usize),
    Cycle(isize),
    Back,
    Forward,
    Reload,
    Recover,
    Go(String),
    PageShortcut(&'static str),
    FullScreen,
    Quit,
    MinimizeWindow,
    ToggleMaximize,
    DragWindow,
    Home,
    ToggleBookmark(usize),
    OpenBookmark(url::Url),
    ReopenClosed,
    Duplicate(usize),
    ReloadTab(usize),
    CloseOthers(usize),
    CloseRight(usize),
    OpenSettings,
    OpenDownloads,
    SiteEngineAutomatic,
    DismissEngineNotice(String),
    FindAllTabs(search::Query),
    OpenPath(std::path::PathBuf),
    OpenFolder(std::path::PathBuf),
    OpenHit(usize),
    Page(PageCommand),
    SwitchEngine(bool),
    Stop,
    Zoom(i32),
    Find(i32),
    EndFind,
    ViewSource,
    GoWith(String, &'static str),
    GoNewTab(String),
    NewTerminal,
    NewConnection,
    ToolPage(&'static str),
    RestartForUpdate,
    NewShell,
    NewFileTransfer,
    NewDesktop,
    OpenInternal(browser::Internal),
    NewWindow(bool),
    SavePage,
    Print,
    PrintInChromium,
    DevTools,
    InspectInChromium,
    ClearSiteCookies,
    ClearData(ClearRequest),
    BookmarkAll,
}

pub struct ClearRequest {
    pub since: Option<u64>,
    pub history: bool,
    pub cookies: bool,
    pub cache: bool,
    pub downloads: bool,
}

struct Suggestions {
    query: String,
    generation: u64,
    items: Vec<crate::history::Suggestion>,
}

pub enum Confirm {
    CloseTab(usize),
    Quit,
}

#[derive(Default)]
pub struct UiState {
    pub location: String,
    pub editing: bool,
    pub focus_location: bool,
    pub about_open: bool,
    about_icon: Option<egui::TextureHandle>,
    pub update_bubble: Option<crate::update::Outcome>,
    seen_url: Option<String>,
    install_dismissed: bool,
    torrent_applied: Option<(bool, bool, Option<u64>)>,
    pub confirm: Option<Confirm>,
    pub notice: Option<String>,
    pub bookmarks: Bookmarks,
    pub drop_hover: bool,
    pub tab_drag_between_windows: bool,
    pub popup_anchor: Option<egui::Rect>,
    pub notice_since: Option<(String, std::time::Instant)>,
    pub pending_go: Option<String>,
    pub popup_rect: Option<egui::Rect>,
    pub popup_focus: bool,
    pub autoscroll_at: Option<egui::Pos2>,
    pub settings: Settings,
    pub menu_peek: bool,
    pub window_maximized: bool,
    last_page: Option<String>,
    pub find_open: bool,
    pub find_text: String,
    pub find_case: bool,
    find_focus: bool,
    applied: Option<(bool, f32, bool)>,
    pub system_dark: Option<bool>,
    pub page_fullscreen: bool,
    pub downloads_open: bool,
    downloads_seen: u64,
    pub results_open: bool,
    results_seen: u64,
    find_files: Option<FindFiles>,
    pub workspace: Option<crate::workspace::Workspace>,
    quick_open: Option<crate::workspace::QuickOpen>,
    split: Option<Split>,
    pub dock_focus: Option<browser::Side>,
    dragging: Option<Dragged>,
    drag_last: Option<egui::Pos2>,
    tab_strip: Option<egui::Rect>,
    pub tab_rects: Vec<egui::Rect>,
    pub page_origin: Option<egui::Pos2>,
    dock_rects: Vec<(browser::Side, egui::Rect)>,
    pub dock_web_rects: Vec<(browser::Side, egui::Rect)>,
    pub pages: crate::pages::Pages,
    suggestions: Option<Suggestions>,
    suggest_index: Option<usize>,
    suggest_rect: Option<egui::Rect>,
    private_styled: bool,
    tab_icon: Option<egui::TextureHandle>,
    toolbar_right: f32,
    location_hover: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Dragged {
    Tab(usize),
    Dock(browser::Side),
}

fn drop_zone(area: egui::Rect, pointer: egui::Pos2) -> Option<browser::Side> {
    if !area.contains(pointer) {
        return None;
    }
    let width = area.width();
    let height = area.height();
    if pointer.x < area.left() + width * 0.28 {
        Some(browser::Side::Left)
    } else if pointer.x > area.right() - width * 0.28 {
        Some(browser::Side::Right)
    } else if pointer.y > area.bottom() - height * 0.38 {
        Some(browser::Side::Bottom)
    } else {
        None
    }
}

fn zone_rect(area: egui::Rect, side: browser::Side) -> egui::Rect {
    let width = area.width();
    let height = area.height();
    match side {
        browser::Side::Left => egui::Rect::from_min_max(area.min, egui::pos2(area.left() + width * 0.42, area.bottom())),
        browser::Side::Right => egui::Rect::from_min_max(egui::pos2(area.right() - width * 0.42, area.top()), area.max),
        browser::Side::Bottom => egui::Rect::from_min_max(egui::pos2(area.left(), area.bottom() - height * 0.38), area.max),
    }
}

fn handle_drag(ctx: &Context, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>, labels: &[browser::TabInfo], content_top: f32) {
    let Some(dragged) = state.dragging else {
        return;
    };
    let (pointer, down) = ctx.input(|input| (input.pointer.latest_pos(), input.pointer.any_down()));
    let screen = ctx.content_rect();
    let pointer = match pointer.or(state.drag_last) {
        Some(pointer) => pointer,
        None => {
            state.dragging = None;
            return;
        },
    };
    state.drag_last = Some(pointer);
    let outside = !screen.shrink(2.0).contains(pointer);
    if outside {
        ctx.request_repaint();
        if down && state.tab_drag_between_windows {
            if let Dragged::Tab(index) = dragged {
                state.dragging = None;
                state.drag_last = None;
                actions.push(Action::StartTabDrag(index));
                return;
            }
        }
        if down {
            return;
        }
        state.dragging = None;
        state.drag_last = None;
        if let Dragged::Tab(index) = dragged {
            if labels.len() > 1 {
                actions.push(Action::TabToWindow(index));
            }
        }
        return;
    }
    let top = state.tab_strip.map(|strip| strip.bottom()).unwrap_or(screen.top()).max(content_top).min(screen.bottom() - 120.0);
    let area = egui::Rect::from_min_max(egui::pos2(screen.left(), top), screen.max);
    let dockable = match dragged {
        Dragged::Tab(index) => browser.dockable(index),
        Dragged::Dock(_) => true,
    };
    let over_strip = state.tab_strip.is_some_and(|strip| strip.expand2(egui::vec2(0.0, 12.0)).contains(pointer));
    let zone = if dockable && !over_strip { drop_zone(area, pointer) } else { None };
    let target = state.tab_rects.iter().filter(|rect| rect.center().x < pointer.x).count();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("mimir-drag")));
    let accent = ctx.global_style().visuals.selection.bg_fill;
    if dockable && !over_strip {
        for side in [browser::Side::Left, browser::Side::Right, browser::Side::Bottom] {
            let rect = zone_rect(area, side).shrink(6.0);
            let hot = zone == Some(side);
            painter.rect_filled(rect, 8.0, accent.gamma_multiply(if hot { 0.32 } else { 0.08 }));
            painter.rect_stroke(rect, 8.0, egui::Stroke::new(if hot { 2.0 } else { 1.0 }, accent.gamma_multiply(if hot { 1.0 } else { 0.5 })), egui::StrokeKind::Inside);
            if hot {
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, format!("Dock {}", side.name().to_lowercase()), egui::FontId::proportional(18.0), egui::Color32::WHITE);
            }
        }
    }
    if over_strip {
        let x = state.tab_rects.get(target).map(|rect| rect.left() - 1.0).or_else(|| state.tab_rects.last().map(|rect| rect.right() + 1.0));
        if let (Some(x), Some(strip)) = (x, state.tab_strip) {
            painter.line_segment([egui::pos2(x, strip.top() + 4.0), egui::pos2(x, strip.bottom() - 4.0)], egui::Stroke::new(3.0, accent));
        }
    }
    let label = match dragged {
        Dragged::Tab(index) => labels.get(index).map(|info| info.label.trim_start_matches("● ").to_string()).unwrap_or_default(),
        Dragged::Dock(side) => browser.dock_label(side).trim_start_matches("● ").to_string(),
    };
    let ghost = egui::Rect::from_min_size(pointer + egui::vec2(12.0, 10.0), egui::vec2(190.0, 26.0));
    painter.rect_filled(ghost, 6.0, ctx.global_style().visuals.window_fill.gamma_multiply(0.95));
    painter.rect_stroke(ghost, 6.0, egui::Stroke::new(1.0, accent), egui::StrokeKind::Inside);
    painter.text(ghost.left_center() + egui::vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, truncate(&label, 24), egui::FontId::proportional(13.0), ctx.global_style().visuals.text_color());
    ctx.request_repaint();
    if down {
        return;
    }
    state.dragging = None;
    state.drag_last = None;
    match dragged {
        Dragged::Tab(index) => {
            if over_strip {
                let to = if index < target { target - 1 } else { target };
                if to != index {
                    actions.push(Action::MoveTab(index, to));
                }
            } else if let Some(side) = zone {
                actions.push(Action::Dock(index, side));
            }
        },
        Dragged::Dock(side) => {
            if over_strip {
                actions.push(Action::Undock(side));
            } else if let Some(zone) = zone.filter(|zone| *zone != side) {
                actions.push(Action::MoveDock(side, zone));
            }
        },
    }
}

struct Split {
    other: u64,
    compare: bool,
    stamp: (u64, u64, u64, u64),
    changes: usize,
    anchors: Vec<(usize, usize)>,
}

type CompareResult = (std::collections::HashMap<usize, u8>, std::collections::HashMap<usize, u8>, Vec<(usize, usize)>);

fn compare_texts(left: &str, right: &str) -> CompareResult {
    let diff = similar::TextDiff::configure().timeout(std::time::Duration::from_millis(800)).diff_lines(left, right);
    let mut a = std::collections::HashMap::new();
    let mut b = std::collections::HashMap::new();
    let mut anchors = Vec::new();
    for op in diff.ops() {
        match *op {
            similar::DiffOp::Equal { .. } => {},
            similar::DiffOp::Delete { old_index, old_len, new_index } => {
                anchors.push((old_index, new_index));
                for line in old_index..old_index + old_len {
                    a.insert(line, 2);
                }
            },
            similar::DiffOp::Insert { old_index, new_index, new_len } => {
                anchors.push((old_index, new_index));
                for line in new_index..new_index + new_len {
                    b.insert(line, 1);
                }
            },
            similar::DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                anchors.push((old_index, new_index));
                for line in old_index..old_index + old_len {
                    a.insert(line, 3);
                }
                for line in new_index..new_index + new_len {
                    b.insert(line, 3);
                }
            },
        }
    }
    (a, b, anchors)
}

pub struct FindFiles {
    query: search::Query,
    dir: String,
    filters: String,
    subfolders: bool,
    hidden: bool,
    error: Option<String>,
}

impl UiState {
    pub fn compare_with_first_other(&mut self, browser: &Browser) {
        let active = browser.active_editor().map(|editor| editor.id);
        if let Some((id, _)) = browser.editor_list().into_iter().find(|(id, _)| Some(*id) != active) {
            self.split = Some(Split { other: id, compare: true, stamp: (0, 0, 0, 0), changes: 0, anchors: Vec::new() });
        }
    }

    pub fn quick_open_now(&mut self) {
        if self.workspace.is_some() {
            self.quick_open = Some(crate::workspace::QuickOpen::default());
        }
    }

    pub fn editor_prefs(&self) -> codeview::Prefs {
        codeview::Prefs {
            tab_width: self.settings.tab_width.max(1),
            spaces: match self.settings.indent.as_str() {
                "spaces" => Some(true),
                "tabs" => Some(false),
                _ => None,
            },
            autocomplete: self.settings.autocomplete,
            guides: self.settings.indent_guides,
            dark: self.applied.map(|applied| applied.0).unwrap_or(false),
            auto_close: self.settings.auto_close,
            minimap: self.settings.minimap,
        }
    }
}

pub struct Frame {
    pub actions: Vec<Action>,
    pub top: f32,
    pub page_visible: bool,
}

#[derive(Clone, Copy)]
enum Icon {
    Back,
    Forward,
    Reload,
    Stop,
    Home,
}

fn shortcut(ctx: &Context, modifiers: Modifiers, key: Key) -> bool {
    ctx.input_mut(|input| input.consume_shortcut(&KeyboardShortcut::new(modifiers, key)))
}

fn item(ui: &mut egui::Ui, label: &str, keys: &str) -> bool {
    let clicked = ui.add(Button::new(label).shortcut_text(keys)).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

fn item_if(ui: &mut egui::Ui, enabled: bool, label: &str, keys: &str) -> bool {
    let clicked = ui.add_enabled(enabled, Button::new(label).shortcut_text(keys)).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

pub fn truncate_text(text: &str, max: usize) -> String {
    truncate(text, max)
}

const PRIVATE_ACCENT: egui::Color32 = look::PRIVATE;

fn highlighted(text: &str, query: &str, font: egui::FontId, bold: egui::FontId, color: egui::Color32, hit: egui::Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let lower = text.to_lowercase();
    let needle = query.trim().to_lowercase();
    let found = (!needle.is_empty() && lower.len() == text.len()).then(|| lower.find(&needle)).flatten();
    match found {
        Some(at) if text.is_char_boundary(at) && text.is_char_boundary(at + needle.len()) => {
            job.append(&text[..at], 0.0, egui::TextFormat::simple(font.clone(), color));
            job.append(&text[at..at + needle.len()], 0.0, egui::TextFormat::simple(bold, hit));
            job.append(&text[at + needle.len()..], 0.0, egui::TextFormat::simple(font, color));
        },
        _ => job.append(text, 0.0, egui::TextFormat::simple(font, color)),
    }
    job.wrap.max_width = f32::INFINITY;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job
}

fn draw_suggestions(ctx: &Context, look: &Look, field: egui::Rect, state: &mut UiState, actions: &mut Vec<Action>) -> Option<egui::Rect> {
    let list = state.suggestions.as_ref()?;
    let items = &list.items;
    if items.is_empty() {
        return None;
    }
    let query = list.query.clone();
    let mut chosen = None;
    let area = egui::Area::new(egui::Id::unique("mimir-suggestions"))
        .order(egui::Order::Foreground)
        .fixed_pos(field.left_bottom() + egui::vec2(0.0, 6.0))
        .show(ctx, |ui| {
            look::popup_frame(look).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                ui.set_width(field.width() - 12.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                for (index, item) in items.iter().enumerate() {
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::click());
                    let selected = state.suggest_index == Some(index);
                    let hover = ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.08);
                    if selected {
                        ui.painter().rect_filled(rect, 9.0, look.menu_hover);
                    } else if hover > 0.0 {
                        ui.painter().rect_filled(rect, 9.0, look.hover.gamma_multiply(hover));
                    }
                    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 22.0, rect.center().y), egui::vec2(28.0, 28.0));
                    ui.painter().rect_filled(icon_rect, 8.0, if selected { look.pal.card } else { look.pal.tile });
                    if item.bookmark {
                        look::filled_star(ui.painter(), icon_rect.center(), 7.0, look::GOLD);
                    } else {
                        look::glyph(ui.painter(), icon_rect.shrink(6.0), Glyph::Clock, look.icon);
                    }
                    let left = icon_rect.right() + 12.0;
                    let width = (rect.right() - left - 10.0).max(20.0);
                    let title = if item.title.trim().is_empty() { browser::display_url(&item.url) } else { item.title.clone() };
                    let mut title_job = highlighted(&title, &query, egui::FontId::proportional(14.0), look::bold(13.5), look.text, look.text);
                    title_job.wrap.max_width = width;
                    let title_galley = ui.painter().layout_job(title_job);
                    ui.painter().galley(egui::pos2(left, rect.top() + 6.0), title_galley, look.text);
                    let address = browser::display_url(&item.url);
                    let mut url_job = highlighted(&address, &query, egui::FontId::proportional(12.0), look::bold(12.0), look.pal.accent_ink, look.pal.accent_ink);
                    url_job.wrap.max_width = width;
                    let url_galley = ui.painter().layout_job(url_job);
                    ui.painter().galley(egui::pos2(left, rect.top() + 25.0), url_galley, look.muted);
                    if response.clicked() {
                        chosen = Some(item.url.to_string());
                    }
                }
            });
        });
    if let Some(url) = chosen {
        actions.push(Action::Go(url));
        state.suggestions = None;
        state.suggest_index = None;
        return None;
    }
    Some(area.response.rect)
}

fn site_info(ui: &mut egui::Ui, look: &Look, page: &browser::PageState, actions: &mut Vec<Action>) {
    ui.set_min_width(290.0);
    let scheme = page.url.as_ref().map(|url| url.scheme().to_string()).unwrap_or_default();
    let host = page.url.as_ref().and_then(|url| url.host_str().map(str::to_string));
    let (kind, warn, title, detail) = if !page.web {
        (Glyph::Info, false, "Mimir page", "This page is part of Mimir.")
    } else {
        match scheme.as_str() {
            "https" => (Glyph::Lock, false, "Connection is secure", "Information you send to this site is private."),
            "http" => (Glyph::Unlocked, true, "Connection is not secure", "Don't enter passwords or card details on this site."),
            "file" => (Glyph::Page, false, "Local file", "This page is a file on this computer."),
            _ => (Glyph::Info, false, "Page", ""),
        }
    };
    egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            look::icon_badge(ui, look, kind, 34.0, warn);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(title).font(look::bold(14.0)).color(if warn { look.pal.danger } else { look.text }));
                if let Some(host) = &host {
                    ui.label(RichText::new(host).size(12.5).color(look.muted));
                }
            });
        });
        if !detail.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(detail).size(12.5).color(look.muted));
        }
        if page.web && page.url.is_some() {
            ui.add_space(4.0);
            ui.label(RichText::new(if page.chromium { "Drawn by Chromium" } else { "Drawn by Servo" }).size(12.5).color(look.muted));
        }
    });
    if page.web && page.url.is_some() {
        ui.separator();
        if item(ui, if page.chromium { "Use Servo for This Site" } else { "Open This Site in Chromium" }, "") {
            actions.push(Action::SwitchEngine(!page.chromium));
        }
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}


const CONTROL_WIDTH: f32 = 46.0;
const CONTROLS_WIDTH: f32 = CONTROL_WIDTH * 3.0;

fn window_drag_area(ui: &mut egui::Ui, actions: &mut Vec<Action>) -> egui::Response {
    let response = ui.interact(ui.max_rect(), egui::Id::new("mimir-window-drag").with(ui.id()), egui::Sense::click_and_drag());
    if response.double_clicked() {
        actions.push(Action::ToggleMaximize);
    } else if response.drag_started_by(egui::PointerButton::Primary) {
        actions.push(Action::DragWindow);
    }
    response
}

fn window_controls(ui: &mut egui::Ui, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>) {
    let look = look::look(ui);
    let inner = ui.max_rect();
    let clip = ui.clip_rect();
    let bar = egui::Rect::from_min_max(egui::pos2(inner.min.x, clip.top().max(inner.top() - 8.0)), egui::pos2(clip.right().min(inner.right() + 8.0).max(inner.right()), inner.bottom().min(clip.top() + 44.0)));
    for index in 0..3 {
        let rect = egui::Rect::from_min_size(egui::pos2(bar.max.x - CONTROL_WIDTH * (3 - index) as f32, bar.min.y), egui::vec2(CONTROL_WIDTH, bar.height()));
        let response = ui.interact(rect, egui::Id::new(("mimir-window-control", index)), egui::Sense::click());
        let painter = ui.painter();
        let mut color = look.icon;
        let hover = ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.08);
        if hover > 0.0 {
            let fill = if index == 2 { egui::Color32::from_rgb(196, 43, 28) } else if response.is_pointer_button_down_on() { look.press } else { look.hover };
            painter.rect_filled(rect, 0.0, fill.gamma_multiply(hover));
            if index == 2 {
                color = look::mix(look.icon, egui::Color32::WHITE, hover);
            }
        }
        let stroke = egui::Stroke::new(1.2, color);
        let center = rect.center();
        match index {
            0 => {
                painter.line_segment([center + egui::vec2(-5.0, 0.0), center + egui::vec2(5.0, 0.0)], stroke);
            },
            1 if state.window_maximized => {
                painter.rect_stroke(egui::Rect::from_center_size(center + egui::vec2(-1.5, 1.5), egui::vec2(8.0, 8.0)), 1.5, stroke, egui::StrokeKind::Middle);
                painter.line_segment([center + egui::vec2(-1.5, -4.5), center + egui::vec2(4.5, -4.5)], stroke);
                painter.line_segment([center + egui::vec2(4.5, -4.5), center + egui::vec2(4.5, 1.5)], stroke);
            },
            1 => {
                painter.rect_stroke(egui::Rect::from_center_size(center, egui::vec2(10.0, 10.0)), 1.5, stroke, egui::StrokeKind::Middle);
            },
            _ => {
                painter.line_segment([center + egui::vec2(-5.0, -5.0), center + egui::vec2(5.0, 5.0)], stroke);
                painter.line_segment([center + egui::vec2(-5.0, 5.0), center + egui::vec2(5.0, -5.0)], stroke);
            },
        }
        let hint = match index {
            0 => "Minimise",
            1 if state.window_maximized => "Restore",
            1 => "Maximise",
            _ => "Close",
        };
        if response.on_hover_text(hint).clicked() {
            match index {
                0 => actions.push(Action::MinimizeWindow),
                1 => actions.push(Action::ToggleMaximize),
                _ => request_quit(browser, state, actions),
            }
        }
    }
}

fn hamburger(ui: &mut egui::Ui, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>, settings_changed: &mut bool, page: &browser::PageState) {
    let look = look::look(ui);
    let memory = egui::Id::unique("mimir-hamburger-open");
    let open = ui.ctx().data(|data| data.get_temp::<bool>(memory)).unwrap_or(false);
    let response = IconButton::new(Glyph::Menu).active(open).show(ui, &look, "Menu");
    let shown = look::popup_menu(&response, |ui| {
        main_menus(ui, browser, state, actions, settings_changed, page);
    })
    .is_some();
    ui.ctx().data_mut(|data| data.insert_temp(memory, shown));
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, enabled: bool, hint: &str) -> bool {
    let look = look::look(ui);
    let (glyph, color) = match icon {
        Icon::Back => (Glyph::Back, None),
        Icon::Forward => (Glyph::Forward, None),
        Icon::Reload => (Glyph::Reload, None),
        Icon::Stop => (Glyph::Stop, None),
        Icon::Home => (Glyph::Home, None),
    };
    let mut button = IconButton::new(glyph).enabled(enabled);
    if let Some(color) = color {
        button = button.color(color);
    }
    let response = button.show(ui, &look, hint);
    enabled && response.clicked()
}

enum TabClick {
    None,
    Select,
    Close,
}

enum TabMark {
    Letter(char),
    Glyph(Glyph),
    Mimir,
}

struct TabView<'a> {
    label: &'a str,
    hint: String,
    loading: bool,
    selected: bool,
    chromium: bool,
    closable: bool,
    width: f32,
    below: bool,
    mark: TabMark,
    container: Option<egui::Color32>,
}

fn tab_widget(ui: &mut egui::Ui, look: &Look, view: &TabView, mimir: egui::TextureId) -> (TabClick, egui::Response) {
    let height = if view.below { 30.0 } else { look::TAB_HEIGHT };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(view.width, height), egui::Sense::click_and_drag());
    let hovered = response.hovered() || response.dragged();
    let hover_t = ui.ctx().animate_bool_with_time(response.id.with("tab-hover"), hovered && !view.selected, 0.1);
    let show_close = view.closable && (view.selected || hovered || view.width >= 132.0);
    let close_rect = egui::Rect::from_center_size(rect.right_center() - egui::vec2(17.0, if view.below { 0.0 } else { 1.0 }), egui::vec2(20.0, 20.0));
    let over_close = show_close && ui.input(|input| input.pointer.hover_pos()).is_some_and(|pos| close_rect.contains(pos));
    let painter = ui.painter();
    let fill = if view.selected { look.bar } else { look.tab_hover };
    if view.below {
        let body = rect.shrink2(egui::vec2(3.0, 0.0));
        if view.selected {
            painter.rect(body, egui::CornerRadius::same(9), look.bar, egui::Stroke::new(1.0, look.line), egui::StrokeKind::Inside);
        } else if hover_t > 0.0 {
            painter.rect_filled(body, egui::CornerRadius::same(9), look.tab_hover.gamma_multiply(hover_t));
        }
    } else if view.selected {
        let foot = 7.0;
        painter.rect_filled(rect, egui::CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 }, look.bar);
        for (corner, center) in [
            (egui::Rect::from_min_max(egui::pos2(rect.left() - foot, rect.bottom() - foot), egui::pos2(rect.left(), rect.bottom())), egui::pos2(rect.left() - foot, rect.bottom() - foot)),
            (egui::Rect::from_min_max(egui::pos2(rect.right(), rect.bottom() - foot), egui::pos2(rect.right() + foot, rect.bottom())), egui::pos2(rect.right() + foot, rect.bottom() - foot)),
        ] {
            painter.rect_filled(corner, 0.0, look.bar);
            painter.circle_filled(center, foot, look.strip);
        }
    } else if hover_t > 0.0 {
        let body = egui::Rect::from_min_max(rect.min + egui::vec2(7.0, 3.0), rect.max - egui::vec2(7.0, 5.0));
        painter.rect_filled(body, egui::CornerRadius::same(8), look.tab_hover.gamma_multiply(hover_t));
    }
    let center_y = if view.below { rect.center().y } else { rect.center().y - 1.0 };
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 22.0, center_y), egui::vec2(16.0, 16.0));
    if view.loading {
        let time = ui.input(|input| input.time);
        look::spinner(painter, icon_rect.center(), 6.0, look.pal.accent, time, look::mix(fill, look.text, 0.12));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    } else {
        match view.mark {
            TabMark::Letter(letter) => look::letter_tile(painter, icon_rect, letter, look),
            TabMark::Glyph(kind) => look::glyph(painter, icon_rect.expand(1.0), kind, look.icon),
            TabMark::Mimir => {
                painter.image(mimir, icon_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            },
        }
    }
    let (dirty, label) = match view.label.strip_prefix("● ") {
        Some(rest) => (true, rest),
        None => (false, view.label),
    };
    let mut right = if show_close || dirty { close_rect.left() - 2.0 } else { rect.right() - 12.0 };
    if view.chromium {
        let badge = egui::Rect::from_min_max(egui::pos2(right - 18.0, center_y - 8.0), egui::pos2(right - 2.0, center_y + 8.0));
        let (badge_fill, badge_ink) = if look.dark {
            (egui::Color32::from_rgb(0x4A, 0x2A, 0x16), egui::Color32::from_rgb(0xFD, 0xBA, 0x74))
        } else {
            (egui::Color32::from_rgb(0xFF, 0xED, 0xD5), egui::Color32::from_rgb(0x9A, 0x34, 0x12))
        };
        painter.rect_filled(badge, 5.0, badge_fill);
        painter.text(badge.center() + egui::vec2(0.0, 0.5), egui::Align2::CENTER_CENTER, "C", look::bold(10.5), badge_ink);
        right = badge.left() - 4.0;
    }
    let text_left = icon_rect.right() + 9.0;
    let text_color = if view.selected { look.text } else { look::mix(look.text, fill, 0.22) };
    let font = egui::FontId::proportional(13.0);
    let galley = painter.layout_no_wrap(label.to_string(), font, text_color);
    let text_rect = egui::Rect::from_min_max(egui::pos2(text_left, rect.top()), egui::pos2(right.max(text_left), rect.bottom()));
    let text_pos = egui::pos2(text_left, center_y - galley.size().y / 2.0);
    let overflow = galley.size().x > text_rect.width();
    painter.with_clip_rect(text_rect.intersect(painter.clip_rect())).galley(text_pos, galley, text_color);
    if overflow && text_rect.width() > 4.0 {
        let fade_width = 22.0f32.min(text_rect.width());
        let bg = if view.selected { look.bar } else if hover_t > 0.5 { look.tab_hover } else { look.strip };
        look::fade_right(painter, egui::Rect::from_min_max(egui::pos2(text_rect.right() - fade_width, rect.top() + 4.0), egui::pos2(text_rect.right(), rect.bottom() - 6.0)), bg);
    }
    if show_close && (!dirty || hovered) {
        if over_close {
            let pressed = ui.input(|input| input.pointer.primary_down());
            painter.circle_filled(close_rect.center(), 10.0, if pressed { look.press } else { look.hover });
        }
        let close_color = if over_close { look.text } else { look.icon };
        look::glyph(painter, egui::Rect::from_center_size(close_rect.center(), egui::vec2(15.0, 15.0)), Glyph::Close, close_color);
    } else if dirty {
        painter.circle_filled(close_rect.center(), 4.0, look.pal.accent);
    }
    if let Some(color) = view.container {
        let inset = if view.below { 12.0 } else { 10.0 };
        let y = if view.below { rect.bottom() - 2.5 } else { rect.bottom() - 3.5 };
        let line = egui::Rect::from_min_max(egui::pos2(rect.left() + inset, y), egui::pos2(rect.right() - inset, y + 2.5));
        painter.rect_filled(line, 1.5, color);
    }
    let response = response.on_hover_text(&view.hint);
    let click = if (view.closable && response.middle_clicked()) || (response.clicked() && over_close) {
        TabClick::Close
    } else if response.clicked() {
        TabClick::Select
    } else {
        TabClick::None
    };
    (click, response)
}

fn tab_menu(ui: &mut egui::Ui, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>, index: usize, count: usize, web: bool, bookmarked: bool) {
    if web {
        let active = index == browser.active_index();
        if item(ui, "Reload Tab", if active { "Ctrl+R" } else { "" }) {
            actions.push(Action::ReloadTab(index));
        }
        if item_if(ui, browser.url_at(index).is_some(), "Duplicate Tab", "") {
            actions.push(Action::Duplicate(index));
        }
        let label = if bookmarked { "Remove Bookmark" } else { "Bookmark Tab" };
        if item_if(ui, browser.url_at(index).is_some(), label, if active { "Ctrl+D" } else { "" }) {
            actions.push(Action::ToggleBookmark(index));
        }
    } else if browser.editor_at(index).is_some() && ui.button("Save").clicked() {
        actions.push(Action::Save(index));
        ui.close();
    }
    if let (Some(id), Some(site)) = (browser.container_at(index), browser.url_at(index).and_then(|url| crate::containers::site_of(&url))) {
        let always = crate::containers::rules().iter().any(|(known, rule)| *known == site && *rule == id);
        if ui.button(if always { format!("Stop Always Opening {site} Here") } else { format!("Always Open {site} in This Container") }).clicked() {
            crate::containers::set_rule(&site, if always { None } else { Some(&id) });
            ui.close();
        }
    }
    if web && browser.url_at(index).is_some() && !crate::containers::list().is_empty() {
        let current = browser.container_at(index);
        ui.menu_button("Reopen in Container", |ui| {
            if ui.add_enabled(current.is_some(), Button::new("No Container")).clicked() {
                actions.push(Action::ReopenInContainer(index, None));
                ui.close();
            }
            for container in crate::containers::list() {
                if ui.add_enabled(current.as_deref() != Some(container.id.as_str()), Button::new(RichText::new(format!("● {}", container.name)).color(crate::containers::color32(&container.color)))).clicked() {
                    actions.push(Action::ReopenInContainer(index, Some(container.id.clone())));
                    ui.close();
                }
            }
        });
    }
    let movable = browser.url_at(index).is_some() || browser.editor_at(index).is_some_and(|editor| editor.path.is_some());
    if ui.add_enabled(movable, Button::new("Move to New Window")).on_disabled_hover_text("Only web pages and saved files can move to another window").clicked() {
        actions.push(Action::TabToWindow(index));
        ui.close();
    }
    if browser.dockable(index) {
        ui.separator();
        for side in [browser::Side::Bottom, browser::Side::Right, browser::Side::Left] {
            if ui.button(format!("Dock at {}", side.name())).clicked() {
                actions.push(Action::Dock(index, side));
                ui.close();
            }
        }
    }
    ui.separator();
    if item_if(ui, count > 1, "Close Tab", if index == browser.active_index() { "Ctrl+W" } else { "" }) {
        request_close(browser, state, actions, index);
    }
    if ui.add_enabled(count > 1, Button::new("Close Other Tabs")).clicked() {
        actions.push(Action::CloseOthers(index));
        ui.close();
    }
    if ui.add_enabled(index + 1 < count, Button::new("Close Tabs to the Right")).clicked() {
        actions.push(Action::CloseRight(index));
        ui.close();
    }
    ui.separator();
    if item_if(ui, browser.has_closed(), "Reopen Closed Tab", "Ctrl+Shift+T") {
        actions.push(Action::ReopenClosed);
    }
}

fn menu_closed_by_outside_click(ctx: &Context, area: egui::Rect) -> bool {
    ctx.input(|input| {
        input.key_pressed(Key::Escape)
            || (input.pointer.any_pressed() && input.pointer.interact_pos().is_some_and(|pos| !area.contains(pos)))
    })
}

fn short(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate(&flat, max)
}

fn draw_autofill(ctx: &Context, browser: &Browser, top: f32, state: &UiState, page_visible: bool) {
    let active = browser.active_tab_key();
    if let Some(dropdown) = crate::autofill::dropdown() {
        let showing = page_visible && dropdown.top && dropdown.tab == active && browser.page_menu.borrow().is_none();
        if showing {
            let scale = dropdown.dpr / ctx.pixels_per_point();
            let left = state.page_origin.map(|origin| origin.x).unwrap_or(0.0);
            let (x, y, width, height) = dropdown.rect;
            let at = egui::pos2(left + x * scale, top + (y + height) * scale + 2.0);
            let site = crate::autofill::site_label(&dropdown.origin);
            egui::Area::new(egui::Id::new("mimir-autofill"))
                .order(egui::Order::Foreground)
                .fixed_pos(at)
                .constrain(true)
                .show(ctx, |ui| {
                    let look = look::look(ui);
                    look::style_menu_ui(ui);
                    look::popup_frame(&look).show(ui, |ui| {
                        ui.set_min_width((width * scale).clamp(240.0, 420.0));
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                ui.label(RichText::new(format!("Saved for {site}")).size(11.5).color(look.muted));
                            });
                            ui.add_space(2.0);
                            for (id, username) in &dropdown.logins {
                                let name = if username.is_empty() { "(no username)".to_string() } else { username.clone() };
                                let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), egui::Sense::click());
                                if response.hovered() {
                                    ui.painter().rect_filled(rect, 8.0, look.menu_hover);
                                }
                                let badge = egui::Rect::from_center_size(egui::pos2(rect.left() + 18.0, rect.center().y), egui::vec2(24.0, 24.0));
                                ui.painter().rect_filled(badge, 7.0, look.tint);
                                crate::settingsui::paint_icon(ui.painter(), badge.shrink(4.0), crate::settingsui::Icon::Key, look.pal.accent_ink, 1.5);
                                ui.painter().text(egui::pos2(badge.right() + 10.0, rect.center().y), egui::Align2::LEFT_CENTER, &name, egui::FontId::proportional(13.5), look.text);
                                if response.clicked() {
                                    crate::autofill::pick(&dropdown.token, *id);
                                }
                            }
                        });
                    });
                });
        }
    }
    if let Some(prompt) = crate::autofill::save_prompt() {
        let right = ctx.content_rect().right();
        let site = crate::autofill::site_label(&prompt.origin);
        egui::Area::new(egui::Id::new("mimir-save-password"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(right - 380.0, top + 8.0))
            .constrain(true)
            .show(ctx, |ui| {
                let look = look::look(ui);
                look::card_frame(&look).show(ui, |ui| {
                    ui.set_width(360.0);
                    let title = if prompt.update { format!("Update the saved password for {site}?") } else { format!("Save password for {site}?") };
                    ui.horizontal(|ui| {
                        let (badge, _) = ui.allocate_exact_size(egui::vec2(38.0, 38.0), egui::Sense::hover());
                        ui.painter().rect_filled(badge, 11.0, look.tint);
                        crate::settingsui::paint_icon(ui.painter(), badge.shrink(9.0), crate::settingsui::Icon::Key, look.pal.accent_ink, 1.7);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.add(egui::Label::new(RichText::new(title).font(look::bold(14.5)).color(look.text)).wrap());
                            if !prompt.username.is_empty() {
                                ui.label(RichText::new(&prompt.username).size(13.0).color(look.text));
                            }
                            ui.label(RichText::new("It's encrypted on this computer.").size(12.0).color(look.muted));
                        });
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let save = if prompt.update { "Update" } else { "Save" };
                        let mut problem = None;
                        if look::primary(ui, &look, save).clicked() {
                            problem = crate::autofill::answer(prompt.id, crate::autofill::Answer::Save).err();
                        }
                        if look::secondary(ui, &look, "Not Now").clicked() {
                            let _ = crate::autofill::answer(prompt.id, crate::autofill::Answer::NotNow);
                        }
                        if !prompt.update && look::quiet(ui, &look, "Never for This Site").clicked() {
                            let _ = crate::autofill::answer(prompt.id, crate::autofill::Answer::Never);
                        }
                        if let Some(problem) = problem {
                            eprintln!("mimir: saving a password failed: {problem}");
                        }
                    });
                });
            });
    }
}

fn draw_page_menu(ctx: &Context, browser: &Browser, top: f32, state: &UiState, actions: &mut Vec<Action>, active_index: usize) {
    let Some((hit, dock)) = browser.page_menu.borrow().as_ref().map(|pending| (pending.hit.clone(), pending.dock)) else {
        return;
    };
    let dock_origin = dock.and_then(|side| state.dock_web_rects.iter().find(|(other, _)| *other == side).map(|(_, rect)| rect.min));
    let page = browser.page_state();
    let pixels_per_point = ctx.pixels_per_point();
    let left = state.page_origin.map(|origin| origin.x).unwrap_or(0.0);
    let at = match dock_origin {
        Some(origin) => origin + egui::vec2(hit.x / pixels_per_point, hit.y / pixels_per_point),
        None => egui::pos2(left + hit.x / pixels_per_point, top + hit.y / pixels_per_point),
    };
    let mut command: Option<PageCommand> = None;
    let engine = if state.settings.engine == "Custom" { "the web".to_string() } else { state.settings.engine.clone() };
    let marked = page.url.as_ref().is_some_and(|url| state.bookmarks.contains(url));
    let area = egui::Area::new(egui::Id::unique("mimir-page-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(true)
        .show(ctx, |ui| {
            let menu_look = look::look(ui);
            look::style_menu_ui(ui);
            look::popup_frame(&menu_look).show(ui, |ui| {
                ui.set_min_width(250.0);
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                    let mut any = false;
                    if let Some(link) = &hit.link {
                        if item(ui, "Open Link in New Tab", "") {
                            command = Some(PageCommand::OpenTab(link.clone()));
                        }
                        if item(ui, "Open Link in Background Tab", "") {
                            command = Some(PageCommand::OpenBackground(link.clone()));
                        }
                        let mut picked = None;
                        container_menu(ui, "Open Link in New Container Tab", |id| picked = Some(id));
                        if let Some(id) = picked {
                            actions.push(Action::OpenInContainer(link.clone(), id));
                            command = Some(PageCommand::Dismiss);
                        }
                        ui.separator();
                        if item(ui, "Copy Link", "") {
                            ctx.copy_text(link.to_string());
                            command = Some(PageCommand::Dismiss);
                        }
                        if item(ui, "Save Link As...", "") {
                            command = Some(PageCommand::Save(link.clone()));
                        }
                        any = true;
                    }
                    if let Some(image) = &hit.image {
                        if any {
                            ui.separator();
                        }
                        if item(ui, "Open Image in New Tab", "") {
                            command = Some(PageCommand::OpenTab(image.clone()));
                        }
                        if item(ui, "Copy Image Address", "") {
                            ctx.copy_text(image.to_string());
                            command = Some(PageCommand::Dismiss);
                        }
                        if item(ui, "Save Image As...", "") {
                            command = Some(PageCommand::Save(image.clone()));
                        }
                        any = true;
                    }
                    if let Some(media) = &hit.media {
                        if any {
                            ui.separator();
                        }
                        if item(ui, "Open Video in New Tab", "") {
                            command = Some(PageCommand::OpenTab(media.clone()));
                        }
                        if item(ui, "Copy Video Address", "") {
                            ctx.copy_text(media.to_string());
                            command = Some(PageCommand::Dismiss);
                        }
                        if item(ui, "Save Video As...", "") {
                            command = Some(PageCommand::Save(media.clone()));
                        }
                        any = true;
                    }
                    if hit.editable {
                        if any {
                            ui.separator();
                        }
                        let origin = page.url.as_ref().and_then(|url| crate::passwords::origin_of(url.as_str()));
                        if let (Some(origin), Some(tab)) = (origin, browser.active_tab_key()) {
                            let logins = crate::passwords::logins_for(&origin);
                            for (id, username) in &logins {
                                let name = if username.is_empty() { "(no username)".to_string() } else { username.clone() };
                                if item(ui, &format!("Fill Password: {name}"), "") {
                                    crate::autofill::pick_for_tab(&tab, &origin, *id);
                                    command = Some(PageCommand::Dismiss);
                                }
                            }
                            if !logins.is_empty() {
                                ui.separator();
                            }
                        }
                        if hit.chromium {
                            if item_if(ui, hit.can_undo, "Undo", "Ctrl+Z") {
                                command = Some(PageCommand::Undo);
                            }
                            if item_if(ui, hit.can_redo, "Redo", "Ctrl+Shift+Z") {
                                command = Some(PageCommand::Redo);
                            }
                            ui.separator();
                        }
                        if item_if(ui, hit.can_cut, "Cut", "Ctrl+X") {
                            command = Some(PageCommand::Cut);
                        }
                        if item_if(ui, hit.can_copy, "Copy", "Ctrl+C") {
                            command = Some(PageCommand::Copy);
                        }
                        if item_if(ui, hit.can_paste, "Paste", "Ctrl+V") {
                            command = Some(PageCommand::Paste);
                        }
                        ui.separator();
                        if item(ui, "Select All", "Ctrl+A") {
                            command = Some(PageCommand::SelectAll);
                        }
                        any = true;
                    } else if hit.selection.is_some() || hit.can_copy {
                        if any {
                            ui.separator();
                        }
                        if item(ui, "Copy", "Ctrl+C") {
                            match (&hit.selection, hit.chromium) {
                                (Some(text), false) => {
                                    ctx.copy_text(text.clone());
                                    command = Some(PageCommand::Dismiss);
                                },
                                _ => command = Some(PageCommand::Copy),
                            }
                        }
                        if let Some(text) = &hit.selection {
                            if item(ui, &format!("Search {engine} for \u{201c}{}\u{201d}", short(text, 24)), "") {
                                actions.push(Action::GoNewTab(text.clone()));
                                command = Some(PageCommand::Dismiss);
                            }
                        }
                        any = true;
                    }
                    if !any {
                        if item_if(ui, page.can_back, "Back", "Alt+Left") {
                            command = Some(PageCommand::Back);
                        }
                        if item_if(ui, page.can_forward, "Forward", "Alt+Right") {
                            command = Some(PageCommand::Forward);
                        }
                        if item(ui, "Reload", "Ctrl+R") {
                            command = Some(PageCommand::Reload);
                        }
                        ui.separator();
                        if item_if(ui, page.url.is_some(), if marked { "Remove Bookmark" } else { "Bookmark This Page" }, "Ctrl+D") {
                            actions.push(Action::ToggleBookmark(active_index));
                            command = Some(PageCommand::Dismiss);
                        }
                        if dock.is_none() && item_if(ui, page.url.is_some(), "Save Page As...", "Ctrl+S") {
                            command = Some(PageCommand::SavePage);
                        }
                        if dock.is_none() && item(ui, "Print...", "Ctrl+P") {
                            if hit.chromium {
                                command = Some(PageCommand::Print);
                            } else {
                                actions.push(Action::Print);
                                command = Some(PageCommand::Dismiss);
                            }
                        }
                        if item_if(ui, page.url.is_some(), "Copy Page Address", "") {
                            if let Some(url) = &page.url {
                                ctx.copy_text(url.to_string());
                            }
                            command = Some(PageCommand::Dismiss);
                        }
                        ui.separator();
                        if item(ui, "Select All", "Ctrl+A") {
                            command = Some(PageCommand::SelectAll);
                        }
                        if dock.is_none() && item(ui, "View Page Source", "Ctrl+U") {
                            command = Some(PageCommand::ViewSource);
                        }
                        if dock.is_none() && item(ui, if hit.chromium { "Open This Site in Servo" } else { "Open This Site in Chromium" }, "") {
                            command = Some(PageCommand::OtherEngine);
                        }
                    }
                    if let Some((host, id, info)) = extension_menu_items(ui, &hit, page.url.as_ref(), !any) {
                        actions.push(Action::ExtensionMenu(host, id, info));
                        command = Some(PageCommand::Dismiss);
                    }
                });
            });
        });
    if command.is_none() && menu_closed_by_outside_click(ctx, area.response.rect) {
        command = Some(PageCommand::Dismiss);
    }
    if let Some(command) = command {
        actions.push(Action::Page(command));
    }
}

#[derive(Clone)]
pub enum BookmarkDrag {
    Item(usize),
    Folder(String),
}

pub enum BookmarkChange {
    Before(BookmarkDrag, usize),
    After(BookmarkDrag, usize),
    Into(BookmarkDrag, String),
    Remove(usize),
}

pub fn apply_bookmark_changes(bookmarks: &mut crate::bookmarks::Bookmarks, changes: Vec<BookmarkChange>, notice: &mut Option<String>) {
    for change in changes {
        let result = match change {
            BookmarkChange::Before(BookmarkDrag::Item(index), target) => bookmarks.move_before(index, target),
            BookmarkChange::After(BookmarkDrag::Item(index), target) => bookmarks.move_after(index, target),
            BookmarkChange::Before(BookmarkDrag::Folder(path), target) | BookmarkChange::After(BookmarkDrag::Folder(path), target) => {
                let into = bookmarks.folder_of(target).to_string();
                bookmarks.move_folder(&path, &into)
            },
            BookmarkChange::Into(BookmarkDrag::Item(index), folder) => bookmarks.set_folder(index, &folder),
            BookmarkChange::Into(BookmarkDrag::Folder(path), folder) => bookmarks.move_folder(&path, &folder),
            BookmarkChange::Remove(index) => bookmarks.remove(index),
        };
        if let Err(error) = result {
            *notice = Some(format!("Could not save bookmarks: {error}"));
        }
    }
}

fn drop_marker(ui: &egui::Ui, rect: egui::Rect, horizontal: bool, before: bool) {
    let color = ui.style().visuals.selection.bg_fill;
    let stroke = egui::Stroke::new(2.5, color);
    if horizontal {
        let x = if before { rect.left() - 1.0 } else { rect.right() + 1.0 };
        ui.painter().line_segment([egui::pos2(x, rect.top() + 2.0), egui::pos2(x, rect.bottom() - 2.0)], stroke);
    } else {
        let y = if before { rect.top() } else { rect.bottom() };
        ui.painter().line_segment([egui::pos2(rect.left() + 4.0, y), egui::pos2(rect.right() - 4.0, y)], stroke);
    }
}

fn item_drop(ui: &egui::Ui, response: &egui::Response, index: usize, horizontal: bool, changes: &mut Vec<BookmarkChange>) {
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let before = pointer.is_some_and(|pos| if horizontal { pos.x < response.rect.center().x } else { pos.y < response.rect.center().y });
    if let Some(payload) = response.dnd_hover_payload::<BookmarkDrag>() {
        if !matches!(&*payload, BookmarkDrag::Item(dragged) if *dragged == index) {
            drop_marker(ui, response.rect, horizontal, before);
        }
    }
    if let Some(payload) = response.dnd_release_payload::<BookmarkDrag>() {
        let payload = (*payload).clone();
        if !matches!(&payload, BookmarkDrag::Item(dragged) if *dragged == index) {
            changes.push(if before { BookmarkChange::Before(payload, index) } else { BookmarkChange::After(payload, index) });
        }
    }
}

fn folder_drop(ui: &egui::Ui, response: &egui::Response, folder: &str, changes: &mut Vec<BookmarkChange>) {
    if let Some(payload) = response.dnd_hover_payload::<BookmarkDrag>() {
        if !matches!(&*payload, BookmarkDrag::Folder(path) if path == folder) {
            ui.painter().rect_stroke(response.rect.expand(1.0), 4.0, egui::Stroke::new(2.0, ui.style().visuals.selection.bg_fill), egui::StrokeKind::Outside);
        }
    }
    if let Some(payload) = response.dnd_release_payload::<BookmarkDrag>() {
        let payload = (*payload).clone();
        if !matches!(&payload, BookmarkDrag::Folder(path) if path == folder || folder.starts_with(&format!("{path}/"))) {
            changes.push(BookmarkChange::Into(payload, folder.to_string()));
        }
    }
}

pub fn folder_drop_target(ui: &egui::Ui, response: &egui::Response, folder: &str, changes: &mut Vec<BookmarkChange>) {
    folder_drop(ui, response, folder, changes);
}

pub fn item_drop_target(ui: &egui::Ui, response: &egui::Response, index: usize, changes: &mut Vec<BookmarkChange>) {
    item_drop(ui, response, index, false, changes);
}

fn bookmark_chip_width(ui: &egui::Ui, label: &str) -> f32 {
    ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(13.0), egui::Color32::WHITE).size().x + 40.0
}

fn bookmark_chip(ui: &mut egui::Ui, look: &Look, label: &str, url: Option<&url::Url>, active: bool) -> egui::Response {
    let width = bookmark_chip_width(ui, label);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click_and_drag());
    let hover = ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered() || active, 0.08);
    if response.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 8.0, look.press);
    } else if hover > 0.0 {
        ui.painter().rect_filled(rect, 8.0, look.hover.gamma_multiply(hover));
    }
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 16.0, rect.center().y), egui::vec2(16.0, 16.0));
    match url {
        Some(url) => match look::site_letter(Some(url)) {
            Some(letter) if url.scheme() != "file" => look::letter_tile(ui.painter(), icon_rect, letter, look),
            _ => look::glyph(ui.painter(), icon_rect.expand(1.0), if url.scheme() == "file" { Glyph::Page } else { Glyph::Globe }, look.icon),
        },
        None => look::glyph(ui.painter(), icon_rect.expand(1.0), Glyph::Folder, look::mix(look.icon, look.pal.accent, 0.35)),
    }
    ui.painter().text(egui::pos2(icon_rect.right() + 7.0, rect.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), look::mix(look.text, look.bar, 0.08));
    response
}

fn bookmark_bar_item(ui: &mut egui::Ui, bookmarks: &crate::bookmarks::Bookmarks, index: usize, actions: &mut Vec<Action>, changes: &mut Vec<BookmarkChange>) {
    let look = look::look(ui);
    let (title, url) = &bookmarks.items[index];
    let response = bookmark_chip(ui, &look, &truncate(title, 22), Some(url), false).on_hover_text(url.as_str());
    if response.drag_started() {
        response.dnd_set_drag_payload(BookmarkDrag::Item(index));
    }
    if response.clicked() {
        actions.push(Action::OpenBookmark(url.clone()));
    }
    if response.middle_clicked() {
        actions.push(Action::GoNewTab(url.to_string()));
    }
    item_drop(ui, &response, index, true, changes);
    look::context_menu(&response, |ui| bookmark_context(ui, url, index, actions, changes));
}

fn bookmark_context(ui: &mut egui::Ui, url: &url::Url, index: usize, actions: &mut Vec<Action>, changes: &mut Vec<BookmarkChange>) {
    if ui.button("Open").clicked() {
        actions.push(Action::OpenBookmark(url.clone()));
        ui.close();
    }
    if ui.button("Open in New Tab").clicked() {
        actions.push(Action::GoNewTab(url.to_string()));
        ui.close();
    }
    if ui.button("Copy Address").clicked() {
        ui.ctx().copy_text(url.to_string());
        ui.close();
    }
    ui.separator();
    if ui.button("Edit or Move...").clicked() {
        actions.push(Action::OpenInternal(browser::Internal::Bookmarks));
        ui.close();
    }
    if ui.button("Delete").clicked() {
        changes.push(BookmarkChange::Remove(index));
        ui.close();
    }
}

fn bookmark_folder_button(ui: &mut egui::Ui, bookmarks: &crate::bookmarks::Bookmarks, folder: &str, actions: &mut Vec<Action>, changes: &mut Vec<BookmarkChange>) {
    let look = look::look(ui);
    let name = truncate(crate::bookmarks::name_of(folder), 22);
    let memory = egui::Id::unique(("mimir-bookmark-folder-open", folder.to_string()));
    let open = ui.ctx().data(|data| data.get_temp::<bool>(memory)).unwrap_or(false);
    let response = bookmark_chip(ui, &look, &name, None, open).on_hover_text(format!("{} bookmarks", bookmarks.count_in(folder)));
    if response.drag_started() {
        response.dnd_set_drag_payload(BookmarkDrag::Folder(folder.to_string()));
    }
    folder_drop(ui, &response, folder, changes);
    let shown = look::popup_menu(&response, |ui| {
        folder_contents(ui, bookmarks, folder, actions, changes);
    })
    .is_some();
    ui.ctx().data_mut(|data| data.insert_temp(memory, shown));
}

fn bookmark_folder_menu(ui: &mut egui::Ui, bookmarks: &crate::bookmarks::Bookmarks, folder: &str, actions: &mut Vec<Action>, changes: &mut Vec<BookmarkChange>) {
    let look = look::look(ui);
    let inner = ui.menu_button(format!("\u{2002}\u{2002}\u{2002}{}", truncate(crate::bookmarks::name_of(folder), 50)), |ui| {
        folder_contents(ui, bookmarks, folder, actions, changes);
    });
    let response = inner.response.interact(egui::Sense::drag());
    look::glyph(ui.painter(), egui::Rect::from_center_size(egui::pos2(response.rect.left() + 17.0, response.rect.center().y), egui::vec2(17.0, 17.0)), Glyph::Folder, look::mix(look.icon, look.pal.accent, 0.35));
    if response.drag_started() {
        response.dnd_set_drag_payload(BookmarkDrag::Folder(folder.to_string()));
    }
    folder_drop(ui, &response, folder, changes);
}

fn folder_contents(ui: &mut egui::Ui, bookmarks: &crate::bookmarks::Bookmarks, folder: &str, actions: &mut Vec<Action>, changes: &mut Vec<BookmarkChange>) {
    let subfolders = bookmarks.subfolders(folder);
    let items = bookmarks.items_in(folder);
    if subfolders.is_empty() && items.is_empty() {
        ui.add_enabled(false, Button::new("Empty folder"));
        return;
    }
    let room = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 60.0).max(120.0);
    let wanted = ((subfolders.len() + items.len()) as f32 * 24.0 + 8.0).min(room);
    egui::ScrollArea::vertical().id_salt(("mimir-bookmark-folder", folder.to_string())).max_height(room).min_scrolled_height(wanted).show(ui, |ui| {
        for sub in &subfolders {
            bookmark_folder_menu(ui, bookmarks, sub, actions, changes);
        }
        for index in &items {
            bookmark_menu_item(ui, bookmarks, *index, actions, changes);
        }
    });
    if items.len() > 1 {
        ui.separator();
        if ui.button(format!("Open All {} in Tabs", items.len())).clicked() {
            for index in &items {
                actions.push(Action::GoNewTab(bookmarks.items[*index].1.to_string()));
            }
            ui.close();
        }
    }
}

fn bookmark_menu_item(ui: &mut egui::Ui, bookmarks: &crate::bookmarks::Bookmarks, index: usize, actions: &mut Vec<Action>, changes: &mut Vec<BookmarkChange>) {
    let look = look::look(ui);
    let (title, url) = &bookmarks.items[index];
    let response = ui.add(Button::new(format!("\u{2002}\u{2002}\u{2002}{}", truncate(title, 60))).sense(egui::Sense::click_and_drag())).on_hover_text(url.as_str());
    let icon_rect = egui::Rect::from_center_size(egui::pos2(response.rect.left() + 17.0, response.rect.center().y), egui::vec2(15.0, 15.0));
    match look::site_letter(Some(url)) {
        Some(letter) if url.scheme() != "file" => look::letter_tile(ui.painter(), icon_rect, letter, &look),
        _ => look::glyph(ui.painter(), icon_rect.expand(1.0), if url.scheme() == "file" { Glyph::Page } else { Glyph::Globe }, look.icon),
    }
    if response.drag_started() {
        response.dnd_set_drag_payload(BookmarkDrag::Item(index));
    }
    if response.clicked() {
        actions.push(Action::OpenBookmark(url.clone()));
        ui.close();
    }
    if response.middle_clicked() {
        actions.push(Action::GoNewTab(url.to_string()));
    }
    item_drop(ui, &response, index, false, changes);
    look::context_menu(&response, |ui| bookmark_context(ui, url, index, actions, changes));
}

fn container_menu(ui: &mut egui::Ui, label: &str, mut chosen: impl FnMut(String)) {
    let list = crate::containers::list();
    if list.is_empty() {
        return;
    }
    look::menu_button(ui, label, |ui| {
        for container in list {
            if ui.button(RichText::new(format!("● {}", container.name)).color(crate::containers::color32(&container.color))).clicked() {
                chosen(container.id.clone());
                ui.close();
            }
        }
    });
}

fn extension_menu_items(ui: &mut egui::Ui, hit: &browser::PageHit, page: Option<&url::Url>, plain_page: bool) -> Option<(String, String, serde_json::Value)> {
    let menus = crate::extensions::menus();
    if menus.is_empty() {
        return None;
    }
    let page_url = page.map(|url| url.to_string()).unwrap_or_default();
    let mut contexts = vec!["all"];
    if plain_page {
        contexts.push("page");
    }
    contexts.push("frame");
    if hit.link.is_some() {
        contexts.push("link");
    }
    if hit.image.is_some() {
        contexts.push("image");
    }
    if hit.media.is_some() {
        contexts.push("video");
        contexts.push("audio");
    }
    if hit.selection.as_deref().is_some_and(|text| !text.trim().is_empty()) {
        contexts.push("selection");
    }
    if hit.editable {
        contexts.push("editable");
    }
    let target = hit.link.as_ref().or(hit.image.as_ref()).or(hit.media.as_ref()).map(|url| url.to_string());
    let shown = |item: &crate::extensions::MenuItem| item.visible;
    let fits = |item: &crate::extensions::MenuItem| {
        shown(item)
            && item.contexts.iter().any(|context| contexts.contains(&context.as_str()) || context == "all")
            && (item.patterns.is_empty() || crate::extensions::api::matches_any(&item.patterns, &page_url))
            && (item.target_patterns.is_empty() || target.as_ref().is_none_or(|target| crate::extensions::api::matches_any(&item.target_patterns, target)))
    };
    let selection = hit.selection.clone().unwrap_or_default();
    let title = |item: &crate::extensions::MenuItem| item.title.replace("%s", &short(&selection, 32));
    let info = |item: &crate::extensions::MenuItem| {
        let mut info = serde_json::json!({ "menuItemId": item.id, "editable": hit.editable, "pageUrl": page_url, "frameUrl": page_url, "frameId": 0 });
        if let Some(parent) = &item.parent {
            info["parentMenuItemId"] = serde_json::json!(parent);
        }
        if let Some(link) = &hit.link {
            info["linkUrl"] = serde_json::json!(link.as_str());
        }
        if let Some(image) = &hit.image {
            info["srcUrl"] = serde_json::json!(image.as_str());
            info["mediaType"] = serde_json::json!("image");
        }
        if let Some(media) = &hit.media {
            info["srcUrl"] = serde_json::json!(media.as_str());
            info["mediaType"] = serde_json::json!("video");
        }
        if !selection.is_empty() {
            info["selectionText"] = serde_json::json!(selection);
        }
        if item.kind == "checkbox" || item.kind == "radio" {
            info["wasChecked"] = serde_json::json!(item.checked);
            info["checked"] = serde_json::json!(if item.kind == "checkbox" { !item.checked } else { true });
        }
        info
    };
    let mut picked = None;
    let mut hosts: Vec<String> = Vec::new();
    for item in &menus {
        if !hosts.contains(&item.ext) {
            hosts.push(item.ext.clone());
        }
    }
    let mut first = true;
    for host in hosts {
        let items: Vec<&crate::extensions::MenuItem> = menus.iter().filter(|item| item.ext == host).collect();
        let tops: Vec<&crate::extensions::MenuItem> = items.iter().copied().filter(|item| item.parent.is_none() && fits(item)).collect();
        if tops.is_empty() {
            continue;
        }
        if first {
            ui.separator();
            first = false;
        }
        fn draw(ui: &mut egui::Ui, item: &crate::extensions::MenuItem, all: &[&crate::extensions::MenuItem], fits: &dyn Fn(&crate::extensions::MenuItem) -> bool, title: &dyn Fn(&crate::extensions::MenuItem) -> String, picked: &mut Option<(String, String)>) {
            let children: Vec<&crate::extensions::MenuItem> = all.iter().copied().filter(|child| child.parent.as_deref() == Some(item.id.as_str()) && fits(child)).collect();
            if item.kind == "separator" {
                ui.separator();
                return;
            }
            let label = match item.kind.as_str() {
                "checkbox" | "radio" if item.checked => format!("✓ {}", title(item)),
                "checkbox" | "radio" => format!("    {}", title(item)),
                _ => title(item),
            };
            if !children.is_empty() {
                look::menu_button(ui, label, |ui| {
                    for child in &children {
                        draw(ui, child, all, fits, title, picked);
                    }
                });
            } else if ui.add_enabled(item.enabled, egui::Button::new(label)).clicked() {
                *picked = Some((item.ext.clone(), item.id.clone()));
            }
        }
        let mut chosen: Option<(String, String)> = None;
        if tops.len() == 1 {
            draw(ui, tops[0], &items, &fits, &title, &mut chosen);
        } else {
            let name = crate::extensions::find(&host).map(|ext| ext.name).unwrap_or_default();
            look::menu_button(ui, name, |ui| {
                for top in &tops {
                    draw(ui, top, &items, &fits, &title, &mut chosen);
                }
            });
        }
        if let Some((host, id)) = chosen {
            if let Some(item) = items.iter().find(|item| item.id == id) {
                picked = Some((host, id, info(item)));
            }
        }
    }
    picked
}

#[derive(Clone, Copy)]
enum CodeIcon {
    New,
    OpenFile,
    OpenFolder,
    Save,
    SaveAll,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Find,
    Replace,
    FindFiles,
    Comment,
    Indent,
    Outdent,
    FoldAll,
    UnfoldAll,
    Bookmark,
    Wrap,
    Whitespace,
    Guides,
    Map,
    Sidebar,
    Record(bool),
    Play,
    Compare,
}

fn code_icon(ui: &mut egui::Ui, icon: CodeIcon, enabled: bool, active: bool, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(26.0, 24.0), egui::Sense::click());
    let response = response.on_hover_text(hint);
    let visuals = ui.visuals().clone();
    if active {
        ui.painter().rect_filled(rect.shrink(1.0), 4.0, visuals.selection.bg_fill.gamma_multiply(0.35));
    } else if enabled && (response.hovered() || response.is_pointer_button_down_on()) {
        ui.painter().rect_filled(rect.shrink(1.0), 4.0, visuals.widgets.hovered.weak_bg_fill);
    }
    let color = if enabled { visuals.text_color() } else { visuals.weak_text_color().gamma_multiply(0.6) };
    let accent = if enabled { visuals.selection.bg_fill } else { color };
    let stroke = egui::Stroke::new(1.4, color);
    let thin = egui::Stroke::new(1.1, color);
    let c = rect.center();
    let p = ui.painter();
    let v = |x: f32, y: f32| c + egui::vec2(x, y);
    let line = |a: egui::Pos2, b: egui::Pos2, s: egui::Stroke| p.line_segment([a, b], s);
    let page = |dx: f32, dy: f32| {
        let points = vec![v(-5.0 + dx, -7.0 + dy), v(2.0 + dx, -7.0 + dy), v(5.0 + dx, -4.0 + dy), v(5.0 + dx, 7.0 + dy), v(-5.0 + dx, 7.0 + dy)];
        p.add(egui::Shape::closed_line(points, stroke));
        line(v(2.0 + dx, -7.0 + dy), v(2.0 + dx, -4.0 + dy), thin);
        line(v(2.0 + dx, -4.0 + dy), v(5.0 + dx, -4.0 + dy), thin);
    };
    let folder = |dx: f32, dy: f32| {
        let points = vec![v(-7.0 + dx, -5.0 + dy), v(-2.0 + dx, -5.0 + dy), v(0.0 + dx, -3.0 + dy), v(7.0 + dx, -3.0 + dy), v(7.0 + dx, 6.0 + dy), v(-7.0 + dx, 6.0 + dy)];
        p.add(egui::Shape::closed_line(points, stroke));
    };
    let floppy = |dx: f32, dy: f32| {
        let points = vec![v(-6.0 + dx, -6.0 + dy), v(4.0 + dx, -6.0 + dy), v(6.0 + dx, -4.0 + dy), v(6.0 + dx, 6.0 + dy), v(-6.0 + dx, 6.0 + dy)];
        p.add(egui::Shape::closed_line(points, stroke));
        p.rect_stroke(egui::Rect::from_min_max(v(-3.0 + dx, -6.0 + dy), v(3.0 + dx, -2.0 + dy)), 0.0, thin, egui::StrokeKind::Middle);
        p.rect_stroke(egui::Rect::from_min_max(v(-4.0 + dx, 1.0 + dy), v(4.0 + dx, 6.0 + dy)), 0.0, thin, egui::StrokeKind::Middle);
    };
    let magnifier = |dx: f32, dy: f32, r: f32| {
        p.circle_stroke(v(-1.5 + dx, -1.5 + dy), r, stroke);
        line(v(-1.5 + dx + r * 0.7, -1.5 + dy + r * 0.7), v(dx + r + 2.5, dy + r + 2.5), egui::Stroke::new(2.0, color));
    };
    let arc = |flip: f32| {
        let points: Vec<egui::Pos2> = (0..=16).map(|i| {
            let angle = std::f32::consts::PI * (1.1 - i as f32 / 16.0 * 1.2);
            v(flip * angle.cos() * 5.0, 2.0 - angle.sin() * 5.0)
        }).collect();
        let tip = points[0];
        p.add(egui::Shape::line(points, stroke));
        line(tip, tip + egui::vec2(flip * -0.5, -4.0), stroke);
        line(tip, tip + egui::vec2(flip * 4.0, -0.5), stroke);
    };
    let text_lines = |x0: f32, widths: &[f32]| {
        for (i, w) in widths.iter().enumerate() {
            let y = -5.0 + i as f32 * 3.4;
            line(v(x0, y), v(x0 + w, y), thin);
        }
    };
    match icon {
        CodeIcon::New => {
            page(-1.0, 0.0);
            line(v(4.0, 4.0), v(9.0, 4.0), egui::Stroke::new(1.6, accent));
            line(v(6.5, 1.5), v(6.5, 6.5), egui::Stroke::new(1.6, accent));
        },
        CodeIcon::OpenFile => {
            page(-2.0, 0.0);
            line(v(1.0, 2.0), v(8.0, 2.0), egui::Stroke::new(1.6, accent));
            line(v(5.0, -1.0), v(8.0, 2.0), egui::Stroke::new(1.6, accent));
            line(v(5.0, 5.0), v(8.0, 2.0), egui::Stroke::new(1.6, accent));
        },
        CodeIcon::OpenFolder => folder(0.0, 0.0),
        CodeIcon::Save => floppy(0.0, 0.0),
        CodeIcon::SaveAll => {
            floppy(2.0, 2.0);
            line(v(-8.0, -4.0), v(-8.0, -8.0), thin);
            line(v(-8.0, -8.0), v(2.0, -8.0), thin);
        },
        CodeIcon::Undo => arc(1.0),
        CodeIcon::Redo => arc(-1.0),
        CodeIcon::Cut => {
            p.circle_stroke(v(-4.0, 5.0), 2.3, stroke);
            p.circle_stroke(v(4.0, 5.0), 2.3, stroke);
            line(v(-2.6, 3.4), v(4.0, -7.0), stroke);
            line(v(2.6, 3.4), v(-4.0, -7.0), stroke);
        },
        CodeIcon::Copy => {
            p.rect_stroke(egui::Rect::from_min_max(v(-6.0, -6.0), v(2.0, 3.0)), 1.5, stroke, egui::StrokeKind::Middle);
            p.rect_stroke(egui::Rect::from_min_max(v(-2.0, -2.0), v(6.0, 7.0)), 1.5, stroke, egui::StrokeKind::Middle);
        },
        CodeIcon::Paste => {
            p.rect_stroke(egui::Rect::from_min_max(v(-6.0, -5.0), v(6.0, 7.0)), 1.5, stroke, egui::StrokeKind::Middle);
            p.rect_filled(egui::Rect::from_min_max(v(-3.0, -7.5), v(3.0, -4.0)), 1.0, color);
            text_lines(-3.0, &[6.0, 4.0]);
        },
        CodeIcon::Find => magnifier(0.0, 0.0, 4.5),
        CodeIcon::Replace => {
            magnifier(-2.0, -2.0, 3.5);
            line(v(1.0, 7.0), v(8.0, 7.0), egui::Stroke::new(1.5, accent));
            line(v(5.5, 4.5), v(8.0, 7.0), egui::Stroke::new(1.5, accent));
        },
        CodeIcon::FindFiles => {
            folder(-1.0, 1.0);
            p.circle_filled(v(3.5, -0.5), 3.4, visuals.panel_fill);
            p.circle_stroke(v(3.5, -0.5), 2.8, egui::Stroke::new(1.3, accent));
            line(v(5.5, 1.5), v(8.5, 4.5), egui::Stroke::new(1.8, accent));
        },
        CodeIcon::Comment => {
            p.text(c, egui::Align2::CENTER_CENTER, "//", egui::FontId::monospace(13.0), color);
        },
        CodeIcon::Indent | CodeIcon::Outdent => {
            text_lines(-1.0, &[8.0, 6.0, 8.0, 6.0]);
            let (from, to) = if matches!(icon, CodeIcon::Indent) { (-8.0, -3.0) } else { (-3.0, -8.0) };
            let s = egui::Stroke::new(1.5, accent);
            line(v(from, 0.0), v(to, 0.0), s);
            line(v(to, 0.0), v(to + (from - to) * 0.5, -2.5), s);
            line(v(to, 0.0), v(to + (from - to) * 0.5, 2.5), s);
        },
        CodeIcon::FoldAll | CodeIcon::UnfoldAll => {
            for dy in [-4.0, 4.0] {
                let r = egui::Rect::from_center_size(v(-3.0, dy), egui::vec2(7.0, 7.0));
                p.rect_stroke(r, 1.0, thin, egui::StrokeKind::Middle);
                line(r.center() - egui::vec2(2.0, 0.0), r.center() + egui::vec2(2.0, 0.0), thin);
                if matches!(icon, CodeIcon::UnfoldAll) {
                    line(r.center() - egui::vec2(0.0, 2.0), r.center() + egui::vec2(0.0, 2.0), thin);
                }
                line(v(2.0, dy), v(8.0, dy), thin);
            }
        },
        CodeIcon::Bookmark => {
            text_lines(-2.0, &[9.0, 7.0, 9.0, 7.0]);
            p.circle_filled(v(-6.0, -1.6), 2.8, accent);
        },
        CodeIcon::Wrap => {
            line(v(-7.0, -5.0), v(7.0, -5.0), thin);
            let points = vec![v(-7.0, 0.0), v(5.0, 0.0), v(7.0, 2.0), v(5.0, 4.0), v(-1.0, 4.0)];
            p.add(egui::Shape::line(points, thin));
            line(v(-1.0, 4.0), v(1.5, 1.5), thin);
            line(v(-1.0, 4.0), v(1.5, 6.5), thin);
        },
        CodeIcon::Whitespace => {
            for x in [-6.0, -2.5, 1.0] {
                p.circle_filled(v(x, -3.0), 1.2, color);
            }
            line(v(-6.0, 4.0), v(6.0, 4.0), thin);
            line(v(6.0, 4.0), v(3.5, 1.5), thin);
            line(v(6.0, 4.0), v(3.5, 6.5), thin);
        },
        CodeIcon::Guides => {
            for x in [-5.0, -1.0, 3.0] {
                let mut y = -7.0;
                while y < 7.0 {
                    line(v(x, y), v(x, y + 1.6), thin);
                    y += 3.2;
                }
            }
            line(v(5.0, -2.0), v(8.0, -2.0), thin);
        },
        CodeIcon::Map => {
            p.rect_stroke(egui::Rect::from_min_max(v(-7.0, -7.0), v(7.0, 7.0)), 1.5, thin, egui::StrokeKind::Middle);
            p.rect_filled(egui::Rect::from_min_max(v(2.0, -6.0), v(6.0, 6.0)), 0.0, color.gamma_multiply(0.35));
            text_lines(-5.0, &[5.0, 3.0, 5.0, 4.0]);
        },
        CodeIcon::Sidebar => {
            p.rect_stroke(egui::Rect::from_min_max(v(-7.0, -6.0), v(7.0, 6.0)), 1.5, thin, egui::StrokeKind::Middle);
            p.rect_filled(egui::Rect::from_min_max(v(-7.0, -6.0), v(-2.0, 6.0)), 1.0, color.gamma_multiply(0.45));
        },
        CodeIcon::Record(recording) => {
            if recording {
                p.rect_filled(egui::Rect::from_center_size(c, egui::vec2(9.0, 9.0)), 1.5, egui::Color32::from_rgb(0xDC, 0x26, 0x26));
            } else {
                p.circle_filled(c, 5.0, if enabled { egui::Color32::from_rgb(0xDC, 0x26, 0x26) } else { color });
            }
        },
        CodeIcon::Play => {
            p.add(egui::Shape::convex_polygon(vec![v(-4.0, -6.0), v(6.0, 0.0), v(-4.0, 6.0)], color, egui::Stroke::NONE));
        },
        CodeIcon::Compare => {
            p.rect_stroke(egui::Rect::from_min_max(v(-8.0, -6.0), v(-1.0, 6.0)), 1.0, thin, egui::StrokeKind::Middle);
            p.rect_stroke(egui::Rect::from_min_max(v(1.0, -6.0), v(8.0, 6.0)), 1.0, thin, egui::StrokeKind::Middle);
            p.rect_filled(egui::Rect::from_min_max(v(-7.0, -1.5), v(-2.0, 1.0)), 0.0, egui::Color32::from_rgb(0xE0, 0x9A, 0x20));
            p.rect_filled(egui::Rect::from_min_max(v(2.0, -1.5), v(7.0, 1.0)), 0.0, egui::Color32::from_rgb(0xE0, 0x9A, 0x20));
        },
    }
    enabled && response.clicked()
}

fn code_toolbar(root: &mut egui::Ui, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>, active_index: usize, settings_changed: &mut bool) {
    let (has_path, dirty, has_selection, wrap, whitespace, recording, has_macro, language) = match browser.active_editor() {
        Some(editor) => (
            editor.path.is_some(),
            editor.dirty,
            editor.view.has_selection(),
            editor.wrap,
            editor.view.show_whitespace,
            editor.view.recording.is_some(),
            !editor.view.last_macro.is_empty(),
            editor.language_name(),
        ),
        None => return,
    };
    let any_dirty = browser.dirty_editors() > 0;
    let others = browser.editor_list().len() > 1;
    let mut command: Option<&str> = None;
    let separator = |ui: &mut egui::Ui| {
        ui.add_space(3.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, 18.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 0.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
        ui.add_space(3.0);
    };
    Panel::top("mimir-code-toolbar").show(root, |ui| {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            if code_icon(ui, CodeIcon::New, true, false, "New text file (Ctrl+Shift+N)") {
                actions.push(Action::NewEditor);
            }
            if code_icon(ui, CodeIcon::OpenFile, true, false, "Open file (Ctrl+O)") {
                actions.push(Action::OpenFile);
            }
            if code_icon(ui, CodeIcon::OpenFolder, true, state.workspace.is_some(), "Open folder (Ctrl+Shift+E)") {
                if let Some(dir) = rfd::FileDialog::new().set_title("Open Folder").pick_folder() {
                    actions.push(Action::OpenFolder(dir));
                }
            }
            if code_icon(ui, CodeIcon::Save, dirty || !has_path, false, "Save (Ctrl+S)") {
                actions.push(Action::Save(active_index));
            }
            if code_icon(ui, CodeIcon::SaveAll, any_dirty, false, "Save all") {
                actions.push(Action::SaveAll);
            }
            separator(ui);
            if code_icon(ui, CodeIcon::Undo, true, false, "Undo (Ctrl+Z)") {
                command = Some("undo");
            }
            if code_icon(ui, CodeIcon::Redo, true, false, "Redo (Ctrl+Y)") {
                command = Some("redo");
            }
            separator(ui);
            let cut = code_icon(ui, CodeIcon::Cut, has_selection, false, "Cut (Ctrl+X)");
            let copy = code_icon(ui, CodeIcon::Copy, has_selection, false, "Copy (Ctrl+C)");
            if cut || copy {
                if let Some(mut editor) = browser.active_editor() {
                    ui.ctx().copy_text(editor.view.selected_text());
                    if cut {
                        let (start, end) = editor.view.selection();
                        editor.view.replace_range(start, end, "");
                    }
                    editor.view.focus = true;
                }
            }
            if code_icon(ui, CodeIcon::Paste, true, false, "Paste (Ctrl+V)") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.view.focus = true;
                }
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            separator(ui);
            if code_icon(ui, CodeIcon::Find, true, false, "Find (Ctrl+F)") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.open_find(false);
                }
            }
            if code_icon(ui, CodeIcon::Replace, true, false, "Replace (Ctrl+H)") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.open_find(true);
                }
            }
            if code_icon(ui, CodeIcon::FindFiles, true, false, "Find in files (Ctrl+Shift+F)") {
                command = Some("find_files");
            }
            separator(ui);
            if code_icon(ui, CodeIcon::Comment, true, false, "Toggle comment (Ctrl+/)") {
                command = Some("comment");
            }
            if code_icon(ui, CodeIcon::Indent, true, false, "Indent (Tab)") {
                command = Some("indent");
            }
            if code_icon(ui, CodeIcon::Outdent, true, false, "Outdent (Shift+Tab)") {
                command = Some("outdent");
            }
            if code_icon(ui, CodeIcon::FoldAll, true, false, "Fold all (Alt+0)") {
                command = Some("fold_all");
            }
            if code_icon(ui, CodeIcon::UnfoldAll, true, false, "Unfold all (Alt+Shift+0)") {
                command = Some("unfold_all");
            }
            if code_icon(ui, CodeIcon::Bookmark, true, false, "Toggle bookmark on this line (Ctrl+F2)") {
                command = Some("mark");
            }
            separator(ui);
            if code_icon(ui, CodeIcon::Wrap, true, wrap, "Word wrap") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.toggle_wrap();
                }
            }
            if code_icon(ui, CodeIcon::Whitespace, true, whitespace, "Show spaces and tabs") {
                command = Some("whitespace");
            }
            if code_icon(ui, CodeIcon::Guides, true, state.settings.indent_guides, "Indent guides") {
                state.settings.indent_guides = !state.settings.indent_guides;
                *settings_changed = true;
            }
            if code_icon(ui, CodeIcon::Map, true, state.settings.minimap, "Document map") {
                state.settings.minimap = !state.settings.minimap;
                *settings_changed = true;
            }
            if code_icon(ui, CodeIcon::Sidebar, state.workspace.is_some(), state.workspace.is_some() && state.settings.folder_panel, "Folder panel (Ctrl+Shift+E)") {
                state.settings.folder_panel = !state.settings.folder_panel;
                *settings_changed = true;
            }
            separator(ui);
            if code_icon(ui, CodeIcon::Record(recording), true, recording, if recording { "Stop recording the macro (Ctrl+Shift+R)" } else { "Record a macro (Ctrl+Shift+R)" }) {
                command = Some("record");
            }
            if code_icon(ui, CodeIcon::Play, has_macro && !recording, false, "Play the macro (Ctrl+Alt+R)") {
                command = Some("play");
            }
            separator(ui);
            let compare = code_icon(ui, CodeIcon::Compare, others, state.split.as_ref().is_some_and(|split| split.compare), "Compare with another open file");
            if compare {
                if state.split.as_ref().is_some_and(|split| split.compare) {
                    state.split = None;
                } else {
                    state.compare_with_first_other(browser);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                let mut chosen = None;
                egui::ComboBox::from_id_salt("mimir-code-language").selected_text(language).width(150.0).height(400.0).show_ui(ui, |ui| {
                    if ui.selectable_label(language == "Normal text", "Normal text").clicked() {
                        chosen = Some("Normal text");
                    }
                    for (_, names) in languages::menu_groups() {
                        for name in names {
                            if ui.selectable_label(language == name, name).clicked() {
                                chosen = Some(name);
                            }
                        }
                    }
                });
                if let Some(name) = chosen {
                    if let Some(mut editor) = browser.active_editor() {
                        editor.set_language(name);
                    }
                }
                ui.label(RichText::new("Language").small().weak());
            });
        });
        ui.add_space(2.0);
    });
    if let Some(name) = command {
        if let Some(mut editor) = browser.active_editor() {
            editor.command(name);
        }
    }
}

fn mimir_icon(ctx: &Context, slot: &mut Option<egui::TextureHandle>) -> egui::TextureId {
    slot.get_or_insert_with(|| {
        let decoded = image::load_from_memory(include_bytes!("../assets/icons/mimir-256.png")).map(|image| image.to_rgba8()).ok();
        let image = match decoded {
            Some(rgba) => egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()),
            None => egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT),
        };
        ctx.load_texture("mimir-icon", image, egui::TextureOptions::LINEAR)
    })
    .id()
}

fn mimir_small(ctx: &Context, slot: &mut Option<egui::TextureHandle>) -> egui::TextureId {
    slot.get_or_insert_with(|| {
        let decoded = image::load_from_memory(include_bytes!("../assets/icons/mimir-64.png")).map(|image| image.to_rgba8()).ok();
        let image = match decoded {
            Some(rgba) => egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()),
            None => egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT),
        };
        ctx.load_texture("mimir-tab-icon", image, egui::TextureOptions::LINEAR)
    })
    .id()
}

fn update_bubble(ctx: &Context, state: &mut UiState, actions: &mut Vec<Action>, settings_changed: &mut bool) {
    use crate::update::{Outcome, Progress};
    let progress = crate::update::progress();
    let installing = progress != Progress::Idle;
    if state.update_bubble.is_none() && (!installing || state.install_dismissed) {
        return;
    }
    let outcome = state.update_bubble.clone();
    let icon = mimir_icon(ctx, &mut state.about_icon);
    let mut close = false;
    egui::Area::new(egui::Id::unique("mimir-update-bubble"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-18.0, -18.0))
        .show(ctx, |ui| {
            let look = look::look(ui);
            look::card_frame(&look).show(ui, |ui| {
                ui.set_width(340.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new((icon, egui::vec2(40.0, 40.0))));
                    ui.vertical(|ui| {
                        if installing {
                            match &progress {
                                Progress::Downloading { done, total } => {
                                    ui.label(RichText::new("Updating Mimir").font(look::bold(14.0)).color(look.text));
                                    let amount = if *total > 0 { format!("{} of {}", downloads::size(*done), downloads::size(*total)) } else { downloads::size(*done) };
                                    ui.label(RichText::new(format!("Downloading · {amount}")).size(12.5).color(look.muted));
                                },
                                Progress::Installing => {
                                    ui.label(RichText::new("Updating Mimir").font(look::bold(14.0)).color(look.text));
                                    ui.label(RichText::new("Checking the signature and installing").size(12.5).color(look.muted));
                                },
                                Progress::Ready(version) => {
                                    ui.label(RichText::new(format!("Mimir {version} is installed")).font(look::bold(14.0)).color(look.text));
                                    ui.label(RichText::new("Restart Mimir to start using it. Your tabs come back.").size(12.5).color(look.muted));
                                },
                                Progress::Failed(reason) => {
                                    ui.label(RichText::new("The update did not finish").font(look::bold(14.0)).color(look.text));
                                    ui.label(RichText::new(reason).size(12.5).color(look.muted));
                                },
                                Progress::Idle => {},
                            }
                        } else {
                            match &outcome {
                                Some(Outcome::Available(release)) => {
                                    ui.label(RichText::new(format!("Mimir {} is available", release.version)).font(look::bold(14.0)).color(look.text));
                                    ui.label(RichText::new(format!("You have {}{}", env!("CARGO_PKG_VERSION"), if release.date.is_empty() { String::new() } else { format!(". Released {}", release.date) })).size(12.5).color(look.muted));
                                },
                                Some(Outcome::Current) => {
                                    ui.label(RichText::new("Mimir is up to date").font(look::bold(14.0)).color(look.text));
                                    ui.label(RichText::new(format!("You have the newest version, {}.", env!("CARGO_PKG_VERSION"))).size(12.5).color(look.muted));
                                },
                                Some(Outcome::Failed(reason)) => {
                                    ui.label(RichText::new("Could not check for updates").font(look::bold(14.0)).color(look.text));
                                    ui.label(RichText::new(reason).size(12.5).color(look.muted));
                                },
                                None => {},
                            }
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if IconButton::new(Glyph::Close).size(egui::vec2(28.0, 28.0)).show(ui, &look, "Close").clicked() {
                            close = true;
                        }
                    });
                });
                if installing {
                    ui.add_space(8.0);
                    match &progress {
                        Progress::Downloading { done, total } => {
                            ui.add(egui::ProgressBar::new(if *total > 0 { *done as f32 / *total as f32 } else { 0.0 }).desired_height(6.0));
                        },
                        Progress::Installing => {
                            ui.add(egui::ProgressBar::new(1.0).desired_height(6.0).animate(true));
                        },
                        Progress::Ready(_) => {
                            ui.horizontal(|ui| {
                                if look::primary(ui, &look, "Restart Now").clicked() {
                                    actions.push(Action::RestartForUpdate);
                                }
                                if look::secondary(ui, &look, "Later").clicked() {
                                    close = true;
                                }
                            });
                        },
                        Progress::Failed(_) => {
                            ui.horizontal(|ui| {
                                if look::primary(ui, &look, "Open the Download Page").clicked() {
                                    actions.push(Action::GoNewTab("https://mimir.syluxium.com/download/".into()));
                                    close = true;
                                }
                            });
                        },
                        Progress::Idle => {},
                    }
                    return;
                }
                if let Some(Outcome::Available(release)) = &outcome {
                    if !release.notes.is_empty() {
                        ui.add_space(6.0);
                        ui.label(RichText::new("What's new").small().font(look::bold(14.0)).color(look.text));
                        for note in release.notes.iter().take(6) {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("•").size(12.5).color(look.pal.accent_ink));
                                ui.label(RichText::new(note).size(12.5).color(look.text));
                            });
                        }
                        if release.notes.len() > 6 {
                            ui.label(RichText::new(format!("and {} more on the download page", release.notes.len() - 6)).size(12.5).color(look.muted));
                        }
                    }
                    ui.add_space(8.0);
                    let managed = crate::update::system_managed();
                    let in_place = managed.is_none() && release.asset.is_some() && crate::update::install_kind().is_some();
                    if let Some(source) = managed.as_ref() {
                        ui.label(RichText::new(format!("This copy of Mimir is updated through {source}.")).size(12.5).color(look.muted));
                        ui.add_space(4.0);
                    }
                    ui.horizontal(|ui| {
                        if managed.is_some() {
                        } else if in_place {
                            if look::primary(ui, &look, "Update Now").clicked() {
                                let wake = ctx.clone();
                                state.install_dismissed = false;
                                crate::update::install(release.clone(), std::sync::Arc::new(move || wake.request_repaint()));
                            }
                        } else if look::primary(ui, &look, "Download").clicked() {
                            actions.push(Action::GoNewTab(release.page.clone()));
                            close = true;
                        }
                        if look::secondary(ui, &look, "Later").clicked() {
                            close = true;
                        }
                        if look::quiet(ui, &look, "Skip This Version").clicked() {
                            state.settings.skip_version = release.version.clone();
                            *settings_changed = true;
                            close = true;
                        }
                    });
                }
            });
        });
    if close {
        state.update_bubble = None;
        if installing {
            state.install_dismissed = true;
        }
    }
}

fn home_dir() -> String {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| "/".into())
}

fn find_files_state(browser: &Browser, query: search::Query) -> FindFiles {
    let dir = browser
        .active_editor()
        .and_then(|editor| editor.path.as_ref().and_then(|path| path.parent()).map(|dir| dir.display().to_string()))
        .unwrap_or_else(home_dir);
    FindFiles { query, dir, filters: "*.*".into(), subfolders: true, hidden: false, error: None }
}

fn draw_find_files(ctx: &Context, browser: &Browser, state: &mut UiState) {
    let Some(find) = state.find_files.as_mut() else {
        return;
    };
    let mut open = true;
    let mut start = false;
    egui::Window::new("Find in Files")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 90.0))
        .show(ctx, |ui| {
            egui::Grid::new("mimir-find-files").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                ui.label("Find what");
                let field = ui.add(egui::TextEdit::singleline(&mut find.query.text).desired_width(360.0));
                if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                    start = true;
                }
                ui.end_row();
                ui.label("Files");
                ui.add(egui::TextEdit::singleline(&mut find.filters).desired_width(360.0).hint_text("*.rs *.c *.h"));
                ui.end_row();
                ui.label("In folder");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut find.dir).desired_width(280.0));
                    if ui.button("Browse...").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().set_title("Find in Folder").set_directory(&find.dir).pick_folder() {
                            find.dir = dir.display().to_string();
                        }
                    }
                });
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut find.subfolders, "Include subfolders");
                ui.checkbox(&mut find.hidden, "Include hidden");
                ui.checkbox(&mut find.query.match_case, "Match case");
                ui.checkbox(&mut find.query.whole_word, "Whole word");
                ui.checkbox(&mut find.query.regex, "Regular expression");
            });
            if let Some(error) = &find.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Find All").clicked() {
                    start = true;
                }
                if browser.active_editor().is_some_and(|editor| editor.path.is_some()) && ui.button("Use This File's Folder").clicked() {
                    if let Some(dir) = browser.active_editor().and_then(|editor| editor.path.as_ref().and_then(|path| path.parent()).map(|dir| dir.display().to_string())) {
                        find.dir = dir;
                    }
                }
            });
        });
    if start {
        let wake_ctx = ctx.clone();
        let result = search::find_in_files(
            search::FilesSearch {
                query: find.query.clone(),
                dir: std::path::PathBuf::from(find.dir.trim()),
                filters: find.filters.clone(),
                subfolders: find.subfolders,
                hidden: find.hidden,
            },
            std::sync::Arc::new(move || wake_ctx.request_repaint()),
        );
        match result {
            Ok(()) => {
                find.error = None;
                open = false;
                state.results_open = true;
            },
            Err(error) => find.error = Some(error),
        }
    }
    if !open {
        state.find_files = None;
    }
}

fn draw_results(root: &mut egui::Ui, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>) {
    let _ = browser;
    let mut close = false;
    Panel::bottom("mimir-search-results").resizable(true).default_size(220.0).min_size(90.0).show(root, |ui| {
        search::with(|results| {
            let Some(results) = results else {
                return;
            };
            ui.horizontal(|ui| {
                let files: std::collections::HashSet<String> = results
                    .hits
                    .iter()
                    .map(|hit| match &hit.source {
                        search::Source::Tab(id, _) => format!("tab{id}"),
                        search::Source::File(path) => path.display().to_string(),
                    })
                    .collect();
                ui.label(RichText::new(format!(
                    "Search {}: {} hit{} in {} file{}{}",
                    results.title,
                    results.hits.len(),
                    if results.hits.len() == 1 { "" } else { "s" },
                    files.len(),
                    if files.len() == 1 { "" } else { "s" },
                    if results.running { format!(" (searching, {} files read)", results.searched) } else { String::new() }
                )).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Close").clicked() {
                        close = true;
                    }
                    if results.running && ui.small_button("Stop").clicked() {
                        search::stop();
                    }
                });
            });
            ui.separator();
            let row_height = ui.text_style_height(&egui::TextStyle::Monospace) + 4.0;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_height, results.hits.len(), |ui, range| {
                for index in range {
                    let hit = &results.hits[index];
                    let source = match &hit.source {
                        search::Source::Tab(_, title) => title.trim_start_matches("● ").to_string(),
                        search::Source::File(path) => path.display().to_string(),
                    };
                    let text = format!("{}:{}  {}", source, hit.line + 1, hit.text);
                    if ui.add(egui::Button::new(RichText::new(text).monospace().size(12.0)).frame_when_inactive(false).wrap_mode(egui::TextWrapMode::Truncate)).clicked() {
                        actions.push(Action::OpenHit(index));
                    }
                }
            });
        });
    });
    if close {
        state.results_open = false;
        search::clear();
    }
}

fn download_more(ui: &mut egui::Ui, entry: &downloads::Item) {
    let id = entry.id;
    ui.menu_button("More", |ui| {
        ui.set_min_width(240.0);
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
            ui.add(egui::TextEdit::singleline(&mut link).hint_text("Paste the new download link").desired_width(230.0));
            let parsed = url::Url::parse(link.trim()).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
            if ui.add_enabled(parsed.is_some(), Button::new("Continue With This Link")).clicked() {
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

fn download_row(ui: &mut egui::Ui, entry: &downloads::Item, wide: bool) {
    ui.horizontal(|ui| {
        let buttons = if wide { 300.0 } else { 170.0 };
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - buttons).max(120.0));
            let name = if entry.state == downloads::State::Done && !entry.path.exists() {
                format!("{} (moved or deleted)", entry.name)
            } else {
                entry.name.clone()
            };
            ui.label(RichText::new(truncate(&name, if wide { 70 } else { 34 })).strong()).on_hover_text(entry.path.display().to_string());
            if !entry.finished() {
                let fraction = entry.fraction().unwrap_or(0.0);
                ui.add(egui::ProgressBar::new(fraction).desired_height(5.0).animate(entry.active() && entry.fraction().is_none()));
            }
            let mut status = entry.status();
            if entry.state == downloads::State::Queued {
                if let Some(position) = downloads::queue_position(entry.id) {
                    status = format!("Queued, number {position} · {}", entry.status().trim_start_matches("Queued · "));
                }
            }
            if wide {
                if let Some(host) = entry.url.host_str() {
                    status.push_str(&format!(" · {host}"));
                }
            }
            ui.label(RichText::new(status).small());
            if let Some(note) = &entry.note {
                ui.label(RichText::new(note).small().color(ui.visuals().selection.bg_fill));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let id = entry.id;
            match &entry.state {
                downloads::State::Done => {
                    if ui.small_button("Remove").on_hover_text("Remove from the list").clicked() {
                        downloads::remove(id);
                    }
                    if ui.small_button("Folder").on_hover_text("Show in folder").clicked() {
                        downloads::show_in_folder(&entry.path);
                    }
                    if ui.add_enabled(entry.path.exists(), Button::new("Open").small()).clicked() {
                        downloads::open(&entry.path);
                    }
                },
                downloads::State::Failed(_) | downloads::State::Cancelled => {
                    if ui.small_button("Remove").on_hover_text("Remove from the list").clicked() {
                        downloads::remove(id);
                    }
                    if entry.chromium.is_none() {
                        download_more(ui, entry);
                    }
                    let label = if entry.expired || entry.received > 0 && entry.resumable { "Resume" } else { "Retry" };
                    if ui.small_button(label).clicked() {
                        downloads::pause(id, false);
                    }
                },
                state => {
                    if entry.chromium.is_none() {
                        download_more(ui, entry);
                    }
                    if ui.small_button("Cancel").clicked() {
                        downloads::cancel(id);
                    }
                    let paused = *state == downloads::State::Paused;
                    if ui.small_button(if paused { "Resume" } else { "Pause" }).clicked() {
                        downloads::pause(id, !paused);
                    }
                },
            }
        });
    });
}

fn torrent_row(ui: &mut egui::Ui, torrent: &crate::torrent::TorrentStatus) {
    use crate::torrent::TorrentState;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 260.0).max(120.0));
            ui.label(RichText::new(truncate(&torrent.name, 70)).strong()).on_hover_text(torrent.path.display().to_string());
            if !matches!(torrent.state, TorrentState::Finished | TorrentState::Seeding) {
                ui.add(egui::ProgressBar::new(torrent.fraction().unwrap_or(0.0)).desired_height(5.0));
            }
            let amount = if torrent.total_bytes > 0 {
                format!("{} of {}", downloads::size(torrent.downloaded_bytes), downloads::size(torrent.total_bytes))
            } else {
                downloads::size(torrent.downloaded_bytes)
            };
            let status = match &torrent.state {
                TorrentState::Metadata => "Getting the torrent's details".to_string(),
                TorrentState::Checking => format!("Checking existing data · {amount}"),
                TorrentState::Downloading => format!(
                    "{amount} · {}/s down · {}/s up · {} peer{}",
                    downloads::size(torrent.download_speed),
                    downloads::size(torrent.upload_speed),
                    torrent.peers,
                    if torrent.peers == 1 { "" } else { "s" }
                ),
                TorrentState::Seeding => format!("Done, sharing · {}/s up · {} sent", downloads::size(torrent.upload_speed), downloads::size(torrent.uploaded_bytes)),
                TorrentState::Paused => format!("Paused · {amount}"),
                TorrentState::Finished => format!("Done · {}", downloads::size(torrent.total_bytes)),
                TorrentState::Error(text) => format!("Failed · {text}"),
            };
            ui.label(RichText::new(format!("BitTorrent · {status}")).small());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let id = torrent.id;
            ui.menu_button("Remove", |ui| {
                if ui.button("Remove, Keep the Files").clicked() {
                    let _ = crate::torrent::remove(id, false);
                    ui.close();
                }
                if ui.button("Remove and Delete the Files").clicked() {
                    let _ = crate::torrent::remove(id, true);
                    ui.close();
                }
            });
            if ui.small_button("Folder").clicked() {
                downloads::show_in_folder(&torrent.path);
            }
            match torrent.state {
                TorrentState::Paused | TorrentState::Error(_) => {
                    if ui.small_button("Resume").clicked() {
                        let _ = crate::torrent::resume(id);
                    }
                },
                TorrentState::Finished => {
                    if ui.small_button("Share").on_hover_text("Keep the torrent online so others can download it from you").clicked() {
                        let _ = crate::torrent::resume(id);
                    }
                },
                _ => {
                    if ui.small_button("Pause").clicked() {
                        let _ = crate::torrent::pause(id);
                    }
                },
            }
        });
    });
}

fn download_button(ui: &mut egui::Ui, look: &Look, items: &[downloads::Item], open: bool) -> egui::Response {
    let running: Vec<&downloads::Item> = items.iter().filter(|entry| !entry.finished()).collect();
    let hint = if running.is_empty() {
        "Downloads (Ctrl+Shift+Y)".to_string()
    } else {
        format!("{} download{} in progress", running.len(), if running.len() == 1 { "" } else { "s" })
    };
    let color = if running.is_empty() { look.icon } else { look.pal.accent_ink };
    let response = IconButton::new(Glyph::Download).active(open).color(color).show(ui, look, &hint);
    if !running.is_empty() {
        let (received, total) = running.iter().fold((0u64, 0u64), |(r, t), entry| (r + entry.received, t + entry.total.unwrap_or(0)));
        let fraction = if total > 0 { (received as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
        let center = response.rect.center();
        let painter = ui.painter();
        painter.circle_stroke(center, 13.0, egui::Stroke::new(2.0, look::mix(look.bar, look.text, 0.12)));
        if fraction > 0.0 {
            let start = -std::f32::consts::FRAC_PI_2;
            let points: Vec<egui::Pos2> = (0..=40).map(|i| {
                let t = start + std::f32::consts::TAU * fraction * i as f32 / 40.0;
                center + egui::vec2(t.cos(), t.sin()) * 13.0
            }).collect();
            painter.add(egui::Shape::line(points, egui::Stroke::new(2.0, look.pal.accent)));
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
    response
}

fn draw_downloads_popup(ctx: &Context, state: &mut UiState, actions: &mut Vec<Action>, anchor: egui::Rect) {
    let items = downloads::items();
    let width = 400.0;
    let at = egui::pos2((anchor.right() - width - 26.0).max(4.0), anchor.bottom() + 6.0);
    let area = egui::Area::new(egui::Id::unique("mimir-downloads-popup")).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
        let look = look::look(ui);
        look::card_frame(&look).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Downloads").font(look::bold(15.0)).color(look.text));
            });
            ui.add_space(4.0);
            let torrents = crate::torrent::list();
            for torrent in torrents.iter().take(3) {
                torrent_row(ui, torrent);
                ui.separator();
            }
            if items.is_empty() && torrents.is_empty() {
                ui.label(RichText::new("Nothing downloaded yet.").color(look.muted));
            }
            for (index, entry) in items.iter().take(6).enumerate() {
                if index > 0 {
                    ui.separator();
                }
                download_row(ui, entry, false);
            }
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if look::primary(ui, &look, "Show All Downloads").clicked() {
                    actions.push(Action::OpenDownloads);
                    state.downloads_open = false;
                }
                if items.iter().any(|entry| entry.finished()) && look::secondary(ui, &look, "Clear List").clicked() {
                    downloads::clear_finished();
                }
            });
        });
    });
    let clicked_button = ctx.input(|input| input.pointer.interact_pos()).is_some_and(|pos| anchor.contains(pos));
    if !clicked_button && menu_closed_by_outside_click(ctx, area.response.rect) {
        state.downloads_open = false;
    }
}

fn draw_controls(ctx: &Context, browser: &Browser, top: f32, left: f32) {
    let pixels_per_point = ctx.pixels_per_point();
    let count = browser.controls.borrow().len();
    for index in (0..count).rev() {
        let mut finished = false;
        let mut confirmed = false;
        {
            let mut controls = browser.controls.borrow_mut();
            let Some(control) = controls.get_mut(index) else {
                continue;
            };
            match control {
                Control::Select(select) => {
                    let rect = select.position();
                    let at = egui::pos2(
                        left + rect.min.x as f32 / pixels_per_point,
                        top + rect.max.y as f32 / pixels_per_point,
                    );
                    let width = (rect.width() as f32 / pixels_per_point).max(160.0);
                    let selected = select.selected_options();
                    let mut chosen = None;
                    let area = egui::Area::new(egui::Id::unique(("mimir-select", index)))
                        .order(egui::Order::Foreground)
                        .fixed_pos(at)
                        .show(ctx, |ui| {
                            let look = look::look(ui);
                            look::style_menu_ui(ui);
                            look::popup_frame(&look).show(ui, |ui| {
                                ui.set_min_width(width);
                                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                                    let mut option = |ui: &mut egui::Ui, option: &servo::SelectElementOption, indent: bool| {
                                        let label = if indent { format!("    {}", option.label) } else { option.label.clone() };
                                        let response = ui.add_enabled(
                                            !option.is_disabled,
                                            Button::selectable(selected.contains(&option.id), label),
                                        );
                                        if response.clicked() {
                                            chosen = Some(option.id);
                                        }
                                    };
                                    for entry in select.options() {
                                        match entry {
                                            servo::SelectElementOptionOrOptgroup::Option(item) => option(ui, item, false),
                                            servo::SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                                                ui.label(RichText::new(label).strong());
                                                for item in options {
                                                    option(ui, item, true);
                                                }
                                            },
                                        }
                                    }
                                });
                            });
                        });
                    let clicked_away = ctx.input(|input| input.pointer.any_pressed())
                        && !area.response.contains_pointer();
                    let escape = ctx.input(|input| input.key_pressed(Key::Escape));
                    if let Some(id) = chosen {
                        select.select(vec![id]);
                        finished = true;
                    } else if clicked_away || escape {
                        finished = true;
                    }
                },
                Control::Color(picker) => {
                    let current = picker.current_color().map(|color| [color.red, color.green, color.blue]).unwrap_or([0, 0, 0]);
                    let mut color = egui::Color32::from_rgb(current[0], current[1], current[2]);
                    let mut done = None;
                    egui::Window::new("Choose a colour")
                        .id(egui::Id::unique(("mimir-color", index)))
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                        .show(ctx, |ui| {
                            egui::widgets::color_picker::color_picker_color32(ui, &mut color, egui::color_picker::Alpha::Opaque);
                            ui.horizontal(|ui| {
                                if ui.button("OK").clicked() {
                                    done = Some(true);
                                }
                                if ui.button("Cancel").clicked() {
                                    done = Some(false);
                                }
                            });
                        });
                    if color.r() != current[0] || color.g() != current[1] || color.b() != current[2] {
                        picker.select(Some(servo::RgbColor { red: color.r(), green: color.g(), blue: color.b() }));
                    }
                    if let Some(keep) = done {
                        if !keep {
                            picker.select(Some(servo::RgbColor { red: current[0], green: current[1], blue: current[2] }));
                        }
                        finished = true;
                    }
                },
                Control::Dialog(dialog, value) => {
                    let mut outcome = None;
                    let message = dialog.message().to_string();
                    let is_prompt = matches!(dialog, servo::SimpleDialog::Prompt(_));
                    let is_alert = matches!(dialog, servo::SimpleDialog::Alert(_));
                    egui::Area::new(egui::Id::unique(("mimir-dialog", index)))
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top + 24.0))
                        .show(ctx, |ui| {
                            let look = look::look(ui);
                            look::card_frame(&look).inner_margin(egui::Margin::same(20)).show(ui, |ui| {
                                ui.set_width(440.0);
                                ui.label(RichText::new("This page says").font(look::bold(15.0)).color(look.text));
                                ui.add_space(4.0);
                                ui.add(egui::Label::new(RichText::new(&message).size(13.5).color(look.text)).wrap());
                                if is_prompt {
                                    ui.add_space(6.0);
                                    look::field_pill(ui, &look, ui.available_width(), 32.0, |ui, inner| {
                                        ui.put(inner, egui::TextEdit::singleline(value).frame(egui::Frame::NONE).margin(egui::Margin::symmetric(0, 0)).desired_width(inner.width()).font(egui::FontId::proportional(13.5)))
                                    });
                                }
                                ui.add_space(14.0);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if look::primary(ui, &look, "OK").clicked() {
                                        outcome = Some(true);
                                    }
                                    if !is_alert && look::secondary(ui, &look, "Cancel").clicked() {
                                        outcome = Some(false);
                                    }
                                });
                            });
                        });
                    if let Some(accepted) = outcome {
                        if let servo::SimpleDialog::Prompt(prompt) = dialog {
                            prompt.set_current_value(value);
                        }
                        confirmed = accepted;
                        finished = true;
                    }
                },
                Control::Files(_) => {},
            }
        }
        if finished {
            let control = browser.controls.borrow_mut().remove(index);
            match control {
                Control::Select(select) => select.submit(),
                Control::Color(picker) => picker.submit(),
                Control::Dialog(dialog, _) => {
                    if confirmed {
                        dialog.confirm();
                    } else {
                        dialog.dismiss();
                    }
                },
                Control::Files(_) => {},
            }
        }
    }
}

fn toolbar_toggles(ui: &mut egui::Ui, settings: &mut Settings) -> bool {
    let mut changed = false;
    changed |= ui.checkbox(&mut settings.menu_bar, "Menu Bar").changed();
    changed |= ui.checkbox(&mut settings.bookmarks_bar, "Bookmarks Toolbar").changed();
    changed |= ui.checkbox(&mut settings.tabs_below, "Tabs Below the Address Bar").changed();
    ui.separator();
    changed |= ui.checkbox(&mut settings.show_back_forward, "Back and Forward Buttons").changed();
    changed |= ui.checkbox(&mut settings.show_reload, "Reload Button").changed();
    changed |= ui.checkbox(&mut settings.show_home, "Home Button").changed();
    changed |= ui.checkbox(&mut settings.show_star, "Bookmark Star").changed();
    changed
}

fn request_close(browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>, index: usize) {
    if browser.editor_at(index).is_some_and(|editor| editor.dirty) {
        state.confirm = Some(Confirm::CloseTab(index));
    } else {
        actions.push(Action::CloseTab(index));
    }
}

fn request_quit(browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>) {
    if (browser.dirty_editors() > 0 && !state.settings.remember_files) || downloads::running() > 0 {
        state.confirm = Some(Confirm::Quit);
    } else {
        actions.push(Action::Quit);
    }
}

fn main_menus(ui: &mut egui::Ui, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>, settings_changed: &mut bool, page: &browser::PageState) {
    let ctx = &ui.ctx().clone();
    let active = page.web.then_some(());
    let active_index = browser.active_index();
    let editor_active = browser.active_editor().is_some();
    let (editor_has_path, editor_is_html) = browser
        .active_editor()
        .map(|editor| (editor.path.is_some(), editor.is_html()))
        .unwrap_or((false, false));
    let can_back = page.can_back;
    let can_forward = page.can_forward;
    ui.menu_button("File", |ui| {
        if item(ui, "New Tab", "Ctrl+T") {
            actions.push(Action::NewTab);
        }
        container_menu(ui, "New Container Tab", |id| actions.push(Action::NewContainerTab(id)));
        if item(ui, "Open Folder...", "Ctrl+Shift+E") {
            if let Some(dir) = rfd::FileDialog::new().set_title("Open Folder").pick_folder() {
                actions.push(Action::OpenFolder(dir));
            }
        }
        if item_if(ui, state.workspace.is_some(), "Go to File in Folder...", "Ctrl+Alt+O") {
            state.quick_open = Some(crate::workspace::QuickOpen::default());
        }
        if item_if(ui, state.workspace.is_some(), "Close Folder", "") {
            state.workspace = None;
            state.settings.workspace.clear();
            *settings_changed = true;
        }
        ui.separator();
        if item(ui, "New Text File", "Ctrl+Shift+N") {
            actions.push(Action::NewEditor);
        }
        if item(ui, "New Window", "Ctrl+N") {
            actions.push(Action::NewWindow(false));
        }
        if item(ui, "New Private Window", "Ctrl+Shift+P") {
            actions.push(Action::NewWindow(true));
        }
        if item(ui, "New Terminal", "Ctrl+Alt+T") {
            actions.push(Action::NewTerminal);
        }
        if item(ui, "New Connection (SSH, Telnet, Serial)...", "") {
            actions.push(Action::NewConnection);
        }
        if item(ui, "New File Transfer...", "Ctrl+Shift+X") {
            actions.push(Action::NewFileTransfer);
        }
        ui.separator();
        if item(ui, "Open File...", "Ctrl+O") {
            actions.push(Action::OpenFile);
        }
        if editor_active {
            if item(ui, "Save", "Ctrl+S") {
                actions.push(Action::Save(active_index));
            }
            if item(ui, "Save As...", "Ctrl+Shift+S") {
                actions.push(Action::SaveAs(active_index));
            }
        } else if item_if(ui, page.url.is_some(), "Save Page As...", "Ctrl+S") {
            actions.push(Action::SavePage);
        }
        if item_if(ui, page.url.is_some() && !editor_active, "Print...", "Ctrl+P") {
            actions.push(Action::Print);
        }
        ui.separator();
        if item(ui, "Close Tab", "Ctrl+W") {
            request_close(browser, state, actions, active_index);
        }
        if item(ui, "Exit", "Ctrl+Q") {
            request_quit(browser, state, actions);
        }
    });
    ui.menu_button("Edit", |ui| {
        let edits: [(&str, &str, &'static str, Key); 6] = [
            ("Undo", "Ctrl+Z", "z", Key::Z),
            ("Redo", "Ctrl+Y", "y", Key::Y),
            ("Cut", "Ctrl+X", "x", Key::X),
            ("Copy", "Ctrl+C", "c", Key::C),
            ("Paste", "Ctrl+V", "v", Key::V),
            ("Select All", "Ctrl+A", "a", Key::A),
        ];
        for (position, (label, keys, letter, key)) in edits.into_iter().enumerate() {
            if position == 2 {
                ui.separator();
            }
            if item(ui, label, keys) {
                if editor_active {
                    if let Some(mut editor) = browser.active_editor() {
                        match key {
                            Key::X | Key::C => {
                                let text = editor.view.selected_text();
                                if !text.is_empty() {
                                    ctx.copy_text(text);
                                    if key == Key::X {
                                        let (start, end) = editor.view.selection();
                                        editor.view.replace_range(start, end, "");
                                    }
                                }
                                editor.view.focus = true;
                            },
                            Key::V => {
                                editor.view.focus = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                            },
                            Key::Z => editor.command("undo"),
                            Key::Y => editor.command("redo"),
                            _ => editor.command("select_all"),
                        }
                    }
                } else if let Some(mut terminal) = browser.active_terminal() {
                    match key {
                        Key::X | Key::C => terminal.edit(ctx, "copy"),
                        Key::V => terminal.edit(ctx, "paste"),
                        Key::A => terminal.edit(ctx, "select_all"),
                        _ => {},
                    }
                } else {
                    actions.push(Action::PageShortcut(letter));
                }
            }
        }
        ui.separator();
        if editor_active {
            if item(ui, "Find...", "Ctrl+F") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.open_find(false);
                }
            }
            if item(ui, "Replace...", "Ctrl+H") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.open_find(true);
                }
            }
            if item(ui, "Go to Line...", "Ctrl+G") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.command("goto");
                }
            }
            if item(ui, "Find in All Open Files", "") {
                if let Some(editor) = browser.active_editor() {
                    actions.push(Action::FindAllTabs(editor.find_all_tabs_query()));
                }
            }
            ui.separator();
            let commands: [(&str, &str, &str); 12] = [
                ("Toggle Comment", "Ctrl+/", "comment"),
                ("Duplicate Line or Selection", "Ctrl+D", "duplicate"),
                ("Delete Line", "Ctrl+Shift+L", "delete_line"),
                ("Move Line Up", "Alt+Up", "line_up"),
                ("Move Line Down", "Alt+Down", "line_down"),
                ("UPPERCASE", "Ctrl+Shift+U", "upper"),
                ("lowercase", "Ctrl+Alt+U", "lower"),
                ("Suggest Words", "Ctrl+Space", "complete"),
                ("Fold Block", "Ctrl+Shift+[", "fold"),
                ("Unfold Block", "Ctrl+Shift+]", "unfold"),
                ("Fold All", "Alt+0", "fold_all"),
                ("Unfold All", "Alt+Shift+0", "unfold_all"),
            ];
            for (index, (label, keys, command)) in commands.into_iter().enumerate() {
                if index == 5 || index == 8 {
                    ui.separator();
                }
                if item(ui, label, keys) {
                    if let Some(mut editor) = browser.active_editor() {
                        editor.command(command);
                    }
                }
            }
            ui.menu_button("Line Operations", |ui| {
                let operations: [(&str, &str); 12] = [
                    ("Sort Lines A to Z", "lines:sort"),
                    ("Sort Lines Z to A", "lines:sort_desc"),
                    ("Sort Lines Ignoring Case", "lines:sort_nocase"),
                    ("Sort Lines as Numbers", "lines:sort_numeric"),
                    ("Reverse Line Order", "lines:reverse"),
                    ("Remove Duplicate Lines", "lines:unique"),
                    ("Remove Empty Lines", "lines:remove_empty"),
                    ("Trim Trailing Spaces", "lines:trim_trailing"),
                    ("Trim Leading Spaces", "lines:trim_leading"),
                    ("Join Lines", "lines:join"),
                    ("Tabs to Spaces", "lines:tabs_to_spaces"),
                    ("Leading Spaces to Tabs", "lines:spaces_to_tabs"),
                ];
                ui.label(RichText::new("Works on the selected lines, or the whole file").small().weak());
                for (index, (label, command)) in operations.into_iter().enumerate() {
                    if index == 5 || index == 10 {
                        ui.separator();
                    }
                    if item(ui, label, "") {
                        if let Some(mut editor) = browser.active_editor() {
                            editor.command(command);
                        }
                    }
                }
            });
            ui.menu_button("Multiple Cursors", |ui| {
                for (label, keys, command) in [
                    ("Select All Occurrences", "Alt+F3", "occurrences"),
                    ("Add Cursor Above", "Ctrl+Alt+Up", "caret_above"),
                    ("Add Cursor Below", "Ctrl+Alt+Down", "caret_below"),
                ] {
                    if item(ui, label, keys) {
                        if let Some(mut editor) = browser.active_editor() {
                            editor.command(command);
                        }
                    }
                }
                ui.label(RichText::new("Ctrl+click adds a cursor. Alt+drag selects a column. Esc goes back to one cursor.").small().weak());
            });
            ui.menu_button("Text Tools", |ui| {
                ui.label(RichText::new("Works on the selection, or the whole file").small().weak());
                let tools: [(&str, &str); 14] = [
                    ("Format JSON", "tool:json_format"),
                    ("Minify JSON", "tool:json_minify"),
                    ("Check JSON", "tool:json_check"),
                    ("Format XML or HTML", "tool:markup_format"),
                    ("Base64 Encode", "tool:base64_encode"),
                    ("Base64 Decode", "tool:base64_decode"),
                    ("URL Encode", "tool:url_encode"),
                    ("URL Decode", "tool:url_decode"),
                    ("Escape HTML", "tool:html_escape"),
                    ("Unescape HTML", "tool:html_unescape"),
                    ("Hashes (MD5, SHA)...", "tool:hashes"),
                    ("Word and Character Count", "tool:statistics"),
                    ("Insert Date and Time", "tool:date"),
                    ("Go to Matching Bracket", "bracket"),
                ];
                for (index, (label, command)) in tools.into_iter().enumerate() {
                    if matches!(index, 4 | 10) {
                        ui.separator();
                    }
                    if item(ui, label, if command == "bracket" { "Ctrl+B" } else { "" }) {
                        if let Some(mut editor) = browser.active_editor() {
                            editor.command(command);
                        }
                    }
                }
            });
            ui.menu_button("Macro", |ui| {
                let recording = browser.active_editor().is_some_and(|editor| editor.view.recording.is_some());
                let has_macro = browser.active_editor().is_some_and(|editor| !editor.view.last_macro.is_empty());
                let run = |ui: &mut egui::Ui, enabled: bool, label: &str, keys: &str, command: &str| {
                    if item_if(ui, enabled, label, keys) {
                        if let Some(mut editor) = browser.active_editor() {
                            editor.command(command);
                        }
                    }
                };
                run(ui, true, if recording { "Stop Recording" } else { "Start Recording" }, "Ctrl+Shift+R", "record");
                run(ui, has_macro && !recording, "Play Once", "Ctrl+Alt+R", "play");
                run(ui, has_macro && !recording, "Play 10 Times", "", "play:10");
                run(ui, has_macro && !recording, "Play 100 Times", "", "play:100");
                run(ui, has_macro && !recording, "Play to End of File", "", "play_to_end");
            });
            ui.menu_button("Bookmarks in File", |ui| {
                for (label, keys, command) in [
                    ("Toggle Bookmark", "Ctrl+F2", "mark"),
                    ("Next Bookmark", "F2", "next_mark"),
                    ("Previous Bookmark", "Shift+F2", "previous_mark"),
                    ("Clear Bookmarks", "Ctrl+Shift+F2", "clear_marks"),
                ] {
                    if item(ui, label, keys) {
                        if let Some(mut editor) = browser.active_editor() {
                            editor.command(command);
                        }
                    }
                }
            });
            ui.separator();
        } else {
            if item_if(ui, active.is_some(), "Find in Page...", "Ctrl+F") {
                state.find_open = true;
                state.find_focus = true;
            }
        }
        if item(ui, "Find in Files...", "Ctrl+Shift+F") {
            let query = browser.active_editor().map(|editor| editor.find_all_tabs_query()).unwrap_or_default();
            state.find_files = Some(find_files_state(browser, query));
        }
        if item(ui, "Settings", "") {
            actions.push(Action::OpenSettings);
        }
    });
    ui.menu_button("View", |ui| {
        if editor_active {
            let wrap = browser.active_editor().is_some_and(|editor| editor.wrap);
            if item(ui, if wrap { "Word Wrap: On" } else { "Word Wrap: Off" }, "") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.toggle_wrap();
                }
            }
            if item_if(ui, editor_has_path && editor_is_html, "Open in Browser Tab", "") {
                actions.push(Action::OpenInBrowser);
            }
            if item(ui, if state.settings.minimap { "Hide Document Map" } else { "Show Document Map" }, "") {
                state.settings.minimap = !state.settings.minimap;
                *settings_changed = true;
            }
            let whitespace = browser.active_editor().is_some_and(|editor| editor.view.show_whitespace);
            if item(ui, if whitespace { "Hide Spaces and Tabs" } else { "Show Spaces and Tabs" }, "") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.command("whitespace");
                }
            }
            if item_if(ui, editor_has_path, "Reload From Disk", "") {
                if let Some(mut editor) = browser.active_editor() {
                    editor.command("reload");
                }
            }
            ui.separator();
            let active_id = browser.active_editor().map(|editor| editor.id);
            let others: Vec<(u64, String)> = browser.editor_list().into_iter().filter(|(id, _)| Some(*id) != active_id).collect();
            ui.add_enabled_ui(!others.is_empty(), |ui| {
                ui.menu_button("Show Beside", |ui| {
                    for (id, title) in &others {
                        if ui.button(title.trim_start_matches("● ")).clicked() {
                            state.split = Some(Split { other: *id, compare: false, stamp: (0, 0, 0, 0), changes: 0, anchors: Vec::new() });
                            ui.close();
                        }
                    }
                });
                ui.menu_button("Compare With", |ui| {
                    for (id, title) in &others {
                        if ui.button(title.trim_start_matches("● ")).clicked() {
                            state.split = Some(Split { other: *id, compare: true, stamp: (0, 0, 0, 0), changes: 0, anchors: Vec::new() });
                            ui.close();
                        }
                    }
                });
            });
            if item_if(ui, state.split.is_some(), "Close Side View", "") {
                state.split = None;
            }
            let current_language = browser.active_editor().map(|editor| editor.language_name()).unwrap_or("Normal text");
            ui.menu_button("Language", |ui| {
                let mut chosen = None;
                if ui.selectable_label(current_language == "Normal text", "Normal text").clicked() {
                    chosen = Some("Normal text");
                }
                for (letter, names) in languages::menu_groups() {
                    ui.menu_button(letter.to_string(), |ui| {
                        for name in names {
                            if ui.selectable_label(current_language == name, name).clicked() {
                                chosen = Some(name);
                            }
                        }
                    });
                }
                if let Some(name) = chosen {
                    if let Some(mut editor) = browser.active_editor() {
                        editor.set_language(name);
                    }
                    ui.close();
                }
            });
        } else {
            if item(ui, "Reload", "Ctrl+R") {
                actions.push(Action::Reload);
            }
            if item_if(ui, page.chromium && page.loading, "Stop", "Esc") {
                actions.push(Action::Stop);
            }
        }
        ui.separator();
        if item(ui, "Zoom In", "Ctrl++") {
            actions.push(Action::Zoom(1));
        }
        if item(ui, "Zoom Out", "Ctrl+-") {
            actions.push(Action::Zoom(-1));
        }
        if item(ui, "Actual Size", "Ctrl+0") {
            actions.push(Action::Zoom(0));
        }
        ui.separator();
        ui.menu_button("Toolbars", |ui| {
            *settings_changed |= toolbar_toggles(ui, &mut state.settings);
        });
        if item(ui, "Full Screen", "F11") {
            actions.push(Action::FullScreen);
        }
        if item_if(ui, active.is_some(), "Page Source", "Ctrl+U") {
            actions.push(Action::ViewSource);
        }
    });
    ui.menu_button("History", |ui| {
        if item_if(ui, can_back, "Back", "Alt+Left") {
            actions.push(Action::Back);
        }
        if item_if(ui, can_forward, "Forward", "Alt+Right") {
            actions.push(Action::Forward);
        }
        if item(ui, "Home", "Alt+Home") {
            actions.push(Action::Home);
        }
        ui.separator();
        if item_if(ui, browser.has_closed(), "Reopen Closed Tab", "Ctrl+Shift+T") {
            actions.push(Action::ReopenClosed);
        }
        if item(ui, "Show All History", "Ctrl+H") {
            actions.push(Action::OpenInternal(browser::Internal::History));
        }
        if item(ui, "Clear Recent History...", "Ctrl+Shift+Del") {
            state.pages.open_clear();
        }
        let recent = crate::history::recent(15);
        if !recent.is_empty() {
            ui.separator();
            ui.label(RichText::new("Recently visited").small().weak());
            for entry in recent {
                if ui.add(Button::new(truncate(entry.label(), 60))).on_hover_text(&entry.url).clicked() {
                    if let Ok(url) = url::Url::parse(&entry.url) {
                        actions.push(Action::OpenBookmark(url));
                    }
                    ui.close();
                }
            }
        }
    });
    ui.menu_button("Bookmarks", |ui| {
        let current = page.url.clone();
        let marked = current.as_ref().is_some_and(|url| state.bookmarks.contains(url));
        if item_if(ui, current.is_some(), if marked { "Remove Bookmark" } else { "Bookmark This Page" }, "Ctrl+D") {
            actions.push(Action::ToggleBookmark(active_index));
        }
        if item(ui, "Bookmark All Tabs...", "Ctrl+Shift+D") {
            state.pages.bookmark_all = true;
        }
        if item(ui, "Manage Bookmarks", "Ctrl+Shift+O") {
            actions.push(Action::OpenInternal(browser::Internal::Bookmarks));
        }
        if item(ui, "New Bookmark Folder...", "") {
            state.pages.new_folder = Some(String::new());
            actions.push(Action::OpenInternal(browser::Internal::Bookmarks));
        }
        ui.separator();
        if state.bookmarks.items.is_empty() && state.bookmarks.empty_folders.is_empty() {
            ui.add_enabled(false, Button::new("No bookmarks yet"));
        }
        let mut changes: Vec<BookmarkChange> = Vec::new();
        let folders = state.bookmarks.subfolders("");
        let items = state.bookmarks.items_in("");
        let room = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 24.0).max(120.0);
        let wanted = ((folders.len() + items.len()) as f32 * 24.0 + 8.0).min(room);
        egui::ScrollArea::vertical().id_salt("mimir-bookmarks-menu").max_height(room).min_scrolled_height(wanted).show(ui, |ui| {
            for folder in &folders {
                bookmark_folder_menu(ui, &state.bookmarks, folder, actions, &mut changes);
            }
            for index in &items {
                bookmark_menu_item(ui, &state.bookmarks, *index, actions, &mut changes);
            }
        });
        apply_bookmark_changes(&mut state.bookmarks, changes, &mut state.notice);
    });
    ui.menu_button("Tools", |ui| {
        if item(ui, "Downloads", "Ctrl+J") {
            actions.push(Action::OpenDownloads);
        }
        if item(ui, "Terminal", "Ctrl+Alt+T") {
            actions.push(Action::NewTerminal);
        }
        if item(ui, "Connect to a Server (SSH, Telnet, Serial)...", "") {
            actions.push(Action::NewConnection);
        }
        ui.menu_button("Serial and Device Tools", |ui| {
            if item(ui, "USB Devices and Serial Ports", "") {
                actions.push(Action::ToolPage("usb"));
            }
            if item(ui, "Virtual Serial Ports", "") {
                actions.push(Action::ToolPage("ports"));
            }
            if item(ui, "Hex Editor...", "") {
                actions.push(Action::ToolPage("hex"));
            }
        });
        if item(ui, "File Transfer...", "Ctrl+Shift+X") {
            actions.push(Action::NewFileTransfer);
        }
        if item(ui, "Remote Desktop...", "") {
            actions.push(Action::NewDesktop);
        }
        ui.separator();
        ui.add_enabled_ui(page.web, |ui| {
            ui.menu_button("Site Engine", |ui| {
                let reason = browser.engine_reason();
                let user = matches!(reason, Some((_, crate::engine::Why::User)));
                let user_engine = reason.as_ref().map(|(engine, _)| *engine);
                if ui.radio(!user, "Automatic").clicked() && user {
                    actions.push(Action::SiteEngineAutomatic);
                    ui.close();
                }
                if ui.radio(user && user_engine == Some(crate::engine::Engine::Servo), "Always Servo").clicked() {
                    actions.push(Action::SwitchEngine(false));
                    ui.close();
                }
                if ui.radio(user && user_engine == Some(crate::engine::Engine::Chromium), "Always Chromium").clicked() {
                    actions.push(Action::SwitchEngine(true));
                    ui.close();
                }
                ui.separator();
                let explanation = match &reason {
                    Some((_, crate::engine::Why::User)) => "You chose the engine for this site.".to_string(),
                    Some((_, crate::engine::Why::BuiltIn(why))) => format!("Chromium, because {}.", why.to_lowercase()),
                    Some((_, crate::engine::Why::Learned(why))) => format!("Chromium, because {why}. Mimir tries Servo again in 30 days."),
                    _ => "Servo. Mimir switches to Chromium by itself if the site doesn't work.".to_string(),
                };
                ui.set_max_width(300.0);
                ui.label(RichText::new(explanation).small());
            });
        });
        let site_theme = browser.site_theme();
        ui.add_enabled_ui(page.web && site_theme.is_some(), |ui| {
            ui.menu_button("Site Theme", |ui| {
                let current = site_theme.flatten();
                if ui.radio(current.is_none(), "Follow Mimir's theme").clicked() {
                    browser.set_site_theme(None);
                    ui.close();
                }
                for theme in [crate::sitetheme::SiteTheme::Light, crate::sitetheme::SiteTheme::Dark, crate::sitetheme::SiteTheme::ForceDark] {
                    if ui.radio(current == Some(theme), theme.label()).clicked() {
                        browser.set_site_theme(Some(theme));
                        ui.close();
                    }
                }
                ui.separator();
                ui.set_max_width(300.0);
                ui.label(RichText::new("Always light and Always dark pick the site's own light or dark look. Force dark also darkens sites that have no dark look.").small());
            });
        });
        if state.settings.block_ads && crate::ubo::available() {
            let site = page.url.as_ref().filter(|url| page.web && url.host_str().is_some() && matches!(url.scheme(), "http" | "https"));
            let tab = browser.active().filter(|_| !page.chromium).and_then(|view| crate::ubo::tab_id(&format!("s{:?}", view.id())));
            let known = site.and_then(|url| crate::blockerui::site_blocking(ui.ctx(), url, tab));
            let mut blocking = known.unwrap_or(true);
            if ui.add_enabled(known.is_some(), egui::Checkbox::new(&mut blocking, "Block Ads on This Site")).clicked() {
                if let Some(url) = site {
                    crate::blockerui::set_site_blocking(url, tab, blocking);
                }
                ui.close();
            }
        }
        if item_if(ui, page.url.is_some(), "Clear Cookies for This Site", "") {
            actions.push(Action::ClearSiteCookies);
        }
        ui.separator();
        if item_if(ui, page.web, "Developer Tools", "F12") {
            actions.push(Action::DevTools);
        }
    });
    ui.menu_button("Help", |ui| {
        if item(ui, "Keyboard Shortcuts", "") {
            actions.push(Action::OpenInternal(browser::Internal::Shortcuts));
        }
        if item(ui, "Check for Updates...", "") {
            actions.push(Action::CheckUpdates);
        }
        if item(ui, "About Mimir", "") {
            state.about_open = true;
        }
    });
}

pub fn draw(root: &mut egui::Ui, browser: &Browser, state: &mut UiState) -> Frame {
    let ctx = &root.ctx().clone();
    let mut actions = Vec::new();
    let dark = match state.settings.theme {
        Theme::Light => false,
        Theme::Dark => true,
        Theme::System => state.system_dark.unwrap_or_else(|| ctx.system_theme() == Some(egui::Theme::Dark)),
    };
    let wanted = (dark, state.settings.scale, state.settings.force_dark);
    if state.applied.is_none() {
        look::install(ctx);
    }
    if state.applied != Some(wanted) {
        ctx.set_theme(if dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
        ctx.set_zoom_factor(wanted.1);
        if state.applied.map(|applied| (applied.0, applied.2)) != Some((dark, wanted.2)) {
            browser.set_page_theme(dark, wanted.2);
        }
        state.applied = Some(wanted);
    }
    if crate::instance::private() && !state.private_styled {
        state.private_styled = true;
        ctx.all_styles_mut(|style| {
            style.visuals.selection.bg_fill = PRIVATE_ACCENT;
            style.visuals.selection.stroke.color = egui::Color32::WHITE;
        });
    }
    let mut settings_changed = false;
    crate::ubo::set_enabled(state.settings.block_ads);
    if crate::passwordsui::take_bookmarks_changed() {
        state.bookmarks.reload();
    }
    if crate::blockerui::take_reload() {
        actions.push(Action::Reload);
    }
    downloads::set_preferences(
        (!state.settings.download_dir.trim().is_empty()).then(|| std::path::PathBuf::from(state.settings.download_dir.trim())),
        state.settings.ask_downloads,
    );
    let torrent_wanted = (
        state.settings.torrents_enabled && !crate::instance::private(),
        state.settings.seed_after_finish,
        (state.settings.download_limit_kb > 0).then_some(state.settings.download_limit_kb * 1024),
    );
    if state.torrent_applied != Some(torrent_wanted) {
        if state.torrent_applied.map(|applied| applied.0) != Some(torrent_wanted.0) {
            crate::torrent::set_enabled(torrent_wanted.0);
        }
        crate::torrent::set_seed_after_finish(torrent_wanted.1);
        crate::torrent::set_limits(torrent_wanted.2, None);
        state.torrent_applied = Some(torrent_wanted);
    }
    downloads::configure(downloads::Options {
        max_active: state.settings.max_downloads.max(1),
        segments: state.settings.download_segments.clamp(1, 16),
        global_limit: (state.settings.download_limit_kb > 0).then_some(state.settings.download_limit_kb * 1024),
        sort: state.settings.sort_downloads,
        categories: state.settings.download_categories.clone(),
    });
    if let Some(side) = browser.dock_shown.take() {
        state.dock_focus = Some(side);
    }
    if let Some(pos) = ctx.input(|input| input.pointer.any_pressed().then(|| input.pointer.interact_pos()).flatten()) {
        let in_dock = state.dock_rects.iter().find(|(_, rect)| rect.contains(pos)).map(|(side, _)| *side);
        let content_top = state.page_origin.map(|origin| origin.y).unwrap_or(f32::MAX);
        if in_dock.is_some() || pos.y >= content_top {
            state.dock_focus = in_dock;
        }
    }
    if state.dock_focus.is_some_and(|side| !browser.dock_sides().contains(&side)) {
        state.dock_focus = None;
    }
    let previous_focus = browser.web_focus.get();
    browser.web_focus.set(state.dock_focus.filter(|side| browser.dock_is_web(*side)));
    if previous_focus != browser.web_focus.get() {
        state.editing = false;
    }
    let page = browser.page_state();
    if let Some(url) = page.url.clone() {
        state.last_page = Some(url.to_string());
    }
    let active = page.web.then_some(());
    let active_index = browser.active_index();
    let editor_active = browser.active_editor().is_some();
    let can_back = page.can_back;
    let can_forward = page.can_forward;
    let dock_editor_focused = state.dock_focus.is_some_and(|side| browser.dock_editor(side).is_some());
    for side in browser.dock_sides() {
        if let Some(mut terminal) = browser.dock_terminal(side) {
            terminal.claim_keys(ctx);
        }
    }
    if let Some(mut terminal) = browser.active_terminal() {
        terminal.claim_keys(ctx);
    }
    if let Some(mut desktop) = browser.active_desktop() {
        desktop.claim_keys(ctx);
    }
    if let (true, Some(side)) = (dock_editor_focused, state.dock_focus) {
        let save = browser.dock_editor(side).is_some_and(|mut editor| editor.shortcuts(ctx));
        if save {
            actions.push(Action::SaveDock(side));
        }
    }

    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::T) {
        actions.push(Action::ReopenClosed);
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::ALT, Key::T) {
        actions.push(Action::NewTerminal);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::T) {
        actions.push(Action::NewTab);
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::N) {
        actions.push(Action::NewEditor);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::N) {
        actions.push(Action::NewWindow(false));
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::P) {
        actions.push(Action::NewWindow(true));
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::O) {
        actions.push(Action::OpenInternal(browser::Internal::Bookmarks));
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::X) {
        actions.push(Action::NewFileTransfer);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::O) {
        actions.push(Action::OpenFile);
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::D) {
        state.pages.bookmark_all = true;
    }
    if !editor_active {
        if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::Delete) {
            state.pages.open_clear();
        }
        if shortcut(ctx, Modifiers::COMMAND, Key::H) {
            actions.push(Action::OpenInternal(browser::Internal::History));
        }
    }
    if page.web && !editor_active {
        if shortcut(ctx, Modifiers::COMMAND, Key::S) {
            actions.push(Action::SavePage);
        }
        if shortcut(ctx, Modifiers::COMMAND, Key::P) {
            actions.push(Action::Print);
        }
        if shortcut(ctx, Modifiers::NONE, Key::F12) {
            actions.push(Action::DevTools);
        }
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::W) {
        request_quit(browser, state, &mut actions);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::W) {
        request_close(browser, state, &mut actions, active_index);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::Q) {
        request_quit(browser, state, &mut actions);
    }
    if editor_active && !dock_editor_focused {
        if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            actions.push(Action::SaveAs(active_index));
        }
        let save = browser.active_editor().is_some_and(|mut editor| editor.shortcuts(ctx));
        if save {
            actions.push(Action::Save(active_index));
        }
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::E) {
        if state.workspace.is_some() {
            state.settings.folder_panel = !state.settings.folder_panel;
            settings_changed = true;
        } else if let Some(dir) = rfd::FileDialog::new().set_title("Open Folder").pick_folder() {
            actions.push(Action::OpenFolder(dir));
        }
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::ALT, Key::O) && state.workspace.is_some() {
        state.quick_open = Some(crate::workspace::QuickOpen::default());
    }
    if !editor_active && shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::F) {
        state.find_files = Some(find_files_state(browser, search::Query::default()));
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::L)
        || shortcut(ctx, Modifiers::ALT, Key::D)
        || shortcut(ctx, Modifiers::NONE, Key::F6)
        || shortcut(ctx, Modifiers::COMMAND, Key::K)
        || shortcut(ctx, Modifiers::COMMAND, Key::E)
    {
        state.focus_location = true;
    }
    if !editor_active
        && (shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::R)
            || shortcut(ctx, Modifiers::COMMAND, Key::F5)
            || shortcut(ctx, Modifiers::COMMAND, Key::R)
            || shortcut(ctx, Modifiers::NONE, Key::F5))
    {
        actions.push(Action::Reload);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::F4) {
        request_close(browser, state, &mut actions, active_index);
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::B) {
        state.settings.bookmarks_bar = !state.settings.bookmarks_bar;
        settings_changed = true;
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::Plus)
        || shortcut(ctx, Modifiers::COMMAND, Key::Equals)
        || shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::Equals)
    {
        actions.push(Action::Zoom(1));
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::Minus) {
        actions.push(Action::Zoom(-1));
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::Num0) {
        actions.push(Action::Zoom(0));
    }
    if !editor_active && active.is_some() {
        if page.chromium && page.loading && shortcut(ctx, Modifiers::NONE, Key::Escape) {
            actions.push(Action::Stop);
        }
        if shortcut(ctx, Modifiers::COMMAND, Key::F) {
            state.find_open = true;
            state.find_focus = true;
        }
        if shortcut(ctx, Modifiers::COMMAND, Key::U) {
            actions.push(Action::ViewSource);
        }
        if state.find_open {
            if shortcut(ctx, Modifiers::SHIFT, Key::F3) || shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::G) {
                actions.push(Action::Find(-1));
            }
            if shortcut(ctx, Modifiers::NONE, Key::F3) || shortcut(ctx, Modifiers::COMMAND, Key::G) {
                actions.push(Action::Find(1));
            }
        }
    }
    if shortcut(ctx, Modifiers::ALT, Key::ArrowLeft) {
        actions.push(Action::Back);
    }
    if shortcut(ctx, Modifiers::ALT, Key::ArrowRight) {
        actions.push(Action::Forward);
    }
    if shortcut(ctx, Modifiers::NONE, Key::F11) {
        actions.push(Action::FullScreen);
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::Tab) || shortcut(ctx, Modifiers::COMMAND, Key::PageUp) {
        actions.push(Action::Cycle(-1));
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::Tab) || shortcut(ctx, Modifiers::COMMAND, Key::PageDown) {
        actions.push(Action::Cycle(1));
    }
    let numbers = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8];
    for (index, key) in numbers.into_iter().enumerate() {
        if shortcut(ctx, Modifiers::COMMAND, key) {
            actions.push(Action::Activate(index));
        }
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::J) || shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::Y) {
        actions.push(Action::OpenDownloads);
    }
    if !editor_active && shortcut(ctx, Modifiers::COMMAND, Key::D) {
        actions.push(Action::ToggleBookmark(active_index));
    }
    if shortcut(ctx, Modifiers::ALT, Key::Home) {
        actions.push(Action::Home);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::Num9) {
        actions.push(Action::Activate(browser.count().saturating_sub(1)));
    }

    let mut top: f32 = 0.0;
    let frameless = !state.settings.menu_bar && !state.page_fullscreen;

    let show_menu = (state.settings.menu_bar || state.menu_peek) && !state.page_fullscreen;
    let menu_look = look::look(root);
    let menu = show_menu.then(|| Panel::top("menu").frame(egui::Frame::new().fill(menu_look.strip).inner_margin(egui::Margin { left: 6, right: 6, top: 2, bottom: 0 })).show_separator_line(false).show(root, |ui| {
        let config = look::menu_config(ui);
        egui::MenuBar::new().config(config).ui(ui, |ui| {
            main_menus(ui, browser, state, &mut actions, &mut settings_changed, &page);
        });
    }));
    if let Some(menu) = menu {
        top = top.max(menu.response.rect.max.y);
        if state.menu_peek && !state.settings.menu_bar && !actions.is_empty() {
            state.menu_peek = false;
        }
    }

    let infos = browser.infos();
    let download_items = downloads::items();
    let torrent_count = crate::torrent::list().len();
    let mut download_anchor: Option<egui::Rect> = None;
    let added = downloads::added();
    if added > state.downloads_seen {
        state.downloads_seen = added;
        state.downloads_open = true;
    }
    let location_id = egui::Id::unique("mimir-location");
    if let Some(text) = state.pending_go.take() {
        actions.push(Action::Go(text));
    }
    let order: &[u8] = if state.page_fullscreen {
        &[]
    } else if state.settings.tabs_below {
        &[1, 2, 0]
    } else {
        &[0, 1, 2]
    };
    for &bar in order {
        match bar {
            0 => {
            let look = look::look(root);
            let below = state.settings.tabs_below;
            let mimir_tab = mimir_small(ctx, &mut state.tab_icon);
            let mut tab_rects: Vec<egui::Rect> = Vec::new();
            let top_margin: i8 = if below { 5 } else if show_menu { 4 } else { 6 };
            let frame = egui::Frame::new().fill(look.strip).inner_margin(egui::Margin { left: 6, right: 0, top: top_margin, bottom: if below { 5 } else { 0 } });
            let tabs = Panel::top("tabs").frame(frame).show_separator_line(below).show(root, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                ui.horizontal(|ui| {
                if !below {
                    window_drag_area(ui, &mut actions);
                }
                if !state.settings.menu_bar && !below {
                    hamburger(ui, browser, state, &mut actions, &mut settings_changed, &page);
                    ui.add_space(2.0);
                }
                let reserved = if frameless && !below { CONTROLS_WIDTH + 8.0 } else { 0.0 };
                let room = (ui.available_width() - reserved).max(80.0);
                let count = infos.len();
                let fixed = if below { 52.0 } else { 60.0 } + if crate::instance::private() { 74.0 } else { 0.0 };
                let tab_width = ((room - fixed) / count.max(1) as f32).clamp(if below { 100.0 } else { 88.0 }, 236.0).floor();
                let no_drag_scroll = egui::containers::scroll_area::ScrollSource { drag: egui::containers::scroll_area::DragScroll::Never, ..egui::containers::scroll_area::ScrollSource::ALL };
                egui::ScrollArea::horizontal().scroll_source(no_drag_scroll).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).max_width(room).max_height(if below { 30.0 } else { look::TAB_HEIGHT }).show(ui, |ui| {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_height(if below { 30.0 } else { look::TAB_HEIGHT });
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if !below {
                            ui.add_space(8.0);
                        }
                        for (index, info) in infos.iter().enumerate() {
                            let selected = index == active_index;
                            let web = browser.is_web(index);
                            let url = browser.url_at(index);
                            let mark = if browser.editor_at(index).is_some() {
                                TabMark::Glyph(Glyph::Code)
                            } else if web {
                                match url.as_ref() {
                                    Some(url) if url.scheme() == "file" => TabMark::Glyph(Glyph::Page),
                                    Some(url) => look::site_letter(Some(url)).map(TabMark::Letter).unwrap_or(TabMark::Glyph(Glyph::Globe)),
                                    None => TabMark::Glyph(Glyph::Globe),
                                }
                            } else {
                                TabMark::Mimir
                            };
                            let container = browser.container_at(index).and_then(|id| crate::containers::get(&id));
                            let hint = match &container {
                                Some(container) => format!("{} (container: {})", info.label.trim_start_matches("● "), container.name),
                                None => info.label.trim_start_matches("● ").to_string(),
                            };
                            let view = TabView {
                                label: &info.label,
                                hint,
                                loading: info.loading,
                                selected,
                                chromium: info.chromium,
                                closable: count > 1,
                                width: tab_width,
                                below,
                                mark,
                                container: container.as_ref().map(|container| crate::containers::color32(&container.color)),
                            };
                            let (click, response) = tab_widget(ui, &look, &view, mimir_tab);
                            if response.drag_started() {
                                state.dragging = Some(Dragged::Tab(index));
                            }
                            if !below && !selected && index + 1 < count && index + 1 != active_index && !response.hovered() {
                                let x = response.rect.right();
                                let y = response.rect.center().y - 1.0;
                                ui.painter().line_segment([egui::pos2(x, y - 8.0), egui::pos2(x, y + 8.0)], egui::Stroke::new(1.0, look.line));
                            }
                            tab_rects.push(response.rect);
                            match click {
                                TabClick::Select => actions.push(Action::Activate(index)),
                                TabClick::Close => request_close(browser, state, &mut actions, index),
                                TabClick::None => {},
                            }
                            let bookmarked = url.as_ref().is_some_and(|url| state.bookmarks.contains(url));
                            look::context_menu(&response, |ui| {
                                tab_menu(ui, browser, state, &mut actions, index, count, web, bookmarked);
                            });
                        }
                        ui.add_space(if below { 4.0 } else { 6.0 });
                        let plus = IconButton::new(Glyph::Plus).size(egui::vec2(30.0, 30.0)).show(ui, &look, "New tab (Ctrl+T)");
                        if plus.clicked() {
                            actions.push(Action::NewTab);
                        }
                        if crate::instance::private() {
                            ui.add_space(10.0);
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(64.0, 22.0), egui::Sense::hover());
                            ui.painter().rect_filled(rect, 11.0, PRIVATE_ACCENT);
                            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Private", look::bold(12.0), egui::Color32::WHITE);
                        }
                    });
                });
                });
                if frameless && !below {
                    window_controls(ui, browser, state, &mut actions);
                }
            });
                        if !below {
                            let rect = tabs.response.rect;
                            let y = rect.bottom() - 0.5;
                            let painter = root.painter_at(rect);
                            let stroke = egui::Stroke::new(1.0, look.line);
                            match tab_rects.get(active_index).filter(|tab| tab.right() > rect.left() && tab.left() < rect.right() - if frameless { CONTROLS_WIDTH } else { 0.0 }) {
                                Some(tab) => {
                                    painter.line_segment([egui::pos2(rect.left(), y), egui::pos2(tab.left() - 7.0, y)], stroke);
                                    painter.line_segment([egui::pos2(tab.right() + 7.0, y), egui::pos2(rect.right(), y)], stroke);
                                },
                                None => {
                                    painter.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], stroke);
                                },
                            }
                        }
                        top = top.max(tabs.response.rect.max.y);
                        state.tab_strip = Some(tabs.response.rect);
                        state.tab_rects = tab_rects;
            },
            1 => {
            let look = look::look(root);
            let below = state.settings.tabs_below;
            let frame = egui::Frame::new().fill(look.bar).inner_margin(egui::Margin { left: 6, right: 6, top: 5, bottom: 5 });
            let toolbar = Panel::top("toolbar").frame(frame).show_separator_line(false).show(root, |ui| {
                if frameless && below {
                    window_drag_area(ui, &mut actions);
                }
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                ui.horizontal(|ui| {
                    if !state.settings.menu_bar && below {
                        hamburger(ui, browser, state, &mut actions, &mut settings_changed, &page);
                        ui.add_space(4.0);
                    }
                    if state.settings.show_back_forward {
                        if icon_button(ui, Icon::Back, can_back, "Back (Alt+Left)") {
                            actions.push(Action::Back);
                        }
                        if icon_button(ui, Icon::Forward, can_forward, "Forward (Alt+Right)") {
                            actions.push(Action::Forward);
                        }
                    }
                    if state.settings.show_reload {
                        if page.loading {
                            if icon_button(ui, Icon::Stop, page.chromium, if page.chromium { "Stop (Esc)" } else { "Stop is not available in Servo yet" }) {
                                actions.push(Action::Stop);
                            }
                        } else if icon_button(ui, Icon::Reload, active.is_some(), "Reload (Ctrl+R)") {
                            actions.push(Action::Reload);
                        }
                    }
                    if state.settings.show_home && icon_button(ui, Icon::Home, true, "Home (Alt+Home)") {
                        actions.push(Action::Home);
                    }
                    ui.add_space(6.0);
                    let current = page.url.clone();
                    let marked = current.as_ref().is_some_and(|url| state.bookmarks.contains(url));
                    if ctx.memory(|memory| memory.has_focus(location_id)) {
                        let completions: [(Modifiers, &'static str); 3] = [
                            (Modifiers::COMMAND | Modifiers::SHIFT, ".org"),
                            (Modifiers::COMMAND, ".com"),
                            (Modifiers::SHIFT, ".net"),
                        ];
                        let mut handled = false;
                        for (modifiers, suffix) in completions {
                            if !handled && ui.input_mut(|input| input.consume_key(modifiers, Key::Enter)) {
                                actions.push(Action::GoWith(state.location.clone(), suffix));
                                handled = true;
                            }
                        }
                        if !handled && ui.input_mut(|input| input.consume_key(Modifiers::ALT, Key::Enter)) {
                            actions.push(Action::GoNewTab(state.location.clone()));
                            handled = true;
                        }
                        if handled {
                            ctx.memory_mut(|memory| memory.surrender_focus(location_id));
                        }
                    }
                    let focused = ctx.memory(|memory| memory.has_focus(location_id));
                    let shown = state.suggestions.as_ref().map(|list| list.items.len()).unwrap_or(0);
                    if focused && shown > 0 {
                        if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                            state.suggest_index = Some(state.suggest_index.map_or(0, |index| (index + 1) % shown));
                        }
                        if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::ArrowUp)) {
                            state.suggest_index = match state.suggest_index {
                                Some(0) | None => None,
                                Some(index) => Some(index - 1),
                            };
                        }
                    }
                    let zoom = page.zoom;
                    if let Some(side) = browser.focus_side() {
                        let badge = format!("{} pane", side.name());
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.painter().layout_no_wrap(badge.clone(), look::bold(11.5), look.pal.accent_ink).size().x + 18.0, look::PILL), egui::Sense::hover());
                        let chip = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width() - 4.0, 24.0));
                        ui.painter().rect_filled(chip, 12.0, look.tint);
                        ui.painter().text(chip.center(), egui::Align2::CENTER_CENTER, badge, look::bold(11.5), look.pal.accent_ink);
                        response.on_hover_text("The address bar and buttons control the selected pane. Click the main page to control it instead.");
                        ui.add_space(4.0);
                    }
                    let selection_id = egui::Id::unique("mimir-location-selection");
                    let menu_frame_id = egui::Id::unique("mimir-location-menu-frame");
                    let frame_number = ui.ctx().cumulative_frame_nr();
                    let menu_was_open = ui.ctx().data(|data| data.get_temp::<u64>(menu_frame_id)).is_some_and(|seen| seen + 1 >= frame_number);
                    if !menu_was_open && !ui.input(|input| input.pointer.secondary_pressed()) {
                        let range = egui::text_edit::TextEditState::load(ui.ctx(), location_id).and_then(|edit| edit.cursor.char_range()).map(|range| (range.primary.index.0, range.secondary.index.0));
                        ui.ctx().data_mut(|data| data.insert_temp(selection_id, range));
                    }
                    let estimate = crate::extensionsui::toolbar_count() as f32 * 30.0 + if download_items.is_empty() && torrent_count == 0 { 0.0 } else { 36.0 };
                    let right_room = if state.toolbar_right > 0.0 { state.toolbar_right } else { estimate } + if frameless && below { CONTROLS_WIDTH + 8.0 } else { 0.0 };
                    let pill_width = (ui.available_width() - right_room - 6.0).max(180.0);
                    let (pill_rect, _) = ui.allocate_exact_size(egui::vec2(pill_width, look::PILL), egui::Sense::hover());
                    let pill_response = ui.interact(pill_rect, egui::Id::unique("mimir-location-pill"), egui::Sense::click());
                    let hover = ui.ctx().animate_bool_with_time(egui::Id::unique("mimir-location-pill-hover"), pill_response.hovered() || state.location_hover, 0.1);
                    let fill = if focused { look.pill_focus } else { look::mix(look.pill, look.pill_hover, hover) };
                    let radius = egui::CornerRadius::same((look::PILL / 2.0) as u8);
                    ui.painter().rect_filled(pill_rect, radius, fill);
                    if focused {
                        ui.painter().rect_stroke(pill_rect, radius, egui::Stroke::new(2.0, look.ring), egui::StrokeKind::Inside);
                    } else if look.dark {
                        ui.painter().rect_stroke(pill_rect, radius, egui::Stroke::new(1.0, look::mix(fill, look.text, 0.06 + 0.06 * hover)), egui::StrokeKind::Inside);
                    }
                    let center_y = pill_rect.center().y;
                    let indicator_rect = egui::Rect::from_center_size(egui::pos2(pill_rect.left() + 19.0, center_y), egui::vec2(26.0, 26.0));
                    let scheme = current.as_ref().map(|url| url.scheme().to_string()).unwrap_or_default();
                    let typing = focused && state.location.trim() != current.as_ref().map(browser::display_url).unwrap_or_default();
                    let (indicator, indicator_color, indicator_hint) = if typing || current.is_none() && page.web {
                        (Glyph::Search, look.icon, "")
                    } else if !page.web {
                        (Glyph::Info, look.icon, "About this page")
                    } else {
                        match scheme.as_str() {
                            "https" => (Glyph::Lock, look.icon, "Connection is secure"),
                            "http" => (Glyph::Unlocked, look.pal.danger, "Connection is not secure"),
                            "file" => (Glyph::Page, look.icon, "Local file"),
                            _ => (Glyph::Info, look.icon, "About this page"),
                        }
                    };
                    let indicator_response = look::icon_at(ui, &look, indicator_rect, egui::Id::unique("mimir-site-info"), indicator, indicator_color, indicator_hint);
                    if indicator != Glyph::Search {
                        look::popup_menu(&indicator_response, |ui| {
                            site_info(ui, &look, &page, &mut actions);
                        });
                    }
                    let mut inner_right = pill_rect.right() - 4.0;
                    if state.settings.show_star {
                        let star_rect = egui::Rect::from_min_size(egui::pos2(inner_right - 28.0, center_y - 14.0), egui::vec2(28.0, 28.0));
                        let hint = if marked { "Remove bookmark (Ctrl+D)" } else { "Bookmark this page (Ctrl+D)" };
                        let (kind, color) = if marked { (Glyph::StarFilled, look::GOLD) } else { (Glyph::Star, if current.is_some() { look.icon } else { look.faint }) };
                        let star = look::icon_at(ui, &look, star_rect, egui::Id::unique("mimir-star"), kind, color, hint);
                        if star.clicked() && current.is_some() {
                            actions.push(Action::ToggleBookmark(active_index));
                        }
                        inner_right = star_rect.left() - 2.0;
                    }
                    if (zoom - 1.0).abs() > 0.001 {
                        let label = format!("{:.0}%", zoom * 100.0);
                        let chip = look::chip_at(ui, &look, inner_right - 2.0, center_y, egui::Id::unique("mimir-zoom-chip"), &label, look.pal.tile, look.text, "Reset zoom (Ctrl+0)");
                        if chip.clicked() {
                            actions.push(Action::Zoom(0));
                        }
                        inner_right = chip.rect.left() - 4.0;
                    }
                    if page.chromium && page.web {
                        let (chip_fill, chip_ink) = if look.dark {
                            (egui::Color32::from_rgb(0x4A, 0x2A, 0x16), egui::Color32::from_rgb(0xFD, 0xBA, 0x74))
                        } else {
                            (egui::Color32::from_rgb(0xFF, 0xED, 0xD5), egui::Color32::from_rgb(0x9A, 0x34, 0x12))
                        };
                        let chip = look::chip_at(ui, &look, inner_right - 2.0, center_y, egui::Id::unique("mimir-engine-chip"), "Chromium", chip_fill, chip_ink, "This page is drawn by Chromium");
                        look::popup_menu(&chip, |ui| {
                            site_info(ui, &look, &page, &mut actions);
                        });
                        inner_right = chip.rect.left() - 4.0;
                    }
                    let text_rect = egui::Rect::from_min_max(egui::pos2(indicator_rect.right() + 6.0, center_y - 10.0), egui::pos2(inner_right.max(indicator_rect.right() + 40.0), center_y + 10.0));
                    let strong = look.text;
                    let soft = look.muted;
                    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
                        let text = text.as_str();
                        let font = egui::FontId::proportional(14.5);
                        let mut job = egui::text::LayoutJob::default();
                        let plain = |job: &mut egui::text::LayoutJob, part: &str, color: egui::Color32| {
                            if !part.is_empty() {
                                job.append(part, 0.0, egui::TextFormat::simple(font.clone(), color));
                            }
                        };
                        match (focused, text.find("://")) {
                            (false, Some(at)) if !text.contains(' ') => {
                                let host_start = at + 3;
                                let host_end = text[host_start..].find(['/', '?', '#']).map(|end| host_start + end).unwrap_or(text.len());
                                plain(&mut job, &text[..host_start], soft);
                                plain(&mut job, &text[host_start..host_end], strong);
                                plain(&mut job, &text[host_end..], soft);
                            },
                            _ => plain(&mut job, text, strong),
                        }
                        job.wrap.max_width = f32::INFINITY;
                        ui.painter().layout_job(job)
                    };
                    let field = ui.put(
                        text_rect,
                        egui::TextEdit::singleline(&mut state.location)
                            .id(location_id)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::symmetric(0, 0))
                            .desired_width(text_rect.width())
                            .font(egui::FontId::proportional(14.5))
                            .layouter(&mut layouter)
                            .hint_text(RichText::new(format!("Search with {} or enter address", if state.settings.engine == "Custom" { "your search engine" } else { state.settings.engine.as_str() })).color(look.faint)),
                    );
                    ui.advance_cursor_after_rect(pill_rect);
                    state.location_hover = field.hovered();
                    if (pill_response.clicked() && !field.has_focus()) || (field.clicked() && !focused && !field.double_clicked()) {
                        state.focus_location = true;
                    }
                    if state.focus_location {
                        field.request_focus();
                        state.focus_location = false;
                        let length = state.location.chars().count();
                        let mut edit = egui::text_edit::TextEditState::load(ui.ctx(), location_id).unwrap_or_default();
                        edit.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(length))));
                        edit.store(ui.ctx(), location_id);
                    }
                    state.editing = field.has_focus();
                    let field_menu = field.clone();
                    look::context_menu(&field_menu, |ui| {
                        ui.ctx().data_mut(|data| data.insert_temp(menu_frame_id, frame_number));
                        let count = state.location.chars().count();
                        let saved: Option<(usize, usize)> = ui.ctx().data(|data| data.get_temp::<Option<(usize, usize)>>(selection_id)).flatten();
                        let (start, end) = saved.map(|(a, b)| {
                            let (a, b) = (a.min(count), b.min(count));
                            (a.min(b), a.max(b))
                        }).unwrap_or((count, count));
                        let selected: String = state.location.chars().skip(start).take(end - start).collect();
                        let has = start < end;
                        let set_cursor = |ctx: &Context, at: usize| {
                            let mut edit = egui::text_edit::TextEditState::load(ctx, location_id).unwrap_or_default();
                            edit.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
                            edit.store(ctx, location_id);
                        };
                        if item_if(ui, has, "Cut", "Ctrl+X") {
                            ui.ctx().copy_text(selected.clone());
                            state.location = state.location.chars().take(start).chain(state.location.chars().skip(end)).collect();
                            set_cursor(ui.ctx(), start);
                            ui.ctx().memory_mut(|memory| memory.request_focus(location_id));
                        }
                        if item_if(ui, has, "Copy", "Ctrl+C") {
                            ui.ctx().copy_text(selected.clone());
                        }
                        if item(ui, "Paste", "Ctrl+V") {
                            actions.push(Action::LocationPaste(start, end, false));
                        }
                        if item(ui, "Paste and Go", "") {
                            actions.push(Action::LocationPaste(start, end, true));
                        }
                        if item_if(ui, has, "Delete", "") {
                            state.location = state.location.chars().take(start).chain(state.location.chars().skip(end)).collect();
                            set_cursor(ui.ctx(), start);
                            ui.ctx().memory_mut(|memory| memory.request_focus(location_id));
                        }
                        ui.separator();
                        if item_if(ui, count > 0, "Select All", "Ctrl+A") {
                            state.focus_location = true;
                        }
                    });
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        let picked = state.suggest_index.and_then(|index| state.suggestions.as_ref().and_then(|list| list.items.get(index)).map(|item| item.url.to_string()));
                        actions.push(Action::Go(picked.unwrap_or_else(|| state.location.clone())));
                        state.suggestions = None;
                        state.suggest_index = None;
                    }
                    let shown_address = page.url.as_ref().map(browser::display_url).unwrap_or_default();
                    let typed = state.location.trim().to_string();
                    if field.has_focus() && !typed.is_empty() && typed != shown_address {
                        let generation = crate::history::generation();
                        let stale = state.suggestions.as_ref().is_none_or(|list| list.query != typed || list.generation != generation);
                        if stale {
                            let items = crate::history::suggest(&typed, &state.bookmarks.items, 8);
                            if state.suggestions.as_ref().is_none_or(|list| list.query != typed) {
                                state.suggest_index = None;
                            }
                            state.suggestions = Some(Suggestions { query: typed, generation, items });
                        }
                    } else if field.has_focus() || !ctx.input(|input| input.pointer.interact_pos()).is_some_and(|pos| state.suggest_rect.is_some_and(|rect| rect.contains(pos))) {
                        state.suggestions = None;
                        state.suggest_index = None;
                    }
                    if state.suggestions.is_some() {
                        state.suggest_rect = draw_suggestions(ctx, &look, pill_rect, state, &mut actions);
                    } else {
                        state.suggest_rect = None;
                    }
                    ui.add_space(6.0);
                    let right_start = ui.cursor().min.x;
                    for event in crate::extensionsui::toolbar(ui, browser.active_tab_key().as_deref()) {
                        actions.push(match event {
                            crate::extensionsui::ButtonEvent::Manage => {
                                crate::settingsui::show_extensions_section(ui.ctx());
                                Action::OpenSettings
                            },
                            crate::extensionsui::ButtonEvent::Click(host, rect) => Action::ExtensionClick(host, rect),
                            crate::extensionsui::ButtonEvent::Options(host) => Action::ExtensionOptions(host),
                            crate::extensionsui::ButtonEvent::Disable(host) => Action::ExtensionDisable(host),
                            crate::extensionsui::ButtonEvent::Remove(host) => Action::ExtensionRemove(host),
                        });
                    }
                    if !download_items.is_empty() || torrent_count > 0 {
                        let button = download_button(ui, &look, &download_items, state.downloads_open);
                        if button.clicked() {
                            state.downloads_open = !state.downloads_open;
                        }
                        download_anchor = Some(button.rect);
                    }
                    #[cfg(target_os = "linux")]
                    if let Some(crate::profilesui::MenuChoice::Manage) = crate::profilesui::toolbar(ui, &look) {
                        crate::settingsui::show_profiles_section(ui.ctx());
                        actions.push(Action::OpenSettings);
                    }
                    let used = ui.cursor().min.x - right_start + 6.0;
                    if (used - state.toolbar_right).abs() > 0.5 {
                        state.toolbar_right = used;
                        ui.ctx().request_repaint();
                    }
                });
                if frameless && below {
                    window_controls(ui, browser, state, &mut actions);
                }
            });
                        let line_y = toolbar.response.rect.bottom() - 0.5;
                        if !state.settings.bookmarks_bar {
                            root.painter_at(toolbar.response.rect).line_segment([egui::pos2(toolbar.response.rect.left(), line_y), egui::pos2(toolbar.response.rect.right(), line_y)], egui::Stroke::new(1.0, look.line));
                        }
                        look::context_menu(&toolbar.response, |ui| {
                            settings_changed |= toolbar_toggles(ui, &mut state.settings);
                        });
                        top = top.max(toolbar.response.rect.max.y);
            },
            _ => {
                if !state.settings.bookmarks_bar {
                    continue;
                }
                let look = look::look(root);
                let frame = egui::Frame::new().fill(look.bar).inner_margin(egui::Margin { left: 8, right: 8, top: 0, bottom: 4 });
                let bar = Panel::top("bookmarks").frame(frame).show_separator_line(false).show(root, |ui| {
                    let drag = window_drag_area(ui, &mut actions);
                    let mut changes: Vec<BookmarkChange> = Vec::new();
                    ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                    ui.horizontal(|ui| {
                        ui.set_min_height(28.0);
                        if state.bookmarks.items.is_empty() && state.bookmarks.empty_folders.is_empty() {
                            ui.add_space(6.0);
                            ui.label(RichText::new("Bookmarks you add with the star appear here.").size(12.5).color(look.muted));
                        }
                        let limit = ui.available_width() - 36.0;
                        let mut used = 0.0;
                        let folders = state.bookmarks.subfolders("");
                        let items = state.bookmarks.items_in("");
                        let total = folders.len() + items.len();
                        let mut shown = 0;
                        for folder in &folders {
                            let width = bookmark_chip_width(ui, &truncate(crate::bookmarks::name_of(folder), 22)) + 2.0;
                            if used + width > limit && shown > 0 {
                                break;
                            }
                            used += width;
                            shown += 1;
                            bookmark_folder_button(ui, &state.bookmarks, folder, &mut actions, &mut changes);
                        }
                        if shown == folders.len() {
                            if !folders.is_empty() && !items.is_empty() {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, 28.0), egui::Sense::hover());
                                ui.painter().line_segment([egui::pos2(rect.center().x, rect.top() + 7.0), egui::pos2(rect.center().x, rect.bottom() - 7.0)], egui::Stroke::new(1.0, look.line));
                                used += 11.0;
                            }
                            for index in &items {
                                let width = bookmark_chip_width(ui, &truncate(&state.bookmarks.items[*index].0, 22)) + 2.0;
                                if used + width > limit && shown > 0 {
                                    break;
                                }
                                used += width;
                                shown += 1;
                                bookmark_bar_item(ui, &state.bookmarks, *index, &mut actions, &mut changes);
                            }
                        }
                        if shown < total {
                            let skip_folders = shown.min(folders.len());
                            let skip_items = shown.saturating_sub(folders.len());
                            let rest_folders: Vec<String> = folders[skip_folders..].to_vec();
                            let rest_items: Vec<usize> = items[skip_items..].to_vec();
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let more = IconButton::new(Glyph::ChevronDown).size(egui::vec2(30.0, 28.0)).show(ui, &look, &format!("{} more", total - shown));
                                look::popup_menu(&more, |ui| {
                                    let room = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 24.0).max(120.0);
                                    egui::ScrollArea::vertical().id_salt("mimir-bookmarks-overflow").max_height(room).min_scrolled_height(room.min((rest_folders.len() + rest_items.len()) as f32 * 30.0 + 8.0)).show(ui, |ui| {
                                        for folder in &rest_folders {
                                            bookmark_folder_menu(ui, &state.bookmarks, folder, &mut actions, &mut changes);
                                        }
                                        for index in &rest_items {
                                            bookmark_menu_item(ui, &state.bookmarks, *index, &mut actions, &mut changes);
                                        }
                                    });
                                });
                            });
                        }
                    });
                    apply_bookmark_changes(&mut state.bookmarks, changes, &mut state.notice);
                    drag
                });
                let line_y = bar.response.rect.bottom() - 0.5;
                root.painter_at(bar.response.rect).line_segment([egui::pos2(bar.response.rect.left(), line_y), egui::pos2(bar.response.rect.right(), line_y)], egui::Stroke::new(1.0, look.line));
                look::context_menu(&bar.inner, |ui| {
                    settings_changed |= toolbar_toggles(ui, &mut state.settings);
                });
                top = top.max(bar.response.rect.max.y);
            },
        }
    }

    let current_url = page.url.as_ref().map(|url| url.to_string());
    let url_changed = page.web && current_url.is_some() && current_url != state.seen_url;
    if page.web {
        state.seen_url = current_url;
    }
    if !state.editing || url_changed {
        state.location = if page.web {
            page.url.as_ref().map(browser::display_url).unwrap_or_default()
        } else if let Some(editor) = browser.active_editor() {
            editor.path.as_ref().map(|path| path.display().to_string()).unwrap_or_default()
        } else if let Some(internal) = browser.internal_active() {
            internal.address().to_string()
        } else if let Some(address) = browser.special_address() {
            address.to_string()
        } else if let Some(address) = browser.tool_address() {
            address
        } else {
            String::new()
        };
    }

    if state.find_open && active.is_some() && !editor_active {
        let mut close = false;
        let look = look::look(root);
        let frame = egui::Frame::new().fill(look.bar).inner_margin(egui::Margin { left: 10, right: 8, top: 6, bottom: 6 });
        let shown = Panel::bottom("find-in-page").frame(frame).show_separator_line(false).show(root, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
            ui.horizontal(|ui| {
                let field = look::field_pill(ui, &look, 300.0, 30.0, |ui, inner| {
                    let icon = egui::Rect::from_center_size(egui::pos2(inner.left() + 7.0, inner.center().y), egui::vec2(16.0, 16.0));
                    look::glyph(ui.painter(), icon, Glyph::Search, look.icon);
                    let count = match browser.find_result() {
                        Some((0, _)) if !state.find_text.is_empty() => Some(("No matches".to_string(), look.pal.danger)),
                        Some((current, total)) if total > 0 => Some((format!("{current} of {total}"), look.muted)),
                        _ => None,
                    };
                    let mut text_right = inner.right();
                    if let Some((text, color)) = count {
                        let galley = ui.painter().layout_no_wrap(text, egui::FontId::proportional(12.0), color);
                        ui.painter().galley(egui::pos2(inner.right() - galley.size().x, inner.center().y - galley.size().y / 2.0), galley.clone(), color);
                        text_right -= galley.size().x + 8.0;
                    }
                    let text_rect = egui::Rect::from_min_max(egui::pos2(icon.right() + 8.0, inner.center().y - 10.0), egui::pos2(text_right, inner.center().y + 10.0));
                    ui.put(
                        text_rect,
                        egui::TextEdit::singleline(&mut state.find_text)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::symmetric(0, 0))
                            .desired_width(text_rect.width())
                            .font(egui::FontId::proportional(13.5))
                            .hint_text(RichText::new("Find in page").color(look.faint)),
                    )
                });
                if state.find_focus {
                    field.request_focus();
                    state.find_focus = false;
                }
                if field.changed() {
                    actions.push(Action::Find(1));
                }
                if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                    let backwards = ui.input(|input| input.modifiers.shift);
                    actions.push(Action::Find(if backwards { -1 } else { 1 }));
                    field.request_focus();
                }
                ui.add_space(4.0);
                if IconButton::new(Glyph::ChevronUp).size(egui::vec2(30.0, 30.0)).show(ui, &look, "Previous match (Shift+F3)").clicked() {
                    actions.push(Action::Find(-1));
                }
                if IconButton::new(Glyph::ChevronDown).size(egui::vec2(30.0, 30.0)).show(ui, &look, "Next match (F3)").clicked() {
                    actions.push(Action::Find(1));
                }
                ui.add_space(6.0);
                if look::toggle_chip(ui, &look, &mut state.find_case, "Match case").changed() {
                    actions.push(Action::Find(1));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if IconButton::new(Glyph::Close).size(egui::vec2(30.0, 30.0)).show(ui, &look, "Close (Esc)").clicked() || ui.input(|input| input.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
            });
        });
        let line_y = shown.response.rect.top() + 0.5;
        root.painter_at(shown.response.rect).line_segment([egui::pos2(shown.response.rect.left(), line_y), egui::pos2(shown.response.rect.right(), line_y)], egui::Stroke::new(1.0, look.line));
        if close {
            state.find_open = false;
            actions.push(Action::EndFind);
        }
    }

    let generation = search::generation();
    if generation != state.results_seen {
        state.results_seen = generation;
        if search::with(|results| results.is_some()) {
            state.results_open = true;
        }
    }
    if state.results_open && search::with(|results| results.is_some()) {
        draw_results(root, browser, state, &mut actions);
    }
    draw_find_files(ctx, browser, state);

    if page.chromium && !state.page_fullscreen {
        let site = page.url.as_ref().and_then(crate::engine::site_of);
        let reason = site.as_ref().and_then(|site| browser.switched.borrow().get(site).cloned());
        if let (Some(site), Some(reason)) = (site, reason) {
            let look = look::look(root);
            let frame = egui::Frame::new().fill(look::mix(look.bar, egui::Color32::from_rgb(0xF9, 0x73, 0x16), if look.dark { 0.1 } else { 0.07 })).inner_margin(egui::Margin { left: 12, right: 8, top: 5, bottom: 5 });
            let shown = Panel::top("mimir-engine-notice").frame(frame).show_separator_line(false).show(root, |ui| {
                ui.horizontal(|ui| {
                    look::icon_badge(ui, &look, Glyph::Info, 24.0, false);
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Opened in Chromium because {reason}.")).size(13.0).color(look.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if look::secondary(ui, &look, "OK").clicked() {
                            actions.push(Action::DismissEngineNotice(site.clone()));
                        }
                        if look::quiet(ui, &look, "Use Servo for This Site").clicked() {
                            actions.push(Action::SwitchEngine(false));
                            actions.push(Action::DismissEngineNotice(site.clone()));
                        }
                    });
                });
            });
            let line_y = shown.response.rect.bottom() - 0.5;
            root.painter_at(shown.response.rect).line_segment([egui::pos2(shown.response.rect.left(), line_y), egui::pos2(shown.response.rect.right(), line_y)], egui::Stroke::new(1.0, look.line));
        }
    }

    if editor_active && !state.page_fullscreen {
        code_toolbar(root, browser, state, &mut actions, active_index, &mut settings_changed);
    }
    if editor_active && state.settings.folder_panel {
        let active_path = browser.active_editor().and_then(|editor| editor.path.clone());
        if let Some(workspace) = state.workspace.as_mut() {
            let mut requests = Vec::new();
            let mut close = false;
            Panel::left("mimir-workspace").resizable(true).default_size(240.0).min_size(150.0).show(root, |ui| {
                let (found, closing) = workspace.show(ui, active_path.as_deref());
                requests = found;
                close = closing;
                if let Some(error) = workspace.error.clone() {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
            for request in requests {
                match request {
                    crate::workspace::Request::Open(path) => actions.push(Action::OpenPath(path)),
                    crate::workspace::Request::FindIn(dir) => {
                        let mut find = find_files_state(browser, search::Query::default());
                        find.dir = dir.display().to_string();
                        state.find_files = Some(find);
                    },
                }
            }
            if close {
                state.workspace = None;
                state.settings.workspace.clear();
                settings_changed = true;
            }
        }
    }
    if let (Some(quick), Some(workspace)) = (state.quick_open.as_mut(), state.workspace.as_mut()) {
        let (chosen, close) = crate::workspace::quick_open(ctx, quick, workspace);
        if let Some(path) = chosen {
            actions.push(Action::OpenPath(path));
        }
        if close {
            state.quick_open = None;
        }
    }

    let devtools_target = browser.focused_web();
    let mut devtools_close = false;
    let mut devtools_sources = Vec::new();
    if browser.devtools_panel.borrow().is_some() && devtools_target.is_none() && browser.active_chromium().is_none() {
        if let Some(old) = browser.devtools_panel.borrow_mut().take() {
            old.close();
        }
    }
    if browser.devtools_panel.borrow().is_some() {
        if let Some(target) = devtools_target.as_ref() {
            let mut panel = browser.devtools_panel.borrow_mut();
            if panel.as_ref().is_some_and(|tools| tools.webview.id() != target.id()) {
                if let Some(old) = panel.take() {
                    old.close();
                }
                *panel = Some(crate::devtools::DevTools::new(target.clone()));
            }
            drop(panel);
            let console = browser.console_for(target);
            let requests = browser.requests_for(target);
            Panel::bottom("mimir-devtools").resizable(true).default_size(320.0).min_size(140.0).show(root, |ui| {
                ui.set_min_height(ui.available_height());
                let mut panel = browser.devtools_panel.borrow_mut();
                if let Some(tools) = panel.as_mut() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(truncate(&tools.label(), 90)).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if IconButton::new(Glyph::Close).size(egui::vec2(26.0, 24.0)).show(ui, &look::look(ui), "Close developer tools (F12)").clicked() {
                                devtools_close = true;
                            }
                        });
                    });
                    tools.show(ui, &console, &requests);
                    devtools_sources.extend(tools.open_requests.drain(..));
                }
            });
        }
    }
    if devtools_close {
        actions.push(Action::DevTools);
    }
    for (name, text, kind, at) in devtools_sources {
        let mut editor = crate::editor::Editor::from_text(browser.next_id(), text, kind, name);
        if let Some((row, column)) = at {
            editor.go_to(row.saturating_sub(1), column.saturating_sub(1), 0);
        }
        browser.open_editor(editor);
    }
    state.dock_rects.clear();
    state.dock_web_rects.clear();
    let dock_prefs = state.editor_prefs();
    for side in browser.dock_sides() {
        let label = browser.dock_label(side);
        let focused = state.dock_focus == Some(side);
        let id = egui::Id::unique(("mimir-dock", side as u8));
        let width = root.available_width();
        let panel = match side {
            browser::Side::Bottom => Panel::bottom(id).resizable(true).default_size(280.0).min_size(110.0),
            browser::Side::Right => Panel::right(id).resizable(true).default_size((width * 0.42).max(320.0)).min_size(240.0),
            browser::Side::Left => Panel::left(id).resizable(true).default_size((width * 0.42).max(320.0)).min_size(240.0),
        };
        let mut request = None;
        let mut web_rect = None;
        let mut header_drag = false;
        let shown = panel.show(root, |ui| {
            ui.set_min_size(ui.available_size());
            let header_rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 22.0)).shrink2(egui::vec2(12.0, 0.0)).intersect(egui::Rect::everything_below(ui.cursor().min.y + 10.0));
            let handle = ui
                .interact(header_rect, egui::Id::unique(("mimir-dock-handle", side as u8)), egui::Sense::drag())
                .on_hover_text("Drag to another side of the window, or onto the tab bar to make it a tab again");
            if handle.hovered() || handle.dragged() {
                ui.ctx().set_cursor_icon(if handle.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
            }
            if handle.drag_started() {
                header_drag = true;
            }
            let header = ui.horizontal(|ui| {
                let pane_look = look::look(ui);
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let small = egui::vec2(26.0, 24.0);
                    if IconButton::new(Glyph::Close).size(small).show(ui, &pane_look, "Close this pane").clicked() {
                        actions.push(Action::CloseDock(side));
                    }
                    if ui.small_button("To Tabs").on_hover_text("Move back into the tab bar").clicked() {
                        actions.push(Action::Undock(side));
                    }
                    if browser.dock_is_web(side) {
                        if IconButton::new(Glyph::Reload).size(small).show(ui, &pane_look, "Reload").clicked() {
                            actions.push(Action::DockNav(side, 0));
                        }
                        if IconButton::new(Glyph::Forward).size(small).show(ui, &pane_look, "Forward").clicked() {
                            actions.push(Action::DockNav(side, 1));
                        }
                        if IconButton::new(Glyph::Back).size(small).show(ui, &pane_look, "Back").clicked() {
                            actions.push(Action::DockNav(side, -1));
                        }
                    }
                    for other in [browser::Side::Left, browser::Side::Right, browser::Side::Bottom] {
                        if other != side && ui.small_button(other.name()).on_hover_text(format!("Move this pane to the {}", other.name().to_lowercase())).clicked() {
                            actions.push(Action::MoveDock(side, other));
                        }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let (grip, _) = ui.allocate_exact_size(egui::vec2(12.0, 18.0), egui::Sense::hover());
                        let dot = ui.visuals().weak_text_color();
                        for row in 0..3 {
                            for column in 0..2 {
                                ui.painter().circle_filled(grip.min + egui::vec2(3.5 + column as f32 * 4.5, 5.0 + row as f32 * 4.5), 1.1, dot);
                            }
                        }
                        ui.add(egui::Label::new(RichText::new(label.trim_start_matches("● ")).small().strong()).truncate());
                    });
                });
            });
            if focused {
                let rect = header.response.rect;
                ui.painter().line_segment([rect.left_top(), rect.right_top()], egui::Stroke::new(2.0, ui.visuals().selection.bg_fill));
            }
            if browser.dock_is_web(side) {
                let rect = ui.available_rect_before_wrap();
                ui.allocate_rect(rect, egui::Sense::hover());
                web_rect = Some(rect);
                if let Some(page) = browser.dock_chromium(side) {
                    let scale = browser.window.scale_factor() as f32;
                    let physical = rect.size() * ui.ctx().pixels_per_point();
                    page.resize((physical.x / scale).round() as i32, (physical.y / scale).round() as i32, scale);
                    match page.texture(ui.ctx()) {
                        Some(texture) => {
                            ui.painter().image(texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                        },
                        None => {
                            ui.painter().rect_filled(rect, 0.0, egui::Color32::WHITE);
                        },
                    }
                }
            } else if let Some(mut terminal) = browser.dock_terminal(side) {
                terminal.show(ui, dark);
            } else if let Some(mut editor) = browser.dock_editor(side) {
                editor.show(ui, &dock_prefs);
                request = editor.take_request();
            } else if let Some(mut files) = browser.dock_files(side) {
                files.show(ui);
            }
        });
        state.dock_rects.push((side, shown.response.rect));
        if header_drag {
            state.dragging = Some(Dragged::Dock(side));
        }
        if let Some(rect) = web_rect {
            state.dock_web_rects.push((side, rect));
        }
        match request {
            Some(crate::editor::Request::FindAllTabs(query)) => actions.push(Action::FindAllTabs(query)),
            Some(crate::editor::Request::FindInFiles(query)) => state.find_files = Some(find_files_state(browser, query)),
            None => {},
        }
    }

    if !editor_active {
        if let Some(split) = state.split.take() {
            if let Some(mut other) = browser.editor_by_id(split.other) {
                other.view.diff.clear();
            }
        }
    }
    let active_editor_id = browser.active_editor().map(|editor| editor.id);
    let side_prefs = state.editor_prefs();
    let mut close_split = false;
    if let (Some(split), Some(active_id)) = (state.split.as_mut(), active_editor_id) {
        let exists = browser.editor_by_id(split.other).is_some();
        if !exists || split.other == active_id {
            close_split = true;
        } else {
            if split.compare {
                let left = browser.active_editor().map(|editor| (editor.view.version, editor.text()));
                let right = browser.editor_by_id(split.other).map(|editor| (editor.view.version, editor.text()));
                if let (Some((left_version, left_text)), Some((right_version, right_text))) = (left, right) {
                    let stamp = (active_id, left_version, split.other, right_version);
                    if stamp != split.stamp {
                        let (a, b, anchors) = compare_texts(&left_text, &right_text);
                        split.stamp = stamp;
                        split.changes = anchors.len();
                        split.anchors = anchors;
                        if let Some(mut editor) = browser.active_editor() {
                            editor.view.diff = a;
                        }
                        if let Some(mut other) = browser.editor_by_id(split.other) {
                            other.view.diff = b;
                        }
                    }
                }
                let mut stop = false;
                let mut step = None;
                Panel::top("mimir-compare").show(root, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if split.changes == 0 { "The files are the same".to_string() } else { format!("{} difference{}", split.changes, if split.changes == 1 { "" } else { "s" }) }).small().strong());
                        if ui.small_button("Previous Difference").clicked() {
                            step = Some(false);
                        }
                        if ui.small_button("Next Difference").clicked() {
                            step = Some(true);
                        }
                        ui.label(RichText::new("Green: only on the right. Red: only on the left. Yellow: changed.").small().weak());
                        if ui.small_button("Stop Comparing").clicked() {
                            stop = true;
                        }
                    });
                });
                if let Some(forward) = step {
                    let line = browser.active_editor().map(|editor| editor.view.cursor.line).unwrap_or(0);
                    let target = if forward {
                        split.anchors.iter().find(|anchor| anchor.0 > line).or_else(|| split.anchors.first())
                    } else {
                        split.anchors.iter().rev().find(|anchor| anchor.0 < line).or_else(|| split.anchors.last())
                    }
                    .copied();
                    if let Some((left_line, right_line)) = target {
                        if let Some(mut editor) = browser.active_editor() {
                            editor.go_to(left_line, 0, 0);
                        }
                        if let Some(mut other) = browser.editor_by_id(split.other) {
                            other.go_to(right_line, 0, 0);
                            other.view.focus = false;
                        }
                    }
                }
                if stop {
                    close_split = true;
                }
            }
            let prefs = &side_prefs;
            let width = root.available_width() * 0.5;
            Panel::right("mimir-side-view").resizable(true).default_size(width).min_size(200.0).show(root, |ui| {
                if let Some(mut other) = browser.editor_by_id(split.other) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(other.title()).small().strong());
                        if let Some(path) = other.path.as_ref() {
                            ui.label(RichText::new(path.display().to_string()).small().weak());
                        }
                    });
                    other.show(ui, prefs);
                }
            });
        }
    }
    if close_split {
        if let Some(split) = state.split.take() {
            if let Some(mut other) = browser.editor_by_id(split.other) {
                other.view.diff.clear();
            }
        }
        if let Some(mut editor) = browser.active_editor() {
            editor.view.diff.clear();
        }
    }

    let mut page_visible = false;
    if editor_active {
        egui::CentralPanel::default().show(root, |ui| {
            let prefs = state.editor_prefs();
            if let Some(mut editor) = browser.active_editor() {
                editor.show(ui, &prefs);
                match editor.take_request() {
                    Some(crate::editor::Request::FindAllTabs(query)) => actions.push(Action::FindAllTabs(query)),
                    Some(crate::editor::Request::FindInFiles(query)) => {
                        let dir = editor.path.as_ref().and_then(|path| path.parent()).map(|dir| dir.display().to_string());
                        let mut find = FindFiles {
                            query,
                            dir: String::new(),
                            filters: "*.*".into(),
                            subfolders: true,
                            hidden: false,
                            error: None,
                        };
                        find.dir = dir.or_else(|| state.find_files.as_ref().map(|old| old.dir.clone())).unwrap_or_else(home_dir);
                        state.find_files = Some(find);
                    },
                    None => {},
                }
            }
            if state.settings.autosave > 0 && browser.dirty_editors() > 0 {
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
        });
    } else if browser.active_terminal().is_some() {
        egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.global_style()).inner_margin(0)).show(root, |ui| {
            if let Some(mut terminal) = browser.active_terminal() {
                terminal.show(ui, dark);
            }
        });
    } else if browser.active_desktop().is_some() {
        egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.global_style()).inner_margin(0)).show(root, |ui| {
            if let Some(mut desktop) = browser.active_desktop() {
                desktop.show(ui);
            }
        });
    } else if browser.active_files().is_some() {
        egui::CentralPanel::default().show(root, |ui| {
            if let Some(mut files) = browser.active_files() {
                files.show(ui);
            }
        });
    } else if browser.downloads_active() {
        state.downloads_open = false;
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
            crate::pages::downloads_page(ui);
        });
    } else if let Some(internal) = browser.internal_active() {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| match internal {
            browser::Internal::History => crate::pages::history_page(ui, state, &mut actions),
            browser::Internal::Bookmarks => crate::pages::bookmarks_page(ui, state, &mut actions),
            browser::Internal::Shortcuts => crate::pages::shortcuts_page(ui, state),
        });
    } else if browser.settings_active() {
        let current = state.last_page.clone();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
            settings_changed |= crate::settingsui::page(ui, &mut state.settings, current, browser);
        });
    } else if browser.active_crashed() {
        egui::CentralPanel::default().show(root, |ui| {
            let look = look::look(ui);
            ui.vertical_centered(|ui| {
                ui.add_space(110.0);
                let (badge, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), egui::Sense::hover());
                ui.painter().rect_filled(badge, 18.0, look::mix(look.pal.card, look.pal.danger, 0.14));
                look::glyph(ui.painter(), badge.shrink(16.0), Glyph::Warning, look.pal.danger);
                ui.add_space(14.0);
                ui.label(RichText::new("This page stopped working").font(look::bold(22.0)).color(look.text));
                ui.add_space(2.0);
                ui.label(RichText::new("Servo ran into a problem drawing it.").size(14.0).color(look.muted));
                ui.add_space(18.0);
                if look::primary(ui, &look, "Reload the page").clicked() {
                    actions.push(Action::Recover);
                }
            });
        });
    } else if crate::pages::new_tab_showing(browser) {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
            crate::pages::new_tab_page(ui, state, &mut actions);
        });
    } else {
        page_visible = true;
    }

    settings_changed |= crate::pages::draw_dialogs(ctx, browser, state, &mut actions);
    if settings_changed {
        if let Err(error) = state.settings.save() {
            state.notice = Some(format!("Could not save settings: {error}"));
        }
    }

    draw_controls(ctx, browser, top, state.page_origin.map(|origin| origin.x).unwrap_or(0.0));
    handle_drag(ctx, browser, state, &mut actions, &infos, top);
    if let Some((outcome, manual)) = crate::update::take() {
        let show = match &outcome {
            crate::update::Outcome::Available(release) => manual || release.version != state.settings.skip_version,
            _ => manual,
        };
        if show {
            state.update_bubble = Some(outcome);
        }
    }
    update_bubble(ctx, state, &mut actions, &mut settings_changed);
    if settings_changed {
        let _ = state.settings.save();
    }
    draw_autofill(ctx, browser, top, state, page_visible);
    draw_page_menu(ctx, browser, top, state, &mut actions, active_index);
    match download_anchor {
        Some(anchor) if state.downloads_open => draw_downloads_popup(ctx, state, &mut actions, anchor),
        _ => {},
    }

    if let Some(at) = state.autoscroll_at {
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("mimir-autoscroll")));
        let at = egui::pos2(at.x / ctx.pixels_per_point(), at.y / ctx.pixels_per_point());
        painter.circle(at, 14.0, egui::Color32::from_white_alpha(230), egui::Stroke::new(1.0, egui::Color32::from_gray(90)));
        let color = egui::Color32::from_gray(60);
        painter.add(egui::Shape::convex_polygon(vec![egui::pos2(at.x, at.y - 10.0), egui::pos2(at.x - 5.0, at.y - 4.0), egui::pos2(at.x + 5.0, at.y - 4.0)], color, egui::Stroke::NONE));
        painter.add(egui::Shape::convex_polygon(vec![egui::pos2(at.x, at.y + 10.0), egui::pos2(at.x + 5.0, at.y + 4.0), egui::pos2(at.x - 5.0, at.y + 4.0)], color, egui::Stroke::NONE));
        painter.circle_filled(at, 2.0, color);
    }

    if state.drop_hover {
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("mimir-drop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(90));
                let inner = rect.shrink(40.0);
                painter.rect_stroke(inner, 12.0, egui::Stroke::new(2.5, egui::Color32::WHITE), egui::StrokeKind::Inside);
                painter.text(
                    inner.center(),
                    egui::Align2::CENTER_CENTER,
                    "Drop to open in a new tab",
                    egui::FontId::proportional(26.0),
                    egui::Color32::WHITE,
                );
            });
    }

    let look = look::look(root);
    if let Some(site) = browser.location_prompt() {
        egui::Area::new(egui::Id::unique("mimir-location-prompt"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top + 12.0))
            .show(ctx, |ui| {
                look::card_frame(&look).show(ui, |ui| {
                    ui.set_width(420.0);
                    ui.horizontal(|ui| {
                        look::icon_badge(ui, &look, Glyph::Pin, 38.0, false);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.label(RichText::new(format!("{site} wants to know your location")).font(look::bold(15.0)).color(look.text));
                            ui.label(RichText::new("Mimir remembers your answer for this site. You can change it in Settings, General.").size(12.5).color(look.muted));
                        });
                    });
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if look::primary(ui, &look, "Allow").clicked() {
                            browser.answer_location(true);
                        }
                        if look::secondary(ui, &look, "Block").clicked() {
                            browser.answer_location(false);
                        }
                    });
                });
            });
    }

    if let Some(prompt) = crate::extensions::permission_prompt() {
        egui::Area::new(egui::Id::unique("mimir-extension-permissions"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top + 12.0))
            .show(ctx, |ui| {
                look::card_frame(&look).show(ui, |ui| {
                    ui.set_width(440.0);
                    ui.horizontal(|ui| {
                        look::icon_badge(ui, &look, Glyph::Puzzle, 38.0, false);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.label(RichText::new(format!("{} wants more permissions", prompt.name)).font(look::bold(15.0)).color(look.text));
                            ui.label(RichText::new("It is asking to:").size(12.5).color(look.muted));
                        });
                    });
                    ui.add_space(8.0);
                    egui::Frame::new().fill(look.pal.tile).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 4.0;
                        let mut seen = Vec::new();
                        for item in &prompt.items {
                            let text = crate::extensions::describe_permission(item);
                            if !seen.contains(&text) {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("•").color(look.pal.accent_ink));
                                    ui.label(RichText::new(&text).size(13.0).color(look.text));
                                });
                                seen.push(text);
                            }
                        }
                    });
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if look::primary(ui, &look, "Allow").clicked() {
                            crate::extensions::answer_permissions(prompt.id, true);
                        }
                        if look::secondary(ui, &look, "Deny").clicked() {
                            crate::extensions::answer_permissions(prompt.id, false);
                        }
                    });
                });
            });
    }

    if let Some(notice) = state.notice.clone() {
        let since = match &state.notice_since {
            Some((text, when)) if *text == notice => *when,
            _ => {
                let now = std::time::Instant::now();
                state.notice_since = Some((notice.clone(), now));
                now
            },
        };
        let mut open = true;
        let shown = egui::Area::new(egui::Id::unique("mimir-notice"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top + 14.0))
            .show(ctx, |ui| {
                look::card_frame(&look).inner_margin(egui::Margin { left: 14, right: 8, top: 10, bottom: 10 }).show(ui, |ui| {
                    ui.set_max_width(520.0);
                    ui.horizontal(|ui| {
                        let warn = notice.starts_with("Could not") || notice.contains("failed") || notice.contains("error");
                        look::icon_badge(ui, &look, if warn { Glyph::Warning } else { Glyph::Bell }, 30.0, warn);
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(&notice).size(13.5).color(look.text)).wrap());
                        ui.add_space(4.0);
                        if IconButton::new(Glyph::Close).size(egui::vec2(28.0, 28.0)).show(ui, &look, "Dismiss").clicked() {
                            open = false;
                        }
                    });
                });
            });
        let outside = ctx.input(|input| input.pointer.any_pressed() && input.pointer.interact_pos().is_some_and(|pos| !shown.response.rect.contains(pos)));
        let left = std::time::Duration::from_secs(15).saturating_sub(since.elapsed());
        if !open || outside || left.is_zero() {
            state.notice = None;
            state.notice_since = None;
        } else {
            ctx.request_repaint_after(left);
        }
    }

    if let Some(confirm) = &state.confirm {
        let body = match confirm {
            Confirm::CloseTab(index) => {
                let name = infos.get(*index).map(|info| info.label.trim_start_matches("● ").to_string()).unwrap_or_default();
                format!("Save changes to {name} before closing?")
            },
            Confirm::Quit => {
                let count = browser.dirty_editors();
                let running = downloads::running();
                let mut parts = Vec::new();
                if count > 0 && !state.settings.remember_files {
                    parts.push(format!("{count} file{} unsaved.", if count == 1 { " is" } else { "s are" }));
                }
                if running > 0 {
                    parts.push(format!("{running} download{} still running and will be stopped.", if running == 1 { " is" } else { "s are" }));
                }
                format!("{} Quit anyway?", parts.join(" "))
            },
        };
        let closing_tab = matches!(confirm, Confirm::CloseTab(_));
        let title = if matches!(confirm, Confirm::Quit) { "Quit Mimir?" } else { "Unsaved changes" };
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("mimir-confirm"))
            .frame(look::card_frame(&look).inner_margin(egui::Margin::same(22)))
            .backdrop_color(egui::Color32::from_black_alpha(if look.dark { 120 } else { 70 }))
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.horizontal(|ui| {
                    look::icon_badge(ui, &look, Glyph::Warning, 40.0, false);
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.label(RichText::new(title).font(look::bold(17.0)).color(look.text));
                        ui.add(egui::Label::new(RichText::new(&body).size(13.5).color(look.muted)).wrap());
                    });
                });
                ui.add_space(18.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if closing_tab {
                        if look::primary(ui, &look, "Save").clicked() {
                            choice = Some(0);
                        }
                        if look::secondary(ui, &look, "Don't Save").clicked() {
                            choice = Some(1);
                        }
                    } else if look::primary(ui, &look, "Quit Without Saving").clicked() {
                        choice = Some(1);
                    }
                    if look::secondary(ui, &look, "Cancel").clicked() {
                        choice = Some(2);
                    }
                });
            });
        if choice.is_none() && modal.should_close() {
            choice = Some(2);
        }
        if let Some(choice) = choice {
            match (state.confirm.take(), choice) {
                (Some(Confirm::CloseTab(index)), 0) => actions.push(Action::SaveAndClose(index)),
                (Some(Confirm::CloseTab(index)), 1) => actions.push(Action::CloseTab(index)),
                (Some(Confirm::Quit), 1) => actions.push(Action::Quit),
                _ => {},
            }
        }
    }

    if state.about_open {
        let icon = mimir_icon(ctx, &mut state.about_icon);
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("mimir-about"))
            .frame(look::card_frame(&look).inner_margin(egui::Margin { left: 28, right: 28, top: 26, bottom: 22 }))
            .backdrop_color(egui::Color32::from_black_alpha(if look.dark { 120 } else { 70 }))
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.add(egui::Image::new((icon, egui::vec2(104.0, 104.0))));
                    ui.add_space(4.0);
                    ui.label(RichText::new("Mimir").font(look::bold(24.0)).color(look.text));
                    let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
                    let galley = ui.painter().layout_no_wrap(version.clone(), look::bold(12.0), look.pal.badge_text);
                    let (rect, _) = ui.allocate_exact_size(galley.size() + egui::vec2(20.0, 8.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 12.0, look.pal.badge);
                    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, look.pal.badge_text);
                    ui.add_space(8.0);
                    ui.label(RichText::new("A plain, fast web browser with a code editor, terminal and file transfer built in.").size(14.0).color(look.text));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "In Norse myth, Odin gave up an eye to drink from Mimir's well of wisdom. \
                             A browser is your well of knowledge.",
                        )
                        .size(13.0)
                        .italics()
                        .color(look.muted),
                    );
                });
                ui.add_space(14.0);
                egui::Frame::new().fill(look.pal.tile).corner_radius(10).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(RichText::new("Web pages are drawn by Servo, with Chromium for sites that need it.").size(12.5).color(look.muted));
                    ui.label(RichText::new("Open source under the Mozilla Public License 2.0.").size(12.5).color(look.muted));
                });
                ui.add_space(14.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if look::primary(ui, &look, "Close").clicked() {
                        close = true;
                    }
                });
            });
        if close || modal.should_close() {
            state.about_open = false;
        }
    }

    Frame { actions, top, page_visible }
}
