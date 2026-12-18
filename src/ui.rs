// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::{Button, Context, Key, KeyboardShortcut, Modifiers, Panel, RichText};

use crate::browser::{self, Browser};

pub enum Action {
    NewTab,
    NewEditor,
    OpenFile,
    CloseTab(usize),
    Save(usize),
    SaveAs(usize),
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
    pub confirm: Option<Confirm>,
    pub notice: Option<String>,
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

fn later(ui: &mut egui::Ui, label: &str, keys: &str) {
    ui.add_enabled(false, Button::new(label).shortcut_text(keys))
        .on_disabled_hover_text("Not built yet");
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

fn key_event(key: Key, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, enabled: bool, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 26.0), egui::Sense::click());
    let response = response.on_hover_text(hint);
    if enabled && (response.hovered() || response.is_pointer_button_down_on()) {
        ui.painter().rect_filled(rect, 5.0, ui.style().visuals.widgets.hovered.weak_bg_fill);
    }
    let color = if enabled { ui.style().visuals.text_color() } else { ui.style().visuals.weak_text_color() };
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
            let points: Vec<egui::Pos2> = (0..=20)
                .map(|i| {
                    let angle = -0.6 + (i as f32 / 20.0) * 5.0;
                    c + egui::vec2(angle.cos() * 6.0, angle.sin() * 6.0)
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

enum TabClick {
    None,
    Select,
    Close,
}

fn tab_widget(ui: &mut egui::Ui, label: &str, loading: bool, selected: bool) -> TabClick {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(200.0, 30.0), egui::Sense::click());
    let close_rect = egui::Rect::from_center_size(rect.right_center() - egui::vec2(16.0, 0.0), egui::vec2(20.0, 20.0));
    let over_close = ui.input(|input| input.pointer.hover_pos()).is_some_and(|pos| close_rect.contains(pos));
    let visuals = ui.style().visuals.clone();
    let fill = if selected {
        visuals.extreme_bg_color
    } else if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        visuals.widgets.inactive.weak_bg_fill
    };
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 }, fill);
    if selected {
        painter.line_segment(
            [rect.left_top() + egui::vec2(6.0, 0.5), rect.right_top() + egui::vec2(-6.0, 0.5)],
            egui::Stroke::new(2.0, visuals.selection.bg_fill),
        );
    }
    let text = if loading { format!("Loading… {}", truncate(label, 15)) } else { truncate(label, 23) };
    let text_color = if selected { visuals.strong_text_color() } else { visuals.text_color() };
    painter.text(
        rect.left_center() + egui::vec2(12.0, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(13.0),
        text_color,
    );
    if over_close {
        painter.rect_filled(close_rect, 4.0, visuals.widgets.hovered.bg_fill);
    }
    let cross = egui::Stroke::new(1.4, if over_close { visuals.strong_text_color() } else { visuals.weak_text_color() });
    let c = close_rect.center();
    painter.line_segment([c + egui::vec2(-4.0, -4.0), c + egui::vec2(4.0, 4.0)], cross);
    painter.line_segment([c + egui::vec2(4.0, -4.0), c + egui::vec2(-4.0, 4.0)], cross);
    let response = response.on_hover_text(label);
    if response.middle_clicked() || (response.clicked() && over_close) {
        TabClick::Close
    } else if response.clicked() {
        TabClick::Select
    } else {
        TabClick::None
    }
}

fn request_close(browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>, index: usize) {
    if browser.editor_at(index).is_some_and(|editor| editor.dirty) {
        state.confirm = Some(Confirm::CloseTab(index));
    } else {
        actions.push(Action::CloseTab(index));
    }
}

fn request_quit(browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>) {
    if browser.dirty_editors() > 0 {
        state.confirm = Some(Confirm::Quit);
    } else {
        actions.push(Action::Quit);
    }
}

