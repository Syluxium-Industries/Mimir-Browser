// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::{Arc, Mutex};

use egui::{Align2, Color32, CornerRadius, FontId, Margin, Pos2, RichText, Sense, Stroke, Vec2, vec2};

use crate::profiles::{self, LockMode, Problem};
use crate::settingsui::{self as kit, Choice, Icon, Pal, bold, bold_font};
use crate::ui::look::{self, Look};

pub fn paint_avatar(painter: &egui::Painter, center: Pos2, radius: f32, initial: &str, (r, g, b): (u8, u8, u8)) {
    let fill = Color32::from_rgb(r, g, b);
    painter.circle_filled(center, radius, fill);
    painter.text(center + vec2(0.0, 0.5), Align2::CENTER_CENTER, initial, bold_font((radius * 0.95).max(9.0)), Color32::WHITE);
}

pub enum MenuChoice {
    Manage,
}

pub fn toolbar(ui: &mut egui::Ui, look: &Look) -> Option<MenuChoice> {
    let profile = profiles::current()?;
    let (rect, response) = ui.allocate_exact_size(vec2(look::BUTTON, look::BUTTON), Sense::click());
    let response = response.on_hover_text(format!("Profile: {}", profile.name));
    look::paint_button_bg(ui, look, rect, &response, true, false, true);
    paint_avatar(ui.painter(), rect.center(), 12.0, &profile.initial(), profile.rgb());
    let mut choice = None;
    look::popup_menu(&response, |ui| {
        ui.set_min_width(240.0);
        ui.horizontal(|ui| {
            let (avatar, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            paint_avatar(ui.painter(), avatar.center(), 18.0, &profile.initial(), profile.rgb());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(bold(crate::ui::truncate_text(&profile.name, 28), 14.5).color(look.text));
                let detail = match profile.lock {
                    LockMode::Close => "Locks when Mimir closes".to_string(),
                    LockMode::Idle => format!("Locks after {} idle", crate::profilegate::minutes(profile.idle_minutes)),
                    LockMode::Stay => "Signed in until you sign out".to_string(),
                };
                ui.label(RichText::new(detail).size(12.0).color(look.muted));
            });
        });
        ui.separator();
        if ui.button("Switch Profile").clicked() {
            let _ = profiles::request("switch");
            ui.close();
        }
        if profile.lock == LockMode::Stay {
            if ui.button("Sign Out").clicked() {
                let _ = profiles::request("signout");
                ui.close();
            }
        } else if ui.button("Lock Now").clicked() {
            let _ = profiles::request("lock");
            ui.close();
        }
        ui.separator();
        if ui.button("Manage Profiles...").clicked() {
            choice = Some(MenuChoice::Manage);
            ui.close();
        }
    });
    choice
}

enum Outcome {
    Password(Result<(), String>),
    Code(Result<String, String>),
    Delete(Result<(), String>),
}

#[derive(Clone, Default)]
struct PageState {
    name: Option<String>,
    current: String,
    new_one: String,
    again: String,
    code_password: String,
    shown_code: Option<String>,
    code_saved: bool,
    delete_password: String,
    delete_sure: bool,
    notes: Vec<(u8, String, bool)>,
    job: Option<(u8, Arc<Mutex<Option<Outcome>>>)>,
}

fn run_job(kind: u8, work: impl FnOnce() -> Outcome + Send + 'static) -> (u8, Arc<Mutex<Option<Outcome>>>) {
    let slot: Arc<Mutex<Option<Outcome>>> = Arc::default();
    let out = slot.clone();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let result = work();
        let failed = matches!(&result, Outcome::Password(Err(_)) | Outcome::Code(Err(_)) | Outcome::Delete(Err(_)));
        if failed {
            std::thread::sleep(std::time::Duration::from_millis(1200).saturating_sub(started.elapsed()));
        }
        if let Ok(mut place) = out.lock() {
            *place = Some(result);
        }
    });
    (kind, slot)
}

fn wrong(problem: Problem) -> String {
    match problem {
        Problem::Wrong => "That password is not right.".into(),
        Problem::Other(text) => text,
    }
}

fn secret_field(ui: &mut egui::Ui, pal: &Pal, text: &mut String, width: f32, hint: &str, id: &str) -> egui::Response {
    egui::Frame::new().fill(pal.field).stroke(Stroke::new(1.0, pal.tile_stroke)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.add(egui::TextEdit::singleline(text).id(egui::Id::unique(("mimir-profile-setting", id))).frame(egui::Frame::NONE).password(true).desired_width(width).hint_text(hint).text_color(pal.text))
    })
    .inner
}

