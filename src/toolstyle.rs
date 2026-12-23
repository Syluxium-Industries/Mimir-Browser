// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use egui::{Color32, CornerRadius, Margin, RichText, Stroke};

pub use crate::settingsui::Pal;

pub fn pal(ui: &egui::Ui) -> Pal {
    crate::settingsui::pal(ui)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    crate::settingsui::shade(a, b, t)
}

pub fn apply(ui: &mut egui::Ui, pal: &Pal) {
    let style = ui.style_mut();
    let visuals = &mut style.visuals;
    visuals.selection.bg_fill = pal.accent;
    visuals.selection.stroke = Stroke::new(1.0, pal.on_accent);
    visuals.extreme_bg_color = pal.field;
    visuals.text_edit_bg_color = Some(pal.field);
    visuals.faint_bg_color = mix(pal.page, pal.text, if pal.dark { 0.03 } else { 0.025 });
    visuals.hyperlink_color = pal.accent_ink;
    let radius = CornerRadius::same(7);
    for widget in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active, &mut visuals.widgets.open] {
        widget.corner_radius = radius;
    }
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.stroke);
    visuals.widgets.noninteractive.fg_stroke.color = pal.soft;
    visuals.widgets.inactive.weak_bg_fill = pal.tile;
    visuals.widgets.inactive.bg_fill = pal.tile;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.tile_stroke);
    visuals.widgets.inactive.fg_stroke.color = pal.text;
    visuals.widgets.hovered.weak_bg_fill = mix(pal.tile, pal.chosen, 0.55);
    visuals.widgets.hovered.bg_fill = mix(pal.tile, pal.chosen, 0.55);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, mix(pal.tile_stroke, pal.accent, 0.5));
    visuals.widgets.hovered.fg_stroke.color = pal.text;
    visuals.widgets.active.weak_bg_fill = pal.chosen;
    visuals.widgets.active.bg_fill = pal.chosen;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, mix(pal.tile_stroke, pal.accent, 0.7));
    visuals.widgets.active.fg_stroke.color = pal.chosen_text;
    visuals.widgets.open.weak_bg_fill = pal.chosen;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, mix(pal.tile_stroke, pal.accent, 0.5));
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    style.spacing.interact_size.y = style.spacing.interact_size.y.max(24.0);
}

pub fn bar_frame(pal: &Pal) -> egui::Frame {
    egui::Frame::new().fill(pal.side).inner_margin(Margin { left: 10, right: 10, top: 6, bottom: 6 }).stroke(Stroke::NONE)
}

pub fn bar<R>(ui: &mut egui::Ui, pal: &Pal, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let inner = bar_frame(pal).show(ui, |ui| {
        apply(ui, pal);
        add(ui)
    });
    let rect = inner.response.rect;
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, pal.stroke));
    inner.inner
}

pub fn card_frame(pal: &Pal) -> egui::Frame {
    egui::Frame::new().fill(pal.card).stroke(Stroke::new(1.0, pal.stroke)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(14))
}

pub fn popup_frame(pal: &Pal) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, pal.tile_stroke))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 10))
        .shadow(egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(if pal.dark { 110 } else { 40 }) })
}

pub fn primary(ui: &mut egui::Ui, pal: &Pal, text: &str) -> egui::Response {
    let fill = pal.accent;
    let button = egui::Button::new(crate::settingsui::bold(text, 13.5).color(pal.on_accent)).fill(fill).stroke(Stroke::NONE).corner_radius(CornerRadius::same(8)).min_size(egui::vec2(96.0, 30.0));
    ui.add(button)
}

pub fn header(ui: &mut egui::Ui, pal: &Pal, eyebrow: &str, title: &str, subtitle: &str) {
    ui.spacing_mut().item_spacing.y = 4.0;
    if !eyebrow.is_empty() {
        ui.label(crate::settingsui::bold(eyebrow.to_uppercase(), 12.0).color(pal.accent_ink));
    }
    ui.label(crate::settingsui::bold(title, 26.0).color(pal.text));
    if !subtitle.is_empty() {
        ui.add(egui::Label::new(RichText::new(subtitle).size(14.0).color(pal.muted)).wrap());
    }
}

pub fn section(ui: &mut egui::Ui, pal: &Pal, text: &str) {
    ui.label(crate::settingsui::bold(text.to_uppercase(), 11.5).color(pal.muted));
}

pub fn muted(pal: &Pal, text: impl Into<String>) -> RichText {
    RichText::new(text).color(pal.muted)
}
