// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::{Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};

use crate::browser::Browser;
use crate::downloads;
use crate::settings::{self, NewTab, Settings, Startup, Theme};

const SIDEBAR: f32 = 268.0;

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("bold".into()))
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(bold_font(size))
}
const COLUMN: f32 = 880.0;

#[derive(Clone, Copy)]
pub struct Pal {
    pub accent: Color32,
    pub accent_ink: Color32,
    pub on_accent: Color32,
    pub page: Color32,
    pub side: Color32,
    pub card: Color32,
    pub stroke: Color32,
    pub tile: Color32,
    pub tile_stroke: Color32,
    pub chosen: Color32,
    pub chosen_text: Color32,
    pub hero: Color32,
    pub hero_stroke: Color32,
    pub stat: Color32,
    pub field: Color32,
    pub text: Color32,
    pub soft: Color32,
    pub muted: Color32,
    pub off_track: Color32,
    pub off_knob: Color32,
    pub badge: Color32,
    pub badge_text: Color32,
    pub danger: Color32,
    pub hover: Color32,
    pub danger_fill: Color32,
    pub dark: bool,
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    lerp_color(a, b, t)
}

fn luminance(color: Color32) -> f32 {
    let channel = |value: u8| {
        let value = value as f32 / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn readable(color: Color32, against: Color32, toward: Color32) -> Color32 {
    let mut out = color;
    for step in 1..=10 {
        if contrast(out, against) >= 4.5 {
            break;
        }
        out = mix(color, toward, step as f32 * 0.1);
    }
    out
}

pub fn pal(ui: &egui::Ui) -> Pal {
    pal_of(ui.visuals())
}

pub fn pal_ctx(ctx: &egui::Context) -> Pal {
    pal_of(&ctx.global_style().visuals)
}

fn pal_of(visuals: &egui::Visuals) -> Pal {
    let dark = visuals.dark_mode;
    let base = visuals.panel_fill;
    let text = visuals.strong_text_color();
    let accent = crate::theme::accent().map(|(r, g, b)| Color32::from_rgb(r, g, b)).unwrap_or(visuals.selection.bg_fill);
    let toward_contrast = if dark { Color32::WHITE } else { Color32::BLACK };
    let card = if dark { mix(base, text, 0.045) } else { mix(base, Color32::WHITE, 0.75) };
    let tile = if dark { mix(base, text, 0.085) } else { mix(base, Color32::WHITE, 0.4) };
    let field = if dark { mix(base, Color32::BLACK, 0.28) } else { Color32::WHITE };
    let on_accent = if contrast(accent, Color32::BLACK) >= contrast(accent, Color32::WHITE) { Color32::from_rgb(0x10, 0x12, 0x14) } else { Color32::WHITE };
    let accent_ink = readable(accent, card, toward_contrast);
    let chosen = mix(tile, accent, if dark { 0.2 } else { 0.14 });
    let hero = mix(card, accent, if dark { 0.1 } else { 0.08 });
    Pal {
        accent,
        accent_ink,
        on_accent,
        page: base,
        side: if dark { mix(base, Color32::BLACK, 0.18) } else { mix(base, Color32::BLACK, 0.035) },
        card,
        stroke: mix(card, text, if dark { 0.1 } else { 0.11 }),
        tile,
        tile_stroke: mix(tile, text, if dark { 0.15 } else { 0.17 }),
        chosen,
        chosen_text: readable(mix(text, accent, 0.35), chosen, toward_contrast),
        hero,
        hero_stroke: mix(card, accent, 0.35),
        stat: if dark { mix(hero, Color32::BLACK, 0.25) } else { mix(hero, Color32::WHITE, 0.7) },
        field,
        text,
        soft: mix(text, base, 0.14),
        muted: readable(mix(text, base, 0.4), card, toward_contrast),
        off_track: mix(base, text, if dark { 0.22 } else { 0.2 }),
        off_knob: if dark { mix(text, base, 0.3) } else { Color32::WHITE },
        badge: mix(card, accent, if dark { 0.22 } else { 0.16 }),
        badge_text: readable(accent, mix(card, accent, 0.2), toward_contrast),
        danger: if dark { Color32::from_rgb(0xe8, 0x8a, 0x7d) } else { Color32::from_rgb(0xb4, 0x3c, 0x2c) },
        hover: mix(card, mix(text, accent, 0.5), if dark { 0.07 } else { 0.05 }),
        danger_fill: if dark { Color32::from_rgb(0xb4, 0x3c, 0x2c) } else { Color32::from_rgb(0xb4, 0x3c, 0x2c) },
        dark,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Gear,
    Moon,
    Layout,
    Shield,
    ShieldCheck,
    Grid,
    Download,
    Code,
    Refresh,
    Home,
    Page,
    Tabs,
    Check,
    Search,
    Key,
    Puzzle,
    Layers,
    ChevronRight,
    ChevronDown,
    Close,
    Trash,
    Folder,
    Star,
    Clock,
    Pencil,
    External,
    Pause,
    Play,
    File,
    Plus,
    Import,
    Export,
    Keyboard,
    Globe,
    Copy,
    Lock,
    Mask,
    Broom,
    Dots,
    Eye,
    EyeOff,
}

pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32, width: f32) {
    let stroke = Stroke::new(width, color);
    let c = rect.center();
    let s = rect.width().min(rect.height()) / 24.0;
    let p = |x: f32, y: f32| pos2(rect.min.x + x * s + (rect.width() - 24.0 * s) / 2.0, rect.min.y + y * s + (rect.height() - 24.0 * s) / 2.0);
    let line = |points: Vec<Pos2>| {
        painter.add(egui::Shape::line(points, stroke));
    };
    match icon {
        Icon::Gear => {
            painter.circle_stroke(c, 3.0 * s, stroke);
            for step in 0..8 {
                let angle = step as f32 * std::f32::consts::FRAC_PI_4;
                let dir = vec2(angle.cos(), angle.sin());
                painter.line_segment([c + dir * 6.5 * s, c + dir * 9.5 * s], stroke);
            }
        },
        Icon::Moon => {
            let points: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let t = -2.2 + i as f32 * (4.4 / 24.0);
                    c + vec2(t.cos(), t.sin()) * 8.5 * s
                })
                .collect();
            let inner: Vec<Pos2> = (0..=24)
                .rev()
                .map(|i| {
                    let t = -1.5 + i as f32 * (3.0 / 24.0);
                    c + vec2(3.5 * s, -3.5 * s) + vec2(t.cos(), t.sin()) * 6.0 * s
                })
                .collect();
            let mut all = points;
            all.extend(inner.into_iter().rev());
            line(all);
        },
        Icon::Layout => {
            painter.rect_stroke(Rect::from_min_max(p(3.0, 4.0), p(21.0, 20.0)), 3.0 * s, stroke, StrokeKind::Middle);
            painter.line_segment([p(3.0, 9.0), p(21.0, 9.0)], stroke);
        },
        Icon::Shield | Icon::ShieldCheck => {
            line(vec![p(12.0, 3.0), p(20.0, 6.0), p(20.0, 12.0), p(17.5, 17.5), p(12.0, 21.0), p(6.5, 17.5), p(4.0, 12.0), p(4.0, 6.0), p(12.0, 3.0)]);
            if icon == Icon::ShieldCheck {
                line(vec![p(8.5, 12.0), p(11.0, 14.5), p(15.5, 9.5)]);
            }
        },
        Icon::Grid => {
            for (x, y) in [(3.0, 3.0), (14.0, 3.0), (3.0, 14.0), (14.0, 14.0)] {
                painter.rect_stroke(Rect::from_min_max(p(x, y), p(x + 7.0, y + 7.0)), 1.5 * s, stroke, StrokeKind::Middle);
            }
        },
        Icon::Download => {
            painter.line_segment([p(12.0, 4.0), p(12.0, 15.0)], stroke);
            line(vec![p(7.0, 10.0), p(12.0, 15.0), p(17.0, 10.0)]);
            painter.line_segment([p(5.0, 20.0), p(19.0, 20.0)], stroke);
        },
        Icon::Code => {
            line(vec![p(8.0, 7.0), p(3.0, 12.0), p(8.0, 17.0)]);
            line(vec![p(16.0, 7.0), p(21.0, 12.0), p(16.0, 17.0)]);
        },
        Icon::Refresh => {
            let points: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let t = -0.9 + i as f32 * (5.2 / 20.0);
                    c + vec2(t.cos(), t.sin()) * 8.0 * s
                })
                .collect();
            line(points);
            line(vec![p(20.0, 4.0), p(20.0, 9.0), p(15.0, 9.0)]);
        },
        Icon::Home => line(vec![p(3.0, 11.0), p(12.0, 4.0), p(21.0, 11.0), p(21.0, 20.0), p(15.0, 20.0), p(15.0, 14.0), p(9.0, 14.0), p(9.0, 20.0), p(3.0, 20.0), p(3.0, 11.0)]),
        Icon::Page => {
            painter.rect_stroke(Rect::from_min_max(p(5.0, 3.0), p(19.0, 21.0)), 2.0 * s, stroke, StrokeKind::Middle);
        },
        Icon::Tabs => {
            painter.rect_stroke(Rect::from_min_max(p(3.0, 7.0), p(21.0, 20.0)), 2.0 * s, stroke, StrokeKind::Middle);
            line(vec![p(7.0, 7.0), p(7.0, 4.0), p(17.0, 4.0), p(17.0, 7.0)]);
        },
        Icon::Check => line(vec![p(5.0, 12.5), p(10.0, 17.0), p(19.0, 7.0)]),
        Icon::Search => {
            painter.circle_stroke(p(11.0, 11.0), 6.5 * s, stroke);
            painter.line_segment([p(16.0, 16.0), p(20.5, 20.5)], stroke);
        },
        Icon::Key => {
            painter.circle_stroke(p(8.0, 12.0), 4.0 * s, stroke);
            painter.line_segment([p(12.0, 12.0), p(21.0, 12.0)], stroke);
            painter.line_segment([p(17.0, 12.0), p(17.0, 15.5)], stroke);
            painter.line_segment([p(20.0, 12.0), p(20.0, 15.5)], stroke);
        },
        Icon::Layers => {
            line(vec![p(12.0, 4.0), p(21.0, 9.0), p(12.0, 14.0), p(3.0, 9.0), p(12.0, 4.0)]);
            line(vec![p(3.0, 13.0), p(12.0, 18.0), p(21.0, 13.0)]);
        },
        Icon::Puzzle => {
            line(vec![p(5.0, 8.0), p(9.5, 8.0), p(9.5, 6.5), p(10.5, 5.0), p(12.5, 5.0), p(13.5, 6.5), p(13.5, 8.0), p(18.0, 8.0), p(18.0, 11.5), p(19.5, 11.5), p(21.0, 12.5), p(21.0, 14.5), p(19.5, 15.5), p(18.0, 15.5), p(18.0, 19.0), p(5.0, 19.0), p(5.0, 8.0)]);
        },
        Icon::ChevronRight => line(vec![p(9.0, 6.0), p(15.0, 12.0), p(9.0, 18.0)]),
        Icon::ChevronDown => line(vec![p(6.0, 9.0), p(12.0, 15.0), p(18.0, 9.0)]),
        Icon::Close => {
            painter.line_segment([p(6.0, 6.0), p(18.0, 18.0)], stroke);
            painter.line_segment([p(18.0, 6.0), p(6.0, 18.0)], stroke);
        },
        Icon::Trash => {
            painter.line_segment([p(4.0, 6.5), p(20.0, 6.5)], stroke);
            line(vec![p(9.0, 6.5), p(9.0, 3.5), p(15.0, 3.5), p(15.0, 6.5)]);
            line(vec![p(6.0, 6.5), p(7.0, 20.5), p(17.0, 20.5), p(18.0, 6.5)]);
            painter.line_segment([p(10.0, 10.5), p(10.0, 16.5)], stroke);
            painter.line_segment([p(14.0, 10.5), p(14.0, 16.5)], stroke);
        },
        Icon::Folder => line(vec![p(3.0, 6.0), p(3.0, 19.0), p(21.0, 19.0), p(21.0, 8.0), p(11.5, 8.0), p(9.5, 5.0), p(3.0, 5.0), p(3.0, 6.0)]),
        Icon::Star => {
            let points: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let r = if i % 2 == 0 { 9.5 } else { 4.2 };
                    let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    p(12.0 + angle.cos() * r, 12.8 + angle.sin() * r)
                })
                .collect();
            line(points);
        },
        Icon::Clock => {
            painter.circle_stroke(c, 9.0 * s, stroke);
            line(vec![p(12.0, 7.0), p(12.0, 12.0), p(15.5, 14.0)]);
        },
        Icon::Pencil => {
            line(vec![p(4.0, 20.0), p(5.0, 15.5), p(16.0, 4.5), p(19.5, 8.0), p(8.5, 19.0), p(4.0, 20.0)]);
            painter.line_segment([p(13.5, 7.0), p(17.0, 10.5)], stroke);
        },
        Icon::External => {
            line(vec![p(11.0, 4.0), p(4.0, 4.0), p(4.0, 20.0), p(20.0, 20.0), p(20.0, 13.0)]);
            line(vec![p(14.0, 4.0), p(20.0, 4.0), p(20.0, 10.0)]);
            painter.line_segment([p(20.0, 4.0), p(11.0, 13.0)], stroke);
        },
        Icon::Pause => {
            painter.line_segment([p(9.0, 5.0), p(9.0, 19.0)], Stroke::new(width * 1.3, color));
            painter.line_segment([p(15.0, 5.0), p(15.0, 19.0)], Stroke::new(width * 1.3, color));
        },
        Icon::Play => line(vec![p(7.0, 4.5), p(19.0, 12.0), p(7.0, 19.5), p(7.0, 4.5)]),
        Icon::File => {
            line(vec![p(5.0, 3.0), p(14.0, 3.0), p(19.0, 8.0), p(19.0, 21.0), p(5.0, 21.0), p(5.0, 3.0)]);
            line(vec![p(14.0, 3.0), p(14.0, 8.0), p(19.0, 8.0)]);
        },
        Icon::Plus => {
            painter.line_segment([p(12.0, 5.0), p(12.0, 19.0)], stroke);
            painter.line_segment([p(5.0, 12.0), p(19.0, 12.0)], stroke);
        },
        Icon::Import => {
            painter.line_segment([p(12.0, 3.0), p(12.0, 14.0)], stroke);
            line(vec![p(7.5, 9.5), p(12.0, 14.0), p(16.5, 9.5)]);
            line(vec![p(4.0, 14.0), p(4.0, 20.0), p(20.0, 20.0), p(20.0, 14.0)]);
        },
        Icon::Export => {
            painter.line_segment([p(12.0, 14.0), p(12.0, 3.0)], stroke);
            line(vec![p(7.5, 7.5), p(12.0, 3.0), p(16.5, 7.5)]);
            line(vec![p(4.0, 14.0), p(4.0, 20.0), p(20.0, 20.0), p(20.0, 14.0)]);
        },
        Icon::Keyboard => {
            painter.rect_stroke(Rect::from_min_max(p(2.5, 6.0), p(21.5, 18.0)), 2.5 * s, stroke, StrokeKind::Middle);
            for (x, y) in [(6.0, 10.0), (9.5, 10.0), (13.0, 10.0), (16.5, 10.0)] {
                painter.circle_filled(p(x + 0.5, y), width * 0.55, color);
            }
            painter.line_segment([p(7.5, 14.5), p(16.5, 14.5)], stroke);
        },
        Icon::Globe => {
            painter.circle_stroke(c, 9.0 * s, stroke);
            painter.line_segment([p(3.0, 12.0), p(21.0, 12.0)], stroke);
            let arc = |sign: f32| -> Vec<Pos2> { (0..=16).map(|i| {
                let t = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 16.0;
                c + vec2(sign * t.cos() * 4.2 * s, t.sin() * 9.0 * s)
            }).collect() };
            line(arc(1.0));
            line(arc(-1.0));
        },
        Icon::Copy => {
            painter.rect_stroke(Rect::from_min_max(p(8.0, 8.0), p(20.0, 20.0)), 2.0 * s, stroke, StrokeKind::Middle);
            line(vec![p(16.0, 8.0), p(16.0, 4.0), p(4.0, 4.0), p(4.0, 16.0), p(8.0, 16.0)]);
        },
        Icon::Lock => {
            painter.rect_stroke(Rect::from_min_max(p(5.0, 10.5), p(19.0, 20.5)), 2.0 * s, stroke, StrokeKind::Middle);
            let points: Vec<Pos2> = (0..=12).map(|i| {
                let t = std::f32::consts::PI + i as f32 * std::f32::consts::PI / 12.0;
                p(12.0 + t.cos() * 4.5, 8.0 + t.sin() * 4.5)
            }).collect();
            let mut all = vec![p(7.5, 10.5)];
            all.extend(points);
            all.push(p(16.5, 10.5));
            line(all);
        },
        Icon::Mask => {
            line(vec![p(2.5, 9.0), p(5.0, 7.0), p(19.0, 7.0), p(21.5, 9.0), p(20.5, 14.0), p(16.5, 17.0), p(13.5, 15.0), p(10.5, 15.0), p(7.5, 17.0), p(3.5, 14.0), p(2.5, 9.0)]);
            painter.circle_filled(p(8.0, 11.5), 1.8 * s, color);
            painter.circle_filled(p(16.0, 11.5), 1.8 * s, color);
        },
        Icon::Eye | Icon::EyeOff => {
            let upper: Vec<Pos2> = (0..=16).map(|i| {
                let t = i as f32 / 16.0;
                p(2.5 + 19.0 * t, 12.0 - (t * std::f32::consts::PI).sin() * 7.0)
            }).collect();
            let lower: Vec<Pos2> = (0..=16).map(|i| {
                let t = i as f32 / 16.0;
                p(2.5 + 19.0 * t, 12.0 + (t * std::f32::consts::PI).sin() * 7.0)
            }).collect();
            line(upper);
            line(lower);
            painter.circle_stroke(c, 3.2 * s, stroke);
            if icon == Icon::EyeOff {
                painter.line_segment([p(4.0, 4.0), p(20.0, 20.0)], stroke);
            }
        },
        Icon::Dots => {
            for y in [5.5, 12.0, 18.5] {
                painter.circle_filled(p(12.0, y), (width * 0.95).max(1.4 * s), color);
            }
        },
        Icon::Broom => {
            painter.line_segment([p(19.5, 3.5), p(12.0, 11.0)], stroke);
            line(vec![p(9.5, 9.5), p(14.5, 14.5), p(11.0, 20.5), p(3.5, 13.0), p(9.5, 9.5)]);
            painter.line_segment([p(7.0, 15.0), p(5.5, 18.5)], stroke);
        },
    }
}

