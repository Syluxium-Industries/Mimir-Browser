// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::RichText;

use crate::passwords::{self, Summary};
use crate::settingsui::{self, Pal};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Reveal(u64),
    Copy(u64),
    Edit(u64),
}

#[derive(Default)]
struct Form {
    open: bool,
    editing: Option<u64>,
    url: String,
    username: String,
    password: String,
    note: String,
    show: bool,
}

#[derive(Default)]
struct State {
    seen_changes: u64,
    list: Option<Result<Vec<Summary>, String>>,
    search: String,
    revealed: HashMap<u64, String>,
    wanted: Option<Wanted>,
    answer: Option<Result<(), String>>,
    message: Option<(String, bool)>,
    form: Form,
    clear_clipboard_at: Option<Instant>,
    confirm_delete: Option<u64>,
    profiles: Option<Vec<Found>>,
    importing: Option<String>,
}

#[derive(Clone)]
struct Found {
    browser: String,
    profile: String,
    path: std::path::PathBuf,
    bookmarks: bool,
    passwords: bool,
}

static BOOKMARKS_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn mark_bookmarks_changed() {
    BOOKMARKS_CHANGED.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn take_bookmarks_changed() -> bool {
    BOOKMARKS_CHANGED.swap(false, std::sync::atomic::Ordering::SeqCst)
}

fn finish_import(message: String, error: bool) {
    let mut state = STATE.lock().unwrap();
    state.importing = None;
    state.message = Some((message, error));
    state.list = None;
    drop(state);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

fn start_import(found: Found, passwords_wanted: bool) {
    let label = format!("{} ({})", found.browser, found.profile);
    std::thread::spawn(move || {
        let Some(profile) = crate::browserimport::find_profiles().into_iter().find(|profile| profile.path == found.path) else {
            finish_import(format!("{label} could not be found any more."), true);
            return;
        };
        if passwords_wanted {
            match crate::browserimport::logins_with_failures(&profile) {
                Ok((logins, failed)) => {
                    let items = logins.into_iter().map(|login| (login.url, login.username, login.password)).collect();
                    match passwords::import(items) {
                        Ok(result) => {
                            let mut parts = vec![format!("{} added", result.added)];
                            if result.updated > 0 {
                                parts.push(format!("{} updated", result.updated));
                            }
                            if result.unchanged > 0 {
                                parts.push(format!("{} already saved", result.unchanged));
                            }
                            if failed > 0 {
                                parts.push(format!("{failed} could not be read"));
                            }
                            finish_import(format!("Passwords from {label}: {}.", parts.join(", ")), false);
                        },
                        Err(message) => finish_import(message, true),
                    }
                },
                Err(message) => finish_import(message, true),
            }
        } else {
            match crate::browserimport::bookmarks(&profile) {
                Ok(list) => {
                    let total = list.len();
                    let items = list
                        .into_iter()
                        .map(|bookmark| {
                            let folder = bookmark.folder.iter().enumerate().filter(|(index, part)| !(*index == 0 && crate::bookmarks::is_toolbar_root(part))).map(|(_, part)| part.replace('/', "-")).collect::<Vec<_>>().join("/");
                            (bookmark.title, bookmark.url, folder)
                        })
                        .collect();
                    let mut store = crate::bookmarks::Bookmarks::load();
                    match store.add_many_into(items) {
                        Ok(added) => {
                            BOOKMARKS_CHANGED.store(true, std::sync::atomic::Ordering::SeqCst);
                            finish_import(format!("Bookmarks from {label}: {added} added, {} already there.", total - added), false);
                        },
                        Err(message) => finish_import(message, true),
                    }
                },
                Err(message) => finish_import(message, true),
            }
        }
    });
}

fn never_card(ui: &mut egui::Ui, pal: &Pal) {
    let sites = passwords::never_list();
    if sites.is_empty() {
        return;
    }
    settingsui::card(ui, pal, "Never saved", Some("Mimir doesn't offer to save passwords on these sites."), |ui| {
        for site in sites {
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::autofill::site_label(&site)).size(14.0).color(pal.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if settingsui::icon_button_sized(ui, pal, settingsui::Icon::Trash, "Remove", 32.0, true).clicked() {
                        passwords::remove_never(&site);
                    }
                });
            });
        }
    });
    ui.add_space(20.0);
}

