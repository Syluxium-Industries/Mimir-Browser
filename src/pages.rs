// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::{Button, Context, RichText};

use crate::browser::Browser;
use crate::history;
use crate::ui::{Action, ClearRequest, UiState};

enum Row {
    Day(String),
    Entry(history::Entry),
}

pub struct ClearDialog {
    range: usize,
    history: bool,
    cookies: bool,
    cache: bool,
    downloads: bool,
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

fn host_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(url) if url.scheme() == "file" => "local file".into(),
        Ok(url) => url.host_str().map(|host| host.strip_prefix("www.").unwrap_or(host).to_string()).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

fn cell<R>(ui: &mut egui::Ui, width: f32, height: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(egui::vec2(width, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(width);
        add(ui)
    })
    .inner
}

fn link(ui: &mut egui::Ui, text: &str, hover: &str, width: f32) -> egui::Response {
    cell(ui, width, 22.0, |ui| {
        ui.add(
            Button::new(RichText::new(crate::ui::truncate_text(text, (width / 7.0) as usize)))
                .frame_when_inactive(false)
                .wrap_mode(egui::TextWrapMode::Truncate),
        )
        .on_hover_text(hover)
    })
}

pub fn history_page(ui: &mut egui::Ui, state: &mut UiState, actions: &mut Vec<Action>) {
    let pages = &mut state.pages;
    let generation = history::generation();
    let seen = (generation, pages.history_search.clone());
    if pages.history_seen.as_ref() != Some(&seen) {
        let wanted = terms(&pages.history_search);
        let entries: Vec<history::Entry> =
            history::entries().into_iter().filter(|entry| matches(&wanted, &entry.url, &entry.title)).collect();
        pages.history_count = entries.len();
        let mut rows = Vec::new();
        let mut day = None;
        for entry in entries {
            let this = history::day_of(entry.last());
            if day != Some(this) {
                day = Some(this);
                rows.push(Row::Day(history::day_label(this)));
            }
            rows.push(Row::Entry(entry));
        }
        pages.history_rows = rows;
        pages.history_seen = Some(seen);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.heading("History");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Clear Recent History...").clicked() {
                pages.open_clear();
            }
        });
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut pages.history_search).desired_width(360.0).hint_text("Search history"));
        if !pages.history_search.is_empty() && ui.small_button("Clear").clicked() {
            pages.history_search.clear();
        }
        ui.label(RichText::new(format!("{} page{}", pages.history_count, if pages.history_count == 1 { "" } else { "s" })).small());
    });
    ui.add_space(8.0);
    if pages.history_rows.is_empty() {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(if pages.history_search.is_empty() {
                if crate::instance::private() { "Private windows do not keep history." } else { "No history yet." }
            } else {
                "Nothing in your history matches."
            })
        });
        return;
    }
    let mut delete = None;
    let row_height = 26.0;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_height, pages.history_rows.len(), |ui, range| {
        ui.set_max_width(1000.0);
        for index in range {
            match &pages.history_rows[index] {
                Row::Day(label) => {
                    let width = ui.available_width();
                    cell(ui, width, row_height, |ui| ui.label(RichText::new(label).strong().size(15.0)));
                },
                Row::Entry(entry) => {
                    ui.horizontal(|ui| {
                        ui.set_height(row_height);
                        ui.label(RichText::new(history::clock(entry.last())).monospace().weak());
                        let width = (ui.available_width() - 330.0).max(160.0);
                        let response = link(ui, entry.label(), &entry.url, width);
                        if response.clicked() || response.middle_clicked() {
                            if let Ok(url) = url::Url::parse(&entry.url) {
                                actions.push(Action::GoNewTab(url.to_string()));
                            }
                        }
                        cell(ui, 170.0, row_height, |ui| ui.label(RichText::new(crate::ui::truncate_text(&host_of(&entry.url), 26)).weak()));
                        let visits = entry.visits.len();
                        cell(ui, 70.0, row_height, |ui| ui.label(RichText::new(format!("{visits} visit{}", if visits == 1 { "" } else { "s" })).small()));
                        if ui.small_button("Delete").on_hover_text("Remove this page from history").clicked() {
                            delete = Some(entry.url.clone());
                        }
                    });
                },
            }
        }
    });
    if let Some(url) = delete {
        history::delete(&url);
    }
}

