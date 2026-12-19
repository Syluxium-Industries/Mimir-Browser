// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, Event, FontId, Key, Modifiers, Pos2, Rect, Sense, Stroke, Vec2};

use crate::termio::Size;

type ColorReply = Arc<dyn Fn(Rgb) -> String + Sync + Send>;
type SizeReply = Arc<dyn Fn(WindowSize) -> String + Sync + Send>;

#[derive(Default)]
struct Pending {
    writes: Vec<u8>,
    title: Option<Option<String>>,
    copy: Option<String>,
    colors: Vec<(usize, ColorReply)>,
    sizes: Vec<SizeReply>,
}

#[derive(Clone, Default)]
struct Listener(Arc<Mutex<Pending>>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let Ok(mut pending) = self.0.lock() else {
            return;
        };
        match event {
            TermEvent::PtyWrite(text) => pending.writes.extend_from_slice(text.as_bytes()),
            TermEvent::Title(title) => pending.title = Some(Some(title)),
            TermEvent::ResetTitle => pending.title = Some(None),
            TermEvent::ClipboardStore(_, text) => pending.copy = Some(text),
            TermEvent::ColorRequest(index, reply) => pending.colors.push((index, reply)),
            TermEvent::TextAreaSizeRequest(reply) => pending.sizes.push(reply),
            _ => {},
        }
    }
}

struct Palette {
    ansi: [Color32; 16],
    fg: Color32,
    bg: Color32,
    selection: Color32,
}

fn palette(dark: bool) -> Palette {
    let rgb = |r, g, b| Color32::from_rgb(r, g, b);
    if dark {
        Palette {
            ansi: [
                rgb(0x1e, 0x1e, 0x1e),
                rgb(0xe0, 0x5a, 0x5a),
                rgb(0x6c, 0xc6, 0x6a),
                rgb(0xe5, 0xc0, 0x7b),
                rgb(0x5c, 0x9c, 0xf5),
                rgb(0xc6, 0x78, 0xdd),
                rgb(0x4e, 0xc0, 0xcf),
                rgb(0xd0, 0xd0, 0xd0),
                rgb(0x76, 0x76, 0x76),
                rgb(0xff, 0x7b, 0x72),
                rgb(0x8d, 0xe0, 0x8a),
                rgb(0xf5, 0xd9, 0x8b),
                rgb(0x82, 0xb8, 0xff),
                rgb(0xdd, 0x9b, 0xf0),
                rgb(0x76, 0xdc, 0xe8),
                rgb(0xff, 0xff, 0xff),
            ],
            fg: rgb(0xd8, 0xd8, 0xd8),
            bg: rgb(0x1b, 0x1b, 0x1d),
            selection: rgb(0x2f, 0x52, 0x7c),
        }
    } else {
        Palette {
            ansi: [
                rgb(0x00, 0x00, 0x00),
                rgb(0xc4, 0x1a, 0x16),
                rgb(0x1d, 0x8a, 0x26),
                rgb(0x9a, 0x6e, 0x00),
                rgb(0x1c, 0x5d, 0xc4),
                rgb(0xa3, 0x2a, 0xb0),
                rgb(0x0b, 0x82, 0x96),
                rgb(0xb8, 0xb8, 0xb8),
                rgb(0x66, 0x66, 0x66),
                rgb(0xe0, 0x3a, 0x32),
                rgb(0x2f, 0xa8, 0x3a),
                rgb(0xb5, 0x8a, 0x00),
                rgb(0x3a, 0x7b, 0xe8),
                rgb(0xc2, 0x43, 0xcf),
                rgb(0x13, 0xa0, 0xb5),
                rgb(0x80, 0x80, 0x80),
            ],
            fg: rgb(0x20, 0x20, 0x20),
            bg: rgb(0xff, 0xff, 0xff),
            selection: rgb(0xb3, 0xd4, 0xfc),
        }
    }
}

fn blend(a: Color32, b: Color32, amount: f32) -> Color32 {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * amount).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

impl Palette {
    fn indexed(&self, index: usize, colors: &Colors) -> Color32 {
        if let Some(rgb) = colors[index] {
            return Color32::from_rgb(rgb.r, rgb.g, rgb.b);
        }
        match index {
            0..16 => self.ansi[index],
            16..232 => {
                let value = index - 16;
                let level = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
                Color32::from_rgb(level(value / 36), level((value / 6) % 6), level(value % 6))
            },
            232..256 => {
                let gray = (8 + (index - 232) * 10) as u8;
                Color32::from_gray(gray)
            },
            256 | 258 | 267 => self.fg,
            257 => self.bg,
            259..=266 => blend(self.indexed(index - 259, colors), self.bg, 0.35),
            268 => blend(self.fg, self.bg, 0.35),
            _ => self.fg,
        }
    }

    fn resolve(&self, color: Color, colors: &Colors) -> Color32 {
        match color {
            Color::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            Color::Indexed(index) => self.indexed(index as usize, colors),
            Color::Named(named) => self.indexed(named as usize, colors),
        }
    }
}

pub struct Screen {
    term: Term<Listener>,
    parser: Processor,
    listener: Listener,
    size: Size,
    cell: Vec2,
    pub title: Option<String>,
    pub focused: bool,
    pub focus_request: bool,
    pending: Vec<Event>,
    expect_paste: Option<std::time::Instant>,
    scroll_rest: f32,
    held: Option<u8>,
    last_report: Option<(usize, usize)>,
    pub font_scale: f32,
    id: egui::Id,
    origin: Pos2,
    selecting: bool,
    dark: bool,
    last_pass: u64,
}

pub struct ScreenOutput {
    pub bytes: Vec<u8>,
    pub resize: Option<Size>,
}