fn mimir_icon(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    static ICON: std::sync::OnceLock<Option<egui::TextureHandle>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let image = image::load_from_memory(include_bytes!("../assets/icons/mimir-128.png")).ok()?.to_rgba8();
        let size = [image.width() as usize, image.height() as usize];
        let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
        Some(ctx.load_texture("mimir-settings-icon", pixels, egui::TextureOptions::LINEAR))
    })
    .clone()
}

pub fn icon(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    paint_icon(ui.painter(), rect, icon, color, 1.8);
}

pub fn card<R>(ui: &mut egui::Ui, pal: &Pal, title: &str, subtitle: Option<&str>, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let inner = egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, pal.stroke))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(26))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 12.0;
            if !title.is_empty() {
                ui.label(bold(title, 19.0).color(pal.text));
            }
            if let Some(subtitle) = subtitle {
                ui.add_space(-6.0);
                ui.label(RichText::new(subtitle).size(14.0).color(pal.muted));
            }
            add(ui)
        });
    ui.add_space(20.0);
    inner.inner
}

pub fn small(pal: &Pal, text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.0).color(pal.muted)
}

pub fn switch(ui: &mut egui::Ui, pal: &Pal, on: &mut bool, label: &str) -> egui::Response {
    let size = vec2(48.0, 28.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, *on, label));
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let track = lerp_color(pal.off_track, pal.accent, t);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(14), track);
    if response.hovered() {
        painter.rect_stroke(rect, CornerRadius::same(14), Stroke::new(1.0, pal.accent.gamma_multiply(0.6)), StrokeKind::Outside);
    }
    if response.has_focus() {
        painter.rect_stroke(rect.expand(2.0), CornerRadius::same(16), Stroke::new(2.0, pal.accent), StrokeKind::Outside);
    }
    let knob = pos2(rect.min.x + 14.0 + t * 20.0, rect.center().y);
    painter.circle_filled(knob, 11.0, lerp_color(pal.off_knob, pal.on_accent, t));
    response
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