pub fn bookmarks_page(ui: &mut egui::Ui, state: &mut UiState, actions: &mut Vec<Action>) {
    let UiState { pages, bookmarks, notice, .. } = state;
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.heading("Bookmarks");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(!bookmarks.items.is_empty(), Button::new("Export...")).on_hover_text("Save as an HTML file that Firefox and Chrome can import, with folders").clicked() {
                if let Some(path) = rfd::FileDialog::new().set_title("Export Bookmarks").set_file_name("bookmarks.html").add_filter("Bookmarks file", &["html", "htm"]).save_file() {
                    *notice = Some(match std::fs::write(&path, bookmarks.export_html()) {
                        Ok(()) => format!("{} bookmark{} exported to {}.", bookmarks.items.len(), if bookmarks.items.len() == 1 { "" } else { "s" }, path.display()),
                        Err(error) => format!("Could not export bookmarks: {error}"),
                    });
                }
            }
            if ui.button("Import...").on_hover_text("Read a bookmarks HTML file exported from Firefox, Chrome or another browser, with its folders").clicked() {
                if let Some(path) = rfd::FileDialog::new().set_title("Import Bookmarks").add_filter("Bookmarks file", &["html", "htm"]).pick_file() {
                    *notice = Some(match std::fs::read(&path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()) {
                        Ok(text) => match bookmarks.import_html(&text) {
                            Ok(added) => format!("{added} new bookmark{} imported.", if added == 1 { "" } else { "s" }),
                            Err(error) => format!("Could not import bookmarks: {error}"),
                        },
                        Err(error) => format!("Could not read {}: {error}", path.display()),
                    });
                }
            }
            if ui.button("New Folder").clicked() {
                pages.new_folder = Some(String::new());
            }
        });
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut pages.bookmark_search).desired_width(360.0).hint_text("Search all bookmarks"));
        if !pages.bookmark_search.is_empty() && ui.small_button("Clear").clicked() {
            pages.bookmark_search.clear();
        }
        ui.label(RichText::new("Drag bookmarks to reorder them, or onto a folder to move them.").small().weak());
    });
    ui.add_space(8.0);
    let mut changes: Vec<crate::ui::BookmarkChange> = Vec::new();
    let folders = bookmarks.all_folders();
    if let Some(view) = pages.folder_view.clone() {
        if !view.is_empty() && !folders.contains(&view) {
            pages.folder_view = None;
        }
    }
    let total_width = ui.available_width().min(1180.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(250.0, ui.available_height()), egui::Layout::top_down(egui::Align::Min), |ui| egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(230.0);
            ui.set_min_height(320.0);
            ui.label(RichText::new("Folders").strong());
            ui.add_space(2.0);
            if ui.selectable_label(pages.folder_view.is_none(), format!("All bookmarks ({})", bookmarks.items.len())).clicked() {
                pages.folder_view = None;
            }
            let top = ui.selectable_label(pages.folder_view.as_deref() == Some(""), format!("Bookmarks bar ({})", bookmarks.items_in("").len()));
            if top.clicked() {
                pages.folder_view = Some(String::new());
            }
            crate::ui::folder_drop_target(ui, &top, "", &mut changes);
            egui::ScrollArea::vertical().id_salt("mimir-folder-list").max_height(420.0).show(ui, |ui| {
                for folder in &folders {
                    let depth = folder.matches('/').count() + 1;
                    ui.horizontal(|ui| {
                        ui.add_space(depth as f32 * 14.0);
                        let label = format!("{} ({})", crate::bookmarks::name_of(folder), bookmarks.count_in(folder));
                        let response = ui.add(egui::Button::selectable(pages.folder_view.as_deref() == Some(folder.as_str()), label).sense(egui::Sense::click_and_drag()));
                        if response.clicked() {
                            pages.folder_view = Some(folder.clone());
                        }
                        if response.drag_started() {
                            response.dnd_set_drag_payload(crate::ui::BookmarkDrag::Folder(folder.clone()));
                        }
                        crate::ui::folder_drop_target(ui, &response, folder, &mut changes);
                    });
                }
            });
            if let Some(name) = pages.new_folder.as_mut() {
                ui.separator();
                let parent = pages.folder_view.clone().unwrap_or_default();
                ui.label(RichText::new(if parent.is_empty() { "New folder".to_string() } else { format!("New folder in {}", crate::bookmarks::name_of(&parent)) }).small());
                let field = ui.add(egui::TextEdit::singleline(name).hint_text("Folder name").desired_width(200.0));
                field.request_focus();
                let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                let mut close = ui.input(|input| input.key_pressed(egui::Key::Escape));
                ui.horizontal(|ui| {
                    if (ui.button("Create").clicked() || enter) && !name.trim().is_empty() {
                        let path = if parent.is_empty() { name.trim().replace('/', "-") } else { format!("{parent}/{}", name.trim().replace('/', "-")) };
                        match bookmarks.create_folder(&path) {
                            Ok(path) => pages.folder_view = Some(path),
                            Err(error) => *notice = Some(format!("Could not create the folder: {error}")),
                        }
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
                if close {
                    pages.new_folder = None;
                }
            }
            if let Some(view) = pages.folder_view.clone().filter(|view| !view.is_empty()) {
                ui.separator();
                if let Some((path, name)) = pages.renaming.as_mut().filter(|(path, _)| *path == view) {
                    let field = ui.add(egui::TextEdit::singleline(name).desired_width(200.0));
                    let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    let mut done = false;
                    ui.horizontal(|ui| {
                        if ui.button("Rename").clicked() || enter {
                            match bookmarks.rename_folder(path, name) {
                                Ok(renamed) => pages.folder_view = Some(renamed),
                                Err(error) => *notice = Some(format!("Could not rename the folder: {error}")),
                            }
                            done = true;
                        }
                        if ui.button("Cancel").clicked() {
                            done = true;
                        }
                    });
                    if done {
                        pages.renaming = None;
                    }
                } else if pages.confirm_folder_delete.as_deref() == Some(view.as_str()) {
                    ui.label(RichText::new(format!("Delete \u{201c}{}\u{201d}?", crate::bookmarks::name_of(&view))).small());
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Keep Its Bookmarks").on_hover_text("Moves its bookmarks to the folder above").clicked() {
                            if let Err(error) = bookmarks.delete_folder(&view, true) {
                                *notice = Some(format!("Could not delete the folder: {error}"));
                            }
                            pages.confirm_folder_delete = None;
                            pages.folder_view = Some(crate::bookmarks::parent_of(&view));
                        }
                        if ui.button("Delete Everything").clicked() {
                            if let Err(error) = bookmarks.delete_folder(&view, false) {
                                *notice = Some(format!("Could not delete the folder: {error}"));
                            }
                            pages.confirm_folder_delete = None;
                            pages.folder_view = Some(crate::bookmarks::parent_of(&view));
                        }
                        if ui.button("Cancel").clicked() {
                            pages.confirm_folder_delete = None;
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        if ui.small_button("Rename").clicked() {
                            pages.renaming = Some((view.clone(), crate::bookmarks::name_of(&view).to_string()));
                        }
                        if ui.small_button("Delete").clicked() {
                            pages.confirm_folder_delete = Some(view.clone());
                        }
                        if ui.small_button("Open All").clicked() {
                            for index in bookmarks.items_in(&view) {
                                actions.push(Action::GoNewTab(bookmarks.items[index].1.to_string()));
                            }
                        }
                    });
                }
            }
        }));
        ui.allocate_ui_with_layout(egui::vec2((total_width - 262.0).max(320.0), ui.available_height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            bookmark_rows(ui, pages, bookmarks, &folders, actions, &mut changes);
        });
    });
    crate::ui::apply_bookmark_changes(bookmarks, changes, notice);
}

