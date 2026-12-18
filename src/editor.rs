// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};

use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{Key, KeyboardShortcut, Modifiers, Panel, RichText};
use egui_extras::syntax_highlighting::{self, CodeTheme};

const MAX_BYTES: u64 = 32 * 1024 * 1024;

pub struct Editor {
    id: u64,
    pub path: Option<PathBuf>,
    pub text: String,
    pub dirty: bool,
    crlf: bool,
    pub wrap: bool,
    find_open: bool,
    replace_open: bool,
    find: String,
    replace: String,
    match_case: bool,
    goto_open: bool,
    goto: String,
    message: Option<String>,
    cursor: usize,
    selection: Option<(usize, usize)>,
    position: (usize, usize),
    focus_find: bool,
    focus_text: bool,
    pending: Option<(usize, usize)>,
    scroll_to: Option<usize>,
    language_override: Option<String>,
    label: Option<String>,
    font_scale: f32,
}

impl Editor {
    pub fn empty(id: u64) -> Self {
        Self {
            id,
            path: None,
            text: String::new(),
            dirty: false,
            crlf: false,
            wrap: false,
            find_open: false,
            replace_open: false,
            find: String::new(),
            replace: String::new(),
            match_case: false,
            goto_open: false,
            goto: String::new(),
            message: None,
            cursor: 0,
            selection: None,
            position: (1, 1),
            focus_find: false,
            focus_text: true,
            pending: Some((0, 0)),
            scroll_to: None,
            language_override: None,
            label: None,
            font_scale: 1.0,
        }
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
                Some("This file is not UTF-8. Unreadable characters are shown as �, and saving writes UTF-8.".to_string()),
            ),
        };
        let crlf = text.contains("\r\n");
        let text = if crlf { text.replace("\r\n", "\n") } else { text };
        let mut editor = Self::empty(id);
        editor.path = Some(path.to_path_buf());
        editor.text = text;
        editor.crlf = crlf;
        editor.message = message;
        Ok(editor)
    }

    pub fn from_text(id: u64, text: String, language: &str, label: String) -> Self {
        let mut editor = Self::empty(id);
        editor.text = text.replace("\r\n", "\n");
        editor.language_override = Some(language.to_string());
        editor.label = Some(label);
        editor
    }

    pub fn zoom(&mut self, step: i32) {
        self.font_scale = match step {
            0 => 1.0,
            s if s > 0 => (self.font_scale + 0.1).min(4.0),
            _ => (self.font_scale - 0.1).max(0.5),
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
        let contents = if self.crlf { self.text.replace('\n', "\r\n") } else { self.text.clone() };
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
        self.dirty = false;
        self.message = Some(format!("Saved {}", path.display()));
        Ok(())
    }

    pub fn save_to(&mut self, path: PathBuf) -> Result<(), String> {
        self.path = Some(path);
        self.save()
    }

    pub fn is_html(&self) -> bool {
        matches!(self.language().as_str(), "html" | "htm" | "xhtml" | "svg")
    }

    fn language(&self) -> String {
        if let (Some(language), None) = (&self.language_override, &self.path) {
            return language.clone();
        }
        self.path
            .as_ref()
            .and_then(|path| path.extension())
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| "txt".into())
    }

    fn language_name(&self) -> String {
        let language = self.language();
        let name = match language.as_str() {
            "rs" => "Rust",
            "py" => "Python",
            "js" | "mjs" | "cjs" => "JavaScript",
            "ts" | "tsx" => "TypeScript",
            "c" | "h" => "C",
            "cpp" | "cc" | "cxx" | "hpp" | "hh" => "C++",
            "cs" => "C#",
            "java" => "Java",
            "go" => "Go",
            "html" | "htm" | "xhtml" => "HTML",
            "css" => "CSS",
            "json" => "JSON",
            "toml" => "TOML",
            "yaml" | "yml" => "YAML",
            "xml" | "svg" => "XML",
            "md" => "Markdown",
            "sh" | "bash" | "zsh" => "Shell",
            "lua" => "Lua",
            "php" => "PHP",
            "rb" => "Ruby",
            "sql" => "SQL",
            "txt" => "Plain text",
            _ => return language.to_uppercase(),
        };
        name.into()
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context) -> bool {
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_shortcut(&KeyboardShortcut::new(modifiers, key)));
        let mut save = false;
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
            self.find_next();
        }
        if pressed(Modifiers::SHIFT, Key::F3) {
            self.find_previous();
        }
        if pressed(Modifiers::COMMAND, Key::S) {
            save = true;
        }
        save
    }

    pub fn open_find(&mut self, replace: bool) {
        self.find_open = true;
        self.replace_open = replace;
        self.focus_find = true;
        if let Some((start, end)) = self.selected_range() {
            let selected: String = self.text.chars().skip(start).take(end - start).collect();
            if !selected.is_empty() && !selected.contains('\n') {
                self.find = selected;
            }
        }
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
    }

    fn selected_range(&self) -> Option<(usize, usize)> {
        self.selection.filter(|(start, end)| start != end)
    }

    fn char_to_byte(&self, index: usize) -> usize {
        self.text.char_indices().nth(index).map(|(byte, _)| byte).unwrap_or(self.text.len())
    }

    fn byte_to_char(&self, byte: usize) -> usize {
        self.text[..byte].chars().count()
    }

    fn matches(&self) -> Vec<(usize, usize)> {
        if self.find.is_empty() {
            return Vec::new();
        }
        let (haystack, needle) = if self.match_case {
            (self.text.clone(), self.find.clone())
        } else {
            (self.text.to_lowercase(), self.find.to_lowercase())
        };
        if haystack.len() != self.text.len() || needle.len() != self.find.len() {
            return self.text.match_indices(&self.find).map(|(at, found)| (at, at + found.len())).collect();
        }
        haystack.match_indices(&needle).map(|(at, found)| (at, at + found.len())).collect()
    }

    fn select_bytes(&mut self, start: usize, end: usize) {
        let start = self.byte_to_char(start);
        let end = self.byte_to_char(end);
        self.selection = Some((start, end));
        self.cursor = end;
        self.focus_text = true;
        self.pending = Some((start, end));
    }

    pub fn find_next(&mut self) {
        let matches = self.matches();
        if matches.is_empty() {
            self.message = Some(format!("\"{}\" was not found", self.find));
            return;
        }
        let from = self.char_to_byte(self.cursor);
        let next = matches.iter().find(|(start, _)| *start >= from).or_else(|| matches.first()).copied();
        if let Some((start, end)) = next {
            self.message = None;
            self.select_bytes(start, end);
        }
    }

    pub fn find_previous(&mut self) {
        let matches = self.matches();
        if matches.is_empty() {
            self.message = Some(format!("\"{}\" was not found", self.find));
            return;
        }
        let before = self.char_to_byte(self.selected_range().map(|(start, _)| start).unwrap_or(self.cursor));
        let previous = matches.iter().rev().find(|(_, end)| *end <= before).or_else(|| matches.last()).copied();
        if let Some((start, end)) = previous {
            self.message = None;
            self.select_bytes(start, end);
        }
    }

    fn replace_one(&mut self) {
        if let Some((start, end)) = self.selected_range() {
            let selected: String = self.text.chars().skip(start).take(end - start).collect();
            let same = if self.match_case { selected == self.find } else { selected.to_lowercase() == self.find.to_lowercase() };
            if same {
                let from = self.char_to_byte(start);
                let to = self.char_to_byte(end);
                self.text.replace_range(from..to, &self.replace.clone());
                self.dirty = true;
                self.cursor = start + self.replace.chars().count();
                self.selection = Some((self.cursor, self.cursor));
            }
        }
        self.find_next();
    }

    fn replace_all(&mut self) {
        let matches = self.matches();
        if matches.is_empty() {
            self.message = Some(format!("\"{}\" was not found", self.find));
            return;
        }
        let count = matches.len();
        for (start, end) in matches.into_iter().rev() {
            self.text.replace_range(start..end, &self.replace.clone());
        }
        self.dirty = true;
        self.message = Some(format!("Replaced {count} occurrence{}", if count == 1 { "" } else { "s" }));
    }

    fn go_to_line(&mut self) {
        let Ok(line) = self.goto.trim().parse::<usize>() else {
            self.message = Some("Enter a line number".into());
            return;
        };
        let line = line.max(1);
        let mut byte = 0;
        for (number, text) in self.text.split('\n').enumerate() {
            if number + 1 == line {
                break;
            }
            byte += text.len() + 1;
        }
        let byte = byte.min(self.text.len());
        self.goto_open = false;
        self.select_bytes(byte, byte);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let text_id = egui::Id::unique(("mimir-editor", self.id));
        let line_ending = if self.crlf { "CRLF" } else { "LF" };
        let status = format!(
            "Ln {}, Col {}    {}    UTF-8    {}    {}",
            self.position.0,
            self.position.1,
            self.language_name(),
            line_ending,
            if self.wrap { "Wrap on" } else { "Wrap off" }
        );
        Panel::bottom(egui::Id::unique(("mimir-editor-status", self.id))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(status).small());
                if let Some(message) = &self.message {
                    ui.separator();
                    ui.label(RichText::new(message).small());
                }
            });
        });

        if self.find_open {
            let mut close = false;
            let mut next = false;
            let mut previous = false;
            let mut replace = false;
            let mut replace_all = false;
            Panel::top(egui::Id::unique(("mimir-editor-find", self.id))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Find");
                    let field = ui.add(egui::TextEdit::singleline(&mut self.find).desired_width(220.0));
                    if self.focus_find {
                        field.request_focus();
                        self.focus_find = false;
                    }
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        next = true;
                        field.request_focus();
                    }
                    if ui.button("Next").clicked() {
                        next = true;
                    }
                    if ui.button("Previous").clicked() {
                        previous = true;
                    }
                    ui.checkbox(&mut self.match_case, "Match case");
                    if self.replace_open {
                        ui.separator();
                        ui.label("Replace with");
                        ui.add(egui::TextEdit::singleline(&mut self.replace).desired_width(220.0));
                        if ui.button("Replace").clicked() {
                            replace = true;
                        }
                        if ui.button("Replace All").clicked() {
                            replace_all = true;
                        }
                    }
                    if ui.button("Close").clicked() || ui.input(|input| input.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
            });
            if next {
                self.find_next();
            }
            if previous {
                self.find_previous();
            }
            if replace {
                self.replace_one();
            }
            if replace_all {
                self.replace_all();
            }
            if close {
                self.find_open = false;
                self.focus_text = true;
            }
        }

        if self.goto_open {
            let mut go = false;
            let mut close = false;
            Panel::top(egui::Id::unique(("mimir-editor-goto", self.id))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Go to line");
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
                self.focus_text = true;
            }
        }

        if (self.font_scale - 1.0).abs() > 0.01 {
            let scale = self.font_scale;
            if let Some(font) = ui.style_mut().text_styles.get_mut(&egui::TextStyle::Monospace) {
                font.size *= scale;
            }
        }
        let theme = CodeTheme::from_memory(ui.ctx(), ui.style());
        let language = self.language();
        let wrap = self.wrap;
        let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
            let mut job = syntax_highlighting::highlight(ui.ctx(), ui.style(), &theme, buffer.as_str(), &language);
            job.wrap.max_width = if wrap { wrap_width } else { f32::INFINITY };
            ui.ctx().fonts_mut(|fonts| fonts.layout_job(job))
        };

        if let Some((start, end)) = self.pending.take() {
            let mut state = TextEditState::load(ui.ctx(), text_id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(start), CCursor::new(end))));
            state.store(ui.ctx(), text_id);
            self.scroll_to = Some(end);
        }

        let line_count = self.text.split('\n').count().max(1);
        let numbers: String = (1..=line_count).map(|number| number.to_string()).collect::<Vec<_>>().join("\n");
        let weak = ui.style().visuals.weak_text_color();
        let scroll_to = self.scroll_to.take();
        let mut changed = false;
        let mut cursor_range = None;
        let scroll = if wrap { egui::ScrollArea::vertical() } else { egui::ScrollArea::both() };
        scroll.id_salt(("mimir-editor-scroll", self.id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                if !wrap {
                    ui.add(egui::Label::new(RichText::new(&numbers).monospace().color(weak)).selectable(false));
                    ui.add_space(8.0);
                }
                let output = egui::TextEdit::multiline(&mut self.text)
                    .id(text_id)
                    .code_editor()
                    .frame(egui::Frame::NONE)
                    .lock_focus(true)
                    .desired_width(if wrap { ui.available_width() } else { f32::INFINITY })
                    .desired_rows(40)
                    .layouter(&mut layouter)
                    .show(ui);
                if self.focus_text {
                    output.response.response.request_focus();
                    self.focus_text = false;
                }
                changed = output.response.response.changed();
                cursor_range = output.cursor_range;
                if let Some(target) = scroll_to {
                    let rect = output.galley.pos_from_cursor(CCursor::new(target)).translate(output.galley_pos.to_vec2());
                    ui.scroll_to_rect(rect.expand(24.0), Some(egui::Align::Center));
                }
            });
        });
        if changed {
            self.dirty = true;
            self.message = None;
        }
        if let Some(range) = cursor_range {
            let primary = range.primary.index.0;
            let secondary = range.secondary.index.0;
            self.cursor = primary;
            self.selection = Some((primary.min(secondary), primary.max(secondary)));
            let byte = self.char_to_byte(primary);
            let before = &self.text[..byte];
            let line = before.matches('\n').count() + 1;
            let column = before.rsplit('\n').next().map(|tail| tail.chars().count()).unwrap_or(0) + 1;
            self.position = (line, column);
        }
    }
}