pub fn switch_row(ui: &mut egui::Ui, pal: &Pal, label: &str, detail: Option<&str>, on: &mut bool, first: bool) -> bool {
    if !first {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, pal.stroke);
    }
    let mut changed = false;
    ui.horizontal(|ui| {
        let text_width = (ui.available_width() - 64.0).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(text_width);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(RichText::new(label).size(15.0).color(pal.text)).wrap());
            if let Some(detail) = detail {
                ui.add(egui::Label::new(small(pal, detail)).wrap());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            changed = switch(ui, pal, on, label).changed();
        });
    });
    changed
}

pub fn primary_button(ui: &mut egui::Ui, pal: &Pal, text: &str, enabled: bool) -> bool {
    tool_button(ui, pal, None, text, true, enabled).clicked()
}

pub fn secondary_button(ui: &mut egui::Ui, pal: &Pal, text: &str, enabled: bool) -> bool {
    tool_button(ui, pal, None, text, false, enabled).clicked()
}

pub fn badge(ui: &mut egui::Ui, pal: &Pal, text: &str) {
    egui::Frame::new().fill(pal.badge).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(9, 3)).show(ui, |ui| {
        ui.label(bold(text, 12.0).color(pal.badge_text));
    });
}

pub fn pills<T: PartialEq + Clone>(ui: &mut egui::Ui, pal: &Pal, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for (option, label) in options {
            let chosen = *value == *option;
            let text = if chosen { bold(format!("✓  {label}"), 14.0).color(pal.text) } else { RichText::new(*label).size(14.0).color(pal.soft) };
            let button = egui::Button::new(text)
                .fill(if chosen { pal.chosen } else { pal.tile })
                .stroke(if chosen { Stroke::new(2.0, pal.accent) } else { Stroke::new(1.0, pal.tile_stroke) })
                .corner_radius(CornerRadius::same(20))
                .min_size(vec2(0.0, 40.0));
            if ui.add(button).clicked() && !chosen {
                *value = option.clone();
                changed = true;
            }
        }
    });
    changed
}

pub fn segmented<T: PartialEq + Clone>(ui: &mut egui::Ui, pal: &Pal, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    egui::Frame::new().fill(pal.field).stroke(Stroke::new(1.0, pal.tile_stroke)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(4)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (option, label) in options {
                let chosen = *value == *option;
                let text = if chosen { bold(*label, 14.0).color(pal.on_accent) } else { RichText::new(*label).size(14.0).color(pal.soft) };
                let button = egui::Button::new(text).fill(if chosen { pal.accent } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).corner_radius(CornerRadius::same(9)).min_size(vec2(0.0, 34.0));
                if ui.add(button).clicked() && !chosen {
                    *value = option.clone();
                    changed = true;
                }
            }
        });
    });
    changed
}

pub struct Choice<'a, T> {
    pub value: T,
    pub icon: Icon,
    pub title: &'a str,
    pub detail: &'a str,
}

pub fn choice_cards<T: PartialEq + Clone>(ui: &mut egui::Ui, pal: &Pal, value: &mut T, choices: &[Choice<'_, T>]) -> bool {
    let mut changed = false;
    let gap = 14.0;
    let fit = (((ui.available_width() + gap) / (190.0 + gap)).floor() as usize).clamp(1, choices.len().max(1));
    let count = fit as f32;
    let width = ((ui.available_width() - gap * (count - 1.0)) / count).max(150.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        for choice in choices {
            let chosen = *value == choice.value;
            let (rect, response) = ui.allocate_exact_size(vec2(width, 124.0), Sense::click());
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, choice.title));
            if response.clicked() && !chosen {
                *value = choice.value.clone();
                changed = true;
            }
            let painter = ui.painter();
            let fill = if chosen { pal.chosen } else if response.hovered() { lerp_color(pal.tile, pal.chosen, 0.4) } else { pal.tile };
            painter.rect_filled(rect, CornerRadius::same(14), fill);
            painter.rect_stroke(rect, CornerRadius::same(14), if chosen { Stroke::new(2.0, pal.accent) } else { Stroke::new(1.0, pal.tile_stroke) }, StrokeKind::Inside);
            let icon_rect = Rect::from_min_size(rect.min + vec2(18.0, 18.0), vec2(24.0, 24.0));
            paint_icon(painter, icon_rect, choice.icon, if chosen { pal.accent_ink } else { pal.muted }, 1.9);
            painter.text(rect.min + vec2(18.0, 58.0), Align2::LEFT_TOP, choice.title, bold_font(15.0), pal.text);
            let galley = painter.layout(choice.detail.to_string(), FontId::proportional(13.0), if chosen { pal.chosen_text } else { pal.muted }, width - 36.0);
            painter.galley(rect.min + vec2(18.0, 82.0), galley, pal.muted);
        }
    });
    changed
}

fn theme_cards(ui: &mut egui::Ui, pal: &Pal, theme: &mut Theme) -> bool {
    let mut changed = false;
    let gap = 14.0;
    let per_row = if ui.available_width() < 3.0 * 150.0 + gap * 2.0 { 2.0 } else { 3.0 };
    let width = ((ui.available_width() - gap * (per_row - 1.0)) / per_row).max(150.0);
    let light_bg = Color32::from_rgb(0xf4, 0xf5, 0xf7);
    let light_bar = Color32::from_rgb(0xd5, 0xd9, 0xdf);
    let dark_bg = Color32::from_rgb(0x1b, 0x20, 0x28);
    let dark_bar = Color32::from_rgb(0x3a, 0x42, 0x4e);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        for (value, title) in [(Theme::System, "Follow the system"), (Theme::Light, "Light"), (Theme::Dark, "Dark")] {
            let chosen = *theme == value;
            let (rect, response) = ui.allocate_exact_size(vec2(width, 150.0), Sense::click());
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, title));
            if response.clicked() && !chosen {
                *theme = value;
                changed = true;
            }
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(14), if chosen { pal.chosen } else { pal.tile });
            painter.rect_stroke(rect, CornerRadius::same(14), if chosen { Stroke::new(2.0, pal.accent) } else { Stroke::new(1.0, pal.tile_stroke) }, StrokeKind::Inside);
            let preview = Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(width - 24.0, 92.0));
            let draw = |area: Rect, bg: Color32, bar: Color32| {
                painter.rect_filled(area, CornerRadius::same(8), bg);
                painter.rect_filled(Rect::from_min_size(area.min + vec2(10.0, 12.0), vec2(area.width() * 0.6, 8.0)), CornerRadius::same(4), bar);
                painter.rect_filled(Rect::from_min_size(area.min + vec2(10.0, 28.0), vec2(area.width() * 0.4, 8.0)), CornerRadius::same(4), bar.gamma_multiply(0.7));
                painter.rect_filled(Rect::from_min_size(area.min + vec2(10.0, 44.0), vec2(area.width() * 0.5, 8.0)), CornerRadius::same(4), bar.gamma_multiply(0.7));
            };
            match value {
                Theme::Light => draw(preview, light_bg, light_bar),
                Theme::Dark => draw(preview, dark_bg, dark_bar),
                Theme::System => {
                    let half = preview.width() / 2.0;
                    draw(Rect::from_min_size(preview.min, vec2(half, preview.height())), light_bg, light_bar);
                    draw(Rect::from_min_size(preview.min + vec2(half, 0.0), vec2(half, preview.height())), dark_bg, dark_bar);
                },
            }
            painter.text(rect.min + vec2(14.0, 118.0), Align2::LEFT_TOP, title, bold_font(14.0), pal.text);
        }
    });
    changed
}