fn bookmark_rows(ui: &mut egui::Ui, pages: &mut Pages, bookmarks: &mut crate::bookmarks::Bookmarks, folders: &[String], actions: &mut Vec<Action>, changes: &mut Vec<crate::ui::BookmarkChange>) {
    let wanted = terms(&pages.bookmark_search);
    let searching = !wanted.is_empty();
    let shown: Vec<usize> = if searching {
        (0..bookmarks.items.len()).filter(|index| {
            let (title, url) = &bookmarks.items[*index];
            matches(&wanted, url.as_str(), title)
        }).collect()
    } else {
        match &pages.folder_view {
            None => (0..bookmarks.items.len()).collect(),
            Some(folder) => bookmarks.items_in(folder),
        }
    };
    if bookmarks.items.is_empty() {
        ui.add_space(40.0);
        ui.label("No bookmarks yet. Add one with the star or Ctrl+D, or import a file.");
        return;
    }
    if shown.is_empty() {
        ui.label(if searching { "No bookmarks match." } else { "This folder has no bookmarks. Drag some here, or onto it in the folder list." });
        return;
    }
    let mut edit_result: Option<Result<(), String>> = None;
    egui::ScrollArea::vertical().id_salt("mimir-bookmark-rows").auto_shrink([false, false]).show(ui, |ui| {
        for index in shown {
            let (title, url) = bookmarks.items[index].clone();
            let folder = bookmarks.folder_of(index).to_string();
            let frame = egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let editing = pages.editing.as_ref().is_some_and(|(at, _, _)| *at == index);
                if editing {
                    if let Some((_, name, address)) = pages.editing.as_mut() {
                        egui::Grid::new(("mimir-bookmark-edit", index)).num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                            ui.label("Name");
                            ui.add(egui::TextEdit::singleline(name).desired_width(460.0));
                            ui.end_row();
                            ui.label("Address");
                            ui.add(egui::TextEdit::singleline(address).desired_width(460.0));
                            ui.end_row();
                        });
                        if let Some(error) = &pages.edit_error {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                        let mut cancel = false;
                        ui.horizontal(|ui| {
                            if ui.button("Save").clicked() {
                                edit_result = Some(bookmarks.update(index, &name.clone(), &address.clone()));
                            }
                            if ui.button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                        if cancel {
                            pages.editing = None;
                            pages.edit_error = None;
                        }
                    }
                } else {
                    ui.horizontal(|ui| {
                        let (grip_rect, grip) = ui.allocate_exact_size(egui::vec2(14.0, 30.0), egui::Sense::drag());
                        let dot = if grip.hovered() || grip.dragged() { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
                        for row in 0..3 {
                            for column in 0..2 {
                                ui.painter().circle_filled(grip_rect.center() + egui::vec2(column as f32 * 5.0 - 2.5, row as f32 * 5.0 - 5.0), 1.3, dot);
                            }
                        }
                        let grip = grip.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text("Drag to reorder or move into a folder");
                        if grip.drag_started() {
                            grip.dnd_set_drag_payload(crate::ui::BookmarkDrag::Item(index));
                        }
                        if grip.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        }
                        let width = (ui.available_width() - 330.0).max(160.0);
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.spacing_mut().item_spacing.y = 0.0;
                            if link(ui, &title, url.as_str(), width).clicked() {
                                actions.push(Action::GoNewTab(url.to_string()));
                            }
                            ui.horizontal(|ui| {
                                ui.add_space(8.0);
                                let place = if folder.is_empty() { String::new() } else { format!("{}  ·  ", folder.replace('/', " › ")) };
                                ui.label(RichText::new(format!("{place}{}", crate::ui::truncate_text(url.as_str(), (width / 6.5) as usize))).small().weak());
                            });
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Delete").clicked() {
                                changes.push(crate::ui::BookmarkChange::Remove(index));
                            }
                            if ui.small_button("Edit").clicked() {
                                pages.editing = Some((index, title.clone(), url.to_string()));
                                pages.edit_error = None;
                            }
                            let shown_folder = if folder.is_empty() { "Bookmarks bar".to_string() } else { crate::bookmarks::name_of(&folder).to_string() };
                            egui::ComboBox::from_id_salt(("mimir-bookmark-folder", index)).width(130.0).selected_text(shown_folder).show_ui(ui, |ui| {
                                if ui.selectable_label(folder.is_empty(), "Bookmarks bar").clicked() && !folder.is_empty() {
                                    changes.push(crate::ui::BookmarkChange::Into(crate::ui::BookmarkDrag::Item(index), String::new()));
                                }
                                for option in folders {
                                    let depth = option.matches('/').count();
                                    let label = format!("{}{}", "   ".repeat(depth), crate::bookmarks::name_of(option));
                                    if ui.selectable_label(folder == *option, label).clicked() && folder != *option {
                                        changes.push(crate::ui::BookmarkChange::Into(crate::ui::BookmarkDrag::Item(index), option.clone()));
                                    }
                                }
                            });
                        });
                    });
                }
            });
            crate::ui::item_drop_target(ui, &frame.response, index, changes);
            ui.add_space(2.0);
        }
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

