// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::Mutex;

use egui::{CornerRadius, RichText, Stroke, vec2};

use crate::containers::{self, COLORS, ICONS};
use crate::settingsui::{self, Pal};

#[derive(Default)]
struct State {
    editing: Option<(String, String, String, String)>,
    confirm_remove: Option<String>,
    new_site: String,
    new_site_container: Option<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn icon_label(icon: &str) -> &'static str {
    match icon {
        "fingerprint" => "Fingerprint",
        "briefcase" => "Briefcase",
        "dollar" => "Money",
        "cart" => "Cart",
        "gift" => "Gift",
        "vacation" => "Vacation",
        "food" => "Food",
        "fruit" => "Fruit",
        "pet" => "Pet",
        "tree" => "Tree",
        "chill" => "Chill",
        "fence" => "Fence",
        _ => "Circle",
    }
}

fn swatch(ui: &mut egui::Ui, color: &str, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
    ui.painter().circle_filled(rect.center(), size / 2.0, containers::color32(color));
    response
}

pub fn page(ui: &mut egui::Ui, pal: &Pal, browser: &crate::browser::Browser) {
    let mut slot = STATE.lock().unwrap();
    let state = slot.get_or_insert_with(State::default);
    let list = containers::list();
    let mut open_tab: Option<String> = None;
    settingsui::card(ui, pal, "Your containers", Some("Each container keeps its own cookies, logins and site data, like a separate browser inside Mimir. Open one from File, New Container Tab, or by right-clicking a link or tab. Container tabs show a coloured line."), |ui| {
        if crate::instance::private() {
            ui.label(settingsui::small(pal, "Containers are not available in private windows."));
            return;
        }
        for (index, container) in list.iter().enumerate() {
            if index > 0 {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
                ui.painter().rect_filled(line, 0.0, pal.stroke);
            }
            let editing = state.editing.as_ref().is_some_and(|(id, ..)| *id == container.id);
            if editing {
                let (_, name, color, icon) = state.editing.as_mut().unwrap();
                ui.horizontal(|ui| {
                    settingsui::input(ui, pal, name, 220.0, "Name");
                    egui::ComboBox::from_id_salt(format!("mimir-container-icon-{}", container.id)).selected_text(icon_label(icon)).show_ui(ui, |ui| {
                        for option in ICONS {
                            ui.selectable_value(icon, option.to_string(), icon_label(option));
                        }
                    });
                });
                ui.horizontal(|ui| {
                    for option in COLORS {
                        let chosen = color == option;
                        let response = swatch(ui, option, if chosen { 24.0 } else { 20.0 }).on_hover_text(option);
                        if chosen {
                            ui.painter().circle_stroke(response.rect.center(), 13.0, Stroke::new(2.0, pal.text));
                        }
                        if response.clicked() {
                            *color = option.to_string();
                        }
                    }
                });
                let mut done = false;
                let mut cancel = false;
                ui.horizontal(|ui| {
                    if settingsui::primary_button(ui, pal, "Save", !name.trim().is_empty()) {
                        done = true;
                    }
                    if settingsui::secondary_button(ui, pal, "Cancel", true) {
                        cancel = true;
                    }
                });
                if done {
                    if let Some((id, name, color, icon)) = state.editing.take() {
                        if let Some(updated) = containers::update(&id, Some(&name), Some(&color), Some(&icon)) {
                            crate::extensions::identities_changed("onUpdated", &updated);
                        }
                    }
                } else if cancel {
                    state.editing = None;
                }
                continue;
            }
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(vec2(36.0, 36.0), egui::Sense::hover());
                ui.painter().rect_filled(tile, CornerRadius::same(10), settingsui::shade(pal.tile, containers::color32(&container.color), 0.22));
                ui.painter().circle_filled(tile.center(), 7.0, containers::color32(&container.color));
                ui.add_space(4.0);
                ui.label(settingsui::bold(&container.name, 15.0).color(pal.text));
                ui.label(RichText::new(icon_label(&container.icon)).size(13.0).color(pal.muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if state.confirm_remove.as_deref() == Some(container.id.as_str()) {
                        if settingsui::tool_button(ui, pal, None, "Keep", false, true).clicked() {
                            state.confirm_remove = None;
                        }
                        if settingsui::danger_button(ui, pal, "Delete") {
                            if let Some(removed) = containers::remove(&container.id) {
                                crate::extensions::identities_changed("onRemoved", &removed);
                            }
                            state.confirm_remove = None;
                        }
                        ui.label(settingsui::danger_text(pal, "Delete it and its cookies and site data?"));
                    } else {
                        if settingsui::icon_button_sized(ui, pal, settingsui::Icon::Trash, "Delete", 34.0, true).clicked() {
                            state.confirm_remove = Some(container.id.clone());
                        }
                        if settingsui::icon_button_sized(ui, pal, settingsui::Icon::Pencil, "Edit", 34.0, false).clicked() {
                            state.editing = Some((container.id.clone(), container.name.clone(), container.color.clone(), container.icon.clone()));
                        }
                        if settingsui::tool_button(ui, pal, Some(settingsui::Icon::Plus), "Open tab", false, true).on_hover_text("Open a new tab in this container").clicked() {
                            open_tab = Some(container.id.clone());
                        }
                    }
                });
            });
        }
        ui.add_space(4.0);
        if settingsui::tool_button(ui, pal, Some(settingsui::Icon::Plus), "New container", false, true).clicked() {
            let color = COLORS[list.len() % 8];
            let container = containers::create(&format!("Container {}", list.len() + 1), color, "circle");
            crate::extensions::identities_changed("onCreated", &container);
            state.editing = Some((container.id.clone(), container.name.clone(), container.color.clone(), container.icon.clone()));
        }
    });
    let rules = containers::rules();
    settingsui::card(ui, pal, "Sites that always open in a container", Some("When you go to one of these sites, Mimir opens it in its container, so its logins stay there. Subdomains follow their site."), |ui| {
        if rules.is_empty() {
            ui.label(settingsui::small(pal, "No sites yet. Right-click a container tab and choose Always Open in This Container, or add one here."));
        }
        let mut remove = None;
        for (site, id) in &rules {
            ui.horizontal(|ui| {
                match containers::get(id) {
                    Some(container) => {
                        swatch(ui, &container.color, 12.0);
                        ui.label(RichText::new(site).size(14.0).color(pal.text));
                        ui.label(settingsui::small(pal, format!("→ {}", container.name)));
                    },
                    None => {
                        ui.label(RichText::new(site).size(14.0).color(pal.text));
                    },
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if settingsui::icon_button_sized(ui, pal, settingsui::Icon::Trash, "Remove", 32.0, true).clicked() {
                        remove = Some(site.clone());
                    }
                });
            });
        }
        if let Some(site) = remove {
            containers::set_rule(&site, None);
        }
        ui.horizontal(|ui| {
            settingsui::input(ui, pal, &mut state.new_site, 220.0, "example.com");
            let chosen = state.new_site_container.clone().and_then(|id| containers::get(&id)).map(|container| container.name).unwrap_or_else(|| "Choose a container".into());
            egui::ComboBox::from_id_salt("mimir-container-rule").selected_text(chosen).show_ui(ui, |ui| {
                for container in &list {
                    ui.selectable_value(&mut state.new_site_container, Some(container.id.clone()), &container.name);
                }
            });
            let site = state.new_site.trim().trim_start_matches("https://").trim_start_matches("http://").split('/').next().unwrap_or_default().to_string();
            if settingsui::secondary_button(ui, pal, "Add", !site.is_empty() && state.new_site_container.is_some()) {
                if let Some(id) = state.new_site_container.clone() {
                    containers::set_rule(&site, Some(&id));
                    state.new_site.clear();
                }
            }
        });
    });
    drop(slot);
    if let Some(id) = open_tab {
        browser.open_tab_in(crate::browser::blank(), Some(id), false);
    }
}