fn field_row(ui: &mut egui::Ui, pal: &Pal, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (rect, _) = ui.allocate_exact_size(vec2(150.0, 36.0), Sense::hover());
        ui.painter().text(pos2(rect.min.x, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.0), pal.soft);
        add(ui);
    });
}

fn divider(ui: &mut egui::Ui, pal: &Pal) {
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(line, 0.0, pal.stroke);
}

fn text_field(ui: &mut egui::Ui, pal: &Pal, text: &mut String, width: f32, hint: &str) -> egui::Response {
    egui::Frame::new().fill(pal.field).stroke(Stroke::new(1.0, pal.tile_stroke)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.add(egui::TextEdit::singleline(text).frame(egui::Frame::NONE).desired_width(width).hint_text(hint).text_color(pal.text))
    })
    .inner
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    General,
    Profiles,
    Appearance,
    Toolbars,
    Blocking,
    Passwords,
    Extensions,
    Containers,
    Engines,
    Downloads,
    Editor,
    Updates,
}

impl Section {
    const ALL: [Section; 12] = [Section::General, Section::Profiles, Section::Appearance, Section::Toolbars, Section::Blocking, Section::Extensions, Section::Containers, Section::Passwords, Section::Engines, Section::Downloads, Section::Editor, Section::Updates];

    fn title(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Profiles => "Profile",
            Section::Appearance => "Appearance",
            Section::Toolbars => "Toolbars and Tabs",
            Section::Blocking => "Ad and Tracker Blocking",
            Section::Passwords => "Passwords",
            Section::Extensions => "Extensions",
            Section::Containers => "Containers",
            Section::Engines => "Site Engines",
            Section::Downloads => "Downloads",
            Section::Editor => "Text Editor",
            Section::Updates => "Updates",
        }
    }

    fn group(self) -> &'static str {
        match self {
            Section::Downloads | Section::Editor | Section::Updates => "Tools",
            _ => "Browsing",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Section::General => Icon::Gear,
            Section::Profiles => Icon::Lock,
            Section::Appearance => Icon::Moon,
            Section::Toolbars => Icon::Layout,
            Section::Blocking => Icon::Shield,
            Section::Passwords => Icon::Key,
            Section::Extensions => Icon::Puzzle,
            Section::Containers => Icon::Layers,
            Section::Engines => Icon::Grid,
            Section::Downloads => Icon::Download,
            Section::Editor => Icon::Code,
            Section::Updates => Icon::Refresh,
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Section::General => "How Mimir starts, what new tabs show and how the address bar searches.",
            Section::Profiles => if profiles_open() { "This profile is encrypted on this computer. Only its password or recovery code opens it, and other user accounts can't read it." } else { "Protect your Mimir data with an encrypted profile." },
            Section::Appearance => "Mimir's theme, dark looks for sites, and the size of the interface.",
            Section::Toolbars => "Which bars and buttons Mimir shows around the page.",
            Section::Blocking => "Built into Mimir, using uBlock Origin's engine and filter lists, in both Servo and Chromium tabs.",
            Section::Containers => "Keep sites apart: each container has its own cookies, logins and site data.",
            Section::Extensions => "Add-ons from the Chrome Web Store, Firefox Add-ons, Edge Add-ons and Opera Add-ons, running side by side.",
            Section::Passwords => "Your saved sign-ins, encrypted on this computer. Import bookmarks and passwords from other browsers here too.",
            Section::Engines => "Mimir draws pages with Servo first and opens sites that need it in Chromium.",
            Section::Downloads => "Where files go, how fast they download, and BitTorrent.",
            Section::Editor => "How the built-in text and code editor behaves.",
            Section::Updates => "How Mimir keeps itself up to date.",
        }
    }

    fn keywords(self) -> &'static str {
        match self {
            Section::General => "start startup home page new tab search engine duckduckgo google bing brave startpage mojeek custom address bar location geolocation permission",
            Section::Profiles => "profile profiles user users account password encrypt encryption lock sign out recovery code delete switch idle",
            Section::Appearance => "theme dark light system darken force dark size scale zoom interface site themes",
            Section::Toolbars => "menu bar bookmarks toolbar tabs below back forward reload home star buttons",
            Section::Blocking => "ads ad block blocker trackers ublock filters lists trusted sites allow whitelist fonts javascript cosmetic",
            Section::Containers => "container containers identity identities multi account accounts cookies separate work personal banking shopping profile isolate",
            Section::Extensions => "extension extensions add-on add-ons addon addons plugin plugins chrome web store firefox edge opera brave crx xpi popup toolbar",
            Section::Passwords => "password passwords login logins sign-in vault keyring import firefox chrome brave opera vivaldi edge chromium bookmarks",
            Section::Engines => "servo chromium engine site rules switch",
            Section::Downloads => "download folder save ask connections speed limit torrent magnet seed sort types",
            Section::Editor => "editor code tab width indent spaces autocomplete guides brackets minimap autosave folder panel",
            Section::Updates => "update version check",
        }
    }
}

pub fn show_profiles_section(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("mimir-settings-section"), Section::Profiles));
}

pub fn show_extensions_section(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("mimir-settings-section"), Section::Extensions));
}

fn nav_item(ui: &mut egui::Ui, pal: &Pal, section: Section, chosen: bool, blocking_on: bool, rail: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), if rail { 44.0 } else { 38.0 }), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, chosen, section.title()));
    let response = if rail { response.on_hover_text(section.title()) } else { response };
    let painter = ui.painter();
    if chosen {
        painter.rect_filled(rect, CornerRadius::same(10), pal.chosen);
        painter.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 9.0), vec2(3.0, rect.height() - 18.0)), CornerRadius::same(2), pal.accent);
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(10), pal.hover);
    }
    let color = if chosen { pal.accent_ink } else { pal.muted };
    let icon_center = if rail { rect.center() } else { pos2(rect.min.x + 21.0, rect.center().y) };
    paint_icon(painter, Rect::from_center_size(icon_center, Vec2::splat(18.0)), section.icon(), color, 1.7);
    if !rail {
        painter.text(pos2(rect.min.x + 42.0, rect.center().y), Align2::LEFT_CENTER, section.title(), if chosen { bold_font(14.0) } else { FontId::proportional(14.0) }, if chosen { pal.text } else { pal.soft });
    }
    if section == Section::Blocking {
        let dot = if rail { pos2(rect.max.x - 10.0, rect.min.y + 10.0) } else { pos2(rect.max.x - 16.0, rect.center().y) };
        painter.circle_filled(dot, 4.5, if blocking_on { pal.accent } else { pal.off_track });
    }
    response.clicked()
}

