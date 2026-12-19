// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use egui::{Color32, FontId, RichText, Sense};

use crate::codepage::CodePage;
use crate::payload;

const MAX_PACKETS: usize = 200_000;
const MAX_BYTES: usize = 48 * 1024 * 1024;
const PER_LINE: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Rx,
    Tx,
}

impl Dir {
    pub fn label(self) -> &'static str {
        match self {
            Dir::Rx => "RX",
            Dir::Tx => "TX",
        }
    }
}

pub struct Packet {
    pub at: SystemTime,
    pub dir: Dir,
    pub bytes: Vec<u8>,
    pub gap: Option<f64>,
    pub mark: bool,
}

pub fn clock(at: SystemTime) -> String {
    jiff::Timestamp::try_from(at).map(|stamp| stamp.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M:%S%.3f").to_string()).unwrap_or_default()
}

pub fn wall(mono: Instant) -> SystemTime {
    SystemTime::now().checked_sub(mono.elapsed()).unwrap_or_else(SystemTime::now)
}

pub fn printable(byte: u8, codepage: CodePage) -> char {
    match byte {
        0x20..=0x7e => byte as char,
        0x80..=0xff if codepage != CodePage::Utf8 => {
            let c = codepage.decode_byte(byte);
            if c.is_control() { '.' } else { c }
        },
        _ if codepage == CodePage::Cp037 => {
            let c = codepage.decode_byte(byte);
            if c.is_control() { '.' } else { c }
        },
        _ => '.',
    }
}

fn ascii_of(bytes: &[u8], codepage: CodePage) -> String {
    bytes.iter().map(|&byte| printable(byte, codepage)).collect()
}

pub struct Traffic {
    packets: VecDeque<Packet>,
    bytes: usize,
    dropped: u64,
    last_rx: Option<Instant>,
    lines: Vec<(u64, u32)>,
    lines_dirty: bool,
    pub search: String,
    pub search_hex: bool,
    pub filter: bool,
    pub show_rx: bool,
    pub show_tx: bool,
    found: Option<u64>,
    scroll_to: Option<usize>,
    pub status: Option<String>,
    pub total_rx: u64,
    pub total_tx: u64,
}

impl Default for Traffic {
    fn default() -> Self {
        Self::new()
    }
}

impl Traffic {
    pub fn new() -> Self {
        Self {
            packets: VecDeque::new(),
            bytes: 0,
            dropped: 0,
            last_rx: None,
            lines: Vec::new(),
            lines_dirty: false,
            search: String::new(),
            search_hex: false,
            filter: false,
            show_rx: true,
            show_tx: true,
            found: None,
            scroll_to: None,
            status: None,
            total_rx: 0,
            total_tx: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn clear(&mut self) {
        self.dropped += self.packets.len() as u64;
        self.packets.clear();
        self.bytes = 0;
        self.lines.clear();
        self.found = None;
    }

    pub fn push(&mut self, dir: Dir, bytes: Vec<u8>, mono: Instant, mark: bool) -> f64 {
        let gap = match dir {
            Dir::Rx => {
                let gap = self.last_rx.map(|last| mono.saturating_duration_since(last).as_secs_f64() * 1000.0);
                self.last_rx = Some(mono);
                self.total_rx += bytes.len() as u64;
                gap
            },
            Dir::Tx => {
                self.total_tx += bytes.len() as u64;
                None
            },
        };
        self.bytes += bytes.len();
        let packet = Packet { at: wall(mono), dir, bytes, gap, mark };
        let index = self.dropped + self.packets.len() as u64;
        if !self.lines_dirty && self.visible(&packet) {
            let count = packet.bytes.len().div_ceil(PER_LINE).max(1);
            for line in 0..count {
                self.lines.push((index, line as u32));
            }
        }
        self.packets.push_back(packet);
        if self.packets.len() > MAX_PACKETS || self.bytes > MAX_BYTES {
            let drop = (self.packets.len() / 10).max(1);
            for _ in 0..drop {
                if let Some(old) = self.packets.pop_front() {
                    self.bytes -= old.bytes.len();
                    self.dropped += 1;
                }
            }
            self.lines_dirty = true;
        }
        gap.unwrap_or(0.0)
    }

    fn needle(&self) -> Option<Vec<u8>> {
        let text = self.search.trim();
        if text.is_empty() {
            return None;
        }
        if self.search_hex { payload::parse_hex(text).ok().filter(|bytes| !bytes.is_empty()) } else { Some(text.as_bytes().to_vec()) }
    }

    fn contains(&self, packet: &Packet, needle: &[u8]) -> bool {
        if self.search_hex {
            packet.bytes.windows(needle.len()).any(|window| window == needle)
        } else {
            packet.bytes.windows(needle.len()).any(|window| window.eq_ignore_ascii_case(needle))
        }
    }

    fn visible(&self, packet: &Packet) -> bool {
        let shown = match packet.dir {
            Dir::Rx => self.show_rx,
            Dir::Tx => self.show_tx,
        };
        if !shown {
            return false;
        }
        if self.filter {
            if let Some(needle) = self.needle() {
                return self.contains(packet, &needle);
            }
        }
        true
    }

    fn rebuild(&mut self) {
        let mut lines = Vec::new();
        for (position, packet) in self.packets.iter().enumerate() {
            if self.visible(packet) {
                let count = packet.bytes.len().div_ceil(PER_LINE).max(1);
                for line in 0..count {
                    lines.push((self.dropped + position as u64, line as u32));
                }
            }
        }
        self.lines = lines;
        self.lines_dirty = false;
    }

    fn get(&self, index: u64) -> Option<&Packet> {
        index.checked_sub(self.dropped).and_then(|position| self.packets.get(position as usize))
    }

    pub fn set_filter(&mut self, text: &str, only_matches: bool) {
        self.search = text.to_string();
        self.filter = only_matches;
        self.found = None;
        self.lines_dirty = true;
    }

    pub fn find_next(&mut self) -> bool {
        let Some(needle) = self.needle() else {
            self.status = Some(if self.search_hex { "Type hexadecimal bytes to look for.".into() } else { "Type something to look for.".into() });
            return false;
        };
        if self.lines_dirty {
            self.rebuild();
        }
        let start = self.found.map(|found| found + 1).unwrap_or(self.dropped);
        let total = self.dropped + self.packets.len() as u64;
        let order = (start..total).chain(self.dropped..start.min(total));
        for index in order {
            let Some(packet) = self.get(index) else {
                continue;
            };
            if self.contains(packet, &needle) {
                self.found = Some(index);
                self.scroll_to = self.lines.iter().position(|(line_packet, _)| *line_packet == index);
                self.status = None;
                return true;
            }
        }
        self.found = None;
        self.status = Some("Not found.".into());
        false
    }

    #[cfg(test)]
    pub fn count_matches(&self) -> usize {
        match self.needle() {
            Some(needle) => self.packets.iter().filter(|packet| self.contains(packet, &needle)).count(),
            None => 0,
        }
    }

    fn line_text(packet: &Packet, line: u32, codepage: CodePage) -> (String, String, String) {
        let start = line as usize * PER_LINE;
        let end = (start + PER_LINE).min(packet.bytes.len());
        let chunk = &packet.bytes[start.min(end)..end];
        let mut hex = String::with_capacity(PER_LINE * 3 + 1);
        for column in 0..PER_LINE {
            if column == 8 {
                hex.push(' ');
            }
            match chunk.get(column) {
                Some(byte) => hex.push_str(&format!("{byte:02X} ")),
                None => hex.push_str("   "),
            }
        }
        let head = if line == 0 {
            let gap = match packet.gap {
                Some(gap) if gap >= 10_000.0 => format!("+{:.1} s", gap / 1000.0),
                Some(gap) => format!("+{gap:.1} ms"),
                None => String::new(),
            };
            format!("{} {:>10} {} {:04X} ", clock(packet.at), gap, packet.dir.label(), start)
        } else {
            format!("{:12} {:>10} {:2} {:04X} ", "", "", "", start)
        };
        (head, hex, ascii_of(chunk, codepage))
    }

    pub fn export(&self, path: &Path, csv: bool, codepage: CodePage) -> Result<usize, String> {
        let file = std::fs::File::create(path).map_err(|error| format!("Could not create {}: {error}", path.display()))?;
        let mut out = std::io::BufWriter::new(file);
        let mut count = 0;
        let write = |out: &mut std::io::BufWriter<std::fs::File>, text: String| out.write_all(text.as_bytes()).map_err(|error| error.to_string());
        if csv {
            write(&mut out, "time,direction,gap_ms,length,hex,text\n".into())?;
        }
        for packet in self.packets.iter().filter(|packet| self.visible(packet)) {
            count += 1;
            if csv {
                let text = ascii_of(&packet.bytes, codepage).replace('"', "\"\"");
                let gap = packet.gap.map(|gap| format!("{gap:.3}")).unwrap_or_default();
                let time = jiff::Timestamp::try_from(packet.at).map(|stamp| stamp.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M:%S%.3f").to_string()).unwrap_or_default();
                write(&mut out, format!("{time},{},{gap},{},{},\"{text}\"\n", packet.dir.label(), packet.bytes.len(), payload::hex_string(&packet.bytes)))?;
            } else {
                let lines = packet.bytes.len().div_ceil(PER_LINE).max(1);
                for line in 0..lines {
                    let (head, hex, ascii) = Self::line_text(packet, line as u32, codepage);
                    write(&mut out, format!("{head} {hex} {ascii}\n"))?;
                }
            }
        }
        out.flush().map_err(|error| error.to_string())?;
        Ok(count)
    }

    pub fn show(&mut self, ui: &mut egui::Ui, codepage: CodePage, id: u64) {
        let mut rebuild = false;
        let mut export: Option<bool> = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Find");
            let field = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(if self.search_hex { "hex bytes, e.g. 0D 0A" } else { "text" }).desired_width(180.0));
            if field.changed() {
                self.found = None;
                if self.filter {
                    rebuild = true;
                }
            }
            if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                self.find_next();
                field.request_focus();
            }
            if ui.selectable_label(self.search_hex, "Hex").on_hover_text("Look for hexadecimal bytes instead of text").clicked() {
                self.search_hex = !self.search_hex;
                rebuild = true;
            }
            if ui.button("Next").clicked() {
                self.find_next();
            }
            if ui.checkbox(&mut self.filter, "Only matches").changed() {
                rebuild = true;
            }
            ui.separator();
            if ui.checkbox(&mut self.show_rx, "RX").changed() {
                rebuild = true;
            }
            if ui.checkbox(&mut self.show_tx, "TX").changed() {
                rebuild = true;
            }
            ui.separator();
            if ui.button("Export CSV...").clicked() {
                export = Some(true);
            }
            if ui.button("Export Text...").clicked() {
                export = Some(false);
            }
            if ui.button("Clear").clicked() {
                self.clear();
            }
        });
        if let Some(csv) = export {
            let name = if csv { "traffic.csv" } else { "traffic.txt" };
            if let Some(path) = rfd::FileDialog::new().set_title("Export Traffic").set_file_name(name).save_file() {
                self.status = Some(match self.export(&path, csv, codepage) {
                    Ok(count) => format!("Exported {count} packets to {}.", path.display()),
                    Err(error) => error,
                });
            }
        }
        if rebuild {
            self.rebuild();
        }
        if self.lines_dirty {
            self.rebuild();
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} packets, {} bytes received, {} sent", self.packets.len(), self.total_rx, self.total_tx)).small().weak());
            if let Some(status) = &self.status {
                ui.label(RichText::new(status).small());
            }
        });
        ui.separator();
        let font = FontId::monospace(13.0);
        let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font)) + 2.0;
        let glyph = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        let visuals = ui.visuals().clone();
        let rx_color = if visuals.dark_mode { Color32::from_rgb(120, 200, 140) } else { Color32::from_rgb(20, 120, 50) };
        let tx_color = if visuals.dark_mode { Color32::from_rgb(120, 170, 240) } else { Color32::from_rgb(30, 80, 180) };
        let mark_fill = if visuals.dark_mode { Color32::from_rgb(90, 60, 20) } else { Color32::from_rgb(255, 230, 170) };
        let found_fill = visuals.selection.bg_fill.gamma_multiply(0.6);
        let weak = visuals.weak_text_color();
        let text = visuals.text_color();
        let mut area = egui::ScrollArea::vertical().id_salt(("mimir-traffic", id)).auto_shrink([false, false]).stick_to_bottom(true);
        if let Some(line) = self.scroll_to.take() {
            area = area.vertical_scroll_offset((line as f32 * (row_height + ui.spacing().item_spacing.y)).max(0.0));
        }
        let lines = &self.lines;
        let packets = &self.packets;
        let dropped = self.dropped;
        let found = self.found;
        area.show_rows(ui, row_height, lines.len(), |ui, range| {
            for &(index, line) in &lines[range] {
                let Some(packet) = index.checked_sub(dropped).and_then(|position| packets.get(position as usize)) else {
                    continue;
                };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_height), Sense::hover());
                let painter = ui.painter_at(rect);
                if found == Some(index) {
                    painter.rect_filled(rect, 0.0, found_fill);
                } else if packet.mark {
                    painter.rect_filled(rect, 0.0, mark_fill);
                }
                let (head, hex, ascii) = Self::line_text(packet, line, codepage);
                let color = if packet.dir == Dir::Rx { rx_color } else { tx_color };
                let mut x = rect.min.x + 4.0;
                let y = rect.min.y + 1.0;
                painter.text(egui::pos2(x, y), egui::Align2::LEFT_TOP, &head, font.clone(), if line == 0 { color } else { weak });
                x += glyph * (head.chars().count() as f32 + 1.0);
                painter.text(egui::pos2(x, y), egui::Align2::LEFT_TOP, &hex, font.clone(), text);
                x += glyph * (hex.chars().count() as f32 + 1.0);
                painter.text(egui::pos2(x, y), egui::Align2::LEFT_TOP, &ascii, font.clone(), weak);
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogMode {
    Text,
    Stripped,
    Binary,
    Packets,
}

impl LogMode {
    pub const ALL: [LogMode; 4] = [LogMode::Text, LogMode::Stripped, LogMode::Binary, LogMode::Packets];

    pub fn label(self) -> &'static str {
        match self {
            LogMode::Text => "Text (received, decoded)",
            LogMode::Stripped => "Plain text (escape codes removed)",
            LogMode::Binary => "Raw bytes (received)",
            LogMode::Packets => "Timestamped packets (both ways)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            LogMode::Binary => "bin",
            _ => "log",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Strip {
    Text,
    Escape,
    Csi,
    Osc,
    OscEscape,
}

pub struct Logger {
    pub path: PathBuf,
    pub mode: LogMode,
    file: std::io::BufWriter<std::fs::File>,
    pub written: u64,
    strip: Strip,
    pub error: Option<String>,
}

impl Logger {
    pub fn open(path: PathBuf, mode: LogMode) -> Result<Logger, String> {
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|error| format!("Could not open {}: {error}", path.display()))?;
        Ok(Logger { path, mode, file: std::io::BufWriter::new(file), written: 0, strip: Strip::Text, error: None })
    }

    fn put(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        match self.file.write_all(bytes) {
            Ok(()) => self.written += bytes.len() as u64,
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn flush(&mut self) {
        let _ = self.file.flush();
    }

    pub fn record(&mut self, dir: Dir, bytes: &[u8], at: SystemTime, codepage: CodePage) {
        match self.mode {
            LogMode::Packets => {
                let line = format!("{} {} {:5} {}  |{}|\n", clock(at), dir.label(), bytes.len(), payload::hex_string(bytes), ascii_of(bytes, codepage));
                self.put(line.as_bytes());
            },
            _ if dir == Dir::Tx => {},
            LogMode::Binary => self.put(bytes),
            LogMode::Text => {
                let text = codepage.decode(bytes);
                self.put(text.as_bytes());
            },
            LogMode::Stripped => {
                let text = codepage.decode(bytes);
                let mut out = String::with_capacity(text.len());
                for c in text.chars() {
                    self.strip = match self.strip {
                        Strip::Text => match c {
                            '\u{1b}' => Strip::Escape,
                            '\n' | '\t' => {
                                out.push(c);
                                Strip::Text
                            },
                            c if c.is_control() => Strip::Text,
                            c => {
                                out.push(c);
                                Strip::Text
                            },
                        },
                        Strip::Escape => match c {
                            '[' => Strip::Csi,
                            ']' => Strip::Osc,
                            _ => Strip::Text,
                        },
                        Strip::Csi => {
                            if ('\u{40}'..='\u{7e}').contains(&c) {
                                Strip::Text
                            } else {
                                Strip::Csi
                            }
                        },
                        Strip::Osc => match c {
                            '\u{7}' => Strip::Text,
                            '\u{1b}' => Strip::OscEscape,
                            _ => Strip::Osc,
                        },
                        Strip::OscEscape => Strip::Text,
                    };
                }
                self.put(out.as_bytes());
            },
        }
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_and_searches() {
        let dir = std::env::temp_dir().join(format!("mimir-traffic-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("log.txt");
        let mut logger = Logger::open(path.clone(), LogMode::Stripped).unwrap();
        logger.record(Dir::Rx, b"\x1b[1;32mgreen\x1b[0m\r\nline\x1b]0;title\x07!", SystemTime::now(), CodePage::Utf8);
        drop(logger);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "green\nline!");
        let mut traffic = Traffic::new();
        let now = Instant::now();
        traffic.push(Dir::Rx, b"hello".to_vec(), now, false);
        traffic.push(Dir::Tx, b"\x01\x02".to_vec(), now, false);
        traffic.push(Dir::Rx, b"world".to_vec(), now, false);
        traffic.search = "WORLD".into();
        assert!(traffic.find_next());
        assert_eq!(traffic.count_matches(), 1);
        traffic.search = "01 02".into();
        traffic.search_hex = true;
        assert_eq!(traffic.count_matches(), 1);
        let csv = dir.join("out.csv");
        assert_eq!(traffic.export(&csv, true, CodePage::Utf8).unwrap(), 3);
        assert!(std::fs::read_to_string(&csv).unwrap().contains(",TX,,2,01 02,"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