pub fn shortcuts_page(ui: &mut egui::Ui) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(820.0);
        ui.add_space(12.0);
        ui.heading("Keyboard Shortcuts");
        ui.add_space(8.0);
        for (index, (section, keys)) in SHORTCUTS.iter().enumerate() {
            ui.add_space(10.0);
            ui.label(RichText::new(*section).strong().size(16.0));
            ui.add_space(4.0);
            egui::Grid::new(("mimir-shortcuts", index)).num_columns(2).spacing([24.0, 6.0]).striped(true).show(ui, |ui| {
                for (key, what) in keys.iter() {
                    cell(ui, 280.0, 18.0, |ui| ui.label(RichText::new(*key).monospace()));
                    ui.label(*what);
                    ui.end_row();
                }
            });
        }
        ui.add_space(24.0);
    });
}

fn dialog(title: &str) -> egui::Window<'static> {
    egui::Window::new(title.to_string()).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
}

pub fn draw_dialogs(ctx: &Context, browser: &Browser, state: &mut UiState, actions: &mut Vec<Action>) -> bool {
    let mut settings_changed = false;
    if let Some(clear) = state.pages.clear.as_mut() {
        let mut outcome = None;
        dialog("Clear Recent History").show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                ui.label("Time range to clear");
                egui::ComboBox::from_id_salt("mimir-clear-range").selected_text(RANGES[clear.range]).show_ui(ui, |ui| {
                    for (index, label) in RANGES.iter().enumerate() {
                        ui.selectable_value(&mut clear.range, index, *label);
                    }
                });
            });
            ui.add_space(6.0);
            ui.checkbox(&mut clear.history, "Browsing history");
            ui.checkbox(&mut clear.cookies, "Cookies and site data");
            ui.checkbox(&mut clear.cache, "Cache");
            ui.checkbox(&mut clear.downloads, "Download list");
            ui.add_space(4.0);
            ui.label(
                RichText::new("Servo keeps cookies and its cache only while Mimir runs; they are cleared completely. Chromium's cache is also cleared completely, whatever the range.")
                    .small(),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let any = clear.history || clear.cookies || clear.cache || clear.downloads;
                if ui.add_enabled(any, Button::new("Clear Now")).clicked() {
                    outcome = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    outcome = Some(false);
                }
            });
        });
        if let Some(go) = outcome {
            if go {
                let since = match clear.range {
                    0 => Some(history::now().saturating_sub(3600)),
                    1 => Some(history::start_of_today()),
                    _ => None,
                };
                actions.push(Action::ClearData(ClearRequest {
                    since,
                    history: clear.history,
                    cookies: clear.cookies,
                    cache: clear.cache,
                    downloads: clear.downloads,
                }));
            }
            state.pages.clear = None;
        }
    }
    if state.pages.bookmark_all {
        let count = browser.web_tabs().len();
        let mut outcome = None;
        dialog("Bookmark All Tabs").show(ctx, |ui| {
            if count == 0 {
                ui.label("No open tab shows a web page.");
            } else {
                ui.label(format!("Bookmark the {count} open web page{}? Pages that are already bookmarked are skipped.", if count == 1 { "" } else { "s" }));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if count > 0 && ui.button("Bookmark").clicked() {
                    outcome = Some(true);
                }
                if ui.button(if count == 0 { "Close" } else { "Cancel" }).clicked() {
                    outcome = Some(false);
                }
            });
        });
        if let Some(go) = outcome {
            if go {
                actions.push(Action::BookmarkAll);
            }
            state.pages.bookmark_all = false;
        }
    }
    if state.pages.print_offer {
        let mut outcome = None;
        dialog("Print").show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label("Servo cannot print pages. Mimir can open this page in a Chromium tab, turn it into a PDF and open that in your PDF viewer, where you can print it.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Print with Chromium").clicked() {
                    outcome = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    outcome = Some(false);
                }
            });
        });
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
        dialog("Developer Tools").show(ctx, |ui| {
            ui.set_max_width(460.0);
            match port {
                Some(port) => {
                    ui.label("Servo's developer tools are used from Firefox:");
                    ui.add_space(4.0);
                    ui.label(format!("1. In Firefox, open about:debugging and choose Setup.\n2. Add localhost:{port} as a network location.\n3. Choose localhost:{port} on the left, press Connect and allow the connection in Mimir.\n4. Pick this tab and press Inspect."));
                    ui.add_space(4.0);
                    ui.label(RichText::new("Or inspect the page with Chromium's built-in developer tools.").small());
                },
                None if state.settings.servo_devtools && browser.devtools.failed.get() => {
                    ui.label(format!("Servo's developer tools could not start because port {} is busy.", crate::instance::devtools_port()));
                    ui.label(RichText::new("You can inspect the page with Chromium instead.").small());
                },
                None if state.settings.servo_devtools => {
                    ui.label("Servo's developer tools start the next time Mimir starts.");
                    ui.label(RichText::new("Until then, you can inspect the page with Chromium.").small());
                },
                None => {
                    ui.label("This tab uses Servo. Servo's developer tools work from Firefox and are turned off.");
                    ui.add_space(4.0);
                    ui.label(RichText::new("Turn them on to connect from Firefox after restarting Mimir, or inspect the page with Chromium now.").small());
                },
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Inspect in Chromium").clicked() {
                    outcome = Some(1);
                }
                if !state.settings.servo_devtools && ui.button("Turn On Servo Developer Tools").clicked() {
                    outcome = Some(2);
                }
                if ui.button("Close").clicked() {
                    outcome = Some(0);
                }
            });
        });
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
        dialog("Developer Tools Connection").show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label("A developer tools client (for example Firefox) wants to connect to Servo in Mimir. Allow it to inspect and control your Servo tabs?");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Allow").clicked() {
                    outcome = Some(true);
                }
                if ui.button("Deny").clicked() {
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