pub fn page(ui: &mut egui::Ui, settings: &mut Settings, current: Option<String>, browser: &Browser) -> bool {
    let pal = pal(ui);
    let mut changed = false;
    let section_id = egui::Id::unique("mimir-settings-section");
    let search_id = egui::Id::unique("mimir-settings-search");
    let mut section = ui.data_mut(|data| data.get_temp::<Section>(section_id)).unwrap_or(Section::General);
    let mut query = ui.data_mut(|data| data.get_temp::<String>(search_id)).unwrap_or_default();
    style_page(ui, &pal);
    ui.style_mut().spacing.slider_width = 260.0;
    let full = ui.available_rect_before_wrap();
    ui.painter().rect_filled(full, 0.0, pal.page);
    let rail = full.width() < 900.0;
    let side_width = if rail { 76.0 } else { SIDEBAR };
    let side_rect = Rect::from_min_max(full.min, pos2((full.min.x + side_width).min(full.max.x), full.max.y));
    ui.painter().rect_filled(side_rect, 0.0, pal.side);
    ui.painter().rect_filled(Rect::from_min_max(pos2(side_rect.max.x - 1.0, full.min.y), pos2(side_rect.max.x, full.max.y)), 0.0, pal.stroke);
    let content_rect = Rect::from_min_max(pos2(side_rect.max.x, full.min.y), full.max);

    let mut restore = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(side_rect.shrink2(vec2(if rail { 10.0 } else { 16.0 }, 0.0))), |ui| {
        egui::ScrollArea::vertical().id_salt("mimir-settings-nav").auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            ui.add_space(if rail { 18.0 } else { 24.0 });
            if rail {
                ui.vertical_centered(|ui| logo(ui, 40.0));
                ui.add_space(14.0);
            } else {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    logo(ui, 40.0);
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(bold("Settings", 20.0).color(pal.text));
                        ui.label(RichText::new(format!("Mimir {}", env!("CARGO_PKG_VERSION"))).size(12.0).color(pal.muted));
                    });
                });
                ui.add_space(16.0);
                let width = ui.available_width();
                search_box(ui, &pal, &mut query, "Find a setting", width);
                ui.add_space(14.0);
            }
            let needle = if rail { String::new() } else { query.trim().to_lowercase() };
            let visible: Vec<Section> = Section::ALL
                .into_iter()
                .filter(|item| *item != Section::Profiles || profiles_shown())
                .filter(|item| needle.is_empty() || item.title().to_lowercase().contains(&needle) || needle.split_whitespace().all(|word| item.keywords().contains(word)))
                .collect();
            if visible.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(small(&pal, "No settings match."));
                });
            }
            if !needle.is_empty() && visible.len() == 1 {
                section = visible[0];
            }
            for group in ["Browsing", "Tools"] {
                let items: Vec<Section> = visible.iter().copied().filter(|item| item.group() == group).collect();
                if items.is_empty() {
                    continue;
                }
                if rail {
                    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                    if group != "Browsing" {
                        ui.painter().rect_filled(Rect::from_center_size(line.center(), vec2(line.width() - 16.0, 1.0)), 0.0, pal.stroke);
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(bold(group.to_uppercase(), 11.0).color(pal.muted));
                    });
                    ui.add_space(2.0);
                }
                ui.spacing_mut().item_spacing.y = 2.0;
                for item in items {
                    if nav_item(ui, &pal, item, item == section, settings.block_ads, rail) {
                        section = item;
                    }
                }
                ui.add_space(if rail { 4.0 } else { 14.0 });
            }
            if rail {
                if icon_button_sized(ui, &pal, Icon::Refresh, "Restore all defaults", 40.0, false).clicked() {
                    restore = true;
                }
            } else {
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    if tool_button(ui, &pal, Some(Icon::Refresh), "Restore all defaults", false, true).on_hover_text("Changes are saved as you make them. This puts every setting back the way Mimir comes.").clicked() {
                        restore = true;
                    }
                });
            }
            ui.add_space(20.0);
        });
    });
    let confirm_id = egui::Id::unique("mimir-restore-defaults-confirm");
    if restore {
        ui.ctx().data_mut(|data| data.insert_temp(confirm_id, true));
    }
    if ui.ctx().data(|data| data.get_temp::<bool>(confirm_id)).unwrap_or(false) {
        let mut answer: Option<bool> = None;
        let shown = egui::Modal::new(egui::Id::unique("mimir-restore-defaults-dialog")).frame(dialog_frame(&pal)).backdrop_color(Color32::from_black_alpha(if pal.dark { 120 } else { 70 })).show(ui.ctx(), |ui| {
            ui.set_max_width(380.0);
            ui.label(bold("Restore all defaults?", 17.0).color(pal.text));
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new("Every setting goes back the way Mimir comes. Your bookmarks, history, passwords, extensions and containers are kept.").size(13.5).color(pal.soft)).wrap());
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if danger_button(ui, &pal, "Restore Defaults") {
                    answer = Some(true);
                }
                if secondary_button(ui, &pal, "Cancel", true) {
                    answer = Some(false);
                }
            });
        });
        if shown.should_close() && answer.is_none() {
            answer = Some(false);
        }
        if let Some(yes) = answer {
            ui.ctx().data_mut(|data| data.remove::<bool>(confirm_id));
            if yes {
                *settings = Settings::default();
                changed = true;
            }
        }
    }

    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
        egui::ScrollArea::vertical().id_salt(("mimir-settings-content", section as u8)).auto_shrink([false, false]).show(ui, |ui| {
            let gutter = if ui.available_width() < 700.0 { 20.0 } else { 44.0 };
            let width = (ui.available_width() - gutter * 2.0).clamp(280.0, COLUMN);
            ui.horizontal(|ui| {
                ui.add_space(gutter);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(38.0);
                    ui.label(bold(section.group().to_uppercase(), 12.0).color(pal.accent_ink));
                    ui.add_space(2.0);
                    ui.label(bold(section.title(), 32.0).color(pal.text));
                    ui.add(egui::Label::new(RichText::new(section.summary()).size(15.0).color(pal.muted)).wrap());
                    ui.add_space(22.0);
                    changed |= match section {
                        Section::General => general(ui, &pal, settings, current.as_deref(), browser),
                        Section::Profiles => profiles_page(ui, &pal),
                        Section::Appearance => appearance(ui, &pal, settings, browser),
                        Section::Toolbars => toolbars(ui, &pal, settings),
                        Section::Blocking => crate::blockerui::page(ui, &pal, settings),
                        Section::Passwords => crate::passwordsui::page(ui, &pal),
                        Section::Containers => {
                            crate::containersui::page(ui, &pal, browser);
                            false
                        },
                        Section::Extensions => {
                            let mut options = None;
                            crate::extensionsui::page(ui, &pal, &mut options);
                            if let Some(page) = options.and_then(|host| crate::extensions::find(&host).and_then(|ext| ext.options_page().map(|page| crate::extensions::ext_url(&host, &page)))) {
                                if let Ok(url) = url::Url::parse(&page) {
                                    browser.open_tab(url);
                                }
                            }
                            false
                        },
                        Section::Engines => engines(ui, &pal, browser),
                        Section::Downloads => downloads_section(ui, &pal, settings),
                        Section::Editor => editor(ui, &pal, settings),
                        Section::Updates => updates(ui, &pal, settings),
                    };
                    ui.add_space(40.0);
                });
            });
        });
    });
    ui.data_mut(|data| {
        data.insert_temp(section_id, section);
        data.insert_temp(search_id, query);
    });
    changed
}

#[cfg(target_os = "linux")]
fn profiles_shown() -> bool {
    crate::profiles::active() || crate::profiles::without_profile()
}

#[cfg(not(target_os = "linux"))]
fn profiles_shown() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn profiles_open() -> bool {
    crate::profiles::active()
}

#[cfg(not(target_os = "linux"))]
fn profiles_open() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn profiles_page(ui: &mut egui::Ui, pal: &Pal) -> bool {
    crate::profilesui::page(ui, pal)
}

#[cfg(not(target_os = "linux"))]
fn profiles_page(_: &mut egui::Ui, _: &Pal) -> bool {
    false
}

fn general(ui: &mut egui::Ui, pal: &Pal, settings: &mut Settings, current: Option<&str>, browser: &Browser) -> bool {
    let mut changed = false;
    card(ui, pal, "Start-up", Some("When Mimir starts, open"), |ui| {
        changed |= choice_cards(
            ui,
            pal,
            &mut settings.startup,
            &[
                Choice { value: Startup::Home, icon: Icon::Home, title: "My home page", detail: "Opens the page you set below" },
                Choice { value: Startup::Blank, icon: Icon::Grid, title: "The new tab page", detail: "Search, top sites and bookmarks" },
                Choice { value: Startup::Restore, icon: Icon::Tabs, title: "The tabs from last time", detail: "Picks up where you left off" },
            ],
        );
        ui.add_space(4.0);
        divider(ui, pal);
        field_row(ui, pal, "Home page", |ui| {
            changed |= text_field(ui, pal, &mut settings.home, 320.0, "https://").changed();
            if let Some(current) = current {
                if secondary_button(ui, pal, "Use current page", true) {
                    settings.home = current.to_string();
                    changed = true;
                }
            }
            if settings.home != Settings::default().home && secondary_button(ui, pal, "Restore default", true) {
                settings.home = Settings::default().home;
                changed = true;
            }
        });
        field_row(ui, pal, "New tabs show", |ui| {
            changed |= segmented(ui, pal, &mut settings.new_tab, &[(NewTab::Blank, "The new tab page"), (NewTab::Home, "My home page")]);
        });
    });
    card(ui, pal, "Search", Some("Search engine for the address bar"), |ui| {
        let options: Vec<(String, &str)> = settings::ENGINES.iter().map(|(name, _)| (name.to_string(), *name)).collect();
        changed |= pills(ui, pal, &mut settings.engine, &options);
        if settings.engine == "Custom" {
            field_row(ui, pal, "Search address", |ui| {
                changed |= text_field(ui, pal, &mut settings.custom_search, 420.0, "https://example.com/search?q=%s").changed();
            });
            if !settings.custom_search.contains("%s") {
                ui.label(small(pal, "Put %s where the search words go. Until then, DuckDuckGo is used."));
            }
        }
    });
    card(ui, pal, "Location", Some("Sites you have allowed or blocked from knowing your location. Mimir asks the first time a site wants it."), |ui| {
        let rows: Vec<(String, bool)> = browser.permissions.borrow().location.iter().map(|(site, allowed)| (site.clone(), *allowed)).collect();
        if rows.is_empty() {
            ui.label(small(pal, "No sites yet."));
        }
        let mut remove = None;
        for (index, (site, allowed)) in rows.iter().enumerate() {
            if index > 0 {
                divider(ui, pal);
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(site).size(14.0).color(pal.text).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, pal, "Remove", true) {
                        remove = Some(site.clone());
                    }
                    badge(ui, pal, if *allowed { "Allowed" } else { "Blocked" });
                });
            });
        }
        if let Some(site) = remove {
            let _ = browser.permissions.borrow_mut().remove_location(&site);
        }
    });
    changed
}

