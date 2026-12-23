// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::{Color32, CornerRadius, FontId, Margin, Pos2, Rect, Response, Sense, Shadow, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use crate::settingsui::{self, Pal};

pub const TAB_HEIGHT: f32 = 34.0;
pub const BUTTON: f32 = 34.0;
pub const PILL: f32 = 34.0;

#[derive(Clone, Copy)]
pub struct Look {
    pub pal: Pal,
    pub dark: bool,
    pub strip: Color32,
    pub bar: Color32,
    pub line: Color32,
    pub hover: Color32,
    pub press: Color32,
    pub tab_hover: Color32,
    pub pill: Color32,
    pub pill_hover: Color32,
    pub pill_focus: Color32,
    pub ring: Color32,
    pub text: Color32,
    pub icon: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub tint: Color32,
    pub menu_hover: Color32,
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), f(a.a(), b.a()))
}

pub const PRIVATE: Color32 = Color32::from_rgb(0x8B, 0x5C, 0xF6);

pub fn look(ui: &Ui) -> Look {
    let mut current = look_from(settingsui::pal(ui), ui.visuals().dark_mode);
    if crate::instance::private() {
        current.ring = PRIVATE;
    }
    current
}

fn look_from(pal: Pal, dark: bool) -> Look {
    let strip = pal.side;
    let bar = pal.card;
    let text = pal.text;
    let pill = if dark { pal.field } else { mix(pal.side, pal.page, 0.35) };
    Look {
        pal,
        dark,
        strip,
        bar,
        line: mix(bar, text, if dark { 0.12 } else { 0.13 }),
        hover: mix(bar, text, if dark { 0.1 } else { 0.075 }),
        press: mix(bar, text, if dark { 0.16 } else { 0.13 }),
        tab_hover: mix(strip, text, if dark { 0.07 } else { 0.06 }),
        pill,
        pill_hover: mix(pill, text, if dark { 0.05 } else { 0.04 }),
        pill_focus: pal.field,
        ring: pal.accent,
        text,
        icon: mix(text, bar, if dark { 0.12 } else { 0.18 }),
        muted: pal.muted,
        faint: mix(text, bar, 0.55),
        tint: mix(bar, pal.accent, if dark { 0.22 } else { 0.18 }),
        menu_hover: mix(pal.card, pal.accent, if dark { 0.2 } else { 0.16 }),
    }
}

pub fn install(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        let dark = style.visuals.dark_mode;
        let radius = CornerRadius::same(7);
        for widget in [
            &mut style.visuals.widgets.noninteractive,
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.open,
        ] {
            widget.corner_radius = radius;
        }
        style.visuals.menu_corner_radius = CornerRadius::same(12);
        style.visuals.window_corner_radius = CornerRadius::same(14);
        style.visuals.popup_shadow = Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(if dark { 110 } else { 34 }) };
        style.visuals.window_shadow = Shadow { offset: [0, 10], blur: 34, spread: 0, color: Color32::from_black_alpha(if dark { 120 } else { 40 }) };
        let base = style.visuals.window_fill;
        let ink = if dark { Color32::WHITE } else { Color32::BLACK };
        style.visuals.window_stroke = Stroke::new(1.0, mix(base, ink, if dark { 0.16 } else { 0.13 }));
        style.spacing.menu_margin = Margin::same(6);
        style.spacing.window_margin = Margin::same(14);
        style.spacing.button_padding = vec2(8.0, 3.0);
    });
}

pub fn menu_style_for(ui: &Ui) -> egui::style::StyleModifier {
    let hover = look(ui).menu_hover;
    let text = look(ui).text;
    (move |style: &mut egui::Style| apply_menu_style(style, hover, text)).into()
}

pub fn apply_menu_style(style: &mut egui::Style, hover: Color32, text: Color32) {
    egui::containers::menu::menu_style(style);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.item_spacing = vec2(8.0, 2.0);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.interact_size.y = 26.0;
    style.spacing.icon_width = 15.0;
    style.spacing.icon_width_inner = 9.0;
    if let Some(font) = style.text_styles.get_mut(&egui::TextStyle::Button) {
        font.size = 13.5;
    }
    if let Some(font) = style.text_styles.get_mut(&egui::TextStyle::Body) {
        font.size = 13.5;
    }
    for widget in [&mut style.visuals.widgets.hovered, &mut style.visuals.widgets.active, &mut style.visuals.widgets.open] {
        widget.weak_bg_fill = hover;
        widget.bg_fill = hover;
        widget.corner_radius = CornerRadius::same(7);
        widget.expansion = 0.0;
        widget.fg_stroke.color = text;
    }
    style.visuals.widgets.inactive.corner_radius = CornerRadius::same(7);
    style.visuals.widgets.noninteractive.bg_stroke.color = style.visuals.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.7);
}