fn note(ui: &mut egui::Ui, pal: &Pal, state: &PageState, which: u8) {
    for (place, text, error) in &state.notes {
        if *place == which {
            ui.add(egui::Label::new(RichText::new(text).size(13.0).color(if *error { pal.danger } else { pal.chosen_text })).wrap());
        }
    }
}

fn set_note(state: &mut PageState, which: u8, text: impl Into<String>, error: bool) {
    state.notes.retain(|(place, _, _)| *place != which);
    state.notes.push((which, text.into(), error));
}

fn code_box(ui: &mut egui::Ui, pal: &Pal, code: &str) {
    egui::Frame::new().fill(pal.stat).stroke(Stroke::new(1.0, pal.hero_stroke)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let groups: Vec<&str> = code.split('-').collect();
        for line in groups.chunks(3) {
            ui.label(RichText::new(line.join("  ")).font(FontId::monospace(22.0)).color(pal.text));
        }
    });
}

pub fn page(ui: &mut egui::Ui, pal: &Pal) -> bool {
    let Some(mut profile) = profiles::current() else {
        if profiles::without_profile() {
            unprotected(ui, pal);
        } else {
            kit::empty_state(ui, pal, Icon::Lock, "No profile is open", "Profiles are used when Mimir starts normally.");
        }
        return false;
    };
    let id = egui::Id::unique("mimir-profile-page");
    let mut state: PageState = ui.ctx().data_mut(|data| data.get_temp(id)).unwrap_or_default();
    if let Some((kind, slot)) = state.job.clone() {
        let done = slot.lock().ok().and_then(|mut place| place.take());
        match done {
            Some(Outcome::Password(result)) => {
                state.job = None;
                match result {
                    Ok(()) => {
                        state.current.clear();
                        state.new_one.clear();
                        state.again.clear();
                        set_note(&mut state, 2, "The password was changed. The old password no longer opens this profile.", false);
                    },
                    Err(text) => set_note(&mut state, 2, text, true),
                }
            },
            Some(Outcome::Code(result)) => {
                state.job = None;
                match result {
                    Ok(code) => {
                        state.code_password.clear();
                        state.shown_code = Some(code);
                        state.code_saved = false;
                        set_note(&mut state, 3, "This is your new recovery code. The old one no longer works.", false);
                    },
                    Err(text) => set_note(&mut state, 3, text, true),
                }
            },
            Some(Outcome::Delete(result)) => {
                state.job = None;
                match result {
                    Ok(()) => set_note(&mut state, 5, "Deleting the profile. Mimir closes now.", false),
                    Err(text) => set_note(&mut state, 5, text, true),
                }
            },
            None => {
                let _ = kind;
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
            },
        }
    }
    let busy = state.job.is_some();
    let busy_kind = state.job.as_ref().map(|(kind, _)| *kind);
    let width = (ui.available_width() - 60.0).clamp(200.0, 360.0);

    kit::card(ui, pal, "This profile", Some("Its name and colour are shown on the profile screen and in the toolbar."), |ui| {
        let mut name = state.name.clone().unwrap_or_else(|| profile.name.clone());
        ui.horizontal(|ui| {
            let (avatar, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
            paint_avatar(ui.painter(), avatar.center(), 30.0, &profile.initial(), profile.rgb());
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.horizontal(|ui| {
                    let response = kit::input(ui, pal, &mut name, width.min(260.0), "Profile name");
                    let changed = name.trim() != profile.name && !name.trim().is_empty();
                    if kit::tool_button(ui, pal, None, "Rename", true, changed && name.trim().chars().count() <= 40).clicked() || (changed && response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))) {
                        if let Ok(mut fresh) = profiles::load(&profile.id) {
                            fresh.name = name.trim().to_string();
                            match fresh.store() {
                                Ok(()) => {
                                    profile = fresh;
                                    set_note(&mut state, 0, "The profile was renamed.", false);
                                },
                                Err(text) => set_note(&mut state, 0, text, true),
                            }
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (index, &(r, g, b)) in profiles::COLORS.iter().enumerate() {
                        let (rect, response) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                        ui.painter().circle_filled(rect.center(), 11.0, Color32::from_rgb(r, g, b));
                        if profile.color == index {
                            ui.painter().circle_stroke(rect.center(), 13.0, Stroke::new(2.0, pal.text));
                        }
                        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, profile.color == index, format!("Colour {}", index + 1)));
                        if response.clicked() && profile.color != index {
                            if let Ok(mut fresh) = profiles::load(&profile.id) {
                                fresh.color = index;
                                if fresh.store().is_ok() {
                                    profile = fresh;
                                }
                            }
                        }
                    }
                });
            });
        });
        state.name = (name != profile.name).then_some(name);
        note(ui, pal, &state, 0);
        ui.add(egui::Label::new(kit::small(pal, "Everything in this profile is encrypted on the disk with AES-256. While it is open, the unlocked copy lives only in this account's private memory folder, never on the disk.")).wrap());
    });

    kit::card(ui, pal, "Locking", Some("When this profile asks for its password again."), |ui| {
        let mut mode = profile.lock;
        let choices = [
            Choice { value: LockMode::Close, icon: Icon::Lock, title: "When Mimir closes", detail: "The next start asks for the password." },
            Choice { value: LockMode::Idle, icon: Icon::Clock, title: "After idle time", detail: "Locks when Mimir hasn't been used for a while." },
            Choice { value: LockMode::Stay, icon: Icon::Key, title: "Stay signed in", detail: "Opens without asking until you sign out." },
        ];
        let mut minutes = profile.idle_minutes;
        let mut changed = kit::choice_cards(ui, pal, &mut mode, &choices);
        if mode == LockMode::Idle {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Lock after").size(14.0).color(pal.soft));
                changed |= ui.add(egui::DragValue::new(&mut minutes).range(1..=1440).speed(0.2)).changed();
                ui.label(RichText::new(if minutes == 1 { "minute without keyboard or mouse use in Mimir" } else { "minutes without keyboard or mouse use in Mimir" }).size(14.0).color(pal.soft));
            });
            ui.add(egui::Label::new(kit::small(pal, "When it locks, Mimir saves your tabs, encrypts the profile, clears the unlocked copy and shows the profile screen.")).wrap());
        }
        if mode == LockMode::Stay {
            egui::Frame::new().fill(pal.hero).stroke(Stroke::new(1.0, pal.hero_stroke)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new("The profile's key is kept in this computer account's keyring, so anyone who uses this computer account can open the profile while it stays signed in. Other computer accounts still can't. Sign Out removes the key and locks the profile.").size(13.0).color(pal.text)).wrap());
            });
        }
        if changed && (mode != profile.lock || minutes != profile.idle_minutes) {
            if let Ok(mut fresh) = profiles::load(&profile.id) {
                fresh.lock = mode;
                fresh.idle_minutes = minutes.clamp(1, 1440);
                match fresh.store() {
                    Ok(()) => profile = fresh,
                    Err(text) => set_note(&mut state, 1, text, true),
                }
            }
        }
        note(ui, pal, &state, 1);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if kit::tool_button(ui, pal, Some(Icon::Lock), "Lock Now", false, true).clicked() {
                let _ = profiles::request("lock");
            }
            if kit::tool_button(ui, pal, None, "Sign Out", false, true).on_hover_text("Lock the profile and forget any key kept in the keyring").clicked() {
                let _ = profiles::request("signout");
            }
            if kit::tool_button(ui, pal, None, "Switch Profile", false, true).clicked() {
                let _ = profiles::request("switch");
            }
        });
    });

    kit::card(ui, pal, "Password", Some("Changing it needs the current password."), |ui| {
        secret_field(ui, pal, &mut state.current, width, "Current password", "current");
        secret_field(ui, pal, &mut state.new_one, width, "New password (at least 8 characters)", "new");
        secret_field(ui, pal, &mut state.again, width, "Type the new password again", "again");
        note(ui, pal, &state, 2);
        let label = if busy_kind == Some(2) { "Changing..." } else { "Change Password" };
        if kit::tool_button(ui, pal, Some(Icon::Key), label, true, !busy).clicked() {
            if state.new_one.chars().count() < profiles::MIN_PASSWORD {
                set_note(&mut state, 2, format!("Use a password of at least {} characters.", profiles::MIN_PASSWORD), true);
            } else if state.new_one != state.again {
                set_note(&mut state, 2, "The two new passwords are not the same.", true);
            } else {
                let current = zeroize::Zeroizing::new(state.current.clone());
                let new_one = zeroize::Zeroizing::new(state.new_one.clone());
                let id = profile.id.clone();
                state.notes.retain(|(place, _, _)| *place != 2);
                state.job = Some(run_job(2, move || {
                    Outcome::Password((|| {
                        let mut fresh = profiles::load(&id)?;
                        let key = fresh.open_with_password(&current).map_err(wrong)?;
                        fresh.set_password(&key, &new_one)?;
                        fresh.store()
                    })())
                }));
            }
        }
    });

    kit::card(ui, pal, "Recovery code", Some("The recovery code unlocks the profile if you forget the password. Making a new one stops the old one from working."), |ui| {
        if let Some(code) = state.shown_code.clone() {
            code_box(ui, pal, &code);
            note(ui, pal, &state, 3);
            ui.horizontal(|ui| {
                if kit::tool_button(ui, pal, Some(Icon::Copy), "Copy", false, true).clicked() {
                    ui.ctx().copy_text(code.clone());
                }
            });
            ui.add(egui::Label::new(kit::danger_text(pal, "If you lose both your password and this code, nobody can open this profile again, and its data is gone.")).wrap());
            kit::check_row(ui, pal, &mut state.code_saved, "I have saved my recovery code", None);
            if kit::tool_button(ui, pal, None, "Done", true, state.code_saved).clicked() {
                state.shown_code = None;
                state.notes.retain(|(place, _, _)| *place != 3);
            }
        } else {
            secret_field(ui, pal, &mut state.code_password, width, "Current password", "code");
            note(ui, pal, &state, 3);
            let label = if busy_kind == Some(3) { "Making..." } else { "Make a New Recovery Code" };
            if kit::tool_button(ui, pal, None, label, false, !busy).clicked() {
                let password = zeroize::Zeroizing::new(state.code_password.clone());
                let id = profile.id.clone();
                state.notes.retain(|(place, _, _)| *place != 3);
                state.job = Some(run_job(3, move || {
                    Outcome::Code((|| {
                        let mut fresh = profiles::load(&id)?;
                        let key = fresh.open_with_password(&password).map_err(wrong)?;
                        let code = fresh.new_recovery(&key)?;
                        fresh.store()?;
                        Ok(code)
                    })())
                }));
            }
        }
    });

    kit::card(ui, pal, "Delete this profile", None, |ui| {
        ui.add(egui::Label::new(RichText::new("Deleting removes this profile's bookmarks, history, saved passwords, cookies, settings and extensions from this computer for good. It can't be undone, and the recovery code can't bring it back.").size(13.5).color(pal.danger)).wrap());
        secret_field(ui, pal, &mut state.delete_password, width, "Password", "delete");
        kit::check_row(ui, pal, &mut state.delete_sure, "I understand that this permanently deletes the profile", None);
        note(ui, pal, &state, 5);
        let enabled = state.delete_sure && !state.delete_password.is_empty() && !busy;
        let (rect, response) = ui.allocate_exact_size(vec2(150.0, 36.0), if enabled { Sense::click() } else { Sense::hover() });
        ui.painter().rect_filled(rect, CornerRadius::same(10), pal.danger_fill.gamma_multiply(if enabled { 1.0 } else { 0.45 }));
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, if busy_kind == Some(5) { "Checking..." } else { "Delete Profile" }, bold_font(14.0), Color32::WHITE.gamma_multiply(if enabled { 1.0 } else { 0.6 }));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Delete Profile"));
        if enabled && response.clicked() {
            let password = zeroize::Zeroizing::new(std::mem::take(&mut state.delete_password));
            let id = profile.id.clone();
            state.job = Some(run_job(5, move || {
                Outcome::Delete((|| {
                    let fresh = profiles::load(&id)?;
                    fresh.open_with_password(&password).map_err(wrong)?;
                    profiles::request("delete")
                })())
            }));
        }
    });
    ui.ctx().data_mut(|data| data.insert_temp(id, state));
    false
}