fn appearance(ui: &mut egui::Ui, pal: &Pal, settings: &mut Settings, browser: &Browser) -> bool {
    let mut changed = false;
    card(ui, pal, "Theme", Some("For Mimir itself, and for pages that offer a dark look"), |ui| {
        changed |= theme_cards(ui, pal, &mut settings.theme);
        egui::Frame::new().fill(pal.tile).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
            changed |= switch_row(ui, pal, "Darken sites that have no dark look", Some("Only when the theme is dark. Each site can be set from Tools, Site Theme."), &mut settings.force_dark, true);
        });
    });
    card(ui, pal, "Interface size", Some("Changes the menus, tabs and toolbars, not the web pages."), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let current = (settings.scale * 100.0).round();
            let pending_id = egui::Id::unique("mimir-scale-pending");
            let mut percent = ui.data_mut(|data| data.get_temp::<f32>(pending_id)).unwrap_or(current);
            ui.add(egui::Slider::new(&mut percent, 75.0..=200.0).step_by(5.0).fixed_decimals(0).suffix("%"));
            if primary_button(ui, pal, "Apply", (percent - current).abs() > 0.5) {
                settings.scale = percent / 100.0;
                changed = true;
            }
            if secondary_button(ui, pal, "Reset", (current - 100.0).abs() > 0.5 || (percent - 100.0).abs() > 0.5) {
                percent = 100.0;
                settings.scale = 1.0;
                changed = true;
            }
            ui.data_mut(|data| data.insert_temp(pending_id, percent));
        });
    });
    card(ui, pal, "Site themes", Some("Choose a theme for a site from Tools, Site Theme while it is open."), |ui| {
        let rows: Vec<(String, &'static str)> = browser.themes.borrow().rules.iter().map(|(site, theme)| (site.clone(), theme.label())).collect();
        if rows.is_empty() {
            ui.label(small(pal, "No site themes yet."));
        }
        let mut remove = None;
        for (index, (site, theme)) in rows.iter().enumerate() {
            if index > 0 {
                divider(ui, pal);
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(site).size(14.0).color(pal.text).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, pal, "Remove", true) {
                        remove = Some(site.clone());
                    }
                    badge(ui, pal, theme);
                });
            });
        }
        if let Some(site) = remove {
            browser.remove_site_theme(&site);
        }
    });
    changed
}

fn toolbars(ui: &mut egui::Ui, pal: &Pal, settings: &mut Settings) -> bool {
    let mut changed = false;
    card(ui, pal, "Bars", Some("With the menu bar hidden, press Alt to show it, or use the menu button at the top left."), |ui| {
        changed |= switch_row(ui, pal, "Menu bar", Some("Without it, Mimir also hides the window's title bar"), &mut settings.menu_bar, true);
        changed |= switch_row(ui, pal, "Bookmarks bar", None, &mut settings.bookmarks_bar, false);
        changed |= switch_row(ui, pal, "Tabs below the address bar", None, &mut settings.tabs_below, false);
    });
    card(ui, pal, "Toolbar buttons", Some("Buttons beside the address bar"), |ui| {
        changed |= switch_row(ui, pal, "Back and forward", None, &mut settings.show_back_forward, true);
        changed |= switch_row(ui, pal, "Reload", None, &mut settings.show_reload, false);
        changed |= switch_row(ui, pal, "Home", None, &mut settings.show_home, false);
        changed |= switch_row(ui, pal, "Bookmark star", None, &mut settings.show_star, false);
    });
    changed
}

fn engines(ui: &mut egui::Ui, pal: &Pal, browser: &Browser) -> bool {
    card(ui, pal, "Automatic switching", None, |ui| {
        let mut sites = browser.sites.borrow_mut();
        let mut automatic = sites.automatic;
        if switch_row(
            ui,
            pal,
            "Switch a site to Chromium by itself when it doesn't work in Servo",
            Some("Sites known to need Chromium, such as YouTube, always open in Chromium. Sites switched by themselves are tried in Servo again after 30 days."),
            &mut automatic,
            true,
        ) {
            let _ = sites.set_automatic(automatic);
        }
    });
    card(ui, pal, "Site rules", Some("Set a site's engine from Tools, Site Engine while it is open."), |ui| {
        let mut sites = browser.sites.borrow_mut();
        let rows: Vec<(String, String)> = sites
            .user
            .iter()
            .map(|(site, engine)| (site.clone(), format!("Always {}", if *engine == crate::engine::Engine::Servo { "Servo" } else { "Chromium" })))
            .chain(sites.learned.iter().map(|learned| (learned.site.clone(), format!("Chromium: {}", learned.reason))))
            .collect();
        if rows.is_empty() {
            ui.label(small(pal, "No site rules yet."));
        }
        let mut remove = None;
        for (index, (site, rule)) in rows.iter().enumerate() {
            if index > 0 {
                divider(ui, pal);
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(site).size(14.0).color(pal.text).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, pal, "Remove", true) {
                        remove = Some(site.clone());
                    }
                    ui.label(small(pal, rule));
                });
            });
        }
        if let Some(site) = remove {
            let _ = sites.reset(&site);
            browser.switched.borrow_mut().remove(&site);
        }
    });
    false
}

