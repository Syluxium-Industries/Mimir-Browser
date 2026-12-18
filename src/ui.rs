// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::{Button, Context, Key, KeyboardShortcut, Modifiers, Panel};

use crate::browser::Browser;

pub enum Action {
    NewTab,
    CloseTab(usize),
    Activate(usize),
    Back,
    Forward,
    Reload,
    Go(String),
    PageShortcut(&'static str),
    FullScreen,
    Quit,
}

#[derive(Default)]
pub struct UiState {
    pub location: String,
    pub editing: bool,
    pub focus_location: bool,
    pub about_open: bool,
}

pub struct Frame {
    pub actions: Vec<Action>,
    pub top: f32,
}

const LOCATION_ID: &str = "mimir-location";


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

fn later(ui: &mut egui::Ui, label: &str, keys: &str) {
    ui.add_enabled(false, Button::new(label).shortcut_text(keys))
        .on_disabled_hover_text("Not built yet");
}

#[derive(Clone, Copy)]
enum Icon {
    Back,
    Forward,
    Reload,
    Stop,
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, enabled: bool, hint: &str) -> bool {
    let size = egui::vec2(28.0, 26.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_text(hint);
    let visuals = if enabled { ui.style().interact(&response) } else { &ui.style().visuals.widgets.noninteractive };
    if enabled && (response.hovered() || response.is_pointer_button_down_on()) {
        ui.painter().rect_filled(rect, 5.0, visuals.weak_bg_fill);
    }
    let color = if enabled { visuals.fg_stroke.color } else { ui.style().visuals.weak_text_color() };
    let stroke = egui::Stroke::new(1.8, color);
    let c = rect.center();
    let painter = ui.painter();
    match icon {
        Icon::Back => {
            painter.line_segment([c + egui::vec2(3.0, -6.0), c + egui::vec2(-3.0, 0.0)], stroke);
            painter.line_segment([c + egui::vec2(-3.0, 0.0), c + egui::vec2(3.0, 6.0)], stroke);
        },
        Icon::Forward => {
            painter.line_segment([c + egui::vec2(-3.0, -6.0), c + egui::vec2(3.0, 0.0)], stroke);
            painter.line_segment([c + egui::vec2(3.0, 0.0), c + egui::vec2(-3.0, 6.0)], stroke);
        },
        Icon::Reload => {
            let radius = 6.0;
            let points: Vec<egui::Pos2> = (0..=20)
                .map(|i| {
                    let angle = -0.6 + (i as f32 / 20.0) * 5.0;
                    c + egui::vec2(angle.cos() * radius, angle.sin() * radius)
                })
                .collect();
            let tip = points[0];
            painter.add(egui::Shape::line(points, stroke));
            painter.line_segment([tip, tip + egui::vec2(-4.0, -1.0)], stroke);
            painter.line_segment([tip, tip + egui::vec2(1.0, -4.5)], stroke);
        },
        Icon::Stop => {
            painter.line_segment([c + egui::vec2(-5.0, -5.0), c + egui::vec2(5.0, 5.0)], stroke);
            painter.line_segment([c + egui::vec2(5.0, -5.0), c + egui::vec2(-5.0, 5.0)], stroke);
        },
    }
    enabled && response.clicked()
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut cut: String = text.chars().take(max - 1).collect();
        cut.push('…');
        cut
    }
}

pub fn draw(root: &mut egui::Ui, browser: &Browser, state: &mut UiState) -> Frame {
    let ctx = &root.ctx().clone();
    let mut actions = Vec::new();
    let active = browser.active();

    if shortcut(ctx, Modifiers::COMMAND, Key::T) {
        actions.push(Action::NewTab);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::W) {
        actions.push(Action::CloseTab(browser.active_index()));
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::Q) {
        actions.push(Action::Quit);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::L) || shortcut(ctx, Modifiers::ALT, Key::D) {
        state.focus_location = true;
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::R) || shortcut(ctx, Modifiers::NONE, Key::F5) {
        actions.push(Action::Reload);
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

    let mut top = 0.0;

    let menu = Panel::top("menu").show(root, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if item(ui, "New Tab", "Ctrl+T") {
                    actions.push(Action::NewTab);
                }
                later(ui, "New Window", "Ctrl+N");
                later(ui, "New Private Window", "Ctrl+Shift+P");
                ui.separator();
                later(ui, "Open File...", "Ctrl+O");
                later(ui, "Save Page As...", "Ctrl+S");
                later(ui, "Print...", "Ctrl+P");
                ui.separator();
                if item(ui, "Close Tab", "Ctrl+W") {
                    actions.push(Action::CloseTab(browser.active_index()));
                }
                if item(ui, "Exit", "Ctrl+Q") {
                    actions.push(Action::Quit);
                }
            });
            ui.menu_button("Edit", |ui| {
                if item(ui, "Undo", "Ctrl+Z") {
                    actions.push(Action::PageShortcut("z"));
                }
                if item(ui, "Redo", "Ctrl+Y") {
                    actions.push(Action::PageShortcut("y"));
                }
                ui.separator();
                if item(ui, "Cut", "Ctrl+X") {
                    actions.push(Action::PageShortcut("x"));
                }
                if item(ui, "Copy", "Ctrl+C") {
                    actions.push(Action::PageShortcut("c"));
                }
                if item(ui, "Paste", "Ctrl+V") {
                    actions.push(Action::PageShortcut("v"));
                }
                if item(ui, "Select All", "Ctrl+A") {
                    actions.push(Action::PageShortcut("a"));
                }
                ui.separator();
                later(ui, "Find in Page...", "Ctrl+F");
                later(ui, "Settings", "");
            });
            ui.menu_button("View", |ui| {
                if item(ui, "Reload", "Ctrl+R") {
                    actions.push(Action::Reload);
                }
                later(ui, "Stop", "Esc");
                ui.separator();
                later(ui, "Zoom In", "Ctrl++");
                later(ui, "Zoom Out", "Ctrl+-");
                later(ui, "Actual Size", "Ctrl+0");
                ui.separator();
                if item(ui, "Full Screen", "F11") {
                    actions.push(Action::FullScreen);
                }
                later(ui, "Page Source", "Ctrl+U");
            });
            ui.menu_button("History", |ui| {
                let can_back = active.as_ref().is_some_and(|webview| webview.can_go_back());
                let can_forward = active.as_ref().is_some_and(|webview| webview.can_go_forward());
                if ui.add_enabled(can_back, Button::new("Back").shortcut_text("Alt+Left")).clicked() {
                    actions.push(Action::Back);
                    ui.close();
                }
                if ui
                    .add_enabled(can_forward, Button::new("Forward").shortcut_text("Alt+Right"))
                    .clicked()
                {
                    actions.push(Action::Forward);
                    ui.close();
                }
                ui.separator();
                later(ui, "Reopen Closed Tab", "Ctrl+Shift+T");
                later(ui, "Show All History", "Ctrl+H");
                later(ui, "Clear Recent History...", "Ctrl+Shift+Del");
            });
            ui.menu_button("Bookmarks", |ui| {
                later(ui, "Bookmark This Page", "Ctrl+D");
                later(ui, "Bookmark All Tabs...", "Ctrl+Shift+D");
                ui.separator();
                later(ui, "Manage Bookmarks", "Ctrl+Shift+O");
            });
            ui.menu_button("Tools", |ui| {
                later(ui, "Downloads", "Ctrl+J");
                ui.menu_button("Site Engine", |ui| {
                    ui.add_enabled(false, Button::new("✔ Servo (default)"));
                    later(ui, "Chromium for this site", "");
                });
                later(ui, "Clear Cookies for This Site", "");
                ui.separator();
                later(ui, "Developer Tools", "F12");
            });
            ui.menu_button("Help", |ui| {
                later(ui, "Keyboard Shortcuts", "");
                if item(ui, "About Mimir", "") {
                    state.about_open = true;
                }
            });
        });
    });
    top = f32::max(top, menu.response.rect.max.y);

    let tabs = Panel::top("tabs").show(root, |ui| {
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                for (index, webview) in browser.tabs().iter().enumerate() {
                    let label = Browser::tab_label(webview);
                    let selected = index == browser.active_index();
                    let text = if Browser::is_loading(webview) {
                        format!("Loading… {}", truncate(&label, 18))
                    } else {
                        truncate(&label, 26)
                    };
                    let tab = ui.add(Button::selectable(selected, text).min_size(egui::vec2(180.0, 26.0)));
                    if tab.clicked() {
                        actions.push(Action::Activate(index));
                    }
                    if tab.middle_clicked() {
                        actions.push(Action::CloseTab(index));
                    }
                    tab.on_hover_text(&label);
                    if ui.small_button("×").on_hover_text("Close tab").clicked() {
                        actions.push(Action::CloseTab(index));
                    }
                    ui.add_space(6.0);
                }
                if ui.button("+").on_hover_text("New tab (Ctrl+T)").clicked() {
                    actions.push(Action::NewTab);
                }
            });
        });
    });
    top = f32::max(top, tabs.response.rect.max.y);

    let location_id = egui::Id::unique(LOCATION_ID);
    let toolbar = Panel::top("toolbar").show(root, |ui| {
        ui.horizontal(|ui| {
            let can_back = active.as_ref().is_some_and(|webview| webview.can_go_back());
            let can_forward = active.as_ref().is_some_and(|webview| webview.can_go_forward());
            if icon_button(ui, Icon::Back, can_back, "Back (Alt+Left)") {
                actions.push(Action::Back);
            }
            if icon_button(ui, Icon::Forward, can_forward, "Forward (Alt+Right)") {
                actions.push(Action::Forward);
            }
            let loading = active.as_ref().is_some_and(Browser::is_loading);
            if loading {
                if icon_button(ui, Icon::Stop, false, "Stop (not built yet)") {}
            } else if icon_button(ui, Icon::Reload, active.is_some(), "Reload (Ctrl+R)") {
                actions.push(Action::Reload);
            }
            let field = ui.add_sized(
                [ui.available_width(), 26.0],
                egui::TextEdit::singleline(&mut state.location)
                    .id(location_id)
                    .hint_text("Search or enter address"),
            );
            if state.focus_location {
                field.request_focus();
                state.focus_location = false;
            }
            state.editing = field.has_focus();
            if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                actions.push(Action::Go(state.location.clone()));
            }
        });
    });
    top = f32::max(top, toolbar.response.rect.max.y);

    if !state.editing {
        state.location = active
            .as_ref()
            .and_then(|webview| webview.url())
            .map(|url| if url.as_str() == "about:blank" { String::new() } else { url.to_string() })
            .unwrap_or_default();
    }

    egui::Window::new("About Mimir")
        .open(&mut state.about_open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.heading(format!("Mimir {}", env!("CARGO_PKG_VERSION")));
            ui.label("A plain, fast web browser.");
            ui.add_space(8.0);
            ui.label(
                "In Norse myth, Odin gave up an eye to drink from Mimir's well of wisdom. \
                 A browser is your well of knowledge.",
            );
            ui.add_space(8.0);
            ui.label("Web pages are drawn by Servo.");
            ui.label("Open source under the Mozilla Public License 2.0.");
        });

    Frame { actions, top }
}