fn import_card(ui: &mut egui::Ui, pal: &Pal, state: &mut State) {
    if state.profiles.is_none() {
        state.profiles = Some(
            crate::browserimport::find_profiles()
                .into_iter()
                .filter(|profile| profile.has_bookmarks || profile.has_passwords)
                .map(|profile| Found { browser: profile.browser, profile: profile.profile, path: profile.path, bookmarks: profile.has_bookmarks, passwords: profile.has_passwords })
                .collect(),
        );
    }
    let profiles = state.profiles.clone().unwrap_or_default();
    let busy = state.importing.clone();
    let mut chosen = None;
    settingsui::card(ui, pal, "Import from another browser", Some("Bring over bookmarks and saved passwords from Firefox, Chrome, Brave, Opera, Vivaldi, Edge and Chromium on this computer."), |ui| {
        if let Some(text) = &busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(settingsui::small(pal, text.clone()));
            });
        }
        if profiles.is_empty() {
            ui.label(settingsui::small(pal, "No other browsers with bookmarks or saved passwords were found."));
        }
        for (index, found) in profiles.iter().enumerate() {
            if index > 0 {
                let (line, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
                ui.painter().rect_filled(line, 0.0, pal.stroke);
            }
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(settingsui::bold(&found.browser, 15.0).color(pal.text));
                    ui.label(RichText::new(format!("Profile: {}", found.profile)).size(13.0).color(pal.muted));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if found.passwords && settingsui::secondary_button(ui, pal, "Import passwords", busy.is_none()) {
                        chosen = Some((found.clone(), true));
                    }
                    if found.bookmarks && settingsui::secondary_button(ui, pal, "Import bookmarks", busy.is_none()) {
                        chosen = Some((found.clone(), false));
                    }
                });
            });
        }
        ui.horizontal(|ui| {
            if settingsui::tool_button(ui, pal, Some(settingsui::Icon::Refresh), "Look again", false, true).clicked() {
                state.profiles = None;
            }
            ui.label(settingsui::small(pal, "Close the other browser first if an import can't read its files."));
        });
    });
    if let Some((found, passwords_wanted)) = chosen {
        state.importing = Some(format!("Importing from {} ({})…", found.browser, found.profile));
        start_import(found, passwords_wanted);
    }
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);
static CTX: OnceLock<egui::Context> = OnceLock::new();


fn ask(wanted: Wanted) {
    STATE.lock().unwrap().wanted = Some(wanted);
    passwords::ask_system_password(|result| {
        STATE.lock().unwrap().answer = Some(result);
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
    });
}

fn perform(ctx: &egui::Context, state: &mut State, wanted: Wanted) {
    match wanted {
        Wanted::Reveal(id) => {
            if let Some(password) = passwords::password(id) {
                state.revealed.insert(id, password);
            }
        },
        Wanted::Copy(id) => {
            if let Some(password) = passwords::password(id) {
                ctx.copy_text(password);
                state.clear_clipboard_at = Some(Instant::now() + Duration::from_secs(30));
                state.message = Some(("Password copied. Mimir clears the clipboard in 30 seconds.".into(), false));
            }
        },
        Wanted::Edit(id) => {
            let summary = state.list.as_ref().and_then(|list| list.as_ref().ok()).and_then(|list| list.iter().find(|item| item.id == id).cloned());
            if let (Some(summary), Some(password)) = (summary, passwords::password(id)) {
                state.form = Form { open: true, editing: Some(id), url: summary.url, username: summary.username, password, note: summary.note, show: false };
            }
        },
    }
}