pub fn menu_config(ui: &Ui) -> egui::containers::menu::MenuConfig {
    egui::containers::menu::MenuConfig::new().style(menu_style_for(ui))
}

pub fn context_menu(response: &Response, add: impl FnOnce(&mut Ui)) -> Option<egui::InnerResponse<()>> {
    let style = menu_style_for_ctx(&response.ctx);
    egui::Popup::context_menu(response).style(style).show(add)
}

pub fn popup_menu(response: &Response, add: impl FnOnce(&mut Ui)) -> Option<egui::InnerResponse<()>> {
    let style = menu_style_for_ctx(&response.ctx);
    egui::Popup::menu(response).style(style).show(add)
}

fn menu_style_for_ctx(ctx: &egui::Context) -> egui::style::StyleModifier {
    let style = ctx.global_style();
    let base = style.visuals.panel_fill;
    let dark = style.visuals.dark_mode;
    let text = style.visuals.strong_text_color();
    let accent = crate::theme::accent().map(|(r, g, b)| Color32::from_rgb(r, g, b)).unwrap_or(style.visuals.selection.bg_fill);
    let card = if dark { mix(base, text, 0.045) } else { mix(base, Color32::WHITE, 0.75) };
    let hover = mix(card, accent, if dark { 0.2 } else { 0.16 });
    (move |style: &mut egui::Style| apply_menu_style(style, hover, text)).into()
}

pub fn menu_button<R>(ui: &mut Ui, label: impl Into<egui::WidgetText>, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
    let config = menu_config(ui);
    let (response, inner) = egui::containers::menu::MenuButton::new(label.into()).config(config).ui(ui, add);
    egui::InnerResponse::new(inner.map(|inner| inner.inner), response)
}

pub fn card_frame(look: &Look) -> egui::Frame {
    egui::Frame::new()
        .fill(look.pal.card)
        .stroke(Stroke::new(1.0, look.pal.stroke))
        .corner_radius(CornerRadius::same(14))
        .shadow(Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(if look.dark { 120 } else { 36 }) })
        .inner_margin(Margin::same(16))
}

pub fn popup_frame(look: &Look) -> egui::Frame {
    egui::Frame::new()
        .fill(look.pal.card)
        .stroke(Stroke::new(1.0, look.pal.stroke))
        .corner_radius(CornerRadius::same(12))
        .shadow(Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(if look.dark { 110 } else { 34 }) })
        .inner_margin(Margin::same(6))
}

pub fn bold(size: f32) -> FontId {
    settingsui::bold_font(size)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    Back,
    Forward,
    Reload,
    Stop,
    Home,
    Star,
    StarFilled,
    Plus,
    Close,
    Menu,
    Lock,
    Unlocked,
    Info,
    Search,
    Globe,
    Clock,
    Page,
    Code,
    Terminal,
    Download,
    Folder,
    ChevronDown,
    ChevronUp,
    ChevronRight,
    More,
    Warning,
    Puzzle,
    Bell,
    Pin,
}

pub const GOLD: Color32 = Color32::from_rgb(0xE8, 0xA3, 0x17);

fn star_points(center: Pos2, radius: f32) -> Vec<Pos2> {
    (0..10)
        .map(|i| {
            let r = if i % 2 == 0 { radius } else { radius * 0.45 };
            let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
            center + vec2(angle.cos() * r, angle.sin() * r)
        })
        .collect()
}

pub fn filled_star(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let points = star_points(center, radius);
    for i in 0..10 {
        painter.add(egui::Shape::convex_polygon(vec![center, points[i], points[(i + 1) % 10]], color, Stroke::NONE));
    }
    painter.add(egui::Shape::closed_line(points, Stroke::new(1.0, color)));
}

