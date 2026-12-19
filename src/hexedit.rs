// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use egui::{Color32, FontId, Key, RichText, Sense};

use crate::payload;

const BLOCK: u64 = 64 * 1024;
const PAGE: u64 = 1024 * 1024;
const PER_ROW: u64 = 16;

enum Found {
    At(u64),
    Missing,
    Failed(String),
}

pub struct HexEditor {
    pub path: PathBuf,
    file: Option<File>,
    pub len: u64,
    blocks: HashMap<u64, Vec<u8>>,
    pub edits: BTreeMap<u64, u8>,
    pub cursor: u64,
    low_nibble: bool,
    ascii: bool,
    page: u64,
    pub status: Option<String>,
    goto: String,
    pub find: String,
    pub find_hex: bool,
    search: Option<(mpsc::Receiver<Found>, Arc<AtomicBool>)>,
    reveal: bool,
    id: egui::Id,
    visible: std::ops::Range<usize>,
}

impl HexEditor {
    pub fn open(id: u64, path: &Path) -> HexEditor {
        let mut editor = HexEditor {
            path: path.to_path_buf(),
            file: None,
            len: 0,
            blocks: HashMap::new(),
            edits: BTreeMap::new(),
            cursor: 0,
            low_nibble: false,
            ascii: false,
            page: 0,
            status: None,
            goto: String::new(),
            find: String::new(),
            find_hex: false,
            search: None,
            reveal: false,
            id: egui::Id::unique(("mimir-hex-editor", id)),
            visible: 0..0,
        };
        editor.reload();
        editor
    }

    fn reload(&mut self) {
        self.blocks.clear();
        match File::open(&self.path).and_then(|file| file.metadata().map(|meta| (file, meta.len()))) {
            Ok((file, len)) => {
                self.file = Some(file);
                self.len = len;
            },
            Err(error) => {
                self.file = None;
                self.len = 0;
                self.status = Some(format!("Could not open {}: {error}", self.path.display()));
            },
        }
        self.cursor = self.cursor.min(self.len.saturating_sub(1));
    }

    pub fn label(&self) -> String {
        let name = crate::remote::file_name(&self.path);
        if self.edits.is_empty() { name } else { format!("{name} (modified)") }
    }

    fn block(&mut self, index: u64) -> Option<&Vec<u8>> {
        if !self.blocks.contains_key(&index) {
            if self.blocks.len() >= 96 {
                self.blocks.clear();
            }
            let file = self.file.as_mut()?;
            let start = index * BLOCK;
            let size = BLOCK.min(self.len.saturating_sub(start)) as usize;
            let mut data = vec![0u8; size];
            file.seek(SeekFrom::Start(start)).ok()?;
            file.read_exact(&mut data).ok()?;
            self.blocks.insert(index, data);
        }
        self.blocks.get(&index)
    }

    pub fn byte(&mut self, offset: u64) -> Option<u8> {
        if offset >= self.len {
            return None;
        }
        if let Some(byte) = self.edits.get(&offset) {
            return Some(*byte);
        }
        self.block(offset / BLOCK).and_then(|block| block.get((offset % BLOCK) as usize).copied())
    }