pub fn page(ui: &mut egui::Ui, pal: &Pal) -> bool {
    let ctx = ui.ctx().clone();
    let _ = CTX.set(ctx.clone());
    let mut state = STATE.lock().unwrap();
    if state.list.is_none() || state.seen_changes != passwords::changes() {
        state.seen_changes = passwords::changes();
        state.list = Some(passwords::list());
    }
    if let Some(answer) = state.answer.take() {
        match answer {
            Ok(()) => {
                if let Some(wanted) = state.wanted.take() {
                    perform(&ctx, &mut state, wanted);
                }
            },
            Err(message) => {
                state.wanted = None;
                state.message = Some((message, true));
            },
        }
    }
    if !passwords::unlocked() && !state.revealed.is_empty() {
        state.revealed.clear();
    }
    if let Some(at) = state.clear_clipboard_at {
        if Instant::now() >= at {
            ctx.copy_text(String::new());
            state.clear_clipboard_at = None;
        } else {
            ctx.request_repaint_after(at - Instant::now());
        }
    }
    if passwords::unlocked() {
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    settingsui::hero_frame(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let unlocked = passwords::unlocked();
            let (badge, _) = ui.allocate_exact_size(egui::Vec2::splat(56.0), egui::Sense::hover());
            ui.painter().rect_filled(badge, egui::CornerRadius::same(16), if unlocked { pal.badge } else { pal.tile });
            settingsui::paint_icon(ui.painter(), badge.shrink(14.0), if unlocked { settingsui::Icon::Key } else { settingsui::Icon::Lock }, if unlocked { pal.accent_ink } else { pal.muted }, 2.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let title = if unlocked { "Passwords can be shown" } else if passwords::asking() { "Waiting for your system password" } else { "Passwords are hidden" };
                ui.label(settingsui::bold(title, 22.0).color(pal.text));
                let detail = if unlocked {
                    let left = passwords::unlock_left().as_secs();
                    format!("For {}:{:02} more. Saved passwords are encrypted with AES-256-GCM.", left / 60, left % 60)
                } else {
                    "Showing, copying or editing a saved password asks for your system password. Saved passwords are encrypted with AES-256-GCM, with the key in your system keyring.".to_string()
                };
                ui.add(egui::Label::new(RichText::new(detail).size(14.0).color(pal.chosen_text)).wrap());
            });
            if unlocked {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if settingsui::tool_button(ui, pal, Some(settingsui::Icon::EyeOff), "Hide again", false, true).clicked() {
                        passwords::lock();
                        state.revealed.clear();
                    }
                });
            }
        });
    });
    ui.add_space(20.0);

    if let Some((message, error)) = state.message.clone() {
        ui.horizontal(|ui| {
            ui.label(if error { settingsui::danger_text(pal, &message) } else { settingsui::small(pal, message.clone()) });
            if settingsui::icon_button_sized(ui, pal, settingsui::Icon::Close, "Dismiss", 26.0, false).clicked() {
                state.message = None;
            }
        });
        ui.add_space(8.0);
    }

    if state.form.open {
        form_card(ui, pal, &mut state);
    }

    let mut wanted = None;
    settingsui::card(ui, pal, "", None, |ui| {
        ui.horizontal(|ui| {
            ui.label(settingsui::bold("Saved passwords", 19.0).color(pal.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !state.form.open && settingsui::tool_button(ui, pal, Some(settingsui::Icon::Plus), "Add password", true, true).clicked() {
                    state.form = Form { open: true, ..Form::default() };
                }
                let width = (ui.available_width() - 20.0).clamp(160.0, 300.0);
                settingsui::search_box(ui, pal, &mut state.search, "Search sites and usernames", width);
            });
        });
        let list = match state.list.clone() {
            Some(Ok(list)) => list,
            Some(Err(message)) => {
                ui.label(settingsui::danger_text(pal, &message));
                return;
            },
            None => Vec::new(),
        };
        if list.is_empty() {
            ui.label(settingsui::small(pal, "No saved passwords yet. Add one, or import them from another browser below."));
            return;
        }
        let needle = state.search.trim().to_lowercase();
        let shown: Vec<&Summary> = list.iter().filter(|item| needle.is_empty() || item.url.to_lowercase().contains(&needle) || item.username.to_lowercase().contains(&needle)).collect();
        if shown.is_empty() {
            ui.label(settingsui::small(pal, "No saved passwords match."));
        }
        ui.label(settingsui::small(pal, format!("{} of {} saved", shown.len(), list.len())));
        for (index, item) in shown.iter().enumerate() {
            if index > 0 {
                let (line, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
                ui.painter().rect_filled(line, 0.0, pal.stroke);
            }
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(38.0), egui::Sense::hover());
                settingsui::letter_tile(ui.painter(), pal, tile, &item.url, 11.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 190.0).max(160.0));
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(settingsui::bold(passwords::display_site(&item.url), 15.0).color(pal.text));
                    let user = if item.username.is_empty() { "(no username)".to_string() } else { item.username.clone() };
                    let shown_password = state.revealed.get(&item.id).cloned().unwrap_or_else(|| "••••••••••".into());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.label(RichText::new(user).size(13.0).color(pal.soft));
                        ui.label(RichText::new(shown_password).size(13.0).monospace().color(pal.muted));
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if state.confirm_delete == Some(item.id) {
                        if settingsui::tool_button(ui, pal, None, "Keep", false, true).clicked() {
                            state.confirm_delete = None;
                        }
                        if settingsui::danger_button(ui, pal, "Delete") {
                            match passwords::remove(item.id) {
                                Ok(()) => state.message = Some(("Password deleted.".into(), false)),
                                Err(message) => state.message = Some((message, true)),
                            }
                            state.confirm_delete = None;
                            state.list = None;
                        }
                    } else {
                        if settingsui::icon_button_sized(ui, pal, settingsui::Icon::Trash, "Delete", 34.0, true).clicked() {
                            state.confirm_delete = Some(item.id);
                        }
                        if settingsui::icon_button_sized(ui, pal, settingsui::Icon::Pencil, "Edit", 34.0, false).clicked() {
                            wanted = Some(Wanted::Edit(item.id));
                        }
                        if settingsui::icon_button_sized(ui, pal, settingsui::Icon::Copy, "Copy password", 34.0, false).clicked() {
                            wanted = Some(Wanted::Copy(item.id));
                        }
                        let revealed = state.revealed.contains_key(&item.id);
                        if settingsui::icon_button_sized(ui, pal, if revealed { settingsui::Icon::EyeOff } else { settingsui::Icon::Eye }, if revealed { "Hide password" } else { "Show password" }, 34.0, false).clicked() {
                            if revealed {
                                state.revealed.remove(&item.id);
                            } else {
                                wanted = Some(Wanted::Reveal(item.id));
                            }
                        }
                    }
                });
            });
        }
    });
    never_card(ui, pal);
    import_card(ui, pal, &mut state);
    if let Some(wanted) = wanted {
        if passwords::unlocked() {
            perform(&ctx, &mut state, wanted);
        } else {
            drop(state);
            ask(wanted);
        }
    }
    false
}

