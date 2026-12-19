// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use egui::{Color32, Event, FontId, Key, Modifiers, Pos2, Rect, Sense, Stroke, Vec2};

use crate::highlight;
use crate::languages::{self, Language};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Debug)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Typing,
    Deleting,
    Other,
}

struct Change {
    at: Pos,
    removed: String,
    inserted: String,
    before: (Pos, Pos),
    after: (Pos, Pos),
    kind: Kind,
    time: Instant,
    group: u64,
}

pub struct Prefs {
    pub tab_width: usize,
    pub spaces: Option<bool>,
    pub autocomplete: bool,
    pub guides: bool,
    pub dark: bool,
    pub auto_close: bool,
    pub minimap: bool,
}

pub struct CodeView {
    pub lines: Vec<String>,
    pub version: u64,
    pub cursor: Pos,
    pub anchor: Pos,
    undo: Vec<Change>,
    redo: Vec<Change>,
    pub language: &'static Language,
    pub wrap: bool,
    pub font_scale: f32,
    folded: BTreeSet<usize>,
    pub marks: BTreeSet<usize>,
    pub show_whitespace: bool,
    pub extras: Vec<(Pos, Pos)>,
    pub diff: std::collections::HashMap<usize, u8>,
    pub recording: Option<Vec<Event>>,
    pub last_macro: Vec<Event>,
    pub playback: usize,
    scroll_to_y: Option<f32>,
    map_state: (f32, f32),
    group: u64,
    batch: bool,
    log: Vec<(Pos, Pos, Pos)>,
    column_drag: bool,
    typing_group: Option<(u64, Instant)>,
    fold_ends: Vec<Option<usize>>,
    fold_version: u64,
    visible: Vec<usize>,
    visible_key: (u64, usize),
    rows: Vec<usize>,
    rows_key: (u64, usize, usize, bool),
    cache: highlight::Cache,
    cache_version: u64,
    edited_from: Option<usize>,
    pub reveal: bool,
    pub focus: bool,
    preferred_x: Option<usize>,
    complete: Option<Completion>,
    words: (u64, Vec<String>),
    pub search: Option<regex::Regex>,
    drag_anchor: Option<Pos>,
    indent_unit: Option<String>,
    pub last_edit: Option<Instant>,
    id: egui::Id,
}

struct Completion {
    start: Pos,
    items: Vec<String>,
    selected: usize,
}

fn char_count(text: &str) -> usize {
    text.chars().count()
}