const SEMANTIC: &str = ",\u{2502}`|:\"' ()[]{}<>\t";

impl Screen {
    pub fn new(id: u64) -> Self {
        let listener = Listener::default();
        let config = Config { scrolling_history: 10_000, semantic_escape_chars: SEMANTIC.into(), ..Default::default() };
        let term = Term::new(config, &TermSize::new(80, 24), listener.clone());
        Self {
            term,
            parser: Processor::new(),
            listener,
            size: Size { cols: 80, rows: 24, width: 0, height: 0 },
            cell: Vec2::new(8.0, 16.0),
            title: None,
            focused: false,
            focus_request: true,
            pending: Vec::new(),
            expect_paste: None,
            scroll_rest: 0.0,
            held: None,
            last_report: None,
            font_scale: 1.0,
            id: egui::Id::unique(("mimir-terminal", id)),
            origin: Pos2::ZERO,
            selecting: false,
            dark: true,
            last_pass: 0,
        }
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn zoom(&mut self, step: i32) {
        self.font_scale = match step {
            0 => 1.0,
            s if s > 0 => (self.font_scale + 0.1).min(3.0),
            _ => (self.font_scale - 0.1).max(0.6),
        };
    }

    pub fn take_writes(&mut self) -> (Vec<u8>, Option<String>) {
        let Ok(mut pending) = self.listener.0.lock() else {
            return (Vec::new(), None);
        };
        let mut writes = std::mem::take(&mut pending.writes);
        for (index, reply) in pending.colors.drain(..) {
            let color = palette(self.dark).indexed(index, self.term.colors());
            writes.extend_from_slice(reply(Rgb { r: color.r(), g: color.g(), b: color.b() }).as_bytes());
        }
        for reply in pending.sizes.drain(..) {
            let size = WindowSize {
                num_lines: self.size.rows,
                num_cols: self.size.cols,
                cell_width: self.cell.x.round() as u16,
                cell_height: self.cell.y.round() as u16,
            };
            writes.extend_from_slice(reply(size).as_bytes());
        }
        if let Some(title) = pending.title.take() {
            self.title = title.filter(|title| !title.trim().is_empty());
        }
        (writes, pending.copy.take())
    }

    pub fn claim_keys(&mut self, ctx: &egui::Context) {
        if !self.focused || !ctx.memory(|memory| memory.has_focus(self.id)) {
            return;
        }
        let mut claimed = Vec::new();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let take = wants(event);
                if take {
                    claimed.push(event.clone());
                }
                !take
            });
        });
        self.pending.extend(claimed);
    }

    fn paste_bytes(&self, text: &str) -> Vec<u8> {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            let clean = text.replace('\x1b', "");
            format!("\x1b[200~{clean}\x1b[201~").into_bytes()
        } else {
            text.into_bytes()
        }
    }

    fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string().filter(|text| !text.is_empty())
    }

    pub fn copy(&mut self, ctx: &egui::Context) {
        if let Some(text) = self.selected_text() {
            ctx.copy_text(text);
        }
        self.focus_request = true;
    }

    pub fn paste(&mut self, ctx: &egui::Context) {
        self.expect_paste = Some(std::time::Instant::now());
        self.focus_request = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }

    pub fn select_all(&mut self) {
        let top = self.term.topmost_line();
        let bottom = self.term.bottommost_line();
        let mut selection = Selection::new(SelectionType::Lines, Point::new(top, Column(0)), Side::Left);
        selection.update(Point::new(bottom, self.term.last_column()), Side::Right);
        self.term.selection = Some(selection);
    }

    fn point_at(&self, pos: Pos2) -> (Point, Side) {
        let x = ((pos.x - self.origin.x) / self.cell.x).max(0.0);
        let y = ((pos.y - self.origin.y) / self.cell.y).max(0.0);
        let col = (x as usize).min(self.size.cols.saturating_sub(1) as usize);
        let row = (y as usize).min(self.size.rows.saturating_sub(1) as usize);
        let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        let offset = self.term.grid().display_offset() as i32;
        (Point::new(Line(row as i32 - offset), Column(col)), side)
    }

    fn cell_at(&self, pos: Pos2) -> (usize, usize) {
        let col = (((pos.x - self.origin.x) / self.cell.x).max(0.0) as usize).min(self.size.cols.saturating_sub(1) as usize);
        let row = (((pos.y - self.origin.y) / self.cell.y).max(0.0) as usize).min(self.size.rows.saturating_sub(1) as usize);
        (col, row)
    }

    fn mouse_report(&self, button: u8, col: usize, row: usize, pressed: bool, modifiers: Modifiers) -> Vec<u8> {
        let mut code = button;
        if modifiers.shift {
            code += 4;
        }
        if modifiers.alt {
            code += 8;
        }
        if modifiers.ctrl {
            code += 16;
        }
        if self.term.mode().contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{code};{};{}{}", col + 1, row + 1, if pressed { 'M' } else { 'm' }).into_bytes()
        } else {
            let code = if pressed { code } else { 3 + (code & !3) };
            if col >= 223 || row >= 223 {
                return Vec::new();
            }
            vec![0x1b, b'[', b'M', 32 + code, 33 + col as u8, 33 + row as u8]
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, dark: bool) -> ScreenOutput {
        let mut out = ScreenOutput { bytes: Vec::new(), resize: None };
        self.dark = dark;
        let palette = palette(dark);
        let ppp = ui.ctx().pixels_per_point();
        let font = FontId::monospace(14.0 * self.font_scale);
        let (glyph, row) = ui.fonts_mut(|fonts| (fonts.glyph_width(&font, 'M'), fonts.row_height(&font)));
        let row = ((row * ppp).ceil() / ppp).max(1.0);
        self.cell = Vec2::new(glyph.max(1.0), row);
        let rect = ui.available_rect_before_wrap();
        let response = ui.interact(rect, self.id, Sense::click_and_drag());
        let inner = rect.shrink2(Vec2::new(6.0, 4.0));
        self.origin = Pos2::new((inner.min.x * ppp).round() / ppp, (inner.min.y * ppp).round() / ppp);
        let cols = ((inner.width() / self.cell.x).floor() as u16).max(2);
        let rows = ((inner.height() / self.cell.y).floor() as u16).max(1);
        let wanted = Size { cols, rows, width: (cols as f32 * self.cell.x * ppp) as u16, height: (rows as f32 * self.cell.y * ppp) as u16 };
        if wanted != self.size {
            if wanted.cols != self.size.cols || wanted.rows != self.size.rows {
                self.term.resize(TermSize::new(cols as usize, rows as usize));
                out.resize = Some(wanted);
            }
            self.size = wanted;
        }

        let pass = ui.ctx().cumulative_pass_nr();
        if pass > self.last_pass + 1 {
            self.focus_request = true;
        }
        self.last_pass = pass;
        if self.focus_request {
            response.request_focus();
            self.focus_request = false;
        }
        if response.clicked() || response.drag_started() || response.secondary_clicked() {
            response.request_focus();
        }
        let focused = response.has_focus();
        if focused != self.focused {
            if self.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                out.bytes.extend_from_slice(if focused { b"\x1b[I" } else { b"\x1b[O" });
            }
            self.focused = focused;
            self.term.is_focused = focused;
        }
        if focused {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(response.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            });
        }

        let modifiers = ui.input(|input| input.modifiers);
        let mode = *self.term.mode();
        let app_mouse = mode.intersects(TermMode::MOUSE_MODE) && !modifiers.shift;
        let mut typed = false;

        let events = std::mem::take(&mut self.pending);
        if focused {
            for event in events {
                match event {
                    Event::Text(text) => {
                        if modifiers.alt && !modifiers.ctrl {
                            out.bytes.push(0x1b);
                        }
                        out.bytes.extend_from_slice(text.as_bytes());
                        typed = true;
                    },
                    Event::Ime(egui::ImeEvent::Commit(text)) => {
                        out.bytes.extend_from_slice(text.as_bytes());
                        typed = true;
                    },
                    Event::Copy => {
                        out.bytes.push(0x03);
                        typed = true;
                    },
                    Event::Cut => {
                        out.bytes.push(0x18);
                        typed = true;
                    },
                    Event::Paste(text) => {
                        if self.expect_paste.take().is_some_and(|when| when.elapsed().as_secs_f32() < 2.0) {
                            out.bytes.extend(self.paste_bytes(&text));
                        } else {
                            out.bytes.push(0x16);
                        }
                        typed = true;
                    },
                    Event::Key { key, pressed: true, modifiers, .. } => {
                        let ctrl = modifiers.ctrl || modifiers.command;
                        if ctrl && modifiers.shift && key == Key::C {
                            if let Some(text) = self.selected_text() {
                                ui.ctx().copy_text(text);
                            }
                            continue;
                        }
                        if (ctrl && modifiers.shift && key == Key::V) || (modifiers.shift && !ctrl && key == Key::Insert) {
                            self.expect_paste = Some(std::time::Instant::now());
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                            continue;
                        }
                        if modifiers.shift && !ctrl && !mode.contains(TermMode::ALT_SCREEN) {
                            let scroll = match key {
                                Key::PageUp => Some(Scroll::PageUp),
                                Key::PageDown => Some(Scroll::PageDown),
                                Key::Home => Some(Scroll::Top),
                                Key::End => Some(Scroll::Bottom),
                                _ => None,
                            };
                            if let Some(scroll) = scroll {
                                self.term.scroll_display(scroll);
                                continue;
                            }
                        }
                        if let Some(bytes) = key_bytes(key, modifiers, mode) {
                            out.bytes.extend(bytes);
                            typed = true;
                        }
                    },
                    _ => {},
                }
            }
        }
        if typed {
            self.term.scroll_display(Scroll::Bottom);
        }

        let mut menu_paste = false;
        let mut menu_copy = false;
        if let Some(pos) = response.hover_pos() {
            let rows = self.size.rows as f32;
            let cell_height = self.cell.y;
            let delta: f32 = ui.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        Event::MouseWheel { unit, delta, .. } => Some(match unit {
                            egui::MouseWheelUnit::Line => delta.y * 3.0,
                            egui::MouseWheelUnit::Page => delta.y * rows,
                            egui::MouseWheelUnit::Point => delta.y / cell_height,
                        }),
                        _ => None,
                    })
                    .sum()
            });
            let _ = pos;
            if delta != 0.0 {
                self.scroll_rest += delta;
                let lines = self.scroll_rest.trunc() as i32;
                self.scroll_rest -= lines as f32;
                if lines != 0 {
                    if app_mouse {
                        let (col, row) = self.cell_at(pos);
                        for _ in 0..lines.unsigned_abs().min(10) {
                            out.bytes.extend(self.mouse_report(if lines > 0 { 64 } else { 65 }, col, row, true, modifiers));
                        }
                    } else if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
                        let arrow: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                            (true, true) => b"\x1bOA",
                            (true, false) => b"\x1b[A",
                            (false, true) => b"\x1bOB",
                            (false, false) => b"\x1b[B",
                        };
                        for _ in 0..lines.unsigned_abs().min(30) {
                            out.bytes.extend_from_slice(arrow);
                        }
                    } else {
                        self.term.scroll_display(Scroll::Delta(lines));
                    }
                }
            }
        }

        if app_mouse {
            let events = ui.input(|input| input.events.clone());
            for event in events {
                match event {
                    Event::PointerButton { pos, button, pressed, modifiers } if inner.expand(6.0).contains(pos) || (!pressed && self.held.is_some()) => {
                        let code = match button {
                            egui::PointerButton::Primary => 0,
                            egui::PointerButton::Middle => 1,
                            egui::PointerButton::Secondary => 2,
                            _ => continue,
                        };
                        let (col, row) = self.cell_at(pos);
                        out.bytes.extend(self.mouse_report(code, col, row, pressed, modifiers));
                        self.held = if pressed { Some(code) } else { None };
                        self.last_report = Some((col, row));
                    },
                    Event::PointerMoved(pos) if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => {
                        let (col, row) = self.cell_at(pos);
                        if self.last_report == Some((col, row)) {
                            continue;
                        }
                        match self.held {
                            Some(code) => out.bytes.extend(self.mouse_report(code + 32, col, row, true, modifiers)),
                            None if mode.contains(TermMode::MOUSE_MOTION) && inner.contains(pos) => out.bytes.extend(self.mouse_report(35, col, row, true, modifiers)),
                            None => continue,
                        }
                        self.last_report = Some((col, row));
                    },
                    _ => {},
                }
            }
        } else {
            self.held = None;
            if let Some(pos) = response.interact_pointer_pos() {
                let (point, side) = self.point_at(pos);
                if response.triple_clicked() {
                    self.term.selection = Some(Selection::new(SelectionType::Lines, point, side));
                    self.selecting = false;
                } else if response.double_clicked() {
                    self.term.selection = Some(Selection::new(SelectionType::Semantic, point, side));
                    self.selecting = false;
                } else if response.drag_started_by(egui::PointerButton::Primary) {
                    let start = ui.input(|input| input.pointer.press_origin()).unwrap_or(pos);
                    let (start, start_side) = self.point_at(start);
                    let kind = if modifiers.alt { SelectionType::Block } else { SelectionType::Simple };
                    let mut selection = Selection::new(kind, start, start_side);
                    selection.update(point, side);
                    self.term.selection = Some(selection);
                    self.selecting = true;
                } else if response.dragged_by(egui::PointerButton::Primary) && self.selecting {
                    if let Some(selection) = self.term.selection.as_mut() {
                        selection.update(point, side);
                    }
                    if pos.y < inner.min.y {
                        self.term.scroll_display(Scroll::Delta(1));
                    } else if pos.y > inner.max.y {
                        self.term.scroll_display(Scroll::Delta(-1));
                    }
                } else if response.clicked_by(egui::PointerButton::Primary) && !response.double_clicked() {
                    self.term.selection = None;
                }
            }
            if response.drag_stopped() && self.selecting {
                self.selecting = false;
                if self.term.selection.as_ref().is_some_and(|selection| selection.is_empty()) {
                    self.term.selection = None;
                }
            }
        }
        for event in ui.input(|input| input.events.clone()) {
            if let Event::MiddleClickPaste { pos, text } = event {
                if rect.contains(pos) && !app_mouse {
                    out.bytes.extend(self.paste_bytes(&text));
                }
            }
        }

        let has_selection = self.selected_text().is_some();
        let mut select_all = false;
        let mut clear = false;
        let mut reset = false;
        response.context_menu(|ui| {
            if ui.add_enabled(has_selection, egui::Button::new("Copy").shortcut_text("Ctrl+Shift+C")).clicked() {
                menu_copy = true;
                ui.close();
            }
            if ui.add(egui::Button::new("Paste").shortcut_text("Ctrl+Shift+V")).clicked() {
                menu_paste = true;
                ui.close();
            }
            if ui.button("Select All").clicked() {
                select_all = true;
                ui.close();
            }
            ui.separator();
            if ui.button("Clear Scrollback").clicked() {
                clear = true;
                ui.close();
            }
            if ui.button("Reset Terminal").clicked() {
                reset = true;
                ui.close();
            }
        });
        if menu_copy {
            if let Some(text) = self.selected_text() {
                ui.ctx().copy_text(text);
            }
        }
        if menu_paste {
            self.expect_paste = Some(std::time::Instant::now());
            self.focus_request = true;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        if select_all {
            self.select_all();
        }
        if clear {
            self.term.grid_mut().clear_history();
        }
        if reset {
            self.feed(b"\x1bc");
        }

        self.paint(ui, rect, &palette, &font, focused, ppp);
        if response.hovered() {
            ui.ctx().set_cursor_icon(if app_mouse { egui::CursorIcon::Default } else { egui::CursorIcon::Text });
        }
        out
    }

    fn paint(&self, ui: &mut egui::Ui, rect: Rect, palette: &Palette, font: &FontId, focused: bool, ppp: f32) {
        let painter = ui.painter_at(rect);
        let content = self.term.renderable_content();
        let colors = content.colors;
        let default_bg = palette.indexed(NamedColor::Background as usize, colors);
        painter.rect_filled(rect, 0.0, default_bg);
        let offset = content.display_offset as i32;
        let cursor = content.cursor;
        let selection = content.selection;
        let cursor_visible = cursor.shape != CursorShape::Hidden && offset == 0;
        let cursor_color = palette.indexed(NamedColor::Cursor as usize, colors);
        let selection_color = palette.selection;
        let cell = self.cell;
        let origin = self.origin;
        let cell_rect = |row: i32, col: usize, width: usize| {
            Rect::from_min_size(Pos2::new(origin.x + col as f32 * cell.x, origin.y + row as f32 * cell.y), Vec2::new(cell.x * width as f32, cell.y))
        };
        let mut backgrounds: Vec<(i32, usize, usize, Color32)> = Vec::new();
        let mut runs: Vec<(i32, usize, String, Color32, bool, bool)> = Vec::new();
        let mut singles: Vec<(i32, usize, usize, String, Color32, bool, bool)> = Vec::new();
        let mut boxes: Vec<(i32, usize, char, Color32)> = Vec::new();
        let mut lines: Vec<(Rect, Color32, bool)> = Vec::new();
        let mut cursor_cell: Option<(i32, usize, usize, Color32)> = None;
        for indexed in content.display_iter {
            let point = indexed.point;
            let cell_ref = indexed.cell;
            let flags = cell_ref.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let row = point.line.0 + offset;
            let col = point.column.0;
            let width = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            let mut fg_color = cell_ref.fg;
            if flags.contains(Flags::BOLD) {
                if let Color::Named(named) = fg_color {
                    let index = named as usize;
                    if index < 8 {
                        fg_color = Color::Indexed(index as u8 + 8);
                    }
                }
            }
            let mut fg = palette.resolve(fg_color, colors);
            let mut bg = palette.resolve(cell_ref.bg, colors);
            if flags.contains(Flags::DIM) {
                fg = blend(fg, bg, 0.4);
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if selection.is_some_and(|range| range.contains(point)) {
                bg = selection_color;
                if !ui.visuals().dark_mode && fg == palette.bg {
                    fg = palette.fg;
                }
            }
            let at_cursor = cursor_visible && point == cursor.point;
            if at_cursor {
                cursor_cell = Some((row, col, width, fg));
                if focused && cursor.shape == CursorShape::Block {
                    fg = if bg == cursor_color { default_bg } else { bg };
                    bg = cursor_color;
                }
            }
            if bg != default_bg {
                match backgrounds.last_mut() {
                    Some(last) if last.0 == row && last.2 == col && last.3 == bg => last.2 = col + width,
                    _ => backgrounds.push((row, col, col + width, bg)),
                }
            }
            let c = cell_ref.c;
            if flags.contains(Flags::HIDDEN) || c == ' ' || c == '\t' || c == '\0' {
                if flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) {
                    lines.push((cell_rect(row, col, width), fg, flags.contains(Flags::STRIKEOUT)));
                }
                continue;
            }
            let bold = flags.contains(Flags::BOLD);
            let italic = flags.contains(Flags::ITALIC);
            if flags.intersects(Flags::ALL_UNDERLINES) {
                lines.push((cell_rect(row, col, width), fg, false));
            }
            if flags.contains(Flags::STRIKEOUT) {
                lines.push((cell_rect(row, col, width), fg, true));
            }
            if ('\u{2500}'..='\u{259f}').contains(&c) && box_supported(c) {
                boxes.push((row, col, c, fg));
                continue;
            }
            let zerowidth = cell_ref.zerowidth().filter(|extra| !extra.is_empty());
            if c.is_ascii_graphic() && width == 1 && zerowidth.is_none() {
                match runs.last_mut() {
                    Some(last) if last.0 == row && last.1 + last.2.len() == col && last.3 == fg && last.4 == bold && last.5 == italic => last.2.push(c),
                    _ => runs.push((row, col, c.to_string(), fg, bold, italic)),
                }
            } else {
                let mut text = c.to_string();
                if let Some(extra) = zerowidth {
                    text.extend(extra.iter());
                }
                singles.push((row, col, width, text, fg, bold, italic));
            }
        }
        for (row, start, end, color) in backgrounds {
            painter.rect_filled(cell_rect(row, start, end - start), 0.0, color);
        }
        let thickness = (cell.y / 16.0).max(1.0 / ppp);
        for (area, color, strike) in lines {
            let y = if strike { area.center().y } else { area.max.y - thickness * 1.5 };
            painter.rect_filled(Rect::from_min_max(Pos2::new(area.min.x, y), Pos2::new(area.max.x, y + thickness)), 0.0, color);
        }
        let format = |color: Color32, italic: bool| TextFormat { font_id: font.clone(), color, italics: italic, ..Default::default() };
        let draw = |pos: Pos2, text: String, color: Color32, bold: bool, italic: bool| {
            let galley = painter.layout_job(LayoutJob::single_section(text, format(color, italic)));
            painter.galley(pos, galley.clone(), color);
            if bold {
                painter.galley(pos + Vec2::new((0.6 / ppp).max(0.5), 0.0), galley, color);
            }
        };
        for (row, col, text, color, bold, italic) in runs {
            draw(cell_rect(row, col, 1).min, text, color, bold, italic);
        }
        for (row, col, width, text, color, bold, italic) in singles {
            let area = cell_rect(row, col, width);
            let galley = painter.layout_job(LayoutJob::single_section(text, format(color, italic)));
            let size = galley.size();
            let x = if size.x > area.width() { area.min.x } else { area.center().x - size.x / 2.0 };
            let pos = Pos2::new(x, area.min.y);
            painter.galley(pos, galley.clone(), color);
            if bold {
                painter.galley(pos + Vec2::new(0.6, 0.0), galley, color);
            }
        }
        for (row, col, c, color) in boxes {
            draw_box(&painter, cell_rect(row, col, 1), c, color, ppp);
        }
        if let Some((row, col, width, _)) = cursor_cell {
            let area = cell_rect(row, col, width);
            let stroke_width = (1.5 / ppp).max(1.0 / ppp).max(thickness);
            match cursor.shape {
                CursorShape::Block if !focused => {
                    painter.rect_stroke(area.shrink(stroke_width / 2.0), 0.0, Stroke::new(stroke_width, cursor_color), egui::StrokeKind::Inside);
                },
                CursorShape::HollowBlock => {
                    painter.rect_stroke(area.shrink(stroke_width / 2.0), 0.0, Stroke::new(stroke_width, cursor_color), egui::StrokeKind::Inside);
                },
                CursorShape::Beam => {
                    painter.rect_filled(Rect::from_min_size(area.min, Vec2::new((2.0 / ppp).max(stroke_width), area.height())), 0.0, cursor_color);
                },
                CursorShape::Underline => {
                    let height = (2.0 / ppp).max(stroke_width);
                    painter.rect_filled(Rect::from_min_max(Pos2::new(area.min.x, area.max.y - height), area.max), 0.0, cursor_color);
                },
                _ => {},
            }
        }
    }
}