pub fn draw(root: &mut egui::Ui, browser: &Browser, state: &mut UiState) -> Frame {
    let ctx = &root.ctx().clone();
    let mut actions = Vec::new();
    let active = browser.active();
    let active_index = browser.active_index();
    let editor_active = browser.active_editor().is_some();
    let (editor_has_path, editor_is_html) = browser
        .active_editor()
        .map(|editor| (editor.path.is_some(), editor.is_html()))
        .unwrap_or((false, false));
    let can_back = active.as_ref().is_some_and(|webview| webview.can_go_back());
    let can_forward = active.as_ref().is_some_and(|webview| webview.can_go_forward());

    if shortcut(ctx, Modifiers::COMMAND, Key::T) {
        actions.push(Action::NewTab);
    }
    if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::N) {
        actions.push(Action::NewEditor);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::O) {
        actions.push(Action::OpenFile);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::W) {
        request_close(browser, state, &mut actions, active_index);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::Q) {
        request_quit(browser, state, &mut actions);
    }
    if shortcut(ctx, Modifiers::COMMAND, Key::L) || shortcut(ctx, Modifiers::ALT, Key::D) {
        state.focus_location = true;
    }
    if !editor_active && (shortcut(ctx, Modifiers::COMMAND, Key::R) || shortcut(ctx, Modifiers::NONE, Key::F5)) {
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
    if shortcut(ctx, Modifiers::COMMAND, Key::Num9) {
        actions.push(Action::Activate(browser.count().saturating_sub(1)));
    }
    if editor_active {
        if shortcut(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            actions.push(Action::SaveAs(active_index));
        }
        let save = browser.active_editor().is_some_and(|mut editor| editor.shortcuts(ctx));
        if save {
            actions.push(Action::Save(active_index));
        }
    }

    let mut top: f32 = 0.0;

    let menu = Panel::top("menu").show(root, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if item(ui, "New Tab", "Ctrl+T") {
                    actions.push(Action::NewTab);
                }
                if item(ui, "New Text File", "Ctrl+Shift+N") {
                    actions.push(Action::NewEditor);
                }
                later(ui, "New Window", "Ctrl+N");
                later(ui, "New Private Window", "Ctrl+Shift+P");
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
                } else {
                    later(ui, "Save Page As...", "Ctrl+S");
                }
                later(ui, "Print...", "Ctrl+P");
                ui.separator();
                if item(ui, "Close Tab", "Ctrl+W") {
                    request_close(browser, state, &mut actions, active_index);
                }
                if item(ui, "Exit", "Ctrl+Q") {
                    request_quit(browser, state, &mut actions);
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
                            match key {
                                Key::X => ctx.input_mut(|input| input.events.push(egui::Event::Cut)),
                                Key::C => ctx.input_mut(|input| input.events.push(egui::Event::Copy)),
                                Key::V => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
                                other => ctx.input_mut(|input| input.events.push(key_event(other, Modifiers::COMMAND))),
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
                        ctx.input_mut(|input| input.events.push(key_event(Key::G, Modifiers::COMMAND)));
                    }
                } else {
                    later(ui, "Find in Page...", "Ctrl+F");
                }
                later(ui, "Settings", "");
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
                } else {
                    if item(ui, "Reload", "Ctrl+R") {
                        actions.push(Action::Reload);
                    }
                    later(ui, "Stop", "Esc");
                }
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
                if item_if(ui, can_back, "Back", "Alt+Left") {
                    actions.push(Action::Back);
                }
                if item_if(ui, can_forward, "Forward", "Alt+Right") {
                    actions.push(Action::Forward);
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
    top = top.max(menu.response.rect.max.y);

    let infos = browser.infos();
    let tabs = Panel::top("tabs").show(root, |ui| {
        ui.add_space(4.0);
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (index, info) in infos.iter().enumerate() {
                    match tab_widget(ui, &info.label, info.loading, index == active_index) {
                        TabClick::Select => actions.push(Action::Activate(index)),
                        TabClick::Close => request_close(browser, state, &mut actions, index),
                        TabClick::None => {},
                    }
                }
                ui.add_space(4.0);
                if ui.add(Button::new("+").min_size(egui::vec2(28.0, 26.0))).on_hover_text("New tab (Ctrl+T)").clicked() {
                    actions.push(Action::NewTab);
                }
            });
        });
    });
    top = top.max(tabs.response.rect.max.y);

    let location_id = egui::Id::unique("mimir-location");
    let toolbar = Panel::top("toolbar").show(root, |ui| {
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Back, can_back, "Back (Alt+Left)") {
                actions.push(Action::Back);
            }
            if icon_button(ui, Icon::Forward, can_forward, "Forward (Alt+Right)") {
                actions.push(Action::Forward);
            }
            let loading = active.as_ref().is_some_and(browser::is_loading);
            if loading {
                icon_button(ui, Icon::Stop, false, "Stop (not built yet)");
            } else if icon_button(ui, Icon::Reload, active.is_some(), "Reload (Ctrl+R)") {
                actions.push(Action::Reload);
            }
            let field = ui.add_sized(
                [ui.available_width(), 26.0],
                egui::TextEdit::singleline(&mut state.location)
                    .id(location_id)
                    .hint_text("Search with DuckDuckGo or enter address"),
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
    top = top.max(toolbar.response.rect.max.y);

    if !state.editing {
        state.location = if let Some(webview) = active.as_ref() {
            webview.url().map(|url| browser::display_url(&url)).unwrap_or_default()
        } else if let Some(editor) = browser.active_editor() {
            editor.path.as_ref().map(|path| path.display().to_string()).unwrap_or_default()
        } else {
            String::new()
        };
    }

    let mut page_visible = false;
    if editor_active {
        egui::CentralPanel::default().show(root, |ui| {
            if let Some(mut editor) = browser.active_editor() {
                editor.show(ui);
            }
        });
    } else if browser.active_crashed() {
        egui::CentralPanel::default().show(root, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(120.0);
                ui.heading("This page stopped working");
                ui.label("Servo ran into a problem drawing it.");
                ui.add_space(12.0);
                if ui.button("Reload the page").clicked() {
                    actions.push(Action::Recover);
                }
            });
        });
    } else {
        page_visible = true;
    }

    if let Some(notice) = state.notice.clone() {
        let mut open = true;
        egui::Window::new("Mimir")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(notice);
            });
        if !open {
            state.notice = None;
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
                format!("{count} file{} unsaved. Quit anyway?", if count == 1 { " is" } else { "s are" })
            },
        };
        let closing_tab = matches!(confirm, Confirm::CloseTab(_));
        let mut choice = None;
        egui::Window::new("Unsaved changes")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(body);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if closing_tab {
                        if ui.button("Save").clicked() {
                            choice = Some(0);
                        }
                        if ui.button("Don't Save").clicked() {
                            choice = Some(1);
                        }
                    } else if ui.button("Quit Without Saving").clicked() {
                        choice = Some(1);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(2);
                    }
                });
            });
        if let Some(choice) = choice {
            match (state.confirm.take(), choice) {
                (Some(Confirm::CloseTab(index)), 0) => actions.push(Action::SaveAndClose(index)),
                (Some(Confirm::CloseTab(index)), 1) => actions.push(Action::CloseTab(index)),
                (Some(Confirm::Quit), 1) => actions.push(Action::Quit),
                _ => {},
            }
        }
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
            ui.label(RichText::new("Web pages are drawn by Servo.").small());
            ui.label(RichText::new("Open source under the Mozilla Public License 2.0.").small());
        });

    Frame { actions, top, page_visible }
}