fn form_card(ui: &mut egui::Ui, pal: &Pal, state: &mut State) {
    let title = if state.form.editing.is_some() { "Edit password" } else { "Add a password" };
    let mut close = false;
    let mut saved = false;
    settingsui::card(ui, pal, title, None, |ui| {
        let form = &mut state.form;
        egui::Grid::new("mimir-password-form").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
            ui.label(RichText::new("Site").size(14.0).color(pal.soft));
            settingsui::input(ui, pal, &mut form.url, 380.0, "example.com");
            ui.end_row();
            ui.label(RichText::new("Username").size(14.0).color(pal.soft));
            settingsui::input(ui, pal, &mut form.username, 380.0, "name@example.com");
            ui.end_row();
            ui.label(RichText::new("Password").size(14.0).color(pal.soft));
            ui.horizontal(|ui| {
                egui::Frame::new().fill(pal.field).stroke(egui::Stroke::new(1.0, pal.tile_stroke)).corner_radius(egui::CornerRadius::same(10)).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut form.password).password(!form.show).frame(egui::Frame::NONE).desired_width(300.0).text_color(pal.text));
                });
                if settingsui::icon_button(ui, pal, if form.show { settingsui::Icon::EyeOff } else { settingsui::Icon::Eye }, if form.show { "Hide" } else { "Show" }).clicked() {
                    form.show = !form.show;
                }
                if settingsui::tool_button(ui, pal, Some(settingsui::Icon::Key), "Make one", false, true).clicked() {
                    form.password = generate_password();
                    form.show = true;
                }
            });
            ui.end_row();
            ui.label(RichText::new("Note").size(14.0).color(pal.soft));
            settingsui::input(ui, pal, &mut form.note, 380.0, "Optional");
            ui.end_row();
        });
        ui.horizontal(|ui| {
            let ready = !form.url.trim().is_empty() && !form.password.is_empty();
            if settingsui::primary_button(ui, pal, "Save", ready) {
                let result = match form.editing {
                    Some(id) => passwords::update(id, &form.url, &form.username, Some(&form.password), &form.note),
                    None => passwords::add(&form.url, &form.username, &form.password, &form.note).map(|_| ()),
                };
                match result {
                    Ok(()) => {
                        close = true;
                        saved = true;
                    },
                    Err(message) => state.message = Some((message, true)),
                }
            }
            if settingsui::secondary_button(ui, pal, "Cancel", true) {
                close = true;
            }
        });
    });
    if close {
        state.form = Form::default();
        state.list = None;
        if saved {
            state.message = Some(("Saved.".into(), false));
        }
    }
}

fn generate_password() -> String {
    use aes_gcm::aead::rand_core::RngCore;
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*-_=+";
    let mut bytes = [0u8; 20];
    aes_gcm::aead::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| CHARS[*byte as usize % CHARS.len()] as char).collect()
}