fn downloads_section(ui: &mut egui::Ui, pal: &Pal, settings: &mut Settings) -> bool {
    let mut changed = false;
    card(ui, pal, "Saving", None, |ui| {
        let shown = if settings.download_dir.trim().is_empty() { downloads::default_dir().display().to_string() } else { settings.download_dir.clone() };
        ui.label(RichText::new("Save files to").size(14.0).color(pal.soft));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let custom = !settings.download_dir.trim().is_empty();
            let buttons = if custom { 220.0 } else { 110.0 };
            let field_width = (ui.available_width() - buttons).max(220.0);
            let (rect, _) = ui.allocate_exact_size(vec2(field_width, 36.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(10), pal.field);
            painter.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal.tile_stroke), StrokeKind::Inside);
            paint_icon(painter, Rect::from_center_size(pos2(rect.min.x + 18.0, rect.center().y), Vec2::splat(16.0)), Icon::Folder, pal.accent_ink, 1.7);
            let mut job = egui::text::LayoutJob::single_section(shown.clone(), egui::TextFormat::simple(FontId::monospace(13.0), pal.text));
            job.wrap = egui::text::TextWrapping { max_width: field_width - 46.0, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            let galley = painter.layout_job(job);
            painter.galley(pos2(rect.min.x + 34.0, rect.center().y - galley.size().y / 2.0), galley, pal.text);
            if tool_button(ui, pal, None, "Choose…", false, true).clicked() {
                if let Some(dir) = rfd::FileDialog::new().set_title("Save Downloads To").pick_folder() {
                    settings.download_dir = dir.display().to_string();
                    changed = true;
                }
            }
            if custom && tool_button(ui, pal, None, "Use default", false, true).clicked() {
                settings.download_dir.clear();
                changed = true;
            }
        });
        divider(ui, pal);
        changed |= switch_row(ui, pal, "Always ask where to save files", None, &mut settings.ask_downloads, true);
    });
    card(ui, pal, "Speed", None, |ui| {
        field_row(ui, pal, "At the same time", |ui| {
            changed |= ui.add(egui::DragValue::new(&mut settings.max_downloads).range(1..=10)).changed();
            ui.label(small(pal, "more wait in the queue"));
        });
        field_row(ui, pal, "Connections per file", |ui| {
            changed |= ui.add(egui::DragValue::new(&mut settings.download_segments).range(1..=16)).changed();
            ui.label(small(pal, "large files download in parallel pieces when the server allows it"));
        });
        field_row(ui, pal, "Speed limit", |ui| {
            changed |= ui.add(egui::DragValue::new(&mut settings.download_limit_kb).range(0..=10_000_000).suffix(" KB/s").speed(32.0)).changed();
            ui.label(small(pal, "0 means no limit"));
        });
    });
    card(ui, pal, "BitTorrent", None, |ui| {
        changed |= switch_row(ui, pal, "Download BitTorrent files and magnet links", Some("Mimir connects to other people's computers to download and share torrents. Private windows never use BitTorrent."), &mut settings.torrents_enabled, true);
        if settings.torrents_enabled {
            changed |= switch_row(ui, pal, "Keep sharing a torrent after it finishes", None, &mut settings.seed_after_finish, false);
        }
    });
    card(ui, pal, "Sorting", None, |ui| {
        changed |= switch_row(ui, pal, "Sort finished downloads into folders by type", Some("A folder without a full path goes inside the download folder."), &mut settings.sort_downloads, true);
        if settings.sort_downloads {
            let mut remove = None;
            let width = ui.available_width();
            let name_w = 110.0;
            let ends_w = ((width - name_w - 40.0 - 24.0) * 0.5).max(140.0);
            let folder_w = (width - name_w - ends_w - 40.0 - 24.0).max(140.0);
            let (head, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
            for (x, label) in [(0.0, "TYPE"), (name_w + 8.0, "FOLDER"), (name_w + folder_w + 16.0, "FILE ENDINGS")] {
                ui.painter().text(pos2(head.min.x + x + 4.0, head.center().y), Align2::LEFT_CENTER, label, bold_font(11.0), pal.muted);
            }
            for (index, category) in settings.download_categories.iter_mut().enumerate() {
                ui.allocate_ui_with_layout(vec2(width, 38.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    changed |= text_field(ui, pal, &mut category.name, name_w - 20.0, "Name").changed();
                    changed |= text_field(ui, pal, &mut category.folder, folder_w - 60.0, "Folder").changed();
                    ui.add_space(-6.0);
                    if icon_button(ui, pal, Icon::Folder, "Choose a folder").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().set_title("Folder for this type").pick_folder() {
                            category.folder = dir.display().to_string();
                            changed = true;
                        }
                    }
                    changed |= text_field(ui, pal, &mut category.extensions, ends_w - 20.0, "pdf, zip").changed();
                    if icon_button_sized(ui, pal, Icon::Trash, "Remove this type", 32.0, true).clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                settings.download_categories.remove(index);
                changed = true;
            }
            ui.horizontal(|ui| {
                if tool_button(ui, pal, Some(Icon::Plus), "Add type", false, true).clicked() {
                    settings.download_categories.push(downloads::Category { name: "New".into(), folder: "New".into(), extensions: String::new() });
                    changed = true;
                }
                if tool_button(ui, pal, None, "Restore default types", false, true).clicked() {
                    settings.download_categories = downloads::default_categories();
                    changed = true;
                }
            });
        }
    });
    changed
}

fn editor(ui: &mut egui::Ui, pal: &Pal, settings: &mut Settings) -> bool {
    let mut changed = false;
    card(ui, pal, "Indentation", None, |ui| {
        field_row(ui, pal, "Tab width", |ui| {
            changed |= segmented(ui, pal, &mut settings.tab_width, &[(2usize, "2"), (4, "4"), (8, "8")]);
        });
        field_row(ui, pal, "Indent with", |ui| {
            changed |= segmented(ui, pal, &mut settings.indent, &[("auto".to_string(), "Whatever the file uses"), ("spaces".to_string(), "Spaces"), ("tabs".to_string(), "Tabs")]);
        });
    });
    card(ui, pal, "Typing and display", None, |ui| {
        changed |= switch_row(ui, pal, "Suggest words while typing", None, &mut settings.autocomplete, true);
        changed |= switch_row(ui, pal, "Close brackets and quotes as you type", None, &mut settings.auto_close, false);
        changed |= switch_row(ui, pal, "Show indent guides", None, &mut settings.indent_guides, false);
        changed |= switch_row(ui, pal, "Show the document map beside text files", None, &mut settings.minimap, false);
        changed |= switch_row(ui, pal, "Show the folder panel beside text files", None, &mut settings.folder_panel, false);
    });
    card(ui, pal, "Saving", Some("Autosave writes files that already have a name; new files still ask where to save."), |ui| {
        field_row(ui, pal, "Autosave", |ui| {
            changed |= segmented(ui, pal, &mut settings.autosave, &[(0u64, "Off"), (30, "30 seconds"), (60, "1 minute"), (300, "5 minutes")]);
        });
        divider(ui, pal);
        changed |= switch_row(ui, pal, "Also save when leaving Mimir's window", None, &mut settings.autosave_leave, true);
        changed |= switch_row(ui, pal, "Reopen text files and unsaved changes from last time", None, &mut settings.remember_files, false);
    });
    changed
}

fn updates(ui: &mut egui::Ui, pal: &Pal, settings: &mut Settings) -> bool {
    let mut changed = false;
    card(ui, pal, "", None, |ui| {
        changed |= switch_row(
            ui,
            pal,
            "Check for new versions of Mimir once a day",
            Some("Mimir asks the Mimir website whether a newer version exists. Nothing about you or your browsing is sent. Help, Check for Updates checks now."),
            &mut settings.auto_update,
            true,
        );
    });
    changed
}

pub fn hero_frame(pal: &Pal) -> egui::Frame {
    egui::Frame::new().fill(pal.hero).stroke(Stroke::new(1.0, pal.hero_stroke)).corner_radius(CornerRadius::same(20)).inner_margin(Margin::same(26))
}

pub fn stat_tile(ui: &mut egui::Ui, pal: &Pal, width: f32, value: &str, label: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 84.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(14), pal.stat);
    painter.text(rect.min + vec2(18.0, 16.0), Align2::LEFT_TOP, value, bold_font(26.0), pal.text);
    painter.text(rect.min + vec2(18.0, 54.0), Align2::LEFT_TOP, label, FontId::proportional(13.0), pal.chosen_text);
}

pub fn chip(ui: &mut egui::Ui, pal: &Pal, text: &str) -> bool {
    let mut removed = false;
    egui::Frame::new().fill(pal.tile).stroke(Stroke::new(1.0, pal.tile_stroke)).corner_radius(CornerRadius::same(17)).inner_margin(Margin { left: 12, right: 4, top: 4, bottom: 4 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new(text).size(13.0).color(pal.text));
            let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Remove {text}")));
            if response.hovered() {
                ui.painter().circle_filled(rect.center(), 12.0, pal.off_track);
            }
            paint_icon(ui.painter(), rect.shrink(6.0), Icon::Close, pal.muted, 1.8);
            removed = response.clicked();
        });
    });
    removed
}

pub fn input(ui: &mut egui::Ui, pal: &Pal, text: &mut String, width: f32, hint: &str) -> egui::Response {
    text_field(ui, pal, text, width, hint)
}

pub fn hero_icon(ui: &mut egui::Ui, pal: &Pal, on: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(16), if on { pal.badge } else { pal.tile });
    paint_icon(ui.painter(), rect.shrink(13.0), if on { Icon::ShieldCheck } else { Icon::Shield }, if on { pal.accent_ink } else { pal.muted }, 2.0);
}

pub fn big_switch(ui: &mut egui::Ui, pal: &Pal, on: &mut bool, label: &str) -> bool {
    switch(ui, pal, on, label).changed()
}

pub fn danger_text(pal: &Pal, text: &str) -> RichText {
    RichText::new(text).size(13.0).color(pal.danger)
}

pub fn shade(a: Color32, b: Color32, t: f32) -> Color32 {
    mix(a, b, t)
}

pub fn style_page(ui: &mut egui::Ui, pal: &Pal) {
    let style = ui.style_mut();
    style.visuals.selection.bg_fill = pal.accent;
    style.visuals.selection.stroke = Stroke::new(1.0, pal.on_accent);
    style.visuals.extreme_bg_color = pal.field;
    style.visuals.widgets.inactive.weak_bg_fill = pal.tile;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.tile_stroke);
    style.visuals.widgets.hovered.weak_bg_fill = mix(pal.tile, pal.chosen, 0.5);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, mix(pal.tile_stroke, pal.accent, 0.5));
    style.visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    style.visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    style.visuals.widgets.active.corner_radius = CornerRadius::same(8);
    style.visuals.widgets.open.corner_radius = CornerRadius::same(8);
}

pub fn column(full: Rect, max: f32) -> (f32, f32) {
    let gutter = if full.width() < 640.0 { 16.0 } else if full.width() < 1000.0 { 28.0 } else { 44.0 };
    let width = (full.width() - gutter * 2.0).min(max).max(120.0);
    (full.min.x + ((full.width() - width) / 2.0).max(0.0), width)
}

pub fn centered<R>(ui: &mut egui::Ui, max: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let full = ui.available_rect_before_wrap();
    let (left, width) = column(full, max);
    ui.horizontal_top(|ui| {
        ui.add_space(left - full.min.x);
        ui.vertical(|ui| {
            ui.set_width(width);
            add(ui)
        })
        .inner
    })
    .inner
}

pub fn page_title(ui: &mut egui::Ui, pal: &Pal, eyebrow: &str, title: &str, subtitle: &str) {
    ui.spacing_mut().item_spacing.y = 4.0;
    if !eyebrow.is_empty() {
        ui.label(bold(eyebrow.to_uppercase(), 12.0).color(pal.accent_ink));
    }
    ui.label(bold(title, 30.0).color(pal.text));
    if !subtitle.is_empty() {
        ui.add(egui::Label::new(RichText::new(subtitle).size(14.5).color(pal.muted)).wrap());
    }
}

pub fn section_label(ui: &mut egui::Ui, pal: &Pal, text: &str) {
    ui.label(bold(text.to_uppercase(), 11.5).color(pal.muted));
}

pub fn icon_button(ui: &mut egui::Ui, pal: &Pal, icon: Icon, hint: &str) -> egui::Response {
    icon_button_sized(ui, pal, icon, hint, 32.0, false)
}

pub fn icon_button_sized(ui: &mut egui::Ui, pal: &Pal, icon: Icon, hint: &str, size: f32, danger: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, hint));
    let hovered = response.hovered() || response.has_focus();
    if hovered {
        let fill = if danger { mix(pal.card, pal.danger, 0.16) } else { mix(pal.tile, pal.chosen, 0.6) };
        ui.painter().rect_filled(rect, CornerRadius::same((size / 2.0 - 4.0).max(4.0) as u8), fill);
    }
    let color = if hovered { if danger { pal.danger } else { pal.text } } else { pal.muted };
    paint_icon(ui.painter(), rect.shrink(size * 0.24), icon, color, 1.7);
    if hint.is_empty() { response } else { response.on_hover_text(hint) }
}