fn arc(center: Pos2, radius: f32, from: f32, to: f32, steps: usize) -> Vec<Pos2> {
    (0..=steps).map(|i| {
        let t = from + (to - from) * i as f32 / steps as f32;
        center + vec2(t.cos(), t.sin()) * radius
    }).collect()
}

pub fn glyph(painter: &egui::Painter, rect: Rect, glyph: Glyph, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) / 20.0;
    let w = (1.55 * s).clamp(1.2, 2.2);
    let stroke = Stroke::new(w, color);
    let p = |x: f32, y: f32| c + vec2((x - 10.0) * s, (y - 10.0) * s);
    let line = |points: Vec<Pos2>| {
        painter.add(egui::Shape::line(points, stroke));
    };
    match glyph {
        Glyph::Back => {
            line(vec![p(9.0, 4.5), p(3.5, 10.0), p(9.0, 15.5)]);
            painter.line_segment([p(3.8, 10.0), p(16.5, 10.0)], stroke);
        },
        Glyph::Forward => {
            line(vec![p(11.0, 4.5), p(16.5, 10.0), p(11.0, 15.5)]);
            painter.line_segment([p(16.2, 10.0), p(3.5, 10.0)], stroke);
        },
        Glyph::Reload => {
            line(arc(c, 6.2 * s, -1.1, 4.1, 28));
            let tip = c + vec2((-1.1f32).cos(), (-1.1f32).sin()) * 6.2 * s;
            painter.add(egui::Shape::convex_polygon(vec![tip + vec2(-3.6, -2.4) * s, tip + vec2(2.6, 0.6) * s, tip + vec2(-0.6, 3.6) * s], color, Stroke::NONE));
        },
        Glyph::Stop | Glyph::Close => {
            let r = if glyph == Glyph::Stop { 5.0 } else { 4.6 };
            painter.line_segment([p(10.0 - r, 10.0 - r), p(10.0 + r, 10.0 + r)], stroke);
            painter.line_segment([p(10.0 + r, 10.0 - r), p(10.0 - r, 10.0 + r)], stroke);
        },
        Glyph::Home => {
            line(vec![p(3.0, 9.5), p(10.0, 3.5), p(17.0, 9.5)]);
            line(vec![p(5.0, 8.0), p(5.0, 16.5), p(8.3, 16.5), p(8.3, 12.0), p(11.7, 12.0), p(11.7, 16.5), p(15.0, 16.5), p(15.0, 8.0)]);
        },
        Glyph::Star => {
            painter.add(egui::Shape::closed_line(star_points(p(10.0, 10.5), 7.2 * s), Stroke::new(w * 0.9, color)));
        },
        Glyph::StarFilled => filled_star(painter, p(10.0, 10.5), 7.2 * s, color),
        Glyph::Plus => {
            painter.line_segment([p(10.0, 4.0), p(10.0, 16.0)], stroke);
            painter.line_segment([p(4.0, 10.0), p(16.0, 10.0)], stroke);
        },
        Glyph::Menu => {
            for y in [5.5, 10.0, 14.5] {
                painter.line_segment([p(4.0, y), p(16.0, y)], stroke);
            }
        },
        Glyph::Lock | Glyph::Unlocked => {
            let body = Rect::from_min_max(p(5.0, 9.0), p(15.0, 16.5));
            painter.rect_filled(body, CornerRadius::same((2.0 * s) as u8), color);
            let shackle = if glyph == Glyph::Lock {
                arc(p(10.0, 7.5), 3.3 * s, std::f32::consts::PI, std::f32::consts::TAU, 16)
            } else {
                arc(p(13.5, 6.5), 3.0 * s, std::f32::consts::PI * 1.05, std::f32::consts::TAU, 16)
            };
            let mut shackle = shackle;
            if glyph == Glyph::Lock {
                shackle.insert(0, p(6.7, 9.0));
                shackle.push(p(13.3, 9.0));
            } else {
                shackle.push(p(16.5, 8.0));
            }
            painter.add(egui::Shape::line(shackle, Stroke::new(w * 0.95, color)));
        },
        Glyph::Info => {
            painter.circle_stroke(c, 7.0 * s, stroke);
            painter.line_segment([p(10.0, 9.0), p(10.0, 14.0)], stroke);
            painter.circle_filled(p(10.0, 6.4), 1.1 * s, color);
        },
        Glyph::Warning => {
            painter.add(egui::Shape::closed_line(vec![p(10.0, 3.5), p(17.0, 16.0), p(3.0, 16.0)], stroke));
            painter.line_segment([p(10.0, 8.0), p(10.0, 11.8)], stroke);
            painter.circle_filled(p(10.0, 14.0), 1.0 * s, color);
        },
        Glyph::Search => {
            painter.circle_stroke(p(8.8, 8.8), 5.0 * s, stroke);
            painter.line_segment([p(12.6, 12.6), p(16.5, 16.5)], stroke);
        },
        Glyph::Globe => {
            painter.circle_stroke(c, 7.0 * s, stroke);
            painter.line_segment([p(3.0, 10.0), p(17.0, 10.0)], Stroke::new(w * 0.8, color));
            let half = 3.2 * s;
            let left: Vec<Pos2> = (0..=16).map(|i| {
                let t = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 16.0;
                c + vec2(-t.cos() * half, t.sin() * 7.0 * s)
            }).collect();
            let right: Vec<Pos2> = left.iter().map(|point| pos2(2.0 * c.x - point.x, point.y)).collect();
            painter.add(egui::Shape::line(left, Stroke::new(w * 0.8, color)));
            painter.add(egui::Shape::line(right, Stroke::new(w * 0.8, color)));
        },
        Glyph::Clock => {
            painter.circle_stroke(c, 7.0 * s, stroke);
            line(vec![p(10.0, 5.8), p(10.0, 10.0), p(13.0, 12.0)]);
        },
        Glyph::Page => {
            line(vec![p(5.0, 3.0), p(12.0, 3.0), p(15.5, 6.5), p(15.5, 17.0), p(5.0, 17.0), p(5.0, 3.0)]);
            line(vec![p(11.5, 3.2), p(11.5, 7.0), p(15.3, 7.0)]);
        },
        Glyph::Code => {
            line(vec![p(7.0, 5.5), p(2.8, 10.0), p(7.0, 14.5)]);
            line(vec![p(13.0, 5.5), p(17.2, 10.0), p(13.0, 14.5)]);
        },
        Glyph::Terminal => {
            painter.rect_stroke(Rect::from_min_max(p(2.5, 4.0), p(17.5, 16.0)), CornerRadius::same((2.0 * s) as u8), Stroke::new(w * 0.9, color), StrokeKind::Middle);
            line(vec![p(5.5, 8.0), p(8.0, 10.0), p(5.5, 12.0)]);
            painter.line_segment([p(9.5, 12.5), p(13.5, 12.5)], stroke);
        },
        Glyph::Download => {
            painter.line_segment([p(10.0, 3.0), p(10.0, 12.5)], stroke);
            line(vec![p(6.0, 8.8), p(10.0, 12.8), p(14.0, 8.8)]);
            line(vec![p(4.0, 14.0), p(4.0, 16.5), p(16.0, 16.5), p(16.0, 14.0)]);
        },
        Glyph::Folder => {
            let tab = Rect::from_min_max(p(3.0, 4.5), p(8.5, 7.5));
            painter.rect_filled(tab, CornerRadius::same((1.2 * s) as u8), color);
            painter.rect_filled(Rect::from_min_max(p(3.0, 6.3), p(17.0, 15.5)), CornerRadius::same((1.8 * s) as u8), color);
        },
        Glyph::ChevronDown => line(vec![p(5.5, 8.0), p(10.0, 12.5), p(14.5, 8.0)]),
        Glyph::ChevronUp => line(vec![p(5.5, 12.0), p(10.0, 7.5), p(14.5, 12.0)]),
        Glyph::ChevronRight => line(vec![p(8.0, 5.5), p(12.5, 10.0), p(8.0, 14.5)]),
        Glyph::More => {
            for x in [5.0, 10.0, 15.0] {
                painter.circle_filled(p(x, 10.0), 1.4 * s, color);
            }
        },
        Glyph::Puzzle => settingsui::paint_icon(painter, rect, settingsui::Icon::Puzzle, color, w),
        Glyph::Bell => {
            let mut points = arc(p(10.0, 9.0), 4.5 * s, std::f32::consts::PI, std::f32::consts::TAU, 14);
            points.insert(0, p(5.5, 13.5));
            points.push(p(14.5, 13.5));
            line(points);
            painter.line_segment([p(3.8, 13.8), p(16.2, 13.8)], stroke);
            painter.line_segment([p(8.6, 16.2), p(11.4, 16.2)], stroke);
        },
        Glyph::Pin => {
            painter.circle_stroke(p(10.0, 7.5), 3.5 * s, stroke);
            painter.line_segment([p(10.0, 11.0), p(10.0, 17.0)], stroke);
        },
    }
}