fn unprotected(ui: &mut egui::Ui, pal: &Pal) {
    let id = egui::Id::new("mimir-profile-setup-confirm");
    let mut asking = ui.ctx().data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
    kit::card(ui, pal, "Your data is not encrypted", Some("Mimir is running without a profile"), |ui| {
        ui.add(egui::Label::new(RichText::new("Your bookmarks, history, cookies, sign-ins, extensions and settings are kept as ordinary files in your home folder. Anyone who can open your files, such as an administrator of this computer or someone with your drive, can read them.").size(13.0).color(pal.text)).wrap());
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new("A profile encrypts all of it with a password only you know. Mimir closes, you choose a name and password, and Mimir moves your data into the profile, checks the encrypted copy and deletes the unencrypted files. Your tabs come back afterwards.").size(13.0).color(pal.muted)).wrap());
        ui.add_space(10.0);
        if !asking {
            if kit::tool_button(ui, pal, Some(Icon::Lock), "Create a Profile", true, true).clicked() {
                asking = true;
            }
        } else {
            ui.label(RichText::new("Close every Mimir window and open the profile set-up now?").size(13.0).color(pal.text));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if kit::tool_button(ui, pal, Some(Icon::Lock), "Close Mimir and Set Up", true, true).clicked() {
                    profiles::request_setup();
                }
                if kit::tool_button(ui, pal, None, "Cancel", false, true).clicked() {
                    asking = false;
                }
            });
        }
    });
    ui.ctx().data_mut(|data| data.insert_temp(id, asking));
}