fn wants(event: &Event) -> bool {
    match event {
        Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::Ime(_) => true,
        Event::Key { key, modifiers, .. } => {
            let ctrl = modifiers.ctrl || modifiers.command;
            if ctrl && modifiers.shift {
                return matches!(key, Key::C | Key::V);
            }
            if ctrl
                && matches!(
                    key,
                    Key::Tab
                        | Key::PageUp
                        | Key::PageDown
                        | Key::Plus
                        | Key::Equals
                        | Key::Minus
                        | Key::Num0
                        | Key::Num1
                        | Key::Num2
                        | Key::Num3
                        | Key::Num4
                        | Key::Num5
                        | Key::Num6
                        | Key::Num7
                        | Key::Num8
                        | Key::Num9
                )
            {
                return false;
            }
            !matches!(key, Key::F11)
        },
        _ => false,
    }
}

fn key_bytes(key: Key, modifiers: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    let ctrl = modifiers.ctrl || modifiers.command;
    let alt = modifiers.alt;
    let shift = modifiers.shift;
    let code = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let cursor = |end: char| {
        if code > 1 {
            format!("\x1b[1;{code}{end}")
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{end}")
        } else {
            format!("\x1b[{end}")
        }
    };
    let tilde = |number: u8| if code > 1 { format!("\x1b[{number};{code}~") } else { format!("\x1b[{number}~") };
    let function = |end: char| if code > 1 { format!("\x1b[1;{code}{end}") } else { format!("\x1bO{end}") };
    let text = match key {
        Key::ArrowUp => cursor('A'),
        Key::ArrowDown => cursor('B'),
        Key::ArrowRight => cursor('C'),
        Key::ArrowLeft => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => function('P'),
        Key::F2 => function('Q'),
        Key::F3 => function('R'),
        Key::F4 => function('S'),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        Key::Enter => return Some(if alt { b"\x1b\r".to_vec() } else { b"\r".to_vec() }),
        Key::Tab => return Some(if shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() }),
        Key::Backspace => {
            return Some(if ctrl {
                vec![0x08]
            } else if alt {
                vec![0x1b, 0x7f]
            } else {
                vec![0x7f]
            });
        },
        Key::Escape => return Some(vec![0x1b]),
        _ if ctrl => {
            let byte = match key {
                Key::Space | Key::Num2 => 0x00,
                Key::OpenBracket | Key::Num3 => 0x1b,
                Key::Backslash | Key::Num4 => 0x1c,
                Key::CloseBracket | Key::Num5 => 0x1d,
                Key::Num6 => 0x1e,
                Key::Slash | Key::Num7 | Key::Minus => 0x1f,
                Key::Num8 => 0x7f,
                _ => {
                    let name = key.name();
                    let letter = name.chars().next().filter(|c| name.len() == 1 && c.is_ascii_alphabetic())?;
                    (letter.to_ascii_uppercase() as u8) - b'A' + 1
                },
            };
            return Some(if alt { vec![0x1b, byte] } else { vec![byte] });
        },
        _ => return None,
    };
    Some(text.into_bytes())
}