pub fn spinner(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32, time: f64, track: Color32) {
    painter.circle_stroke(center, radius, Stroke::new(2.0, track));
    let start = (time * 5.5) as f32;
    painter.add(egui::Shape::line(arc(center, radius, start, start + 4.2, 24), Stroke::new(2.0, color)));
}

pub struct IconButton {
    pub glyph: Glyph,
    pub size: Vec2,
    pub enabled: bool,
    pub active: bool,
    pub color: Option<Color32>,
    pub round: bool,
}

impl IconButton {
    pub fn new(glyph: Glyph) -> Self {
        Self { glyph, size: vec2(BUTTON, BUTTON), enabled: true, active: false, color: None, round: true }
    }

    pub fn size(mut self, size: Vec2) -> Self {
        self.size = size;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }

    pub fn show(self, ui: &mut Ui, look: &Look, hint: &str) -> Response {
        let (rect, response) = ui.allocate_exact_size(self.size, if self.enabled { Sense::click() } else { Sense::hover() });
        let response = if hint.is_empty() { response } else { response.on_hover_text(hint) };
        paint_button_bg(ui, look, rect, &response, self.enabled, self.active, self.round);
        let color = match (self.enabled, self.color) {
            (false, _) => look.faint,
            (true, Some(color)) => color,
            (true, None) => look.icon,
        };
        let glyph_rect = Rect::from_center_size(rect.center(), vec2(20.0, 20.0));
        glyph(ui.painter(), glyph_rect, self.glyph, color);
        response
    }
}

