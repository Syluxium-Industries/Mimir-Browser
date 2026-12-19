// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Key, KeyboardShortcut, Modifiers, Panel, RichText};

use crate::codeview::{CodeView, Pos, Prefs};
use crate::languages::{self, Language};
use crate::search::Query;

const MAX_BYTES: u64 = 32 * 1024 * 1024;

pub enum Request {
    FindAllTabs(Query),
    FindInFiles(Query),
}

pub struct Editor {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub view: CodeView,
    saved_version: u64,
    pub dirty: bool,
    crlf: bool,
    pub wrap: bool,
    find_open: bool,
    replace_open: bool,
    query: Query,
    replace: String,
    wrap_around: bool,
    goto_open: bool,
    goto: String,
    message: Option<String>,
    focus_find: bool,
    label: Option<String>,
    language_chosen: bool,
    request: Option<Request>,
    saved_at: Option<Instant>,
    disk: Option<(std::time::SystemTime, u64)>,
    disk_checked: Option<Instant>,
    pub changed_on_disk: bool,
    tab: usize,
}

fn disk_stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

impl Editor {
    fn build(id: u64, text: &str, path: Option<PathBuf>, language: &'static Language) -> Self {
        let mut view = CodeView::new(text, language, egui::Id::unique(("mimir-code", id)));
        view.detect_indent();
        let saved_version = view.version;
        Self {
            id,
            path,
            view,
            saved_version,
            dirty: false,
            crlf: false,
            wrap: false,
            find_open: false,
            replace_open: false,
            query: Query::default(),
            replace: String::new(),
            wrap_around: true,
            goto_open: false,
            goto: String::new(),
            message: None,
            focus_find: false,
            label: None,
            language_chosen: false,
            request: None,
            saved_at: None,
            disk: None,
            disk_checked: None,
            changed_on_disk: false,
            tab: 4,
        }
    }

    pub fn empty(id: u64) -> Self {
        Self::build(id, "", None, languages::plain())
    }

    pub fn open(id: u64, path: &Path) -> Result<Self, String> {
        let size = std::fs::metadata(path).map_err(|error| error.to_string())?.len();
        if size > MAX_BYTES {
            return Err(format!("{} is {} MB, larger than the editor's 32 MB limit", path.display(), size / (1024 * 1024)));
        }
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        let (text, message) = match String::from_utf8(bytes) {
            Ok(text) => (text, None),
            Err(error) => (
                String::from_utf8_lossy(error.as_bytes()).into_owned(),
                Some("This file is not UTF-8. Unreadable characters are shown as \u{fffd}, and saving writes UTF-8.".to_string()),
            ),
        };
        let crlf = text.contains("\r\n");
        let text = if crlf { text.replace("\r\n", "\n") } else { text };
        let first = text.lines().next().unwrap_or("");
        let language = languages::detect(Some(path), first);
        let mut editor = Self::build(id, &text, Some(path.to_path_buf()), language);
        editor.disk = disk_stamp(path);
        editor.crlf = crlf;
        editor.message = message;
        Ok(editor)
    }

    pub fn from_text(id: u64, text: String, language: &str, label: String) -> Self {
        let language = languages::by_extension(language).or_else(|| languages::by_name(language)).unwrap_or_else(languages::plain);
        let mut editor = Self::build(id, &text.replace("\r\n", "\n"), None, language);
        editor.label = Some(label);
        editor.language_chosen = true;
        editor
    }

    pub fn text(&self) -> String {
        self.view.text()
    }

    pub fn zoom(&mut self, step: i32) {
        self.view.font_scale = match step {
            0 => 1.0,
            s if s > 0 => (self.view.font_scale + 0.1).min(4.0),
            _ => (self.view.font_scale - 0.1).max(0.5),
        };
    }

    pub fn title(&self) -> String {
        if let (Some(label), None) = (&self.label, &self.path) {
            return if self.dirty { format!("● {label}") } else { label.clone() };
        }
        let name = self
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        if self.dirty { format!("● {name}") } else { name }
    }