pub fn tool_button(ui: &mut egui::Ui, pal: &Pal, icon: Option<Icon>, text: &str, primary: bool, enabled: bool) -> egui::Response {
    let font = if primary { bold_font(14.0) } else { FontId::proportional(14.0) };
    let ink = if primary { pal.on_accent } else { pal.text };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, ink);
    let pad = 14.0;
    let icon_w = if icon.is_some() { 24.0 } else { 0.0 };
    let size = vec2(galley.size().x + pad * 2.0 + icon_w, 36.0);
    let (rect, response) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
    let hovered = enabled && (response.hovered() || response.has_focus());
    let painter = ui.painter();
    let radius = CornerRadius::same(10);
    let (fill, stroke) = if primary {
        (if hovered { mix(pal.accent, pal.text, 0.12) } else { pal.accent }, Stroke::NONE)
    } else {
        (if hovered { mix(pal.tile, pal.chosen, 0.6) } else { pal.tile }, Stroke::new(1.0, if hovered { mix(pal.tile_stroke, pal.accent, 0.45) } else { pal.tile_stroke }))
    };
    let alpha = if enabled { 1.0 } else { 0.45 };
    painter.rect_filled(rect, radius, fill.gamma_multiply(alpha));
    if stroke.width > 0.0 {
        painter.rect_stroke(rect, radius, Stroke::new(stroke.width, stroke.color.gamma_multiply(alpha)), StrokeKind::Inside);
    }
    let mut x = rect.min.x + pad;
    if let Some(icon) = icon {
        paint_icon(painter, Rect::from_center_size(pos2(x + 8.0, rect.center().y), Vec2::splat(17.0)), icon, ink.gamma_multiply(alpha), 1.7);
        x += icon_w;
    }
    painter.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, ink.gamma_multiply(alpha));
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

pub fn danger_button(ui: &mut egui::Ui, pal: &Pal, text: &str) -> bool {
    let button = egui::Button::new(bold(text, 14.0).color(Color32::WHITE)).fill(pal.danger_fill).corner_radius(CornerRadius::same(10)).min_size(vec2(0.0, 36.0));
    ui.add(button).clicked()
}

pub fn search_box(ui: &mut egui::Ui, pal: &Pal, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let inner = egui::Frame::new().fill(pal.field).stroke(Stroke::new(1.0, pal.tile_stroke)).corner_radius(CornerRadius::same(12)).inner_margin(Margin { left: 12, right: 5, top: 5, bottom: 5 }).show(ui, |ui| {
        ui.set_width(width - 19.0);
        let row = vec2(ui.available_width(), 26.0);
        ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_height(26.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            icon(ui, Icon::Search, 16.0, pal.muted);
            let clear_w = if text.is_empty() { 0.0 } else { 30.0 };
            let edit = ui.add(egui::TextEdit::singleline(text).frame(egui::Frame::NONE).hint_text(RichText::new(hint).color(pal.muted)).desired_width((ui.available_width() - clear_w).max(40.0)).text_color(pal.text).margin(Margin::symmetric(0, 6)));
            if !text.is_empty() && icon_button_sized(ui, pal, Icon::Close, "Clear", 26.0, false).clicked() {
                text.clear();
            }
            edit
        })
        .inner
    });
    let response = inner.inner;
    if response.has_focus() {
        ui.painter().rect_stroke(inner.response.rect, CornerRadius::same(12), Stroke::new(1.5, pal.accent), StrokeKind::Inside);
    }
    response
}

fn seed_of(text: &str) -> u32 {
    text.bytes().fold(2_166_136_261u32, |hash, byte| (hash ^ byte as u32).wrapping_mul(16_777_619))
}

pub fn site_name(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(url) if url.scheme() == "file" => url.path_segments().and_then(|mut parts| parts.next_back().map(str::to_string)).unwrap_or_else(|| "file".into()),
        Ok(url) => url.host_str().map(|host| host.strip_prefix("www.").unwrap_or(host).to_string()).unwrap_or_else(|| url.scheme().to_string()),
        Err(_) => url.to_string(),
    }
}

fn brand_of(name: &str) -> String {
    if name.parse::<std::net::IpAddr>().is_ok() || name.trim_matches(['[', ']']).parse::<std::net::Ipv6Addr>().is_ok() {
        return name.to_string();
    }
    let labels: Vec<&str> = name.split('.').filter(|label| !label.is_empty()).collect();
    match labels.len() {
        0 | 1 => name.to_string(),
        count => {
            let second = labels[count - 2];
            if second.len() <= 3 && count >= 3 { labels[count - 3].to_string() } else { second.to_string() }
        },
    }
}

pub fn letter_tile(painter: &egui::Painter, pal: &Pal, rect: Rect, key: &str, radius: f32) {
    let host = site_name(key);
    let name = if key.contains("://") && !key.starts_with("file:") { brand_of(&host) } else { host };
    let letter = name.chars().find(|ch| ch.is_alphanumeric()).map(|ch| ch.to_uppercase().to_string()).unwrap_or_else(|| "•".into());
    let steps = [0.16, 0.26, 0.38, 0.52, 0.68];
    let t = steps[(seed_of(&name) % steps.len() as u32) as usize];
    let base = if pal.dark { mix(pal.tile, pal.page, 0.2) } else { pal.tile };
    let fill = mix(base, pal.accent, t);
    let ink = if contrast(pal.text, fill) >= contrast(pal.on_accent, fill) { pal.text } else { pal.on_accent };
    painter.rect_filled(rect, CornerRadius::same(radius.min(255.0) as u8), fill);
    painter.text(rect.center() + vec2(0.0, 0.5), Align2::CENTER_CENTER, letter, bold_font((rect.height() * 0.46).max(9.0)), ink);
}

pub fn empty_state(ui: &mut egui::Ui, pal: &Pal, which: Icon, title: &str, detail: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(36.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(76.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 38.0, pal.badge);
        paint_icon(ui.painter(), rect.shrink(22.0), which, pal.accent_ink, 2.0);
        ui.add_space(14.0);
        ui.label(bold(title, 18.0).color(pal.text));
        ui.add_space(2.0);
        ui.add(egui::Label::new(RichText::new(detail).size(14.0).color(pal.muted)).wrap());
        ui.add_space(36.0);
    });
}

pub fn panel(pal: &Pal) -> egui::Frame {
    egui::Frame::new().fill(pal.card).stroke(Stroke::new(1.0, pal.stroke)).corner_radius(CornerRadius::same(16))
}

pub fn count_badge(painter: &egui::Painter, pal: &Pal, right_center: Pos2, text: &str, strong: bool) -> Rect {
    let galley = painter.layout_no_wrap(text.to_string(), bold_font(11.5), if strong { pal.badge_text } else { pal.muted });
    let size = vec2((galley.size().x + 14.0).max(24.0), 20.0);
    let rect = Rect::from_min_size(pos2(right_center.x - size.x, right_center.y - size.y / 2.0), size);
    painter.rect_filled(rect, CornerRadius::same(10), if strong { pal.badge } else { pal.tile });
    painter.galley(rect.center() - galley.size() / 2.0, galley, pal.muted);
    rect
}

pub fn dialog_frame(pal: &Pal) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, pal.tile_stroke))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(24))
        .shadow(egui::Shadow { offset: [0, 10], blur: 36, spread: 0, color: Color32::from_black_alpha(if pal.dark { 120 } else { 48 }) })
}

pub fn check_row(ui: &mut egui::Ui, pal: &Pal, on: &mut bool, label: &str, detail: Option<&str>) -> bool {
    let width = ui.available_width();
    let height = if detail.is_some() { 52.0 } else { 40.0 };
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, label));
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(10), pal.hover);
    }
    let box_rect = Rect::from_center_size(pos2(rect.min.x + 20.0, rect.center().y), Vec2::splat(20.0));
    if *on {
        painter.rect_filled(box_rect, CornerRadius::same(6), pal.accent);
        paint_icon(painter, box_rect.shrink(3.0), Icon::Check, pal.on_accent, 2.2);
    } else {
        painter.rect_filled(box_rect, CornerRadius::same(6), pal.field);
        painter.rect_stroke(box_rect, CornerRadius::same(6), Stroke::new(1.5, pal.tile_stroke), StrokeKind::Inside);
    }
    let x = rect.min.x + 42.0;
    match detail {
        Some(detail) => {
            painter.text(pos2(x, rect.center().y - 9.0), Align2::LEFT_CENTER, label, FontId::proportional(14.5), pal.text);
            painter.text(pos2(x, rect.center().y + 10.0), Align2::LEFT_CENTER, detail, FontId::proportional(12.5), pal.muted);
        },
        None => {
            painter.text(pos2(x, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.5), pal.text);
        },
    }
    response.changed()
}

pub fn logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if let Some(texture) = mimir_icon(ui.ctx()) {
        ui.painter().image(texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
}