pub fn paint_button_bg(ui: &Ui, look: &Look, rect: Rect, response: &Response, enabled: bool, active: bool, round: bool) {
    let hover = ui.ctx().animate_bool_with_time(response.id.with("hover"), enabled && (response.hovered() || active), 0.08);
    let pressed = enabled && response.is_pointer_button_down_on();
    let radius = if round { CornerRadius::same((rect.height() / 2.0).min(255.0) as u8) } else { CornerRadius::same(8) };
    if pressed {
        ui.painter().rect_filled(rect, radius, look.press);
    } else if hover > 0.0 {
        ui.painter().rect_filled(rect, radius, look.hover.gamma_multiply(hover));
    }
}

pub fn fade_right(painter: &egui::Painter, rect: Rect, color: Color32) {
    let mut mesh = egui::Mesh::default();
    let clear = Color32::from_rgba_premultiplied(0, 0, 0, 0);
    let clear = if color.a() == 255 { color.gamma_multiply(0.0) } else { clear };
    mesh.colored_vertex(rect.left_top(), clear);
    mesh.colored_vertex(rect.right_top(), color);
    mesh.colored_vertex(rect.right_bottom(), color);
    mesh.colored_vertex(rect.left_bottom(), clear);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

pub fn site_letter(url: Option<&url::Url>) -> Option<char> {
    let host = url?.host_str()?.to_string();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    host.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_ascii_uppercase())
}

pub fn letter_tile(painter: &egui::Painter, rect: Rect, letter: char, look: &Look) {
    painter.rect_filled(rect, CornerRadius::same((rect.height() * 0.3) as u8), mix(look.bar, look.pal.accent, if look.dark { 0.35 } else { 0.3 }));
    painter.text(rect.center() + vec2(0.0, 0.5), egui::Align2::CENTER_CENTER, letter.to_string(), bold(rect.height() * 0.62), look.pal.accent_ink);
}

pub fn primary(ui: &mut Ui, look: &Look, text: &str) -> Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).font(bold(13.5)).color(look.pal.on_accent))
            .fill(look.pal.accent)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(9))
            .min_size(vec2(84.0, 32.0)),
    )
}

pub fn secondary(ui: &mut Ui, look: &Look, text: &str) -> Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(13.5).color(look.text))
            .fill(look.pal.tile)
            .stroke(Stroke::new(1.0, look.pal.tile_stroke))
            .corner_radius(CornerRadius::same(9))
            .min_size(vec2(84.0, 32.0)),
    )
}