    pub fn set(&mut self, offset: u64, value: u8) {
        if offset >= self.len {
            return;
        }
        let original = self.block(offset / BLOCK).and_then(|block| block.get((offset % BLOCK) as usize).copied());
        if original == Some(value) {
            self.edits.remove(&offset);
        } else {
            self.edits.insert(offset, value);
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        if self.edits.is_empty() {
            return Ok(());
        }
        let mut file = std::fs::OpenOptions::new().write(true).open(&self.path).map_err(|error| format!("Could not write {}: {error}", self.path.display()))?;
        let mut run: Vec<u8> = Vec::new();
        let mut run_start = 0u64;
        let edits: Vec<(u64, u8)> = self.edits.iter().map(|(offset, byte)| (*offset, *byte)).collect();
        let flush = |file: &mut File, start: u64, run: &mut Vec<u8>| -> Result<(), String> {
            if run.is_empty() {
                return Ok(());
            }
            file.seek(SeekFrom::Start(start)).map_err(|error| error.to_string())?;
            file.write_all(run).map_err(|error| error.to_string())?;
            run.clear();
            Ok(())
        };
        for (offset, byte) in edits {
            if run.is_empty() || offset != run_start + run.len() as u64 {
                flush(&mut file, run_start, &mut run)?;
                run_start = offset;
            }
            run.push(byte);
        }
        flush(&mut file, run_start, &mut run)?;
        file.sync_all().map_err(|error| error.to_string())?;
        let count = self.edits.len();
        self.edits.clear();
        self.reload();
        self.status = Some(format!("Saved {count} changed bytes."));
        Ok(())
    }

    pub fn go_to(&mut self, offset: u64) {
        self.cursor = offset.min(self.len.saturating_sub(1));
        self.page = self.cursor / PAGE;
        self.low_nibble = false;
        self.reveal = true;
    }

    pub fn start_search(&mut self) {
        let needle = if self.find_hex { payload::parse_hex(&self.find) } else { Ok(self.find.as_bytes().to_vec()) };
        let needle = match needle {
            Ok(needle) if !needle.is_empty() => needle,
            Ok(_) => return,
            Err(error) => {
                self.status = Some(error);
                return;
            },
        };
        let (sender, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = cancel.clone();
        let path = self.path.clone();
        let edits = self.edits.clone();
        let start = (self.cursor + 1).min(self.len);
        let len = self.len;
        let _ = std::thread::Builder::new().name("mimir-hex-search".into()).spawn(move || {
            let result = (|| -> Result<Option<u64>, String> {
                let mut file = File::open(&path).map_err(|error| error.to_string())?;
                let chunk = 4 * 1024 * 1024usize;
                for (from, to) in [(start, len), (0, start.saturating_add(needle.len() as u64).min(len))] {
                    let mut position = from;
                    while position < to {
                        if thread_cancel.load(Ordering::SeqCst) {
                            return Ok(None);
                        }
                        let size = (chunk as u64 + needle.len() as u64 - 1).min(len - position) as usize;
                        let mut data = vec![0u8; size];
                        file.seek(SeekFrom::Start(position)).map_err(|error| error.to_string())?;
                        file.read_exact(&mut data).map_err(|error| error.to_string())?;
                        for (offset, byte) in edits.range(position..position + size as u64) {
                            data[(offset - position) as usize] = *byte;
                        }
                        if let Some(at) = data.windows(needle.len()).position(|window| window == &needle[..]) {
                            let found = position + at as u64;
                            if found < to {
                                return Ok(Some(found));
                            }
                        }
                        position += chunk as u64;
                    }
                }
                Ok(None)
            })();
            let _ = sender.send(match result {
                Ok(Some(offset)) => Found::At(offset),
                Ok(None) => Found::Missing,
                Err(error) => Found::Failed(error),
            });
            crate::remote::wake();
        });
        self.search = Some((receiver, cancel));
        self.status = Some("Searching...".into());
    }

    fn move_cursor(&mut self, delta: i64) {
        let target = (self.cursor as i64 + delta).clamp(0, self.len.saturating_sub(1) as i64) as u64;
        self.cursor = target;
        self.low_nibble = false;
        self.page = self.cursor / PAGE;
        self.reveal = true;
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            if self.cursor >= self.len {
                return;
            }
            if self.ascii {
                if (c as u32) < 0x100 {
                    self.set(self.cursor, c as u32 as u8);
                    self.move_cursor(1);
                }
            } else if let Some(digit) = c.to_digit(16) {
                let current = self.byte(self.cursor).unwrap_or(0);
                let value = if self.low_nibble { (current & 0xF0) | digit as u8 } else { (current & 0x0F) | ((digit as u8) << 4) };
                self.set(self.cursor, value);
                if self.low_nibble {
                    self.move_cursor(1);
                } else {
                    self.low_nibble = true;
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if let Some((receiver, _)) = &self.search {
            if let Ok(found) = receiver.try_recv() {
                self.search = None;
                match found {
                    Found::At(offset) => {
                        self.go_to(offset);
                        self.status = Some(format!("Found at 0x{offset:X} ({offset})."));
                    },
                    Found::Missing => self.status = Some("Not found.".into()),
                    Found::Failed(error) => self.status = Some(error),
                }
            }
        }
        let pages = self.len.div_ceil(PAGE).max(1);
        egui::Panel::top(egui::Id::unique(("mimir-hex-toolbar", self.id))).show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(self.path.display().to_string()).strong());
                ui.label(RichText::new(format!("{} bytes", self.len)).weak());
                if !self.edits.is_empty() {
                    ui.label(RichText::new(format!("{} changed", self.edits.len())).color(ui.visuals().warn_fg_color));
                }
                if ui.add_enabled(!self.edits.is_empty(), egui::Button::new("Save")).clicked() {
                    if let Err(error) = self.save() {
                        self.status = Some(error);
                    }
                }
                if ui.add_enabled(!self.edits.is_empty(), egui::Button::new("Revert")).clicked() {
                    self.edits.clear();
                    self.status = Some("Changes discarded.".into());
                }
                if ui.button("Reload").clicked() {
                    self.reload();
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Go to");
                let field = ui.add(egui::TextEdit::singleline(&mut self.goto).hint_text("0x1F00 or 7936").desired_width(110.0));
                if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                    let text = self.goto.trim();
                    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                        Some(hex) => u64::from_str_radix(hex, 16).ok(),
                        None => text.parse::<u64>().ok(),
                    };
                    match parsed {
                        Some(offset) => self.go_to(offset),
                        None => self.status = Some("Type an offset, in decimal or with 0x for hex.".into()),
                    }
                }
                ui.separator();
                ui.label("Find");
                let field = ui.add(egui::TextEdit::singleline(&mut self.find).hint_text(if self.find_hex { "DE AD BE EF" } else { "text" }).desired_width(140.0));
                let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                ui.selectable_value(&mut self.find_hex, false, "Text");
                ui.selectable_value(&mut self.find_hex, true, "Hex");
                if self.search.is_some() {
                    ui.spinner();
                    if ui.button("Cancel").clicked() {
                        if let Some((_, cancel)) = self.search.take() {
                            cancel.store(true, Ordering::SeqCst);
                        }
                        self.status = None;
                    }
                } else if ui.button("Find Next").clicked() || enter {
                    self.start_search();
                }
                ui.separator();
                if ui.add_enabled(self.page > 0, egui::Button::new("Previous MB")).clicked() {
                    self.page -= 1;
                    self.cursor = self.page * PAGE;
                    self.reveal = true;
                }
                ui.label(format!("Page {} of {pages}", self.page + 1));
                if ui.add_enabled(self.page + 1 < pages, egui::Button::new("Next MB")).clicked() {
                    self.page += 1;
                    self.cursor = self.page * PAGE;
                    self.reveal = true;
                }
            });
            ui.horizontal(|ui| {
                let value = self.byte(self.cursor);
                let mut info = format!("Offset 0x{:X} ({})", self.cursor, self.cursor);
                if let Some(value) = value {
                    info.push_str(&format!("   byte {value} 0x{value:02X} {value:08b}"));
                    let mut word = [0u8; 4];
                    let mut complete = true;
                    for (index, slot) in word.iter_mut().enumerate() {
                        match self.byte(self.cursor + index as u64) {
                            Some(byte) => *slot = byte,
                            None => complete = false,
                        }
                    }
                    if complete {
                        info.push_str(&format!("   u16 LE {}   u32 LE {}", u16::from_le_bytes([word[0], word[1]]), u32::from_le_bytes(word)));
                    }
                }
                ui.label(RichText::new(info).small().monospace());
                ui.label(RichText::new(if self.ascii { "Typing edits text (Tab for hex)" } else { "Typing edits hex (Tab for text)" }).small().weak());
            });
            if let Some(status) = &self.status {
                ui.label(RichText::new(status).small());
            }
            ui.add_space(2.0);
        });
        let font = FontId::monospace(14.0);
        let glyph = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font)) + 2.0;
        let rect = ui.available_rect_before_wrap();
        let response = ui.interact(rect, self.id, Sense::click());
        if response.clicked() {
            response.request_focus();
        }
        let focused = ui.memory(|memory| memory.has_focus(self.id));
        if focused {
            ui.memory_mut(|memory| memory.set_focus_lock_filter(self.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false }));
            let events = ui.input(|input| input.events.clone());
            let page_rows = (rect.height() / row_height).max(1.0) as i64;
            for event in events {
                match event {
                    egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.ctrl && !modifiers.alt => match key {
                        Key::ArrowLeft => self.move_cursor(-1),
                        Key::ArrowRight => self.move_cursor(1),
                        Key::ArrowUp => self.move_cursor(-(PER_ROW as i64)),
                        Key::ArrowDown => self.move_cursor(PER_ROW as i64),
                        Key::PageUp => self.move_cursor(-(PER_ROW as i64) * page_rows),
                        Key::PageDown => self.move_cursor(PER_ROW as i64 * page_rows),
                        Key::Home => self.move_cursor(-((self.cursor % PER_ROW) as i64)),
                        Key::End => self.move_cursor((PER_ROW - 1 - self.cursor % PER_ROW) as i64),
                        Key::Tab => {
                            self.ascii = !self.ascii;
                            self.low_nibble = false;
                        },
                        _ => {},
                    },
                    egui::Event::Text(text) => self.type_text(&text),
                    _ => {},
                }
            }
        }
        let page_start = self.page * PAGE;
        let page_len = PAGE.min(self.len.saturating_sub(page_start));
        let rows = page_len.div_ceil(PER_ROW) as usize;
        let mut area = egui::ScrollArea::vertical().id_salt(("mimir-hex-rows", self.id, self.page)).auto_shrink([false, false]);
        if self.reveal {
            self.reveal = false;
            let row = ((self.cursor.saturating_sub(page_start)) / PER_ROW) as usize;
            if !self.visible.contains(&row) || self.visible.len() < 3 || row + 1 >= self.visible.end {
                let spacing = ui.spacing().item_spacing.y;
                let target = row.saturating_sub(self.visible.len().saturating_sub(1) / 2);
                area = area.vertical_scroll_offset(target as f32 * (row_height + spacing));
            }
        }
        let visuals = ui.visuals().clone();
        let selection = visuals.selection.bg_fill;
        let changed = if visuals.dark_mode { Color32::from_rgb(240, 170, 80) } else { Color32::from_rgb(190, 90, 0) };
        let weak = visuals.weak_text_color();
        let text_color = visuals.text_color();
        let digits = if self.len > 0xFFFF_FFFF { 12 } else { 8 };
        let mut clicked: Option<(u64, bool)> = None;
        let output = area.show_rows(ui, row_height, rows, |ui, range| {
            for row in range.clone() {
                let offset = page_start + row as u64 * PER_ROW;
                let (row_rect, row_response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_height), Sense::click());
                let painter = ui.painter_at(row_rect);
                let y = row_rect.min.y + 1.0;
                let mut x = row_rect.min.x + 8.0;
                painter.text(egui::pos2(x, y), egui::Align2::LEFT_TOP, format!("{offset:0digits$X}"), font.clone(), weak);
                x += glyph * (digits as f32 + 2.0);
                let hex_x = x;
                let ascii_x = hex_x + glyph * (PER_ROW as f32 * 3.0 + 2.0);
                for column in 0..PER_ROW {
                    let at = offset + column;
                    let Some(value) = self.byte(at) else {
                        break;
                    };
                    let cell_x = hex_x + glyph * (column as f32 * 3.0 + if column >= 8 { 1.0 } else { 0.0 });
                    let modified = self.edits.contains_key(&at);
                    if at == self.cursor {
                        let fill = if self.ascii { selection.gamma_multiply(0.4) } else { selection };
                        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(cell_x - 1.0, row_rect.min.y), egui::vec2(glyph * 2.0 + 2.0, row_height)), 2.0, fill);
                        let fill = if self.ascii { selection } else { selection.gamma_multiply(0.4) };
                        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(ascii_x + glyph * column as f32, row_rect.min.y), egui::vec2(glyph, row_height)), 2.0, fill);
                        if !self.ascii && self.low_nibble {
                            painter.line_segment([egui::pos2(cell_x + glyph, row_rect.max.y - 1.0), egui::pos2(cell_x + glyph * 2.0, row_rect.max.y - 1.0)], egui::Stroke::new(2.0, text_color));
                        }
                    }
                    let color = if modified { changed } else { text_color };
                    painter.text(egui::pos2(cell_x, y), egui::Align2::LEFT_TOP, format!("{value:02X}"), font.clone(), color);
                    let c = if (0x20..0x7f).contains(&value) { value as char } else { '.' };
                    painter.text(egui::pos2(ascii_x + glyph * column as f32, y), egui::Align2::LEFT_TOP, c.to_string(), font.clone(), if modified { changed } else { weak });
                }
                if row_response.clicked() {
                    if let Some(pos) = row_response.interact_pointer_pos() {
                        if pos.x >= ascii_x {
                            let column = (((pos.x - ascii_x) / glyph) as u64).min(PER_ROW - 1);
                            clicked = Some((offset + column, true));
                        } else if pos.x >= hex_x {
                            let mut relative = pos.x - hex_x;
                            if relative >= glyph * 24.0 {
                                relative -= glyph;
                            }
                            let column = ((relative / (glyph * 3.0)) as u64).min(PER_ROW - 1);
                            clicked = Some((offset + column, false));
                        }
                    }
                }
            }
            range
        });
        self.visible = output.inner;
        if let Some((offset, ascii)) = clicked {
            if offset < self.len {
                self.cursor = offset;
                self.ascii = ascii;
                self.low_nibble = false;
            }
            ui.memory_mut(|memory| memory.request_focus(self.id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_and_saves() {
        let dir = std::env::temp_dir().join(format!("mimir-hex-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("data.bin");
        let mut data = vec![0u8; 200_000];
        data[150_000..150_004].copy_from_slice(b"FIND");
        std::fs::write(&path, &data).unwrap();
        let mut editor = HexEditor::open(1, &path);
        assert_eq!(editor.len, 200_000);
        editor.cursor = 10;
        editor.type_text("4a");
        assert_eq!(editor.byte(10), Some(0x4A));
        assert_eq!(editor.cursor, 11);
        editor.ascii = true;
        editor.type_text("Z");
        assert_eq!(editor.byte(11), Some(b'Z'));
        editor.set(100_000, 7);
        editor.save().unwrap();
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(&saved[10..12], &[0x4A, b'Z']);
        assert_eq!(saved[100_000], 7);
        assert_eq!(saved.len(), 200_000);
        editor.find = "FIND".into();
        editor.start_search();
        let (receiver, _) = editor.search.take().unwrap();
        match receiver.recv().unwrap() {
            Found::At(offset) => assert_eq!(offset, 150_000),
            _ => panic!("not found"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