const BOX_LINES: [u8; 128] = {
    const fn d(up: u8, right: u8, down: u8, left: u8) -> u8 {
        up | (right << 2) | (down << 4) | (left << 6)
    }
    [
        d(0, 1, 0, 1), d(0, 2, 0, 2), d(1, 0, 1, 0), d(2, 0, 2, 0), d(0, 1, 0, 1), d(0, 2, 0, 2), d(1, 0, 1, 0), d(2, 0, 2, 0),
        d(0, 1, 0, 1), d(0, 2, 0, 2), d(1, 0, 1, 0), d(2, 0, 2, 0), d(0, 1, 1, 0), d(0, 2, 1, 0), d(0, 1, 2, 0), d(0, 2, 2, 0),
        d(0, 0, 1, 1), d(0, 0, 1, 2), d(0, 0, 2, 1), d(0, 0, 2, 2), d(1, 1, 0, 0), d(1, 2, 0, 0), d(2, 1, 0, 0), d(2, 2, 0, 0),
        d(1, 0, 0, 1), d(1, 0, 0, 2), d(2, 0, 0, 1), d(2, 0, 0, 2), d(1, 1, 1, 0), d(1, 2, 1, 0), d(2, 1, 1, 0), d(1, 1, 2, 0),
        d(2, 1, 2, 0), d(2, 2, 1, 0), d(1, 2, 2, 0), d(2, 2, 2, 0), d(1, 0, 1, 1), d(1, 0, 1, 2), d(2, 0, 1, 1), d(1, 0, 2, 1),
        d(2, 0, 2, 1), d(2, 0, 1, 2), d(1, 0, 2, 2), d(2, 0, 2, 2), d(0, 1, 1, 1), d(0, 1, 1, 2), d(0, 2, 1, 1), d(0, 2, 1, 2),
        d(0, 1, 2, 1), d(0, 1, 2, 2), d(0, 2, 2, 1), d(0, 2, 2, 2), d(1, 1, 0, 1), d(1, 1, 0, 2), d(1, 2, 0, 1), d(1, 2, 0, 2),
        d(2, 1, 0, 1), d(2, 1, 0, 2), d(2, 2, 0, 1), d(2, 2, 0, 2), d(1, 1, 1, 1), d(1, 1, 1, 2), d(1, 2, 1, 1), d(1, 2, 1, 2),
        d(2, 1, 1, 1), d(1, 1, 2, 1), d(2, 1, 2, 1), d(2, 1, 1, 2), d(2, 2, 1, 1), d(1, 1, 2, 2), d(1, 2, 2, 1), d(2, 2, 1, 2),
        d(1, 2, 2, 2), d(2, 1, 2, 2), d(2, 2, 2, 1), d(2, 2, 2, 2), d(0, 1, 0, 1), d(0, 2, 0, 2), d(1, 0, 1, 0), d(2, 0, 2, 0),
        d(0, 3, 0, 3), d(3, 0, 3, 0), d(0, 3, 1, 0), d(0, 1, 3, 0), d(0, 3, 3, 0), d(0, 0, 1, 3), d(0, 0, 3, 1), d(0, 0, 3, 3),
        d(1, 3, 0, 0), d(3, 1, 0, 0), d(3, 3, 0, 0), d(1, 0, 0, 3), d(3, 0, 0, 1), d(3, 0, 0, 3), d(1, 3, 1, 0), d(3, 1, 3, 0),
        d(3, 3, 3, 0), d(1, 0, 1, 3), d(3, 0, 3, 1), d(3, 0, 3, 3), d(0, 3, 1, 3), d(0, 1, 3, 1), d(0, 3, 3, 3), d(1, 3, 0, 3),
        d(3, 1, 0, 1), d(3, 3, 0, 3), d(1, 3, 1, 3), d(3, 1, 3, 1), d(3, 3, 3, 3), d(0, 1, 1, 0), d(0, 0, 1, 1), d(1, 0, 0, 1),
        d(1, 1, 0, 0), 0, 0, 0, d(0, 0, 0, 1), d(1, 0, 0, 0), d(0, 1, 0, 0), d(0, 0, 1, 0),
        d(0, 0, 0, 2), d(2, 0, 0, 0), d(0, 2, 0, 0), d(0, 0, 2, 0), d(0, 2, 0, 1), d(1, 0, 2, 0), d(0, 1, 0, 2), d(2, 0, 1, 0),
    ]
};