    pub fn save(&mut self) -> Result<(), String> {
        let path = self.path.clone().ok_or("no file chosen yet")?;
        let text = self.view.text();
        let contents = if self.crlf { text.replace('\n', "\r\n") } else { text };
        let temporary = path.with_file_name(format!(
            ".{}.mimir-save",
            path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
        ));
        std::fs::write(&temporary, contents.as_bytes()).map_err(|error| error.to_string())?;
        if let Ok(metadata) = std::fs::metadata(&path) {
            let _ = std::fs::set_permissions(&temporary, metadata.permissions());
        }
        std::fs::rename(&temporary, &path).map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            error.to_string()
        })?;
        self.saved_version = self.view.version;
        self.dirty = false;
        self.saved_at = Some(Instant::now());
        self.disk = disk_stamp(&path);
        self.changed_on_disk = false;
        self.message = Some(format!("Saved {}", path.display()));
        Ok(())
    }

    pub fn save_to(&mut self, path: PathBuf) -> Result<(), String> {
        if !self.language_chosen {
            let first = self.view.lines.first().cloned().unwrap_or_default();
            let detected = languages::detect(Some(&path), &first);
            if detected.name != "Normal text" || self.view.language.name == "Normal text" {
                self.view.set_language(detected);
            }
        }
        self.path = Some(path);
        self.save()
    }

    pub fn autosave_due(&self, seconds: u64) -> bool {
        self.dirty
            && self.path.is_some()
            && seconds > 0
            && self.view.last_edit.is_some_and(|edit| edit.elapsed() >= Duration::from_secs(seconds))
    }

    pub fn autosave(&mut self) -> Result<(), String> {
        self.save()?;
        self.message = Some("Autosaved".into());
        Ok(())
    }

    pub fn is_html(&self) -> bool {
        matches!(self.view.language.name, "HTML" | "XML") && self.path.as_ref().is_some_and(|path| {
            path.extension().is_some_and(|extension| matches!(extension.to_string_lossy().to_lowercase().as_str(), "html" | "htm" | "xhtml" | "svg"))
        })
    }

    pub fn language_name(&self) -> &'static str {
        self.view.language.name
    }

    pub fn set_language(&mut self, name: &str) {
        if let Some(language) = languages::by_name(name) {
            self.view.set_language(language);
            self.language_chosen = true;
        }
    }

    pub fn is_label_only(&self) -> bool {
        self.label.is_some() && self.path.is_none()
    }

    pub fn restore_unsaved(&mut self, text: &str) {
        if self.view.text() != text {
            self.view.replace_all_text(text);
            self.view.undo_clear();
            self.saved_version = 0;
            self.dirty = true;
            self.message = Some("Restored your unsaved changes from last time".into());
        }
    }

    pub fn reload(&mut self) -> Result<(), String> {
        let path = self.path.clone().ok_or("this file has not been saved yet")?;
        let fresh = Self::open(self.id, &path)?;
        let cursor = self.view.cursor;
        let language = self.view.language;
        let marks = self.view.marks.clone();
        self.view.replace_all_text(&fresh.view.text());
        self.view.set_language(language);
        self.view.marks = marks;
        self.view.select(cursor, cursor);
        self.crlf = fresh.crlf;
        self.saved_version = self.view.version;
        self.dirty = false;
        self.disk = disk_stamp(&path);
        self.changed_on_disk = false;
        self.message = Some("Reloaded from disk".into());
        Ok(())
    }

    fn check_disk(&mut self) {
        if self.disk_checked.is_some_and(|checked| checked.elapsed() < Duration::from_millis(1500)) {
            return;
        }
        self.disk_checked = Some(Instant::now());
        let Some(path) = self.path.clone() else {
            return;
        };
        let now = disk_stamp(&path);
        if now == self.disk || self.changed_on_disk {
            return;
        }
        match now {
            None => {
                self.changed_on_disk = true;
                self.message = Some("The file was deleted or moved on disk".into());
            },
            Some(_) if !self.dirty => {
                if self.reload().is_ok() {
                    self.message = Some("Reloaded: the file changed on disk".into());
                }
            },
            Some(_) => self.changed_on_disk = true,
        }
    }

    pub fn take_request(&mut self) -> Option<Request> {
        self.request.take()
    }

    pub fn go_to(&mut self, line: usize, col: usize, len: usize) {
        let start = Pos::new(line, col);
        let end = Pos::new(line, col + len);
        self.view.select(start, end);
        self.view.focus = true;
        self.find_open = self.find_open && self.query.text.is_empty();
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context) -> bool {
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_shortcut(&KeyboardShortcut::new(modifiers, key)));
        let mut save = false;
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::F) {
            self.request = Some(Request::FindInFiles(self.query_from_selection()));
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::U) {
            self.view.change_case(true);
        }
        if pressed(Modifiers::COMMAND | Modifiers::ALT, Key::U) {
            self.view.change_case(false);
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::OpenBracket) {
            self.view.fold_at_cursor(true);
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::CloseBracket) {
            self.view.fold_at_cursor(false);
        }
        if pressed(Modifiers::ALT | Modifiers::SHIFT, Key::Num0) {
            self.view.fold_all(false);
        }
        if pressed(Modifiers::ALT, Key::F3) {
            self.command("occurrences");
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::F2) {
            self.command("clear_marks");
        }
        if pressed(Modifiers::COMMAND, Key::F2) {
            self.command("mark");
        }
        if pressed(Modifiers::SHIFT, Key::F2) {
            self.command("previous_mark");
        }
        if pressed(Modifiers::NONE, Key::F2) {
            self.command("next_mark");
        }
        if pressed(Modifiers::COMMAND, Key::F) {
            self.open_find(false);
        }
        if pressed(Modifiers::COMMAND, Key::H) {
            self.open_find(true);
        }
        if pressed(Modifiers::COMMAND, Key::G) {
            self.goto_open = true;
            self.goto.clear();
        }
        if pressed(Modifiers::NONE, Key::F3) {
            self.find_next(true);
        }
        if pressed(Modifiers::SHIFT, Key::F3) {
            self.find_next(false);
        }
        if pressed(Modifiers::COMMAND, Key::S) {
            save = true;
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::L) || pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::K) {
            self.view.delete_line();
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            self.view.duplicate();
        }
        if pressed(Modifiers::COMMAND, Key::Slash) {
            self.view.toggle_comment();
        }
        if pressed(Modifiers::COMMAND, Key::Space) {
            self.view.open_completion(true);
        }
        if pressed(Modifiers::ALT, Key::Num0) {
            self.view.fold_all(true);
        }

        save
    }

    fn query_from_selection(&self) -> Query {
        let mut query = self.query.clone();
        let selected = self.view.selected_text();
        if !selected.is_empty() && !selected.contains('\n') {
            query.text = selected;
        }
        query
    }

    pub fn open_find(&mut self, replace: bool) {
        self.find_open = true;
        self.replace_open = replace;
        self.focus_find = true;
        self.query = self.query_from_selection();
    }

    pub fn find_all_tabs_query(&self) -> Query {
        self.query_from_selection()
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.view.wrap = self.wrap;
    }

    pub fn command(&mut self, name: &str) {
        match name {
            "undo" => self.view.undo(),
            "redo" => self.view.redo(),
            "select_all" => self.view.select_all(),
            "comment" => self.view.toggle_comment(),
            "duplicate" => self.view.duplicate(),
            "delete_line" => self.view.delete_line(),
            "line_up" => self.view.move_lines(false),
            "line_down" => self.view.move_lines(true),
            "upper" => self.view.change_case(true),
            "lower" => self.view.change_case(false),
            "fold" => self.view.fold_at_cursor(true),
            "unfold" => self.view.fold_at_cursor(false),
            "fold_all" => self.view.fold_all(true),
            "unfold_all" => self.view.fold_all(false),
            "complete" => self.view.open_completion(true),
            "goto" => {
                self.goto_open = true;
                self.goto.clear();
            },
            "find_files" => self.request = Some(Request::FindInFiles(self.query_from_selection())),
            "occurrences" => {
                let count = self.view.select_all_occurrences();
                self.message = Some(if count == 0 { "Nothing to select".into() } else { format!("{count} cursors") });
            },
            "caret_above" => self.view.add_caret_vertical(false, self.tab),
            "caret_below" => self.view.add_caret_vertical(true, self.tab),
            "mark" => self.view.toggle_mark(),
            "next_mark" => {
                if !self.view.next_mark(true) {
                    self.message = Some("No bookmarks in this file. Ctrl+F2 adds one.".into());
                }
            },
            "previous_mark" => {
                if !self.view.next_mark(false) {
                    self.message = Some("No bookmarks in this file. Ctrl+F2 adds one.".into());
                }
            },
            "clear_marks" => self.view.marks.clear(),
            "whitespace" => self.view.show_whitespace = !self.view.show_whitespace,
            "reload" => {
                if let Err(error) = self.reload() {
                    self.message = Some(error);
                }
            },
            operation if operation.starts_with("lines:") => {
                let count = self.view.line_operation(&operation[6..], self.tab);
                self.message = Some(if count == 0 { "Nothing to change".into() } else { "Lines changed".into() });
            },
            _ => {},
        }
        self.view.focus = true;
    }

    fn find_next(&mut self, forward: bool) {
        let regex = match self.query.build() {
            Ok(regex) => regex,
            Err(error) => {
                self.message = Some(error);
                return;
            },
        };
        let text = self.view.text();
        let starts = self.view.line_starts();
        let (start, end) = self.view.selection();
        let found = if forward {
            let from = self.view.offset_of(end);
            regex
                .find_at(&text, from.min(text.len()))
                .filter(|found| found.end() > found.start() || found.start() > from)
                .or_else(|| if self.wrap_around { regex.find(&text) } else { None })
        } else {
            let before = self.view.offset_of(start);
            let mut last = None;
            for found in regex.find_iter(&text) {
                if found.start() >= before {
                    break;
                }
                last = Some(found);
            }
            if last.is_none() && self.wrap_around {
                last = regex.find_iter(&text).last();
            }
            last
        };
        match found {
            Some(found) => {
                let a = self.view.pos_of(&starts, found.start());
                let b = self.view.pos_of(&starts, found.end());
                self.view.select(a, b);
                self.message = None;
            },
            None => self.message = Some(format!("\u{201c}{}\u{201d} was not found", self.query.text)),
        }
    }

    fn count(&mut self) {
        match self.query.build() {
            Ok(regex) => {
                let count = regex.find_iter(&self.view.text()).filter(|found| found.end() > found.start()).count();
                self.message = Some(format!("{count} match{}", if count == 1 { "" } else { "es" }));
            },
            Err(error) => self.message = Some(error),
        }
    }

    fn replace_one(&mut self) {
        let regex = match self.query.build() {
            Ok(regex) => regex,
            Err(error) => {
                self.message = Some(error);
                return;
            },
        };
        let selected = self.view.selected_text();
        if let Some(found) = regex.find(&selected).filter(|found| found.start() == 0 && found.end() == selected.len() && !selected.is_empty()) {
            let replacement = if self.query.regex { regex.replace(found.as_str(), self.replace.as_str()).into_owned() } else { self.replace.clone() };
            let (start, end) = self.view.selection();
            self.view.replace_range(start, end, &replacement);
        }
        self.find_next(true);
    }

    fn replace_all(&mut self) {
        let regex = match self.query.build() {
            Ok(regex) => regex,
            Err(error) => {
                self.message = Some(error);
                return;
            },
        };
        let text = self.view.text();
        let count = regex.find_iter(&text).filter(|found| found.end() > found.start()).count();
        if count == 0 {
            self.message = Some(format!("\u{201c}{}\u{201d} was not found", self.query.text));
            return;
        }
        let replaced = if self.query.regex {
            regex.replace_all(&text, self.replace.as_str()).into_owned()
        } else {
            regex.replace_all(&text, regex::NoExpand(&self.replace)).into_owned()
        };
        self.view.replace_all_text(&replaced);
        self.message = Some(format!("Replaced {count} occurrence{}", if count == 1 { "" } else { "s" }));
    }

    fn go_to_line(&mut self) {
        let Ok(line) = self.goto.trim().parse::<usize>() else {
            self.message = Some("Enter a line number".into());
            return;
        };
        let line = line.clamp(1, self.view.lines.len()) - 1;
        self.goto_open = false;
        self.view.select(Pos::new(line, 0), Pos::new(line, 0));
        self.view.focus = true;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, prefs: &Prefs) {
        self.tab = prefs.tab_width.max(1);
        self.check_disk();
        if self.changed_on_disk {
            let mut reload = false;
            let mut keep = false;
            Panel::top(egui::Id::unique(("mimir-editor-disk", self.id))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let exists = self.path.as_ref().is_some_and(|path| path.exists());
                    if exists {
                        ui.label("This file changed on disk while you were editing it.");
                        if ui.button("Reload From Disk").clicked() {
                            reload = true;
                        }
                        if ui.button("Keep My Version").clicked() {
                            keep = true;
                        }
                    } else {
                        ui.label("This file was deleted or moved on disk. Saving writes it again.");
                        if ui.button("OK").clicked() {
                            keep = true;
                        }
                    }
                });
            });
            if reload {
                if let Err(error) = self.reload() {
                    self.message = Some(error);
                }
            }
            if keep {
                self.changed_on_disk = false;
                self.disk = self.path.as_deref().and_then(disk_stamp);
            }
        }
        let (start, end) = self.view.selection();
        let selected = if self.view.has_selection() {
            let chars = self.view.selected_text().chars().count();
            format!("    Sel {chars}{}", if end.line > start.line { format!(" ({} lines)", end.line - start.line + 1) } else { String::new() })
        } else {
            String::new()
        };
        let unit = self.view.indent_unit(prefs);
        let indent = if unit == "\t" { "Tabs".to_string() } else { format!("Spaces: {}", unit.len()) };
        let status = format!(
            "Ln {}, Col {}{selected}    {} lines    {indent}    UTF-8    {}    {}",
            self.view.cursor.line + 1,
            self.view.cursor.col + 1,
            self.view.lines.len(),
            if self.crlf { "Windows (CRLF)" } else { "Unix (LF)" },
            if self.wrap { "Wrap on" } else { "Wrap off" }
        );
        let mut chosen_language = None;
        Panel::bottom(egui::Id::unique(("mimir-editor-status", self.id))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.menu_button(RichText::new(self.view.language.name).small(), |ui| {
                    if ui.button("Normal text").clicked() {
                        chosen_language = Some("Normal text");
                        ui.close();
                    }
                    for (letter, names) in languages::menu_groups() {
                        ui.menu_button(letter.to_string(), |ui| {
                            for name in names {
                                if ui.selectable_label(self.view.language.name == name, name).clicked() {
                                    chosen_language = Some(name);
                                    ui.close();
                                }
                            }
                        });
                    }
                });
                ui.label(RichText::new(status).small());
                if ui.small_button(if self.crlf { "To LF" } else { "To CRLF" }).on_hover_text("Change the line endings used when saving").clicked() {
                    self.crlf = !self.crlf;
                    self.saved_version = 0;
                }
                if let Some(message) = &self.message {
                    ui.separator();
                    ui.label(RichText::new(message).small());
                }
            });
        });
        if let Some(name) = chosen_language {
            self.set_language(name);
        }

        if self.find_open {
            let mut close = false;
            let mut next = None;
            let mut replace = false;
            let mut replace_all = false;
            let mut count = false;
            let before = self.query.clone();
            Panel::top(egui::Id::unique(("mimir-editor-find", self.id))).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Find");
                    let field = ui.add(egui::TextEdit::singleline(&mut self.query.text).desired_width(220.0).hint_text(if self.query.regex { "Regular expression" } else { "Text" }));
                    if self.focus_find {
                        field.request_focus();
                        self.focus_find = false;
                    }
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        next = Some(!ui.input(|input| input.modifiers.shift));
                        field.request_focus();
                    }
                    if ui.button("Next").on_hover_text("F3").clicked() {
                        next = Some(true);
                    }
                    if ui.button("Previous").on_hover_text("Shift+F3").clicked() {
                        next = Some(false);
                    }
                    if ui.button("Count").clicked() {
                        count = true;
                    }
                    if ui.button("Find in All Open Files").clicked() {
                        self.request = Some(Request::FindAllTabs(self.query.clone()));
                    }
                    if ui.button("Find in Files...").clicked() {
                        self.request = Some(Request::FindInFiles(self.query.clone()));
                    }
                    ui.checkbox(&mut self.query.match_case, "Match case");
                    ui.checkbox(&mut self.query.whole_word, "Whole word");
                    ui.checkbox(&mut self.query.regex, "Regular expression");
                    ui.checkbox(&mut self.wrap_around, "Wrap around");
                    if ui.button("Close").clicked() || ui.input(|input| input.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
                if self.replace_open {
                    ui.horizontal(|ui| {
                        ui.label("Replace with");
                        ui.add(egui::TextEdit::singleline(&mut self.replace).desired_width(220.0).hint_text(if self.query.regex { "$1, $2 insert groups" } else { "" }));
                        if ui.button("Replace").clicked() {
                            replace = true;
                        }
                        if ui.button("Replace All").clicked() {
                            replace_all = true;
                        }
                    });
                }
            });
            if self.query != before {
                self.message = None;
            }
            self.view.search = self.query.build().ok();
            if let Some(forward) = next {
                self.find_next(forward);
            }
            if count {
                self.count();
            }
            if replace {
                self.replace_one();
            }
            if replace_all {
                self.replace_all();
            }
            if close {
                self.find_open = false;
                self.view.search = None;
                self.view.focus = true;
            }
        } else {
            self.view.search = None;
        }

        if self.goto_open {
            let mut go = false;
            let mut close = false;
            Panel::top(egui::Id::unique(("mimir-editor-goto", self.id))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Go to line (1 to {})", self.view.lines.len()));
                    let field = ui.add(egui::TextEdit::singleline(&mut self.goto).desired_width(80.0));
                    if !field.has_focus() && self.goto.is_empty() {
                        field.request_focus();
                    }
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        go = true;
                    }
                    if ui.button("Go").clicked() {
                        go = true;
                    }
                    if ui.button("Close").clicked() || ui.input(|input| input.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
            });
            if go {
                self.go_to_line();
            }
            if close {
                self.goto_open = false;
                self.view.focus = true;
            }
        }

        self.view.wrap = self.wrap;
        let version = self.view.version;
        let response = self.view.show(ui, prefs);
        if self.view.version != version {
            self.message = None;
        }
        self.dirty = self.view.version != self.saved_version;
        response.context_menu(|ui| {
            let has_selection = self.view.has_selection();
            if ui.add_enabled(has_selection, egui::Button::new("Cut").shortcut_text("Ctrl+X")).clicked() {
                ui.ctx().copy_text(self.view.selected_text());
                let (start, end) = self.view.selection();
                self.view.replace_range(start, end, "");
                ui.close();
            }
            if ui.add_enabled(has_selection, egui::Button::new("Copy").shortcut_text("Ctrl+C")).clicked() {
                ui.ctx().copy_text(self.view.selected_text());
                ui.close();
            }
            ui.label(RichText::new("Paste with Ctrl+V").small().weak());
            ui.separator();
            if ui.add(egui::Button::new("Select All").shortcut_text("Ctrl+A")).clicked() {
                self.view.select_all();
                ui.close();
            }
            ui.separator();
            if ui.add(egui::Button::new("Toggle Comment").shortcut_text("Ctrl+/")).clicked() {
                self.view.toggle_comment();
                ui.close();
            }
            if ui.add(egui::Button::new("Duplicate").shortcut_text("Ctrl+D")).clicked() {
                self.view.duplicate();
                ui.close();
            }
            if ui.add_enabled(has_selection, egui::Button::new("UPPERCASE").shortcut_text("Ctrl+Shift+U")).clicked() {
                self.view.change_case(true);
                ui.close();
            }
            if ui.add_enabled(has_selection, egui::Button::new("lowercase").shortcut_text("Ctrl+Alt+U")).clicked() {
                self.view.change_case(false);
                ui.close();
            }
            ui.separator();
            if ui.add(egui::Button::new("Fold All").shortcut_text("Alt+0")).clicked() {
                self.view.fold_all(true);
                ui.close();
            }
            if ui.add(egui::Button::new("Unfold All").shortcut_text("Alt+Shift+0")).clicked() {
                self.view.fold_all(false);
                ui.close();
            }
            self.view.focus = true;
        });
    }
}