pub fn quiet(ui: &mut Ui, look: &Look, text: &str) -> Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(13.0).color(look.pal.accent_ink))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 30.0)),
    )
}

pub fn icon_badge(ui: &mut Ui, look: &Look, glyph_kind: Glyph, size: f32, warn: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let fill = if warn { mix(look.pal.card, look.pal.danger, 0.16) } else { look.tint };
    let ink = if warn { look.pal.danger } else { look.pal.accent_ink };
    ui.painter().rect_filled(rect, CornerRadius::same((size * 0.3) as u8), fill);
    glyph(ui.painter(), Rect::from_center_size(rect.center(), vec2(size * 0.55, size * 0.55)), glyph_kind, ink);
}

pub fn icon_at(ui: &mut Ui, look: &Look, rect: Rect, id: egui::Id, kind: Glyph, color: Color32, hint: &str) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    let response = if hint.is_empty() { response } else { response.on_hover_text(hint) };
    let hover = ui.ctx().animate_bool_with_time(id.with("hover"), response.hovered(), 0.08);
    let radius = CornerRadius::same((rect.height() / 2.0) as u8);
    if response.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, radius, look.press);
    } else if hover > 0.0 {
        ui.painter().rect_filled(rect, radius, look.hover.gamma_multiply(hover));
    }
    glyph(ui.painter(), Rect::from_center_size(rect.center(), vec2(18.0, 18.0)), kind, color);
    response
}

pub fn chip_at(ui: &mut Ui, look: &Look, right: f32, center_y: f32, id: egui::Id, text: &str, fill: Color32, ink: Color32, hint: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), bold(11.5), ink);
    let size = vec2(galley.size().x + 16.0, 22.0);
    let rect = Rect::from_min_size(pos2(right - size.x, center_y - size.y / 2.0), size);
    let response = ui.interact(rect, id, Sense::click());
    let response = if hint.is_empty() { response } else { response.on_hover_text(hint) };
    let fill = if response.hovered() { mix(fill, look.text, 0.08) } else { fill };
    ui.painter().rect_filled(rect, CornerRadius::same(11), fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
    response
}

pub fn style_menu_ui(ui: &mut Ui) {
    let current = look(ui);
    apply_menu_style(ui.style_mut(), current.menu_hover, current.text);
}

pub fn field_pill(ui: &mut Ui, look: &Look, width: f32, height: f32, add: impl FnOnce(&mut Ui, Rect) -> Response) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let id = ui.next_auto_id();
    let focused_before = ui.ctx().data(|data| data.get_temp::<bool>(id.with("focus"))).unwrap_or(false);
    let radius = CornerRadius::same((height / 2.0) as u8);
    ui.painter().rect_filled(rect, radius, if focused_before { look.pill_focus } else { look.pill });
    let inner = Rect::from_min_max(rect.min + vec2(12.0, 1.0), rect.max - vec2(12.0, 1.0));
    let response = add(ui, inner);
    ui.advance_cursor_after_rect(rect);
    let focused = response.has_focus();
    if focused {
        ui.painter().rect_stroke(rect, radius, Stroke::new(2.0, look.ring), StrokeKind::Inside);
    } else if look.dark {
        ui.painter().rect_stroke(rect, radius, Stroke::new(1.0, mix(look.pill, look.text, 0.08)), StrokeKind::Inside);
    }
    if focused != focused_before {
        ui.ctx().data_mut(|data| data.insert_temp(id.with("focus"), focused));
        ui.ctx().request_repaint();
    }
    response
}

pub fn toggle_chip(ui: &mut Ui, look: &Look, on: &mut bool, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(12.5), look.text);
    let size = vec2(galley.size().x + 22.0, 26.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let fill = if *on { look.tint } else if response.hovered() { look.hover } else { Color32::TRANSPARENT };
    let stroke = if *on { Stroke::new(1.0, mix(look.tint, look.pal.accent, 0.5)) } else { Stroke::new(1.0, look.line) };
    ui.painter().rect(rect, CornerRadius::same(13), fill, stroke, StrokeKind::Inside);
    let ink = if *on { look.pal.accent_ink } else { look.text };
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(12.5), ink);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
    response
}
