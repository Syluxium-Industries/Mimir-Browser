// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::VecDeque;

use egui::{Color32, FontId, RichText, Sense, Stroke};

const MAX_SERIES: usize = 8;

pub const COLORS: [Color32; 8] = [
    Color32::from_rgb(80, 170, 255),
    Color32::from_rgb(255, 140, 60),
    Color32::from_rgb(90, 200, 110),
    Color32::from_rgb(230, 80, 100),
    Color32::from_rgb(180, 120, 240),
    Color32::from_rgb(230, 200, 60),
    Color32::from_rgb(60, 200, 200),
    Color32::from_rgb(200, 200, 200),
];

pub struct Scope {
    line: Vec<u8>,
    series: Vec<VecDeque<f64>>,
    names: Vec<String>,
    pub points: usize,
    pub paused: bool,
    pub lines_seen: u64,
    bits: VecDeque<u8>,
    named: bool,
}

impl Default for Scope {
    fn default() -> Self {
        Self { line: Vec::new(), series: Vec::new(), names: Vec::new(), points: 500, paused: false, lines_seen: 0, bits: VecDeque::new(), named: false }
    }
}

pub fn parse_line(line: &str) -> Vec<(Option<String>, f64)> {
    let mut values = Vec::new();
    let mut line = line.to_string();
    for (from, to) in [(": ", ":"), ("= ", "="), (" =", "="), (" :", ":")] {
        while line.contains(from) {
            line = line.replace(from, to);
        }
    }
    for field in line.split([',', ';', '\t', ' ']) {
        let field = field.trim();
        if field.is_empty() {
            continue;
        }
        let (name, number) = match field.split_once(['=', ':']) {
            Some((name, number)) => (Some(name.trim().to_string()), number.trim()),
            None => (None, field),
        };
        let number = number.trim_end_matches(|c: char| c.is_alphabetic() || c == '%');
        if let Ok(value) = number.parse::<f64>() {
            if value.is_finite() {
                values.push((name, value));
            }
        }
    }
    values
}