fn box_supported(c: char) -> bool {
    let code = c as u32;
    code >= 0x2580 || BOX_LINES[(code - 0x2500) as usize] != 0 || (0x2571..=0x2573).contains(&code)
}

fn draw_box(painter: &egui::Painter, area: Rect, c: char, color: Color32, ppp: f32) {
    let snap = |value: f32| (value * ppp).round() / ppp;
    let code = c as u32;
    let (x0, y0, x1, y1) = (area.min.x, area.min.y, area.max.x, area.max.y);
    let w = area.width();
    let h = area.height();
    let fill = |rect: Rect, color: Color32| painter.rect_filled(rect, 0.0, color);
    if code >= 0x2580 {
        let part = |left: f32, top: f32, right: f32, bottom: f32| {
            Rect::from_min_max(Pos2::new(snap(x0 + w * left), snap(y0 + h * top)), Pos2::new(snap(x0 + w * right), snap(y0 + h * bottom)))
        };
        match code {
            0x2580 => {
                fill(part(0.0, 0.0, 1.0, 0.5), color);
            },
            0x2581..=0x2588 => {
                let eighths = (code - 0x2580) as f32;
                fill(part(0.0, 1.0 - eighths / 8.0, 1.0, 1.0), color);
            },
            0x2589..=0x258f => {
                let eighths = (0x2590 - code) as f32;
                fill(part(0.0, 0.0, eighths / 8.0, 1.0), color);
            },
            0x2590 => {
                fill(part(0.5, 0.0, 1.0, 1.0), color);
            },
            0x2591 => {
                fill(area, color.gamma_multiply(0.25));
            },
            0x2592 => {
                fill(area, color.gamma_multiply(0.5));
            },
            0x2593 => {
                fill(area, color.gamma_multiply(0.75));
            },
            0x2594 => {
                fill(part(0.0, 0.0, 1.0, 0.125), color);
            },
            0x2595 => {
                fill(part(0.875, 0.0, 1.0, 1.0), color);
            },
            _ => {
                let quadrants: u8 = match code {
                    0x2596 => 0b0100,
                    0x2597 => 0b1000,
                    0x2598 => 0b0001,
                    0x2599 => 0b1101,
                    0x259a => 0b1001,
                    0x259b => 0b0111,
                    0x259c => 0b1011,
                    0x259d => 0b0010,
                    0x259e => 0b0110,
                    _ => 0b1110,
                };
                let cells = [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.5, 0.5)];
                for (index, (left, top)) in cells.into_iter().enumerate() {
                    if quadrants & (1 << index) != 0 {
                        fill(part(left, top, left + 0.5, top + 0.5), color);
                    }
                }
            },
        }
        return;
    }
    let light = (w / 8.0).max(1.0 / ppp);
    let light = snap(light).max(1.0 / ppp);
    let heavy = light * 2.0;
    let cx = snap(x0 + w / 2.0);
    let cy = snap(y0 + h / 2.0);
    if (0x2571..=0x2573).contains(&code) {
        let stroke = Stroke::new(light, color);
        if code != 0x2572 {
            painter.line_segment([Pos2::new(x1, y0), Pos2::new(x0, y1)], stroke);
        }
        if code != 0x2571 {
            painter.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], stroke);
        }
        return;
    }
    let spec = BOX_LINES[(code - 0x2500) as usize];
    let up = spec & 3;
    let right = (spec >> 2) & 3;
    let down = (spec >> 4) & 3;
    let left = (spec >> 6) & 3;
    if (0x256d..=0x2570).contains(&code) {
        let radius = (w / 2.0).min(h / 2.0);
        let (corner, start, end) = match code {
            0x256d => (Pos2::new(cx + radius, cy + radius), 180.0f32, 270.0f32),
            0x256e => (Pos2::new(cx - radius, cy + radius), 270.0, 360.0),
            0x256f => (Pos2::new(cx - radius, cy - radius), 0.0, 90.0),
            _ => (Pos2::new(cx + radius, cy - radius), 90.0, 180.0),
        };
        let mut points = Vec::new();
        for step in 0..=12 {
            let angle = (start + (end - start) * step as f32 / 12.0).to_radians();
            points.push(Pos2::new(corner.x + radius * angle.cos(), corner.y + radius * angle.sin()));
        }
        let stroke = Stroke::new(light, color);
        painter.add(egui::Shape::line(points, stroke));
        let half = light / 2.0;
        if up != 0 {
            fill(Rect::from_min_max(Pos2::new(cx - half, y0), Pos2::new(cx + half, cy - radius + 0.5)), color);
        }
        if down != 0 {
            fill(Rect::from_min_max(Pos2::new(cx - half, cy + radius - 0.5), Pos2::new(cx + half, y1)), color);
        }
        if left != 0 {
            fill(Rect::from_min_max(Pos2::new(x0, cy - half), Pos2::new(cx - radius + 0.5, cy + half)), color);
        }
        if right != 0 {
            fill(Rect::from_min_max(Pos2::new(cx + radius - 0.5, cy - half), Pos2::new(x1, cy + half)), color);
        }
        return;
    }
    let reach = |kind: u8| match kind {
        2 => heavy / 2.0,
        3 => light * 1.5,
        1 => light / 2.0,
        _ => 0.0,
    };
    let vertical_reach = reach(up.max(down)).max(if left == 3 || right == 3 { light * 1.5 } else { 0.0 });
    let horizontal_reach = reach(left.max(right)).max(if up == 3 || down == 3 { light * 1.5 } else { 0.0 });
    let half = light / 2.0;
    let gap = light;
    let bar = |horizontal: bool, offset: f32, from: f32, to: f32| {
        let (a, b) = if from < to { (from, to) } else { (to, from) };
        let rect = if horizontal {
            Rect::from_min_max(Pos2::new(a, cy + offset - half), Pos2::new(b, cy + offset + half))
        } else {
            Rect::from_min_max(Pos2::new(cx + offset - half, a), Pos2::new(cx + offset + half, b))
        };
        fill(rect, color);
    };
    let single = |kind: u8, horizontal: bool, from: f32, to: f32| {
        let (a, b) = if from < to { (from, to) } else { (to, from) };
        let width = if kind == 2 { heavy / 2.0 } else { half };
        let rect = if horizontal {
            Rect::from_min_max(Pos2::new(a, cy - width), Pos2::new(b, cy + width))
        } else {
            Rect::from_min_max(Pos2::new(cx - width, a), Pos2::new(cx + width, b))
        };
        fill(rect, color);
    };
    let (du, dr, dd, dl) = (up == 3, right == 3, down == 3, left == 3);
    let near = |toward: bool, across: bool, opposite: bool| {
        if toward {
            gap
        } else if across && !opposite {
            -gap
        } else {
            0.0
        }
    };
    match right {
        3 => {
            bar(true, -gap, cx + near(du, dd, dl) - half, x1);
            bar(true, gap, cx + near(dd, du, dl) - half, x1);
        },
        0 => {},
        kind => single(kind, true, cx - horizontal_reach, x1),
    }
    match left {
        3 => {
            bar(true, -gap, x0, cx - near(du, dd, dr) + half);
            bar(true, gap, x0, cx - near(dd, du, dr) + half);
        },
        0 => {},
        kind => single(kind, true, x0, cx + horizontal_reach),
    }
    match down {
        3 => {
            bar(false, -gap, cy + near(dl, dr, du) - half, y1);
            bar(false, gap, cy + near(dr, dl, du) - half, y1);
        },
        0 => {},
        kind => single(kind, false, cy - vertical_reach, y1),
    }
    match up {
        3 => {
            bar(false, -gap, y0, cy - near(dl, dr, dd) + half);
            bar(false, gap, y0, cy - near(dr, dl, dd) + half);
        },
        0 => {},
        kind => single(kind, false, y0, cy + vertical_reach),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_keys() {
        let none = TermMode::empty();
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        assert_eq!(key_bytes(Key::C, ctrl, none), Some(vec![3]));
        assert_eq!(key_bytes(Key::ArrowUp, Modifiers::NONE, none), Some(b"\x1b[A".to_vec()));
        assert_eq!(key_bytes(Key::ArrowUp, Modifiers::NONE, TermMode::APP_CURSOR), Some(b"\x1bOA".to_vec()));
        assert_eq!(key_bytes(Key::ArrowLeft, ctrl, none), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(key_bytes(Key::F5, Modifiers::NONE, none), Some(b"\x1b[15~".to_vec()));
        assert_eq!(key_bytes(Key::A, Modifiers::NONE, none), None);
        assert_eq!(BOX_LINES[0x0c], 0b0001_0100);
        assert_eq!(BOX_LINES[0x3c], 0b0101_0101);
        assert_eq!(BOX_LINES[0x50], 0b1100_1100);
        assert_eq!(BOX_LINES[0x6c], 0b1111_1111);
        assert_eq!(BOX_LINES[0x7f], 0b0001_0010);
    }
}