fn byte_at(text: &str, col: usize) -> usize {
    text.char_indices().nth(col).map(|(byte, _)| byte).unwrap_or(text.len())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl CodeView {
    pub fn new(text: &str, language: &'static Language, id: egui::Id) -> Self {
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        Self {
            lines: if lines.is_empty() { vec![String::new()] } else { lines },
            version: 1,
            cursor: Pos::default(),
            anchor: Pos::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            language,
            wrap: false,
            font_scale: 1.0,
            folded: BTreeSet::new(),
            marks: BTreeSet::new(),
            show_whitespace: false,
            extras: Vec::new(),
            diff: std::collections::HashMap::new(),
            recording: None,
            last_macro: Vec::new(),
            playback: 0,
            scroll_to_y: None,
            map_state: (0.0, 1.0),
            group: 0,
            batch: false,
            log: Vec::new(),
            column_drag: false,
            typing_group: None,
            fold_ends: Vec::new(),
            fold_version: 0,
            visible: Vec::new(),
            visible_key: (0, 0),
            rows: Vec::new(),
            rows_key: (0, 0, 0, false),
            cache: highlight::Cache::default(),
            cache_version: 1,
            edited_from: None,
            reveal: false,
            focus: true,
            preferred_x: None,
            complete: None,
            words: (0, Vec::new()),
            search: None,
            drag_anchor: None,
            indent_unit: None,
            last_edit: None,
            id,
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn set_language(&mut self, language: &'static Language) {
        self.language = language;
        self.cache.clear();
        self.fold_version = 0;
        self.folded.clear();
    }

    pub fn line_len(&self, line: usize) -> usize {
        self.lines.get(line).map(|text| char_count(text)).unwrap_or(0)
    }

    fn clamp(&self, pos: Pos) -> Pos {
        let line = pos.line.min(self.lines.len().saturating_sub(1));
        Pos::new(line, pos.col.min(self.line_len(line)))
    }

    pub fn selection(&self) -> (Pos, Pos) {
        if self.cursor <= self.anchor { (self.cursor, self.anchor) } else { (self.anchor, self.cursor) }
    }

    pub fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }

    pub fn slice(&self, start: Pos, end: Pos) -> String {
        let (start, end) = (self.clamp(start), self.clamp(end));
        if start.line == end.line {
            let text = &self.lines[start.line];
            return text[byte_at(text, start.col)..byte_at(text, end.col)].to_string();
        }
        let mut out = String::new();
        let first = &self.lines[start.line];
        out.push_str(&first[byte_at(first, start.col)..]);
        for line in &self.lines[start.line + 1..end.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        let last = &self.lines[end.line];
        out.push_str(&last[..byte_at(last, end.col)]);
        out
    }

    pub fn selected_text(&self) -> String {
        let (start, end) = self.selection();
        self.slice(start, end)
    }

    fn raw_replace(&mut self, start: Pos, end: Pos, text: &str) -> Pos {
        let (start, end) = (self.clamp(start), self.clamp(end));
        let first = &self.lines[start.line];
        let prefix = first[..byte_at(first, start.col)].to_string();
        let last = &self.lines[end.line];
        let suffix = last[byte_at(last, end.col)..].to_string();
        let mut pieces: Vec<String> = text.split('\n').map(str::to_string).collect();
        let last_piece_chars = char_count(pieces.last().map(String::as_str).unwrap_or(""));
        let end_line = start.line + pieces.len() - 1;
        let end_col = if pieces.len() == 1 { start.col + last_piece_chars } else { last_piece_chars };
        pieces[0] = format!("{prefix}{}", pieces[0]);
        if let Some(tail) = pieces.last_mut() {
            tail.push_str(&suffix);
        }
        let removed_lines = end.line - start.line + 1;
        let added_lines = pieces.len();
        self.lines.splice(start.line..=end.line, pieces);
        if removed_lines != added_lines {
            let shift = added_lines as isize - removed_lines as isize;
            let moved: BTreeSet<usize> = self
                .folded
                .iter()
                .filter_map(|&line| {
                    if line <= start.line {
                        Some(line)
                    } else if line > end.line {
                        Some((line as isize + shift).max(0) as usize)
                    } else {
                        None
                    }
                })
                .collect();
            self.folded = moved;
            let marks: BTreeSet<usize> = self
                .marks
                .iter()
                .map(|&line| {
                    if line <= start.line {
                        line
                    } else if line > end.line {
                        (line as isize + shift).max(0) as usize
                    } else {
                        start.line
                    }
                })
                .collect();
            self.marks = marks;
        }
        self.version += 1;
        self.edited_from = Some(self.edited_from.map_or(start.line, |line| line.min(start.line)));
        self.log.push((start, end, Pos::new(end_line, end_col)));
        Pos::new(end_line, end_col)
    }

    fn edit(&mut self, start: Pos, end: Pos, text: &str, kind: Kind) {
        let (start, end) = (self.clamp(start), self.clamp(end));
        let removed = self.slice(start, end);
        if removed.is_empty() && text.is_empty() {
            return;
        }
        if !self.batch {
            self.group += 1;
        }
        let before = (self.cursor, self.anchor);
        let after_pos = self.raw_replace(start, end, text);
        self.cursor = after_pos;
        self.anchor = after_pos;
        self.redo.clear();
        self.last_edit = Some(Instant::now());
        self.preferred_x = None;
        if let Some(last) = self.undo.last_mut() {
            let mergeable = last.kind == kind
                && kind != Kind::Other
                && self.extras.is_empty()
                && last.time.elapsed() < Duration::from_millis(1200)
                && !text.contains('\n');
            if mergeable && kind == Kind::Typing && removed.is_empty() && last.after.0 == start {
                last.inserted.push_str(text);
                last.after = (after_pos, after_pos);
                last.time = Instant::now();
                self.reveal = true;
                return;
            }
            if mergeable && kind == Kind::Deleting && text.is_empty() && last.inserted.is_empty() {
                if end == last.at {
                    last.removed = format!("{removed}{}", last.removed);
                    last.at = start;
                    last.after = (after_pos, after_pos);
                    last.time = Instant::now();
                    self.reveal = true;
                    return;
                }
                if start == last.at {
                    last.removed.push_str(&removed);
                    last.after = (after_pos, after_pos);
                    last.time = Instant::now();
                    self.reveal = true;
                    return;
                }
            }
        }
        self.undo.push(Change { at: start, removed, inserted: text.to_string(), before, after: (after_pos, after_pos), kind, time: Instant::now(), group: self.group });
        if self.undo.len() > 5000 {
            self.undo.remove(0);
        }
        self.reveal = true;
    }

    fn end_of(start: Pos, text: &str) -> Pos {
        let pieces: Vec<&str> = text.split('\n').collect();
        let last = char_count(pieces.last().copied().unwrap_or(""));
        if pieces.len() == 1 { Pos::new(start.line, start.col + last) } else { Pos::new(start.line + pieces.len() - 1, last) }
    }

    pub fn next_diff(&mut self, forward: bool) -> bool {
        let line = self.cursor.line;
        let mut starts: Vec<usize> = self.diff.keys().copied().filter(|line| !self.diff.contains_key(&line.wrapping_sub(1))).collect();
        starts.sort();
        let target = if forward {
            starts.iter().find(|start| **start > line).or_else(|| starts.first()).copied()
        } else {
            starts.iter().rev().find(|start| **start < line).or_else(|| starts.last()).copied()
        };
        match target {
            Some(target) => {
                self.select(Pos::new(target, 0), Pos::new(target, 0));
                true
            },
            None => false,
        }
    }

    pub fn go_to_bracket(&mut self) -> bool {
        match self.matching_bracket() {
            Some((_, target)) => {
                self.select(target, target);
                true
            },
            None => false,
        }
    }

    pub fn indent_selection(&mut self, outdent: bool, tab: usize) {
        let prefs = Prefs { tab_width: tab, spaces: None, autocomplete: false, guides: false, dark: false, auto_close: false, minimap: false };
        self.indent_lines(outdent, &prefs);
        self.focus = true;
    }

    pub fn undo_clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    pub fn undo(&mut self) {
        self.extras.clear();
        let Some(group) = self.undo.last().map(|change| change.group) else {
            return;
        };
        while self.undo.last().is_some_and(|change| change.group == group) {
            if let Some(change) = self.undo.pop() {
                let end = Self::end_of(change.at, &change.inserted);
                self.raw_replace(change.at, end, &change.removed);
                self.cursor = change.before.0;
                self.anchor = change.before.1;
                self.redo.push(change);
            }
        }
        self.cursor = self.clamp(self.cursor);
        self.anchor = self.clamp(self.anchor);
        self.reveal = true;
        self.last_edit = Some(Instant::now());
    }

    pub fn redo(&mut self) {
        self.extras.clear();
        let Some(group) = self.redo.last().map(|change| change.group) else {
            return;
        };
        while self.redo.last().is_some_and(|change| change.group == group) {
            if let Some(change) = self.redo.pop() {
                let end = Self::end_of(change.at, &change.removed);
                self.raw_replace(change.at, end, &change.inserted);
                self.cursor = change.after.0;
                self.anchor = change.after.1;
                self.undo.push(change);
            }
        }
        self.cursor = self.clamp(self.cursor);
        self.anchor = self.clamp(self.anchor);
        self.reveal = true;
        self.last_edit = Some(Instant::now());
    }

    fn shift_pos(pos: Pos, start: Pos, old_end: Pos, new_end: Pos) -> Pos {
        if pos < start {
            return pos;
        }
        if pos < old_end {
            return new_end;
        }
        if pos.line == old_end.line {
            Pos::new(new_end.line, new_end.col + (pos.col - old_end.col))
        } else {
            Pos::new(pos.line - old_end.line + new_end.line, pos.col)
        }
    }

    pub fn caret_count(&self) -> usize {
        1 + self.extras.len()
    }

    fn each_caret(&mut self, action: impl FnMut(&mut Self, usize)) {
        self.each_caret_grouped(false, action);
    }

    fn type_everywhere(&mut self, text: &str, prefs: &Prefs) {
        let word = text.chars().all(is_word);
        self.each_caret_grouped(word, |view, _| view.type_text(text, prefs));
    }

    fn each_caret_grouped(&mut self, typing: bool, mut action: impl FnMut(&mut Self, usize)) {
        let mut carets: Vec<(usize, Pos, Pos)> = std::iter::once((0, self.cursor, self.anchor))
            .chain(self.extras.iter().enumerate().map(|(index, (cursor, anchor))| (index + 1, *cursor, *anchor)))
            .collect();
        let mut order: Vec<(usize, Pos)> = carets.iter().map(|(index, cursor, anchor)| (*index, (*cursor).min(*anchor))).collect();
        order.sort_by_key(|(_, pos)| *pos);
        let rank: std::collections::HashMap<usize, usize> = order.iter().enumerate().map(|(rank, (index, _))| (*index, rank)).collect();
        carets.sort_by(|a, b| b.1.max(b.2).cmp(&a.1.max(a.2)));
        let continuing = typing
            && !self.extras.is_empty()
            && self.typing_group.is_some_and(|(group, when)| group == self.group && when.elapsed() < Duration::from_millis(1200));
        if !continuing {
            self.group += 1;
        }
        self.batch = true;
        let single = carets.len() == 1;
        let mut done: Vec<(usize, Pos, Pos)> = Vec::with_capacity(carets.len());
        for (index, cursor, anchor) in carets {
            self.cursor = self.clamp(cursor);
            self.anchor = self.clamp(anchor);
            if !single {
                self.preferred_x = None;
            }
            self.log.clear();
            action(self, rank.get(&index).copied().unwrap_or(0));
            let changes = std::mem::take(&mut self.log);
            for (start, old_end, new_end) in changes {
                for entry in done.iter_mut() {
                    entry.1 = Self::shift_pos(entry.1, start, old_end, new_end);
                    entry.2 = Self::shift_pos(entry.2, start, old_end, new_end);
                }
            }
            done.push((index, self.cursor, self.anchor));
        }
        self.batch = false;
        self.typing_group = if typing { Some((self.group, Instant::now())) } else { None };
        let primary = done.iter().find(|(index, _, _)| *index == 0).map(|(_, cursor, anchor)| (*cursor, *anchor)).unwrap_or((self.cursor, self.anchor));
        self.cursor = primary.0;
        self.anchor = primary.1;
        self.extras = done.into_iter().filter(|(index, _, _)| *index != 0).map(|(_, cursor, anchor)| (cursor, anchor)).collect();
        self.normalize_carets();
    }

    fn normalize_carets(&mut self) {
        let primary = (self.cursor, self.anchor);
        let mut all: Vec<(Pos, Pos)> = std::iter::once(primary).chain(self.extras.iter().copied()).map(|(c, a)| (self.clamp(c), self.clamp(a))).collect();
        all.sort_by_key(|(cursor, anchor)| (*cursor).min(*anchor));
        let mut merged: Vec<(Pos, Pos)> = Vec::new();
        for caret in all {
            if let Some(last) = merged.last() {
                let last_end = last.0.max(last.1);
                let start = caret.0.min(caret.1);
                if start < last_end || (start == last_end && caret.0 == caret.1 && last.0 == last.1) {
                    continue;
                }
            }
            merged.push(caret);
        }
        let primary_index = merged.iter().position(|caret| *caret == (self.clamp(primary.0), self.clamp(primary.1))).unwrap_or(merged.len() - 1);
        let (cursor, anchor) = merged.remove(primary_index);
        self.cursor = cursor;
        self.anchor = anchor;
        self.extras = merged;
    }

    pub fn selections(&self) -> Vec<(Pos, Pos)> {
        let mut all: Vec<(Pos, Pos)> = std::iter::once((self.cursor, self.anchor))
            .chain(self.extras.iter().copied())
            .map(|(cursor, anchor)| if cursor <= anchor { (cursor, anchor) } else { (anchor, cursor) })
            .collect();
        all.sort();
        all
    }

    pub fn add_caret_vertical(&mut self, down: bool, tab: usize) {
        let carets: Vec<Pos> = std::iter::once(self.cursor).chain(self.extras.iter().map(|(cursor, _)| *cursor)).collect();
        let edge = if down { carets.iter().max() } else { carets.iter().min() }.copied().unwrap_or(self.cursor);
        let index = self.visible_index(edge.line) as isize + if down { 1 } else { -1 };
        if index < 0 || index as usize >= self.visible.len() {
            return;
        }
        let line = self.visible[index as usize];
        let display = self.col_to_display(self.cursor.line, self.cursor.col, tab);
        let pos = Pos::new(line, self.display_to_col(line, display, tab));
        self.extras.push((self.cursor, self.anchor));
        self.cursor = pos;
        self.anchor = pos;
        self.normalize_carets();
        self.reveal = true;
    }

    pub fn select_all_occurrences(&mut self) -> usize {
        let needle = if self.has_selection() && self.selection().0.line == self.selection().1.line {
            self.selected_text()
        } else {
            let (start, end) = self.word_bounds(self.cursor);
            self.slice(start, end)
        };
        if needle.trim().is_empty() {
            return 0;
        }
        let mut found = Vec::new();
        for (line, text) in self.lines.iter().enumerate() {
            let mut from = 0;
            while let Some(at) = text[from..].find(&needle) {
                let start = from + at;
                let col = char_count(&text[..start]);
                found.push((Pos::new(line, col + char_count(&needle)), Pos::new(line, col)));
                from = start + needle.len().max(1);
                if found.len() > 5000 {
                    break;
                }
            }
        }
        if found.is_empty() {
            return 0;
        }
        let count = found.len();
        let (cursor, anchor) = found.remove(0);
        self.cursor = cursor;
        self.anchor = anchor;
        self.extras = found;
        self.normalize_carets();
        count
    }

    fn column_select(&mut self, from: Pos, to: Pos, tab: usize) {
        let first = from.line.min(to.line);
        let last = from.line.max(to.line);
        let a = self.col_to_display(from.line, from.col, tab);
        let b = self.col_to_display(to.line, to.col, tab);
        let mut carets = Vec::new();
        for line in first..=last {
            if !self.visible.contains(&line) {
                continue;
            }
            let anchor = Pos::new(line, self.display_to_col(line, a, tab));
            let cursor = Pos::new(line, self.display_to_col(line, b, tab));
            carets.push((cursor, anchor));
        }
        if carets.is_empty() {
            return;
        }
        let primary = if to.line >= from.line { carets.pop() } else { Some(carets.remove(0)) };
        if let Some((cursor, anchor)) = primary {
            self.cursor = cursor;
            self.anchor = anchor;
        }
        self.extras = carets;
    }

    fn copy_text(&self) -> String {
        if self.extras.is_empty() {
            return if self.has_selection() { self.selected_text() } else { format!("{}\n", self.lines[self.cursor.line]) };
        }
        self.selections().into_iter().map(|(start, end)| self.slice(start, end)).collect::<Vec<_>>().join("\n")
    }

    pub fn replace_all_text(&mut self, text: &str) {
        let end = Pos::new(self.lines.len() - 1, self.line_len(self.lines.len() - 1));
        let cursor = self.cursor;
        self.edit(Pos::default(), end, text, Kind::Other);
        self.cursor = self.clamp(cursor);
        self.anchor = self.cursor;
    }

    pub fn replace_range(&mut self, start: Pos, end: Pos, text: &str) {
        self.edit(start, end, text, Kind::Other);
    }

    pub fn insert(&mut self, text: &str) {
        let (start, end) = self.selection();
        let kind = if text.chars().count() == 1 && !text.contains('\n') { Kind::Typing } else { Kind::Other };
        self.edit(start, end, text, kind);
    }

    pub fn select(&mut self, anchor: Pos, cursor: Pos) {
        self.anchor = self.clamp(anchor);
        self.cursor = self.clamp(cursor);
        self.unfold_line(self.cursor.line);
        self.reveal = true;
    }

    pub fn select_all(&mut self) {
        let last = self.lines.len() - 1;
        self.anchor = Pos::default();
        self.cursor = Pos::new(last, self.line_len(last));
    }

    pub fn offset_of(&self, pos: Pos) -> usize {
        let pos = self.clamp(pos);
        let mut offset = 0;
        for line in &self.lines[..pos.line] {
            offset += line.len() + 1;
        }
        offset + byte_at(&self.lines[pos.line], pos.col)
    }

    pub fn line_starts(&self) -> Vec<usize> {
        let mut starts = Vec::with_capacity(self.lines.len());
        let mut offset = 0;
        for line in &self.lines {
            starts.push(offset);
            offset += line.len() + 1;
        }
        starts
    }

    pub fn pos_of(&self, starts: &[usize], offset: usize) -> Pos {
        let line = match starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        };
        let text = &self.lines[line];
        let within = (offset - starts[line]).min(text.len());
        let mut boundary = within;
        while !text.is_char_boundary(boundary) {
            boundary -= 1;
        }
        Pos::new(line, char_count(&text[..boundary]))
    }

    pub fn indent_unit(&self, prefs: &Prefs) -> String {
        if let Some(unit) = &self.indent_unit {
            return unit.clone();
        }
        let spaces = prefs.spaces.unwrap_or(true);
        if spaces { " ".repeat(prefs.tab_width) } else { "\t".into() }
    }

    pub fn detect_indent(&mut self) {
        let mut tabs = 0;
        let mut widths = [0usize; 9];
        let mut previous = 0usize;
        for line in self.lines.iter().take(4000) {
            if line.trim().is_empty() {
                continue;
            }
            if line.starts_with('\t') {
                tabs += 1;
                continue;
            }
            let spaces = line.len() - line.trim_start_matches(' ').len();
            let delta = spaces.abs_diff(previous);
            if (2..=8).contains(&delta) {
                widths[delta] += 1;
            }
            previous = spaces;
        }
        let space_lines: usize = widths.iter().sum();
        if tabs > space_lines && tabs > 0 {
            self.indent_unit = Some("\t".into());
        } else if space_lines > 0 {
            let width = (2..=8).max_by_key(|width| widths[*width]).unwrap_or(4);
            self.indent_unit = Some(" ".repeat(width));
        }
    }

    fn leading(&self, line: usize) -> String {
        self.lines[line].chars().take_while(|c| *c == ' ' || *c == '\t').collect()
    }

    fn display_cols(text: &str, tab: usize) -> usize {
        let mut cols = 0;
        for c in text.chars() {
            cols = if c == '\t' { (cols / tab + 1) * tab } else { cols + 1 };
        }
        cols
    }

    fn col_to_display(&self, line: usize, col: usize, tab: usize) -> usize {
        let text = &self.lines[line];
        let mut cols = 0;
        for c in text.chars().take(col) {
            cols = if c == '\t' { (cols / tab + 1) * tab } else { cols + 1 };
        }
        cols
    }

    fn display_to_col(&self, line: usize, display: usize, tab: usize) -> usize {
        let text = &self.lines[line];
        let mut cols = 0;
        for (index, c) in text.chars().enumerate() {
            let next = if c == '\t' { (cols / tab + 1) * tab } else { cols + 1 };
            if display < next {
                return if display - cols > (next - cols) / 2 { index + 1 } else { index };
            }
            cols = next;
        }
        char_count(text)
    }

    fn compute_folds(&mut self) {
        if self.fold_version == self.version {
            return;
        }
        self.fold_version = self.version;
        let count = self.lines.len();
        let mut ends = vec![None; count];
        if count > 400_000 {
            self.fold_ends = ends;
            return;
        }
        if languages::indent_folding(self.language) || matches!(self.language.name, "HTML" | "XML") {
            let indents: Vec<Option<usize>> =
                self.lines.iter().map(|line| if line.trim().is_empty() { None } else { Some(Self::display_cols(&self.leading_of(line), 4)) }).collect();
            let mut stack: Vec<(usize, usize)> = Vec::new();
            let mut last_content = 0;
            for (index, indent) in indents.iter().enumerate() {
                let Some(indent) = *indent else {
                    continue;
                };
                while let Some(&(open, open_indent)) = stack.last() {
                    if indent <= open_indent {
                        stack.pop();
                        if last_content > open {
                            ends[open] = Some(last_content);
                        }
                    } else {
                        break;
                    }
                }
                stack.push((index, indent));
                last_content = index;
            }
            while let Some((open, _)) = stack.pop() {
                if last_content > open {
                    ends[open] = Some(last_content);
                }
            }
        } else {
            let line_markers: Vec<&str> = self.language.line_comments.iter().map(|marker| marker.trim_end()).filter(|marker| !marker.is_empty()).collect();
            let block = self.language.block_comment;
            let quotes: Vec<char> = self.language.strings.chars().collect();
            let mut stack: Vec<(char, usize)> = Vec::new();
            let mut in_block = false;
            for (index, line) in self.lines.iter().enumerate() {
                let mut chars = line.char_indices().peekable();
                let mut quote: Option<char> = None;
                while let Some((byte, c)) = chars.next() {
                    let rest = &line[byte..];
                    if in_block {
                        if let Some((_, close)) = block {
                            if rest.starts_with(close) {
                                in_block = false;
                                for _ in 1..close.chars().count() {
                                    chars.next();
                                }
                            }
                        }
                        continue;
                    }
                    if let Some(open_quote) = quote {
                        if c == '\\' {
                            chars.next();
                        } else if c == open_quote {
                            quote = None;
                        }
                        continue;
                    }
                    if line_markers.iter().any(|marker| rest.starts_with(marker)) {
                        break;
                    }
                    if let Some((open, _)) = block {
                        if rest.starts_with(open) {
                            in_block = true;
                            for _ in 1..open.chars().count() {
                                chars.next();
                            }
                            continue;
                        }
                    }
                    if quotes.contains(&c) {
                        quote = Some(c);
                        continue;
                    }
                    match c {
                        '{' | '[' | '(' => stack.push((c, index)),
                        '}' | ']' | ')' => {
                            let wanted = match c {
                                '}' => '{',
                                ']' => '[',
                                _ => '(',
                            };
                            if let Some(position) = stack.iter().rposition(|(open, _)| *open == wanted) {
                                let (_, open_line) = stack[position];
                                stack.truncate(position);
                                if index > open_line + 1 {
                                    let end = index - 1;
                                    if ends[open_line].is_none_or(|current: usize| current < end) {
                                        ends[open_line] = Some(end);
                                    }
                                }
                            }
                        },
                        _ => {},
                    }
                }
                if stack.len() > 10_000 {
                    stack.clear();
                }
            }
        }
        self.fold_ends = ends;
        let valid: BTreeSet<usize> = self.folded.iter().copied().filter(|line| self.fold_ends.get(*line).copied().flatten().is_some()).collect();
        self.folded = valid;
    }

    fn leading_of(&self, line: &str) -> String {
        line.chars().take_while(|c| *c == ' ' || *c == '\t').collect()
    }

    pub fn fold_end(&self, line: usize) -> Option<usize> {
        self.fold_ends.get(line).copied().flatten()
    }

    pub fn toggle_fold(&mut self, line: usize) {
        self.compute_folds();
        if self.folded.remove(&line) {
            return;
        }
        if self.fold_end(line).is_some() {
            self.folded.insert(line);
            if let Some(end) = self.fold_end(line) {
                if (line + 1..=end).contains(&self.cursor.line) {
                    self.cursor = Pos::new(line, self.line_len(line));
                    self.anchor = self.cursor;
                }
            }
        }
    }

    pub fn fold_all(&mut self, fold: bool) {
        self.compute_folds();
        if fold {
            self.folded = (0..self.lines.len()).filter(|line| self.fold_end(*line).is_some()).collect();
            let cursor_line = self.visible_start(self.cursor.line);
            self.cursor = Pos::new(cursor_line, 0);
            self.anchor = self.cursor;
        } else {
            self.folded.clear();
        }
    }

    pub fn fold_at_cursor(&mut self, fold: bool) {
        self.compute_folds();
        let line = self.cursor.line;
        if fold {
            let mut candidate = None;
            for start in (0..=line).rev() {
                if let Some(end) = self.fold_end(start) {
                    if start == line || end >= line {
                        candidate = Some(start);
                        break;
                    }
                }
            }
            if let Some(start) = candidate {
                if !self.folded.contains(&start) {
                    self.toggle_fold(start);
                }
            }
        } else {
            self.unfold_line(line);
            self.folded.remove(&line);
        }
    }

    fn unfold_line(&mut self, line: usize) {
        let hiding: Vec<usize> = self.folded.iter().copied().filter(|start| self.fold_end(*start).is_some_and(|end| *start < line && line <= end)).collect();
        for start in hiding {
            self.folded.remove(&start);
        }
    }

    fn visible_start(&self, line: usize) -> usize {
        let mut result = line;
        for &start in &self.folded {
            if start >= line {
                break;
            }
            if self.fold_end(start).is_some_and(|end| line <= end) {
                result = result.min(start);
            }
        }
        result
    }

    fn compute_visible(&mut self) {
        let key = (self.version, self.folded.len() ^ self.folded.iter().fold(0usize, |hash, line| hash.wrapping_mul(31).wrapping_add(*line)));
        if self.visible_key == key && !self.visible.is_empty() {
            return;
        }
        self.visible_key = key;
        self.visible.clear();
        let mut line = 0;
        while line < self.lines.len() {
            self.visible.push(line);
            if self.folded.contains(&line) {
                if let Some(end) = self.fold_end(line) {
                    line = end + 1;
                    continue;
                }
            }
            line += 1;
        }
    }

    fn visible_index(&self, line: usize) -> usize {
        match self.visible.binary_search(&line) {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        }
    }

    fn compute_rows(&mut self, cols: usize, tab: usize) {
        let key = (self.version ^ (self.visible.len() as u64).rotate_left(17) ^ self.visible_key.1 as u64, cols, tab, self.wrap);
        if self.rows_key == key && self.rows.len() == self.visible.len() + 1 {
            return;
        }
        self.rows_key = key;
        self.rows.clear();
        self.rows.reserve(self.visible.len() + 1);
        let mut total = 0;
        self.rows.push(0);
        for &line in &self.visible {
            let count = if self.wrap { Self::display_cols(&self.lines[line], tab).max(1).div_ceil(cols.max(1)) } else { 1 };
            total += count;
            self.rows.push(total);
        }
    }

    fn word_bounds(&self, pos: Pos) -> (Pos, Pos) {
        let chars: Vec<char> = self.lines[pos.line].chars().collect();
        let mut start = pos.col.min(chars.len());
        let mut end = start;
        let class = |c: char| if is_word(c) { 0 } else if c.is_whitespace() { 1 } else { 2 };
        let target = if start < chars.len() { class(chars[start]) } else if start > 0 { class(chars[start - 1]) } else { 1 };
        while start > 0 && class(chars[start - 1]) == target {
            start -= 1;
        }
        while end < chars.len() && class(chars[end]) == target {
            end += 1;
        }
        (Pos::new(pos.line, start), Pos::new(pos.line, end))
    }

    fn word_left(&self, pos: Pos) -> Pos {
        if pos.col == 0 {
            if pos.line == 0 {
                return pos;
            }
            return Pos::new(pos.line - 1, self.line_len(pos.line - 1));
        }
        let chars: Vec<char> = self.lines[pos.line].chars().collect();
        let mut col = pos.col.min(chars.len());
        while col > 0 && chars[col - 1].is_whitespace() {
            col -= 1;
        }
        if col > 0 && is_word(chars[col - 1]) {
            while col > 0 && is_word(chars[col - 1]) {
                col -= 1;
            }
        } else if col > 0 {
            while col > 0 && !is_word(chars[col - 1]) && !chars[col - 1].is_whitespace() {
                col -= 1;
            }
        }
        Pos::new(pos.line, col)
    }

    fn word_right(&self, pos: Pos) -> Pos {
        let length = self.line_len(pos.line);
        if pos.col >= length {
            if pos.line + 1 >= self.lines.len() {
                return pos;
            }
            return Pos::new(pos.line + 1, 0);
        }
        let chars: Vec<char> = self.lines[pos.line].chars().collect();
        let mut col = pos.col;
        if is_word(chars[col]) {
            while col < chars.len() && is_word(chars[col]) {
                col += 1;
            }
        } else if !chars[col].is_whitespace() {
            while col < chars.len() && !is_word(chars[col]) && !chars[col].is_whitespace() {
                col += 1;
            }
        }
        while col < chars.len() && chars[col].is_whitespace() {
            col += 1;
        }
        Pos::new(pos.line, col)
    }

    fn step_left(&self, pos: Pos) -> Pos {
        if pos.col > 0 {
            Pos::new(pos.line, pos.col - 1)
        } else if pos.line > 0 {
            let line = self.visible[self.visible_index(pos.line).saturating_sub(1)];
            let line = if line == pos.line && pos.line > 0 { pos.line - 1 } else { line };
            Pos::new(line, self.line_len(line))
        } else {
            pos
        }
    }

    fn step_right(&self, pos: Pos) -> Pos {
        if pos.col < self.line_len(pos.line) {
            Pos::new(pos.line, pos.col + 1)
        } else {
            let index = self.visible_index(pos.line);
            match self.visible.get(index + 1) {
                Some(&line) => Pos::new(line, 0),
                None => pos,
            }
        }
    }

    fn vertical(&mut self, pos: Pos, delta: isize, cols: usize, tab: usize) -> Pos {
        let display = self.col_to_display(pos.line, pos.col, tab);
        let x = *self.preferred_x.get_or_insert(display);
        if self.wrap && cols > 0 {
            let row_in_line = display / cols;
            let index = self.visible_index(pos.line);
            let global = self.rows[index] + row_in_line;
            let target = (global as isize + delta).clamp(0, *self.rows.last().unwrap_or(&1) as isize - 1) as usize;
            let line_index = match self.rows.binary_search(&target) {
                Ok(found) => found.min(self.visible.len() - 1),
                Err(found) => found.saturating_sub(1),
            };
            let line = self.visible[line_index];
            let row = target - self.rows[line_index];
            return Pos::new(line, self.display_to_col(line, row * cols + x % cols, tab));
        }
        let index = self.visible_index(pos.line) as isize + delta;
        let index = index.clamp(0, self.visible.len() as isize - 1) as usize;
        let line = self.visible[index];
        Pos::new(line, self.display_to_col(line, x, tab))
    }

    fn smart_home(&self, pos: Pos) -> Pos {
        let first = self.lines[pos.line].chars().take_while(|c| c.is_whitespace()).count();
        if pos.col == first { Pos::new(pos.line, 0) } else { Pos::new(pos.line, first) }
    }

    fn move_to(&mut self, pos: Pos, extend: bool) {
        self.cursor = self.clamp(pos);
        if !extend {
            self.anchor = self.cursor;
        }
        self.reveal = true;
    }

    fn line_span(&self) -> (usize, usize, bool) {
        if !self.has_selection() {
            let mut last = self.lines.len() - 1;
            if last > 0 && self.lines[last].is_empty() {
                last -= 1;
            }
            return (0, last, false);
        }
        let (start, end) = self.selection();
        let last = if end.col == 0 && end.line > start.line { end.line - 1 } else { end.line };
        (start.line, last, true)
    }

    pub fn transform_lines(&mut self, change: impl FnOnce(Vec<String>, usize) -> Vec<String>, tab: usize) -> usize {
        let (first, last, selected) = self.line_span();
        let before: Vec<String> = self.lines[first..=last].to_vec();
        let count = before.len();
        let after = change(before.clone(), tab);
        if after == before {
            return 0;
        }
        let changed = after.len().abs_diff(count).max(after.iter().zip(before.iter()).filter(|(a, b)| a != b).count());
        let end_col = self.line_len(last);
        let joined = after.join("\n");
        self.edit(Pos::new(first, 0), Pos::new(last, end_col), &joined, Kind::Other);
        let new_last = first + after.len().saturating_sub(1);
        if selected {
            self.anchor = Pos::new(first, 0);
            self.cursor = Pos::new(new_last, self.line_len(new_last));
        } else {
            self.cursor = self.clamp(self.cursor);
            self.anchor = self.cursor;
        }
        changed.max(1)
    }

    pub fn line_operation(&mut self, name: &str, tab: usize) -> usize {
        let expand = |line: &str, tab: usize| -> String {
            let mut out = String::new();
            let mut col = 0;
            for c in line.chars() {
                if c == '\t' {
                    let next = (col / tab + 1) * tab;
                    out.extend(std::iter::repeat_n(' ', next - col));
                    col = next;
                } else {
                    out.push(c);
                    col += 1;
                }
            }
            out
        };
        match name {
            "sort" => self.transform_lines(|mut lines, _| {
                lines.sort();
                lines
            }, tab),
            "sort_desc" => self.transform_lines(|mut lines, _| {
                lines.sort_by(|a, b| b.cmp(a));
                lines
            }, tab),
            "sort_nocase" => self.transform_lines(|mut lines, _| {
                lines.sort_by_key(|line| line.to_lowercase());
                lines
            }, tab),
            "sort_numeric" => self.transform_lines(|mut lines, _| {
                let number = |line: &str| -> f64 {
                    let digits: String = line.trim_start().chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
                    digits.parse().unwrap_or(f64::MAX)
                };
                lines.sort_by(|a, b| number(a).partial_cmp(&number(b)).unwrap_or(std::cmp::Ordering::Equal));
                lines
            }, tab),
            "reverse" => self.transform_lines(|mut lines, _| {
                lines.reverse();
                lines
            }, tab),
            "unique" => self.transform_lines(|lines, _| {
                let mut seen = std::collections::HashSet::new();
                lines.into_iter().filter(|line| seen.insert(line.clone())).collect()
            }, tab),
            "remove_empty" => self.transform_lines(|lines, _| lines.into_iter().filter(|line| !line.trim().is_empty()).collect(), tab),
            "trim_trailing" => self.transform_lines(|lines, _| lines.into_iter().map(|line| line.trim_end().to_string()).collect(), tab),
            "trim_leading" => self.transform_lines(|lines, _| lines.into_iter().map(|line| line.trim_start().to_string()).collect(), tab),
            "join" => self.transform_lines(|lines, _| {
                let mut joined = String::new();
                for (index, line) in lines.iter().enumerate() {
                    if index == 0 {
                        joined.push_str(line.trim_end());
                    } else if !line.trim().is_empty() {
                        joined.push(' ');
                        joined.push_str(line.trim());
                    }
                }
                vec![joined]
            }, tab),
            "tabs_to_spaces" => self.transform_lines(move |lines, tab| lines.into_iter().map(|line| expand(&line, tab)).collect(), tab),
            "spaces_to_tabs" => self.transform_lines(|lines, tab| {
                lines
                    .into_iter()
                    .map(|line| {
                        let spaces = line.len() - line.trim_start_matches(' ').len();
                        format!("{}{}{}", "\t".repeat(spaces / tab), " ".repeat(spaces % tab), &line[spaces..])
                    })
                    .collect()
            }, tab),
            _ => 0,
        }
    }

    pub fn toggle_mark(&mut self) {
        let line = self.cursor.line;
        if !self.marks.remove(&line) {
            self.marks.insert(line);
        }
    }

    pub fn next_mark(&mut self, forward: bool) -> bool {
        let line = self.cursor.line;
        let target = if forward {
            self.marks.range(line + 1..).next().or_else(|| self.marks.iter().next()).copied()
        } else {
            self.marks.range(..line).next_back().or_else(|| self.marks.iter().next_back()).copied()
        };
        match target {
            Some(target) => {
                self.select(Pos::new(target, 0), Pos::new(target, 0));
                true
            },
            None => false,
        }
    }

    pub fn toggle_comment(&mut self) {
        let (start, end) = self.selection();
        let last = if end.col == 0 && end.line > start.line { end.line - 1 } else { end.line };
        let marker = self.language.line_comments.iter().map(|marker| marker.trim_end()).find(|marker| !marker.is_empty());
        let Some(marker) = marker else {
            if let Some((open, close)) = self.language.block_comment {
                let text = self.slice(Pos::new(start.line, 0), Pos::new(last, self.line_len(last)));
                let trimmed = text.trim();
                let replaced = if trimmed.starts_with(open) && trimmed.ends_with(close) {
                    let lead = &text[..text.len() - text.trim_start().len()];
                    format!("{lead}{}", trimmed[open.len()..trimmed.len() - close.len()].trim())
                } else {
                    let lead = &text[..text.len() - text.trim_start().len()];
                    format!("{lead}{open} {} {close}", text.trim_start())
                };
                self.edit(Pos::new(start.line, 0), Pos::new(last, self.line_len(last)), &replaced, Kind::Other);
                self.anchor = Pos::new(start.line, 0);
            }
            return;
        };
        let lines: Vec<String> = self.lines[start.line..=last].to_vec();
        let all_commented = lines.iter().filter(|line| !line.trim().is_empty()).all(|line| line.trim_start().starts_with(marker));
        let indent = lines.iter().filter(|line| !line.trim().is_empty()).map(|line| line.len() - line.trim_start().len()).min().unwrap_or(0);
        let changed: Vec<String> = lines
            .iter()
            .map(|line| {
                if line.trim().is_empty() {
                    return line.clone();
                }
                if all_commented {
                    let at = line.find(marker).unwrap_or(0);
                    let mut rest = &line[at + marker.len()..];
                    if rest.starts_with(' ') {
                        rest = &rest[1..];
                    }
                    format!("{}{rest}", &line[..at])
                } else {
                    let at = indent.min(line.len());
                    format!("{}{marker} {}", &line[..at], &line[at..])
                }
            })
            .collect();
        let end_col = self.line_len(last);
        self.edit(Pos::new(start.line, 0), Pos::new(last, end_col), &changed.join("\n"), Kind::Other);
        self.anchor = Pos::new(start.line, 0);
        self.cursor = Pos::new(last, self.line_len(last));
    }

    pub fn duplicate(&mut self) {
        if self.has_selection() {
            let text = self.selected_text();
            let (_, end) = self.selection();
            self.edit(end, end, &text, Kind::Other);
            return;
        }
        let line = self.cursor.line;
        let text = self.lines[line].clone();
        let col = self.cursor.col;
        let end = Pos::new(line, self.line_len(line));
        self.edit(end, end, &format!("\n{text}"), Kind::Other);
        self.move_to(Pos::new(line + 1, col), false);
    }

    pub fn delete_line(&mut self) {
        let (start, end) = self.selection();
        let last = end.line;
        if last + 1 < self.lines.len() {
            self.edit(Pos::new(start.line, 0), Pos::new(last + 1, 0), "", Kind::Other);
        } else if start.line > 0 {
            self.edit(Pos::new(start.line - 1, self.line_len(start.line - 1)), Pos::new(last, self.line_len(last)), "", Kind::Other);
        } else {
            self.edit(Pos::new(0, 0), Pos::new(last, self.line_len(last)), "", Kind::Other);
        }
    }

    pub fn move_lines(&mut self, down: bool) {
        let (start, end) = self.selection();
        let last = if end.col == 0 && end.line > start.line { end.line - 1 } else { end.line };
        if (!down && start.line == 0) || (down && last + 1 >= self.lines.len()) {
            return;
        }
        let (cursor, anchor) = (self.cursor, self.anchor);
        let block = self.lines[start.line..=last].join("\n");
        if down {
            let below = self.lines[last + 1].clone();
            self.edit(Pos::new(start.line, 0), Pos::new(last + 1, self.line_len(last + 1)), &format!("{below}\n{block}"), Kind::Other);
            self.cursor = Pos::new(cursor.line + 1, cursor.col);
            self.anchor = Pos::new(anchor.line + 1, anchor.col);
        } else {
            let above = self.lines[start.line - 1].clone();
            self.edit(Pos::new(start.line - 1, 0), Pos::new(last, self.line_len(last)), &format!("{block}\n{above}"), Kind::Other);
            self.cursor = Pos::new(cursor.line - 1, cursor.col);
            self.anchor = Pos::new(anchor.line - 1, anchor.col);
        }
    }

    pub fn change_case(&mut self, upper: bool) {
        if !self.has_selection() {
            return;
        }
        let (start, end) = self.selection();
        let text = self.selected_text();
        let changed = if upper { text.to_uppercase() } else { text.to_lowercase() };
        self.edit(start, end, &changed, Kind::Other);
        self.anchor = start;
    }

    fn indent_lines(&mut self, outdent: bool, prefs: &Prefs) {
        let unit = self.indent_unit(prefs);
        let (start, end) = self.selection();
        let last = if end.col == 0 && end.line > start.line { end.line - 1 } else { end.line };
        let width = if unit == "\t" { prefs.tab_width } else { unit.len() };
        let changed: Vec<String> = self.lines[start.line..=last]
            .iter()
            .map(|line| {
                if outdent {
                    if let Some(rest) = line.strip_prefix('\t') {
                        return rest.to_string();
                    }
                    let spaces = line.len() - line.trim_start_matches(' ').len();
                    line[spaces.min(width)..].to_string()
                } else if line.is_empty() {
                    line.clone()
                } else {
                    format!("{unit}{line}")
                }
            })
            .collect();
        let end_col = self.line_len(last);
        self.edit(Pos::new(start.line, 0), Pos::new(last, end_col), &changed.join("\n"), Kind::Other);
        self.anchor = Pos::new(start.line, 0);
        self.cursor = Pos::new(last, self.line_len(last));
    }

    fn newline(&mut self, prefs: &Prefs) {
        let unit = self.indent_unit(prefs);
        let (start, end) = self.selection();
        let line = &self.lines[start.line];
        let before: String = line.chars().take(start.col).collect();
        let after: String = self.lines[end.line].chars().skip(end.col).collect();
        let mut indent = self.leading(start.line);
        if indent.chars().count() > before.chars().count() {
            indent = before.clone();
        }
        let opener = before.trim_end().chars().last();
        let openers = languages::indent_openers(self.language);
        let opens = opener.is_some_and(|c| openers.contains(c));
        let closer = after.trim_start().chars().next();
        let pair = matches!((opener, closer), (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')')));
        let trimmed_after = after.trim_start().to_string();
        if pair {
            let text = format!("\n{indent}{unit}\n{indent}");
            self.edit(start, Pos::new(end.line, end.col + (char_count(&after) - char_count(&trimmed_after))), &text, Kind::Other);
            let line_number = start.line + 1;
            self.move_to(Pos::new(line_number, char_count(&indent) + char_count(&unit)), false);
        } else {
            let extra = if opens { unit } else { String::new() };
            let skip = char_count(&after) - char_count(&trimmed_after);
            self.edit(start, Pos::new(end.line, end.col + skip), &format!("\n{indent}{extra}"), Kind::Other);
        }
    }

    fn backspace(&mut self, word: bool, prefs: &Prefs) {
        if self.has_selection() {
            let (start, end) = self.selection();
            self.edit(start, end, "", Kind::Deleting);
            return;
        }
        let pos = self.cursor;
        if pos == Pos::default() {
            return;
        }
        if !word && prefs.auto_close && pos.col > 0 {
            let line: Vec<char> = self.lines[pos.line].chars().collect();
            let pair = (line.get(pos.col - 1).copied(), line.get(pos.col).copied());
            if matches!(pair, (Some('('), Some(')')) | (Some('['), Some(']')) | (Some('{'), Some('}')) | (Some('"'), Some('"')) | (Some('\''), Some('\'')) | (Some('`'), Some('`'))) {
                self.edit(Pos::new(pos.line, pos.col - 1), Pos::new(pos.line, pos.col + 1), "", Kind::Deleting);
                return;
            }
        }
        let start = if word {
            self.word_left(pos)
        } else {
            let before: String = self.lines[pos.line].chars().take(pos.col).collect();
            let unit = self.indent_unit(prefs);
            if pos.col > 0 && !before.is_empty() && before.chars().all(|c| c == ' ') && unit != "\t" {
                let width = unit.len();
                let remove = match pos.col % width {
                    0 => width,
                    rest => rest,
                };
                Pos::new(pos.line, pos.col - remove.min(pos.col))
            } else {
                self.step_left(pos)
            }
        };
        self.edit(start, pos, "", Kind::Deleting);
    }

    fn delete_forward(&mut self, word: bool) {
        if self.has_selection() {
            let (start, end) = self.selection();
            self.edit(start, end, "", Kind::Deleting);
            return;
        }
        let pos = self.cursor;
        let end = if word { self.word_right(pos) } else { self.step_right(pos) };
        if self.folded.contains(&pos.line) && pos.col == self.line_len(pos.line) {
            self.folded.remove(&pos.line);
        }
        self.edit(pos, end, "", Kind::Deleting);
    }

    fn type_text(&mut self, text: &str, prefs: &Prefs) {
        let mut chars = text.chars();
        if let (Some(c), None, true) = (chars.next(), chars.next(), prefs.auto_close) {
            let line: Vec<char> = self.lines[self.cursor.line].chars().collect();
            let next = line.get(self.cursor.col).copied();
            let previous = if self.cursor.col > 0 { line.get(self.cursor.col - 1).copied() } else { None };
            let prose = matches!(self.language.name, "Normal text" | "Markdown" | "txt2tags" | "LaTeX" | "TeX");
            let closer = match c {
                '(' => Some(')'),
                '[' => Some(']'),
                '{' => Some('}'),
                '"' if !prose => Some('"'),
                '\'' if !prose && !matches!(self.language.name, "Lisp" | "Scheme" | "Visual Basic" | "Rust") => Some('\''),
                '`' if !prose => Some('`'),
                _ => None,
            };
            if !self.has_selection() && matches!(c, ')' | ']' | '}' | '"' | '\'' | '`') && next == Some(c) {
                self.move_to(Pos::new(self.cursor.line, self.cursor.col + 1), false);
                return;
            }
            if let Some(closer) = closer {
                if self.has_selection() && self.selection().0.line == self.selection().1.line {
                    let (start, end) = self.selection();
                    let inner = self.selected_text();
                    self.edit(start, end, &format!("{c}{inner}{closer}"), Kind::Other);
                    self.anchor = Pos::new(start.line, start.col + 1);
                    self.cursor = Pos::new(start.line, start.col + 1 + char_count(&inner));
                    return;
                }
                let quote = c == closer;
                let next_ok = next.is_none_or(|next| next.is_whitespace() || matches!(next, ')' | ']' | '}' | ',' | ';' | ':' | '>'));
                let previous_ok = !quote || previous.is_none_or(|previous| !is_word(previous) && previous != c && previous != '\\');
                if !self.has_selection() && next_ok && previous_ok {
                    self.insert(&format!("{c}{closer}"));
                    self.move_to(Pos::new(self.cursor.line, self.cursor.col - 1), false);
                    return;
                }
            }
        }
        if text.len() == 1 && matches!(text, "}" | "]" | ")") && !self.has_selection() {
            let line = self.cursor.line;
            let before: String = self.lines[line].chars().take(self.cursor.col).collect();
            if !before.is_empty() && before.chars().all(|c| c == ' ' || c == '\t') {
                let unit = self.indent_unit(prefs);
                let reduced = if let Some(rest) = before.strip_suffix(&unit) { rest.to_string() } else { before.trim_end_matches('\t').to_string() };
                if reduced != before {
                    self.edit(Pos::new(line, 0), self.cursor, &reduced, Kind::Other);
                }
            }
        }
        self.insert(text);
    }

    fn word_prefix(&self) -> Option<(Pos, String)> {
        let pos = self.cursor;
        let chars: Vec<char> = self.lines[pos.line].chars().take(pos.col).collect();
        let mut start = chars.len();
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        if start == chars.len() {
            return None;
        }
        Some((Pos::new(pos.line, start), chars[start..].iter().collect()))
    }

    fn collect_words(&mut self) {
        if self.words.0 == self.version {
            return;
        }
        let mut set = std::collections::HashSet::new();
        let (from, to) = if self.lines.len() > 60_000 {
            (self.cursor.line.saturating_sub(5000), (self.cursor.line + 5000).min(self.lines.len()))
        } else {
            (0, self.lines.len())
        };
        for line in &self.lines[from..to] {
            for word in line.split(|c: char| !is_word(c)) {
                if word.chars().count() >= 3 && !word.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    set.insert(word.to_string());
                }
            }
        }
        for keyword in self.language.keywords.split_whitespace() {
            if keyword.chars().all(is_word) {
                set.insert(keyword.to_string());
            }
        }
        let mut words: Vec<String> = set.into_iter().collect();
        words.sort_by_key(|word| word.to_lowercase());
        self.words = (self.version, words);
    }

    pub fn open_completion(&mut self, forced: bool) {
        let Some((start, prefix)) = self.word_prefix() else {
            self.complete = None;
            return;
        };
        if !forced && prefix.chars().count() < 2 {
            self.complete = None;
            return;
        }
        self.collect_words();
        let after: String = self.lines[self.cursor.line].chars().skip(self.cursor.col).take_while(|c| is_word(*c)).collect();
        let current = format!("{prefix}{after}");
        let elsewhere = self.lines.iter().enumerate().any(|(index, line)| {
            let mut count = line.split(|c: char| !is_word(c)).filter(|word| *word == current).count();
            if index == self.cursor.line {
                count = count.saturating_sub(1);
            }
            count > 0
        });
        let lower = prefix.to_lowercase();
        let mut items: Vec<String> = self
            .words
            .1
            .iter()
            .filter(|word| word.to_lowercase().starts_with(&lower) && **word != prefix && (**word != current || elsewhere))
            .take(200)
            .cloned()
            .collect();
        items.sort_by_key(|word| (!word.starts_with(&prefix), word.len()));
        items.truncate(40);
        self.complete = if items.is_empty() { None } else { Some(Completion { start, items, selected: 0 }) };
    }

    fn accept_completion(&mut self) {
        if let Some(completion) = self.complete.take() {
            if let Some(item) = completion.items.get(completion.selected) {
                let start = completion.start;
                let end = self.cursor;
                self.edit(start, end, item, Kind::Other);
            }
        }
    }

    fn matching_bracket(&self) -> Option<(Pos, Pos)> {
        let pos = self.cursor;
        let line: Vec<char> = self.lines[pos.line].chars().collect();
        let candidates = [(pos.col, 0isize), (pos.col.wrapping_sub(1), 0)];
        for (col, _) in candidates {
            let Some(&c) = line.get(col) else {
                continue;
            };
            let (open, close, forward) = match c {
                '(' => ('(', ')', true),
                '[' => ('[', ']', true),
                '{' => ('{', '}', true),
                ')' => ('(', ')', false),
                ']' => ('[', ']', false),
                '}' => ('{', '}', false),
                _ => continue,
            };
            let mut depth = 0isize;
            let mut budget = 200_000usize;
            if forward {
                let mut line_index = pos.line;
                let mut start = col;
                while line_index < self.lines.len() {
                    for (index, ch) in self.lines[line_index].chars().enumerate().skip(start) {
                        budget = budget.saturating_sub(1);
                        if ch == open {
                            depth += 1;
                        } else if ch == close {
                            depth -= 1;
                            if depth == 0 {
                                return Some((Pos::new(pos.line, col), Pos::new(line_index, index)));
                            }
                        }
                    }
                    if budget == 0 {
                        return None;
                    }
                    line_index += 1;
                    start = 0;
                }
            } else {
                let mut line_index = pos.line as isize;
                let mut end = Some(col);
                while line_index >= 0 {
                    let chars: Vec<char> = self.lines[line_index as usize].chars().collect();
                    let upto = end.map(|end| end + 1).unwrap_or(chars.len()).min(chars.len());
                    for index in (0..upto).rev() {
                        budget = budget.saturating_sub(1);
                        let ch = chars[index];
                        if ch == close {
                            depth += 1;
                        } else if ch == open {
                            depth -= 1;
                            if depth == 0 {
                                return Some((Pos::new(pos.line, col), Pos::new(line_index as usize, index)));
                            }
                        }
                    }
                    if budget == 0 {
                        return None;
                    }
                    line_index -= 1;
                    end = None;
                }
            }
        }
        None
    }

    fn handle_key(&mut self, key: Key, modifiers: Modifiers, prefs: &Prefs, page_rows: usize, cols: usize, clipboard: &mut Option<String>) {
        if modifiers.command && modifiers.alt && matches!(key, Key::ArrowUp | Key::ArrowDown) {
            self.add_caret_vertical(key == Key::ArrowDown, prefs.tab_width.max(1));
            return;
        }
        if self.extras.is_empty() {
            self.group += 1;
            self.batch = true;
            self.key_single(key, modifiers, prefs, page_rows, cols, clipboard);
            self.batch = false;
            return;
        }
        self.complete = None;
        let per_caret = matches!(
            key,
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::Backspace | Key::Delete | Key::Enter | Key::Tab
        ) && !(modifiers.alt && matches!(key, Key::ArrowUp | Key::ArrowDown))
            && !(modifiers.command && matches!(key, Key::Home | Key::End));
        if key == Key::Escape {
            self.extras.clear();
            return;
        }
        if per_caret {
            self.each_caret(|view, _| {
                let mut ignored = None;
                view.key_single(key, modifiers, prefs, page_rows, cols, &mut ignored);
            });
            self.reveal = true;
            return;
        }
        self.extras.clear();
        self.key_single(key, modifiers, prefs, page_rows, cols, clipboard);
    }

    fn key_single(&mut self, key: Key, modifiers: Modifiers, prefs: &Prefs, page_rows: usize, cols: usize, clipboard: &mut Option<String>) {
        let extend = modifiers.shift;
        let tab = prefs.tab_width;
        if let Some(completion) = self.complete.as_mut() {
            match key {
                Key::ArrowDown => {
                    completion.selected = (completion.selected + 1) % completion.items.len();
                    return;
                },
                Key::ArrowUp => {
                    completion.selected = (completion.selected + completion.items.len() - 1) % completion.items.len();
                    return;
                },
                Key::Enter | Key::Tab => {
                    self.accept_completion();
                    return;
                },
                Key::Escape => {
                    self.complete = None;
                    return;
                },
                _ => self.complete = None,
            }
        }
        let vertical_key = matches!(key, Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown);
        if !vertical_key {
            self.preferred_x = None;
        }
        match key {
            Key::ArrowLeft => {
                let target = if modifiers.command {
                    self.word_left(self.cursor)
                } else if self.has_selection() && !extend {
                    self.selection().0
                } else {
                    self.step_left(self.cursor)
                };
                self.move_to(target, extend);
            },
            Key::ArrowRight => {
                let target = if modifiers.command {
                    self.word_right(self.cursor)
                } else if self.has_selection() && !extend {
                    self.selection().1
                } else {
                    self.step_right(self.cursor)
                };
                self.move_to(target, extend);
            },
            Key::ArrowUp if modifiers.alt => self.move_lines(false),
            Key::ArrowDown if modifiers.alt => self.move_lines(true),
            Key::ArrowUp => {
                let target = self.vertical(self.cursor, -1, cols, tab);
                self.move_to(target, extend);
            },
            Key::ArrowDown => {
                let target = self.vertical(self.cursor, 1, cols, tab);
                self.move_to(target, extend);
            },
            Key::PageUp => {
                let target = self.vertical(self.cursor, -(page_rows as isize), cols, tab);
                self.move_to(target, extend);
            },
            Key::PageDown => {
                let target = self.vertical(self.cursor, page_rows as isize, cols, tab);
                self.move_to(target, extend);
            },
            Key::Home if modifiers.command => self.move_to(Pos::default(), extend),
            Key::End if modifiers.command => {
                let last = self.lines.len() - 1;
                self.move_to(Pos::new(last, self.line_len(last)), extend);
            },
            Key::Home => {
                let target = self.smart_home(self.cursor);
                self.move_to(target, extend);
            },
            Key::End => {
                let target = Pos::new(self.cursor.line, self.line_len(self.cursor.line));
                self.move_to(target, extend);
            },
            Key::Backspace => self.backspace(modifiers.command, prefs),
            Key::Delete if modifiers.shift && !modifiers.command => {
                *clipboard = Some(self.cut_text());
            },
            Key::Delete => self.delete_forward(modifiers.command),
            Key::Enter if modifiers.command => {
                let end = Pos::new(self.cursor.line, self.line_len(self.cursor.line));
                self.move_to(end, false);
                self.newline(prefs);
            },
            Key::Enter => self.newline(prefs),
            Key::Tab => {
                let (start, end) = self.selection();
                if modifiers.shift || start.line != end.line {
                    self.indent_lines(modifiers.shift, prefs);
                } else {
                    let unit = self.indent_unit(prefs);
                    let text = if unit == "\t" {
                        unit
                    } else {
                        let display = self.col_to_display(self.cursor.line, self.cursor.col, tab);
                        " ".repeat(unit.len() - display % unit.len())
                    };
                    self.insert(&text);
                }
            },
            Key::A if modifiers.command => self.select_all(),
            Key::Z if modifiers.command && modifiers.shift => self.redo(),
            Key::Z if modifiers.command => self.undo(),
            Key::Y if modifiers.command => self.redo(),
            Key::Escape => {
                self.anchor = self.cursor;
            },
            _ => {},
        }
    }

    fn cut_text(&mut self) -> String {
        if self.has_selection() {
            let text = self.selected_text();
            let (start, end) = self.selection();
            self.edit(start, end, "", Kind::Other);
            text
        } else {
            let line = self.cursor.line;
            let text = format!("{}\n", self.lines[line]);
            self.delete_line();
            text
        }
    }

    fn dispatch(&mut self, event: Event, prefs: &Prefs, page_rows: usize, cols: usize, clipboard_out: &mut Option<String>, typed: &mut bool) {
                    match event {
                        Event::Text(text) => {
                            if self.complete.is_some() && (!text.chars().all(is_word) || !self.extras.is_empty()) {
                                self.complete = None;
                            }
                            self.type_everywhere(&text, prefs);
                            *typed = text.chars().all(is_word) && self.extras.is_empty();
                        },
                        Event::Ime(egui::ImeEvent::Commit(text)) => {
                            if !text.is_empty() {
                                self.each_caret(|view, _| view.type_text(&text, prefs));
                            }
                        },
                        Event::Copy => {
                            *clipboard_out = Some(self.copy_text());
                        },
                        Event::Cut => {
                            if self.extras.is_empty() {
                                *clipboard_out = Some(self.cut_text());
                            } else {
                                *clipboard_out = Some(self.copy_text());
                                self.each_caret(|view, _| {
                                    let (start, end) = view.selection();
                                    view.edit(start, end, "", Kind::Other);
                                });
                            }
                        },
                        Event::Paste(text) => {
                            let text = text.replace("\r\n", "\n").replace('\r', "\n");
                            self.complete = None;
                            let pieces: Vec<String> = text.trim_end_matches('\n').split('\n').map(str::to_string).collect();
                            if !self.extras.is_empty() && pieces.len() == self.caret_count() {
                                self.each_caret(|view, rank| {
                                    let (start, end) = view.selection();
                                    view.edit(start, end, &pieces[rank], Kind::Other);
                                });
                            } else {
                                self.each_caret(|view, _| {
                                    let (start, end) = view.selection();
                                    view.edit(start, end, &text, Kind::Other);
                                });
                            }
                        },
                        Event::Key { key, pressed: true, modifiers, .. } => {
                            let mut clip = None;
                            self.handle_key(key, modifiers, prefs, page_rows, cols, &mut clip);
                            if clip.is_some() {
                                *clipboard_out = clip;
                            }
                            if key == Key::Backspace && self.complete.is_none() && prefs.autocomplete && self.word_prefix().is_some_and(|(_, prefix)| prefix.chars().count() >= 2) {
                                *typed = false;
                            }
                        },
                        _ => {},
                    }
                }

    fn draw_map(&mut self, ui: &mut egui::Ui, rect: Rect, row_height: f32, prefs: &Prefs, background: Color32) {
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, background.lerp_to_gamma(if prefs.dark { Color32::BLACK } else { Color32::WHITE }, 0.25));
        let count = self.visible.len().max(1);
        let line_height = (rect.height() / count as f32).min(3.0);
        let weak = ui.visuals().weak_text_color();
        let step = ((count as f32 * line_height) / rect.height().max(1.0)).ceil().max(1.0) as usize;
        let mut index = 0;
        while index < self.visible.len() {
            let line = self.visible[index];
            let text = &self.lines[line];
            let indent = text.chars().take_while(|c| c.is_whitespace()).count().min(60);
            let length = text.trim_end().chars().count().saturating_sub(indent).min(110);
            if length > 0 {
                let color = self.cache.spans(line).and_then(|spans| spans.iter().find(|span| text.get(span.start..span.end).is_some_and(|piece| !piece.trim().is_empty())).map(|span| span.color)).unwrap_or(weak);
                let y = rect.min.y + index as f32 * line_height;
                let x = rect.min.x + 6.0 + indent as f32 * 0.75;
                painter.rect_filled(Rect::from_min_size(Pos2::new(x, y), Vec2::new(length as f32 * 0.75, (line_height * 0.7).max(1.0))), 0.0, color.gamma_multiply(0.75));
            }
            index += step;
        }
        let (offset, height) = self.map_state;
        let top = rect.min.y + (offset / row_height) * line_height;
        let span = (height / row_height) * line_height;
        let window = Rect::from_min_size(Pos2::new(rect.min.x, top), Vec2::new(rect.width(), span.max(8.0)));
        painter.rect_filled(window, 0.0, if prefs.dark { Color32::from_white_alpha(22) } else { Color32::from_black_alpha(22) });
        let response = ui.interact(rect, self.id.with("map"), Sense::click_and_drag());
        if let Some(point) = response.interact_pointer_pos() {
            if response.clicked() || response.dragged() {
                let index = ((point.y - rect.min.y) / line_height).max(0.0);
                self.scroll_to_y = Some((index * row_height - height / 2.0).max(0.0));
                ui.ctx().request_repaint();
            }
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
        }
    }

    fn pos_at(&self, point: Pos2, origin: Pos2, gutter: f32, char_width: f32, row_height: f32, cols: usize, tab: usize) -> Pos {
        let y = (point.y - origin.y).max(0.0);
        let row = (y / row_height) as usize;
        let total = *self.rows.last().unwrap_or(&1);
        let row = row.min(total.saturating_sub(1));
        let index = match self.rows.binary_search(&row) {
            Ok(found) => found.min(self.visible.len().saturating_sub(1)),
            Err(found) => found.saturating_sub(1),
        };
        let line = self.visible.get(index).copied().unwrap_or(0);
        let within = row - self.rows[index];
        let x = ((point.x - origin.x - gutter) / char_width).max(0.0);
        let display = (x + 0.5) as usize + if self.wrap { within * cols } else { 0 };
        let display = if self.wrap { display.min(within * cols + cols) } else { display };
        Pos::new(line, self.display_to_col(line, display, tab))
    }

    pub fn show(&mut self, ui: &mut egui::Ui, prefs: &Prefs) -> egui::Response {
        let font = FontId::monospace(13.5 * self.font_scale);
        let (char_width, row_height) = ui.fonts_mut(|fonts| (fonts.glyph_width(&font, '0'), fonts.row_height(&font) + 3.0 * self.font_scale));
        let tab = prefs.tab_width.max(1);
        self.compute_folds();
        self.compute_visible();
        if let Some(line) = self.edited_from.take() {
            self.cache.invalidate_from(line);
        }
        let digits = self.lines.len().to_string().len().max(3);
        let gutter = digits as f32 * char_width + 30.0;
        let full = ui.available_rect_before_wrap();
        let map_width = if prefs.minimap && full.width() > 500.0 { 100.0 } else { 0.0 };
        let map_rect = Rect::from_min_max(Pos2::new(full.max.x - map_width, full.min.y), full.max);
        if map_width > 0.0 {
            ui.set_max_width(full.width() - map_width);
        }
        let available = ui.available_size();
        let cols = (((available.x - gutter - 16.0) / char_width).floor() as usize).max(20);
        self.compute_rows(cols, tab);
        let total_rows = *self.rows.last().unwrap_or(&1);
        let longest = if self.wrap { 0 } else { self.visible.iter().map(|line| self.lines[*line].len()).max().unwrap_or(0) };
        let content = Vec2::new(
            if self.wrap { available.x } else { gutter + (longest as f32 + 4.0) * char_width + 40.0 },
            total_rows as f32 * row_height + available.y * 0.5,
        );
        let visuals = ui.visuals().clone();
        let background = highlight::background(prefs.dark).unwrap_or(visuals.extreme_bg_color);
        let plain = visuals.text_color();
        let mut response_out = None;
        let mut reveal_rect = None;
        let page_rows = ((available.y / row_height) as usize).saturating_sub(2).max(1);
        let mut scroll = if self.wrap { egui::ScrollArea::vertical() } else { egui::ScrollArea::both() };
        if let Some(y) = self.scroll_to_y.take() {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let mut clipboard_out: Option<String> = None;
        let scrolled = scroll.id_salt(self.id.with("scroll")).auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
            let origin = ui.min_rect().min;
            let (rect, _) = ui.allocate_exact_size(content, Sense::hover());
            let view = Rect::from_min_size(origin + viewport.min.to_vec2(), viewport.size());
            let text_area = Rect::from_min_max(Pos2::new(view.min.x + gutter, view.min.y), view.max);
            let response = ui.interact(text_area, self.id.with("text"), Sense::click_and_drag());
            let gutter_rect = Rect::from_min_max(view.min, Pos2::new(view.min.x + gutter, view.max.y));
            let gutter_response = ui.interact(gutter_rect, self.id.with("gutter"), Sense::click_and_drag());
            if self.focus {
                response.request_focus();
                self.focus = false;
            }
            let focused = response.has_focus();
            if focused {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(response.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
                });
            }

            if let Some(point) = gutter_response.interact_pointer_pos() {
                if gutter_response.clicked() || gutter_response.drag_started() {
                    let pos = self.pos_at(point, origin, gutter, char_width, row_height, cols, tab);
                    if point.x > view.min.x + gutter - 18.0 && self.fold_end(pos.line).is_some() && gutter_response.clicked() {
                        self.toggle_fold(pos.line);
                    } else {
                        let next = self.visible.get(self.visible_index(pos.line) + 1).copied();
                        let end = match next {
                            Some(line) => Pos::new(line, 0),
                            None => Pos::new(pos.line, self.line_len(pos.line)),
                        };
                        self.anchor = Pos::new(pos.line, 0);
                        self.cursor = end;
                        self.drag_anchor = Some(Pos::new(pos.line, 0));
                    }
                    response.request_focus();
                }
            }

            if let Some(point) = response.interact_pointer_pos() {
                let pos = self.pos_at(point, origin, gutter, char_width, row_height, cols, tab);
                let shift = ui.input(|input| input.modifiers.shift);
                let command = ui.input(|input| input.modifiers.command);
                let alt = ui.input(|input| input.modifiers.alt);
                if response.triple_clicked() {
                    self.extras.clear();
                    let next = self.visible.get(self.visible_index(pos.line) + 1).copied();
                    self.anchor = Pos::new(pos.line, 0);
                    self.cursor = match next {
                        Some(line) => Pos::new(line, 0),
                        None => Pos::new(pos.line, self.line_len(pos.line)),
                    };
                    self.drag_anchor = None;
                } else if response.double_clicked() && !command {
                    self.extras.clear();
                    let (start, end) = self.word_bounds(pos);
                    self.anchor = start;
                    self.cursor = end;
                    self.drag_anchor = None;
                } else if response.drag_started() || response.clicked() {
                    if ui.input(|input| input.pointer.primary_down() || input.pointer.primary_released()) {
                        self.complete = None;
                        self.preferred_x = None;
                        self.column_drag = alt && !command;
                        if command && !shift && response.clicked() {
                            self.extras.push((self.cursor, self.anchor));
                            self.cursor = pos;
                            self.anchor = pos;
                            self.normalize_carets();
                        } else if shift {
                            self.extras.clear();
                            self.cursor = pos;
                        } else {
                            self.extras.clear();
                            self.cursor = pos;
                            self.anchor = pos;
                        }
                        self.drag_anchor = Some(self.anchor);
                        response.request_focus();
                    }
                } else if response.dragged() && ui.input(|input| input.pointer.primary_down()) {
                    if let Some(anchor) = self.drag_anchor {
                        if self.column_drag {
                            self.column_select(anchor, pos, tab);
                        } else {
                            self.anchor = anchor;
                            self.cursor = pos;
                        }
                        self.reveal = true;
                    }
                }
            }
            if response.clicked_by(egui::PointerButton::Secondary) && !self.has_selection() {
                if let Some(point) = response.interact_pointer_pos() {
                    let pos = self.pos_at(point, origin, gutter, char_width, row_height, cols, tab);
                    self.cursor = pos;
                    self.anchor = pos;
                }
            }

            if focused {
                let events = ui.input(|input| input.events.clone());
                let mut typed = false;
                let command_held = ui.input(|input| input.modifiers.command && !input.modifiers.alt);
                for event in events {
                    let wanted = match &event {
                        Event::Text(text) => !command_held && text != "\n" && text != "\r",
                        Event::Ime(egui::ImeEvent::Commit(text)) => !text.is_empty(),
                        Event::Copy | Event::Cut | Event::Paste(_) => true,
                        Event::Key { pressed: true, .. } => true,
                        _ => false,
                    };
                    if !wanted {
                        continue;
                    }
                    if let Some(steps) = self.recording.as_mut() {
                        let skip = matches!(&event, Event::Copy) || matches!(&event, Event::Key { key: Key::R, modifiers, .. } if modifiers.command);
                        if !skip {
                            steps.push(event.clone());
                        }
                    }
                    self.dispatch(event, prefs, page_rows, cols, &mut clipboard_out, &mut typed);
                }
                if self.playback > 0 && self.recording.is_none() && !self.last_macro.is_empty() {
                    let steps = self.last_macro.clone();
                    let to_end = self.playback == usize::MAX;
                    let limit = if to_end { 100_000 } else { self.playback };
                    let mut ignored_clip = None;
                    let mut ignored_typed = false;
                    for _ in 0..limit {
                        let line_before = self.cursor.line;
                        for step in &steps {
                            self.dispatch(step.clone(), prefs, page_rows, cols, &mut ignored_clip, &mut ignored_typed);
                        }
                        if to_end && (self.cursor.line + 1 >= self.lines.len() || self.cursor.line <= line_before) {
                            break;
                        }
                    }
                    self.playback = 0;
                    self.complete = None;
                    self.reveal = true;
                }
                if typed && prefs.autocomplete {
                    self.open_completion(false);
                } else if typed {
                    self.complete = None;
                }
                if self.complete.is_some() {
                    match self.word_prefix() {
                        Some((start, _)) if self.complete.as_ref().is_some_and(|completion| completion.start == start) => {},
                        _ => self.complete = None,
                    }
                }
            }
            if self.version != self.cache_version {
                self.cache_version = self.version;
                self.compute_folds();
                self.compute_visible();
                self.compute_rows(cols, tab);
            }
            if !self.visible.contains(&self.cursor.line) {
                let line = self.visible_start(self.cursor.line);
                self.cursor = Pos::new(line, self.line_len(line).min(self.cursor.col));
                self.anchor = self.cursor;
            }

            let painter = ui.painter_at(view);
            painter.rect_filled(view, 0.0, background);
            let first_row = ((viewport.min.y / row_height).floor().max(0.0)) as usize;
            let last_row = ((viewport.max.y / row_height).ceil() as usize + 1).min(*self.rows.last().unwrap_or(&1));
            let first_index = match self.rows.binary_search(&first_row) {
                Ok(found) => found.min(self.visible.len().saturating_sub(1)),
                Err(found) => found.saturating_sub(1),
            };
            let mut last_index = first_index;
            while last_index < self.visible.len() && self.rows[last_index] < last_row {
                last_index += 1;
            }
            let last_line = self.visible.get(last_index.saturating_sub(1)).copied().unwrap_or(0);
            let highlighted = self.cache.ensure(&self.lines, self.language, prefs.dark, last_line + 1, 30_000);
            if !highlighted {
                ui.ctx().request_repaint_after(Duration::from_millis(30));
            }
            let (sel_start, sel_end) = self.selection();
            let selections = self.selections();
            let bracket = if focused { self.matching_bracket() } else { None };
            let occurrence = if self.has_selection() && sel_start.line == sel_end.line {
                let word = self.selected_text();
                (word.chars().count() >= 2 && word.chars().all(is_word)).then_some(word)
            } else {
                None
            };
            let selection_color = visuals.selection.bg_fill.gamma_multiply(if focused { 0.55 } else { 0.35 });
            let current_line_color = if prefs.dark { Color32::from_white_alpha(10) } else { Color32::from_black_alpha(10) };
            let guide_color = if prefs.dark { Color32::from_white_alpha(28) } else { Color32::from_black_alpha(30) };
            let mark_color = Color32::from_rgba_unmultiplied(230, 180, 40, 70);
            let unit_width = {
                let unit = self.indent_unit(prefs);
                if unit == "\t" { tab } else { unit.len().max(1) }
            };
            let text_x = origin.x + gutter + 4.0;
            let cols_wrap = if self.wrap { cols } else { usize::MAX };
            for index in first_index..last_index.min(self.visible.len()) {
                let line = self.visible[index];
                let text = &self.lines[line];
                let row0 = self.rows[index];
                let row_count = self.rows[index + 1] - row0;
                let y0 = origin.y + row0 as f32 * row_height;
                let line_rect = Rect::from_min_size(Pos2::new(view.min.x, y0), Vec2::new(view.width(), row_count as f32 * row_height));
                if let Some(kind) = self.diff.get(&line) {
                    let color = match kind {
                        1 => Color32::from_rgba_unmultiplied(60, 200, 90, if prefs.dark { 46 } else { 60 }),
                        2 => Color32::from_rgba_unmultiplied(230, 70, 70, if prefs.dark { 46 } else { 55 }),
                        _ => Color32::from_rgba_unmultiplied(230, 180, 40, if prefs.dark { 40 } else { 60 }),
                    };
                    painter.rect_filled(line_rect, 0.0, color);
                }
                if line == self.cursor.line && !self.has_selection() {
                    painter.rect_filled(line_rect, 0.0, current_line_color);
                }
                let mut cells: Vec<(char, Color32, bool)> = Vec::with_capacity(text.len());
                let mut col_display: Vec<usize> = Vec::with_capacity(text.len() + 1);
                let spans = self.cache.spans(line);
                let mut span_index = 0;
                for (byte, c) in text.char_indices() {
                    let (color, italic) = match spans {
                        Some(spans) => {
                            while span_index + 1 < spans.len() && spans[span_index].end <= byte {
                                span_index += 1;
                            }
                            spans.get(span_index).filter(|span| span.start <= byte && byte < span.end).map(|span| (span.color, span.italic)).unwrap_or((plain, false))
                        },
                        None => (plain, false),
                    };
                    col_display.push(cells.len());
                    if c == '\t' {
                        let next = (cells.len() / tab + 1) * tab;
                        while cells.len() < next {
                            cells.push((' ', color, false));
                        }
                    } else {
                        cells.push((c, color, italic));
                    }
                }
                col_display.push(cells.len());
                let cell_pos = |display: usize| -> Pos2 {
                    let (row, col) = if self.wrap { (display / cols_wrap, display % cols_wrap) } else { (0, display) };
                    let (row, col) = if self.wrap && display > 0 && col == 0 && display == cells.len() { (row - 1, cols_wrap) } else { (row, col) };
                    Pos2::new(text_x + col as f32 * char_width, y0 + row as f32 * row_height)
                };
                let mark_range = |start_col: usize, end_col: usize, color: Color32| {
                    let a = col_display[start_col.min(col_display.len() - 1)];
                    let b = col_display[end_col.min(col_display.len() - 1)];
                    let mut d = a;
                    while d < b {
                        let row_end = if self.wrap { ((d / cols_wrap) + 1) * cols_wrap } else { usize::MAX };
                        let e = b.min(row_end);
                        let p = cell_pos(d);
                        painter.rect_filled(Rect::from_min_size(p, Vec2::new((e - d) as f32 * char_width, row_height)), 2.0, color);
                        d = e;
                    }
                };
                if let Some(search) = &self.search {
                    for found in search.find_iter(text).take(500) {
                        if found.start() == found.end() {
                            continue;
                        }
                        let a = char_count(&text[..found.start()]);
                        let b = a + char_count(found.as_str());
                        mark_range(a, b, mark_color);
                    }
                }
                if let Some(word) = &occurrence {
                    let mut from = 0;
                    while let Some(at) = text[from..].find(word.as_str()) {
                        let start = from + at;
                        let end = start + word.len();
                        let left_ok = text[..start].chars().next_back().is_none_or(|c| !is_word(c));
                        let right_ok = text[end..].chars().next().is_none_or(|c| !is_word(c));
                        if left_ok && right_ok {
                            let a = char_count(&text[..start]);
                            mark_range(a, a + char_count(word), Color32::from_rgba_unmultiplied(120, 170, 255, 45));
                        }
                        from = end;
                    }
                }
                for &(sel_start, sel_end) in &selections {
                    if sel_start == sel_end || line < sel_start.line || line > sel_end.line {
                        continue;
                    }
                    let a = if line == sel_start.line { sel_start.col } else { 0 };
                    let b = if line == sel_end.line { sel_end.col } else { char_count(text) };
                    mark_range(a, b, selection_color);
                    if line != sel_end.line {
                        let p = cell_pos(col_display[b.min(col_display.len() - 1)]);
                        painter.rect_filled(Rect::from_min_size(p, Vec2::new(char_width * 0.6, row_height)), 0.0, selection_color);
                    }
                }
                if focused {
                    for (extra, _) in &self.extras {
                        if extra.line == line {
                            let p = cell_pos(col_display[extra.col.min(col_display.len() - 1)]);
                            painter.rect_filled(Rect::from_min_size(p, Vec2::new(2.0, row_height)), 0.0, visuals.text_color().gamma_multiply(0.85));
                        }
                    }
                }
                if let Some((a, b)) = bracket {
                    for spot in [a, b] {
                        if spot.line == line {
                            mark_range(spot.col, spot.col + 1, Color32::from_rgba_unmultiplied(120, 200, 120, 80));
                        }
                    }
                }
                if prefs.guides {
                    let leading = if text.trim().is_empty() {
                        let next = self.lines.get(line + 1).map(|next| Self::display_cols(&self.leading_of(next), tab)).unwrap_or(0);
                        let previous = if line > 0 { Self::display_cols(&self.leading_of(&self.lines[line - 1]), tab) } else { 0 };
                        next.min(previous.max(next))
                    } else {
                        Self::display_cols(&self.leading_of(text), tab)
                    };
                    let mut level = unit_width;
                    while level < leading.max(1) && level < 400 {
                        let x = text_x + level as f32 * char_width - (char_width * 0.5).floor() + 0.5;
                        painter.line_segment([Pos2::new(x, y0), Pos2::new(x, y0 + row_height * row_count as f32)], Stroke::new(1.0, guide_color));
                        level += unit_width;
                    }
                }
                let rows_cells: Vec<&[(char, Color32, bool)]> = if self.wrap { cells.chunks(cols.max(1)).collect() } else { vec![&cells[..]] };
                for (row, chunk) in rows_cells.iter().enumerate() {
                    if chunk.is_empty() {
                        continue;
                    }
                    let (skip, take) = if self.wrap {
                        (0, chunk.len())
                    } else {
                        let start = (((view.min.x - text_x) / char_width).floor().max(0.0)) as usize;
                        let visible_cols = (view.width() / char_width).ceil() as usize + 2;
                        (start.min(chunk.len()), visible_cols)
                    };
                    let piece = &chunk[skip..(skip + take).min(chunk.len())];
                    if piece.is_empty() {
                        continue;
                    }
                    let mut job = egui::text::LayoutJob::default();
                    let mut run = String::new();
                    let mut run_style: Option<(Color32, bool)> = None;
                    for &(c, color, italic) in piece {
                        if run_style != Some((color, italic)) && !run.is_empty() {
                            let (run_color, run_italic) = run_style.unwrap_or((plain, false));
                            job.append(&run, 0.0, egui::TextFormat { font_id: font.clone(), color: run_color, italics: run_italic, ..Default::default() });
                            run.clear();
                        }
                        run_style = Some((color, italic));
                        run.push(c);
                    }
                    if !run.is_empty() {
                        let (run_color, run_italic) = run_style.unwrap_or((plain, false));
                        job.append(&run, 0.0, egui::TextFormat { font_id: font.clone(), color: run_color, italics: run_italic, ..Default::default() });
                    }
                    job.wrap.max_width = f32::INFINITY;
                    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                    painter.galley(Pos2::new(text_x + skip as f32 * char_width, y0 + row as f32 * row_height + 1.5 * self.font_scale), galley, plain);
                }
                if self.show_whitespace {
                    let faint = if prefs.dark { Color32::from_white_alpha(70) } else { Color32::from_black_alpha(80) };
                    let mut display = 0;
                    for c in text.chars() {
                        let width = if c == '\t' { (display / tab + 1) * tab - display } else { 1 };
                        if c == ' ' {
                            let p = cell_pos(display);
                            painter.circle_filled(p + Vec2::new(char_width * 0.5, row_height * 0.55), 1.2 * self.font_scale, faint);
                        } else if c == '\t' {
                            let p = cell_pos(display);
                            let y = p.y + row_height * 0.55;
                            let x0 = p.x + char_width * 0.2;
                            let x1 = p.x + char_width * width as f32 - char_width * 0.25;
                            let stroke = Stroke::new(1.0, faint);
                            painter.line_segment([Pos2::new(x0, y), Pos2::new(x1, y)], stroke);
                            painter.line_segment([Pos2::new(x1 - 3.0, y - 3.0), Pos2::new(x1, y)], stroke);
                            painter.line_segment([Pos2::new(x1 - 3.0, y + 3.0), Pos2::new(x1, y)], stroke);
                        }
                        display += width;
                    }
                    if line + 1 < self.lines.len() {
                        let p = cell_pos(cells.len()) + Vec2::new(char_width * 0.3, 0.0);
                        let stroke = Stroke::new(1.0, faint);
                        let x = p.x + char_width * 0.7;
                        let top = p.y + row_height * 0.3;
                        let bottom = p.y + row_height * 0.7;
                        painter.line_segment([Pos2::new(x, top), Pos2::new(x, bottom)], stroke);
                        painter.line_segment([Pos2::new(x, bottom), Pos2::new(p.x, bottom)], stroke);
                        painter.line_segment([Pos2::new(p.x, bottom), Pos2::new(p.x + 3.0, bottom - 3.0)], stroke);
                        painter.line_segment([Pos2::new(p.x, bottom), Pos2::new(p.x + 3.0, bottom + 3.0)], stroke);
                    }
                }
                if self.folded.contains(&line) {
                    let end = cell_pos(cells.len());
                    let tag = Rect::from_min_size(end + Vec2::new(char_width, 3.0), Vec2::new(char_width * 3.5, row_height - 6.0));
                    painter.rect_stroke(tag, 3.0, Stroke::new(1.0, visuals.weak_text_color()), egui::StrokeKind::Inside);
                    painter.text(tag.center(), egui::Align2::CENTER_CENTER, "...", FontId::monospace(11.0 * self.font_scale), visuals.weak_text_color());
                }
                if line == self.cursor.line {
                    let display = col_display[self.cursor.col.min(col_display.len() - 1)];
                    let p = cell_pos(display);
                    let caret = Rect::from_min_size(p, Vec2::new(2.0, row_height));
                    if focused {
                        let blink = (ui.input(|input| input.time) * 1.6) as i64 % 2 == 0 || self.last_edit.is_some_and(|edit| edit.elapsed() < Duration::from_millis(600));
                        if blink {
                            painter.rect_filled(caret, 0.0, visuals.text_color());
                        }
                        ui.ctx().request_repaint_after(Duration::from_millis(320));
                        ui.ctx().output_mut(|output| {
                            output.ime = Some(egui::output::IMEOutput { purpose: Default::default(), rect: view, cursor_rect: caret, should_interrupt_composition: false });
                        });
                    }
                    if self.reveal {
                        reveal_rect = Some(caret.expand2(Vec2::new(char_width * 4.0, row_height * 1.5)));
                    }
                    if let Some(completion) = &self.complete {
                        let at = cell_pos(col_display[completion.start.col.min(col_display.len() - 1)]) + Vec2::new(-4.0, row_height + 2.0);
                        let mut chosen = None;
                        egui::Area::new(self.id.with("complete")).order(egui::Order::Foreground).fixed_pos(at).show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style()).show(ui, |ui| {
                                ui.set_min_width(180.0);
                                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                                    for (item_index, item) in completion.items.iter().enumerate() {
                                        let selected = item_index == completion.selected;
                                        let label = ui.add(egui::Button::selectable(selected, egui::RichText::new(item).monospace()));
                                        if selected {
                                            label.scroll_to_me(None);
                                        }
                                        if label.clicked() {
                                            chosen = Some(item_index);
                                        }
                                    }
                                });
                            });
                        });
                        if let Some(item_index) = chosen {
                            if let Some(completion) = self.complete.as_mut() {
                                completion.selected = item_index;
                            }
                            self.accept_completion();
                            response.request_focus();
                        }
                    }
                }
            }

            let gutter_painter = ui.painter_at(view);
            gutter_painter.rect_filled(gutter_rect, 0.0, visuals.faint_bg_color.lerp_to_gamma(background, 0.35));
            let weak = visuals.weak_text_color();
            let hover = gutter_response.hover_pos();
            for index in first_index..last_index.min(self.visible.len()) {
                let line = self.visible[index];
                let y0 = origin.y + self.rows[index] as f32 * row_height;
                let color = if line == self.cursor.line { visuals.text_color() } else { weak };
                if self.marks.contains(&line) {
                    let center = Pos2::new(view.min.x + 7.0, y0 + row_height * 0.5);
                    gutter_painter.circle_filled(center, 4.0 * self.font_scale.max(0.8), visuals.selection.bg_fill);
                }
                gutter_painter.text(
                    Pos2::new(view.min.x + gutter - 22.0, y0 + row_height * 0.5),
                    egui::Align2::RIGHT_CENTER,
                    (line + 1).to_string(),
                    FontId::monospace(12.0 * self.font_scale),
                    color,
                );
                if self.fold_end(line).is_some() {
                    let center = Pos2::new(view.min.x + gutter - 10.0, y0 + row_height * 0.5);
                    let box_rect = Rect::from_center_size(center, Vec2::splat(9.0));
                    let hot = hover.is_some_and(|point| point.y >= y0 && point.y < y0 + row_height);
                    let stroke = Stroke::new(1.0, if hot { visuals.text_color() } else { weak });
                    gutter_painter.rect_stroke(box_rect, 1.0, stroke, egui::StrokeKind::Inside);
                    gutter_painter.line_segment([center - Vec2::new(2.5, 0.0), center + Vec2::new(2.5, 0.0)], stroke);
                    if self.folded.contains(&line) {
                        gutter_painter.line_segment([center - Vec2::new(0.0, 2.5), center + Vec2::new(0.0, 2.5)], stroke);
                    }
                }
            }
            if gutter_response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
            } else if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            if let Some(target) = reveal_rect.take() {
                let shifted = target.translate(Vec2::new(-gutter * 0.0, 0.0));
                ui.scroll_to_rect(shifted, None);
                self.reveal = false;
            } else if self.reveal {
                let index = self.visible_index(self.cursor.line);
                let y = origin.y + self.rows.get(index).copied().unwrap_or(0) as f32 * row_height;
                let x = text_x + self.col_to_display(self.cursor.line, self.cursor.col, tab) as f32 * char_width;
                ui.scroll_to_rect(Rect::from_min_size(Pos2::new(x, y), Vec2::new(2.0, row_height)).expand2(Vec2::new(char_width * 4.0, row_height * 1.5)), None);
                self.reveal = false;
            }
            let _ = rect;
            response_out = Some(response);
        });
        self.map_state = (scrolled.state.clamped_offset().y, scrolled.inner_rect.height());
        if map_width > 0.0 {
            self.draw_map(ui, map_rect, row_height, prefs, background);
        }
        if let Some(text) = clipboard_out {
            ui.ctx().copy_text(text);
        }
        response_out.unwrap_or_else(|| ui.allocate_response(Vec2::ZERO, Sense::hover()))
    }
}