impl Scope {
    pub fn clear(&mut self) {
        self.series.clear();
        self.names.clear();
        self.lines_seen = 0;
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.bits.push_back(byte);
            if self.bits.len() > 16 {
                self.bits.pop_front();
            }
        }
        if self.paused {
            return;
        }
        for &byte in bytes {
            if byte == b'\n' || byte == b'\r' {
                if !self.line.is_empty() {
                    let line = String::from_utf8_lossy(&self.line).into_owned();
                    self.line.clear();
                    self.add(&line);
                }
            } else if self.line.len() < 4096 {
                self.line.push(byte);
            }
        }
    }

    fn add(&mut self, line: &str) {
        let values = parse_line(line);
        if values.is_empty() {
            return;
        }
        let named = values.iter().all(|(name, _)| name.is_some());
        if self.series.is_empty() {
            self.named = named;
        } else if named != self.named {
            return;
        }
        if named {
            let known = values.iter().any(|(name, _)| name.as_ref().is_some_and(|name| self.names.contains(name)));
            if !self.series.is_empty() && !known {
                return;
            }
            self.lines_seen += 1;
            for (name, value) in values {
                let Some(name) = name else {
                    continue;
                };
                let index = match self.names.iter().position(|existing| *existing == name) {
                    Some(index) => index,
                    None if self.series.len() < MAX_SERIES => {
                        self.names.push(name);
                        self.series.push(VecDeque::new());
                        self.series.len() - 1
                    },
                    None => continue,
                };
                self.push_value(index, value);
            }
        } else {
            let count = values.len().min(MAX_SERIES);
            if !self.series.is_empty() && count != self.series.len() {
                return;
            }
            self.lines_seen += 1;
            for (index, (_, value)) in values.into_iter().take(MAX_SERIES).enumerate() {
                if self.series.len() <= index {
                    self.series.push(VecDeque::new());
                    self.names.push(format!("Value {}", index + 1));
                }
                self.push_value(index, value);
            }
        }
    }

    fn push_value(&mut self, index: usize, value: f64) {
        let limit = self.points.max(10);
        let series = &mut self.series[index];
        series.push_back(value);
        while series.len() > limit {
            series.pop_front();
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Plots numbers from each received line, for example 12.5,3,-7 or temp=21.5 hum=40.").small().weak());
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.paused, "Pause");
            ui.label("Points");
            ui.add(egui::DragValue::new(&mut self.points).range(10..=10_000));
            if ui.button("Clear").clicked() {
                self.clear();
            }
        });
        let height = 200.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals();
        painter.rect_filled(rect, 4.0, visuals.extreme_bg_color);
        let grid = visuals.weak_text_color().gamma_multiply(0.3);
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for series in &self.series {
            for &value in series {
                low = low.min(value);
                high = high.max(value);
            }
        }
        if self.series.is_empty() || low > high {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Waiting for numbers...", FontId::proportional(13.0), visuals.weak_text_color());
        } else {
            if (high - low).abs() < 1e-9 {
                low -= 1.0;
                high += 1.0;
            }
            let pad = (high - low) * 0.05;
            low -= pad;
            high += pad;
            let plot = rect.shrink2(egui::vec2(6.0, 8.0));
            for step in 0..=4 {
                let y = plot.min.y + plot.height() * step as f32 / 4.0;
                painter.line_segment([egui::pos2(plot.min.x, y), egui::pos2(plot.max.x, y)], Stroke::new(1.0, grid));
                let value = high - (high - low) * step as f64 / 4.0;
                painter.text(egui::pos2(plot.min.x + 2.0, y), if step == 0 { egui::Align2::LEFT_TOP } else { egui::Align2::LEFT_BOTTOM }, format!("{value:.3}"), FontId::monospace(10.0), visuals.weak_text_color());
            }
            let count = self.series.iter().map(VecDeque::len).max().unwrap_or(2).clamp(2, self.points.max(10));
            for (index, series) in self.series.iter().enumerate() {
                let offset = count.saturating_sub(series.len());
                let points: Vec<egui::Pos2> = series
                    .iter()
                    .enumerate()
                    .map(|(position, value)| {
                        let x = plot.min.x + plot.width() * (offset + position) as f32 / (count - 1).max(1) as f32;
                        let y = plot.max.y - plot.height() * ((value - low) / (high - low)) as f32;
                        egui::pos2(x, y)
                    })
                    .collect();
                if points.len() >= 2 {
                    painter.add(egui::Shape::line(points, Stroke::new(1.5, COLORS[index % COLORS.len()])));
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            for (index, series) in self.series.iter().enumerate() {
                let (swatch, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
                ui.painter().rect_filled(swatch, 2.0, COLORS[index % COLORS.len()]);
                ui.label(RichText::new(format!("{} {}", self.names[index], series.back().map(|value| format!("{value}")).unwrap_or_default())).small());
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Bits of the last received bytes").strong());
        let font = FontId::monospace(12.0);
        let cell = 16.0;
        for byte in self.bits.iter().copied().collect::<Vec<u8>>() {
            let (row, _) = ui.allocate_exact_size(egui::vec2(cell * 8.0 + 110.0, cell), Sense::hover());
            let painter = ui.painter_at(row);
            let on = ui.visuals().selection.bg_fill;
            let off = ui.visuals().faint_bg_color;
            for bit in 0..8 {
                let set = byte & (0x80 >> bit) != 0;
                let cell_rect = egui::Rect::from_min_size(egui::pos2(row.min.x + bit as f32 * cell, row.min.y), egui::vec2(cell - 2.0, cell - 2.0));
                painter.rect_filled(cell_rect, 2.0, if set { on } else { off });
                painter.text(cell_rect.center(), egui::Align2::CENTER_CENTER, if set { "1" } else { "0" }, FontId::monospace(10.0), ui.visuals().text_color());
            }
            let label = format!("{byte:02X} {byte:3} {}", if (0x20..0x7f).contains(&byte) { byte as char } else { '.' });
            painter.text(egui::pos2(row.min.x + cell * 8.0 + 8.0, row.min.y), egui::Align2::LEFT_TOP, label, font.clone(), ui.visuals().text_color());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let values = parse_line("12.5,3,-7");
        assert_eq!(values.iter().map(|(_, value)| *value).collect::<Vec<_>>(), vec![12.5, 3.0, -7.0]);
        let values = parse_line("temp=21.5C hum: 40%");
        assert_eq!(values[0], (Some("temp".into()), 21.5));
        assert_eq!(values[1], (Some("hum".into()), 40.0));
        let mut scope = Scope::default();
        scope.feed(b"1,2\r\n3,4\n");
        assert_eq!(scope.lines_seen, 2);
        assert_eq!(scope.series.len(), 2);
    }
}
