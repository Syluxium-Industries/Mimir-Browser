// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::atomic::Ordering;

use egui::RichText;

use crate::sitecfg::Forward;
use crate::termio::SshState;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Hidden,
    Info,
    Tunnels,
}

pub struct Panel {
    page: Page,
    text: String,
    error: Option<String>,
}

pub enum PanelAction {
    OpenFiles,
}

impl Panel {
    pub fn new() -> Self {
        Self { page: Page::Hidden, text: String::new(), error: None }
    }

    pub fn show_page(&mut self, name: &str) {
        self.page = match name {
            "info" => Page::Info,
            "tunnels" => Page::Tunnels,
            _ => Page::Hidden,
        };
    }

    pub fn show(&mut self, ui: &mut egui::Ui, id: u64, state: &SshState) -> Option<PanelAction> {
        let mut action = None;
        let conn = state.conn();
        let pal = crate::toolstyle::pal(ui);
        egui::Panel::top(egui::Id::unique(("mimir-ssh-bar", id))).frame(crate::toolstyle::bar_frame(&pal)).show(ui, |ui| {
            crate::toolstyle::apply(ui, &pal);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if ui.add_enabled(conn.is_some(), egui::Button::new("Open Files")).on_hover_text("Open a file transfer tab on this connection").clicked() {
                    action = Some(PanelAction::OpenFiles);
                }
                if ui.selectable_label(self.page == Page::Info, "Connection Info").clicked() {
                    self.page = if self.page == Page::Info { Page::Hidden } else { Page::Info };
                }
                let count = state.tunnels.rows().len();
                let label = if count > 0 { format!("Tunnels ({count})") } else { "Tunnels".to_string() };
                if ui.selectable_label(self.page == Page::Tunnels, label).clicked() {
                    self.page = if self.page == Page::Tunnels { Page::Hidden } else { Page::Tunnels };
                }
                let notes = state.notes.lock().map(|notes| notes.clone()).unwrap_or_default();
                if let Some(note) = notes.last() {
                    ui.separator();
                    ui.label(RichText::new(note.as_str()).small().color(pal.danger));
                }
            });
            match self.page {
                Page::Hidden => {},
                Page::Info => {
                    ui.separator();
                    match &conn {
                        Some(conn) => {
                            let info = conn.info();
                            egui::Grid::new(egui::Id::unique(("mimir-ssh-info", id))).num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                                let row = |ui: &mut egui::Ui, name: &str, value: String| {
                                    ui.label(RichText::new(name).weak());
                                    ui.add(egui::Label::new(RichText::new(value).monospace()).selectable(true));
                                    ui.end_row();
                                };
                                row(ui, "Route", info.route.join("  then  "));
                                if !info.proxy.is_empty() {
                                    row(ui, "Proxy", info.proxy.clone());
                                }
                                row(ui, "Signed in with", info.method.clone());
                                row(ui, "Host key", format!("{}  {}", info.host_key, info.fingerprint));
                                row(ui, "Key exchange", info.kex.clone());
                                row(ui, "Cipher", if info.cipher_in == info.cipher_out { info.cipher_out.clone() } else { format!("{} out, {} in", info.cipher_out, info.cipher_in) });
                                row(ui, "MAC", if info.mac_in == info.mac_out { info.mac_out.clone() } else { format!("{} out, {} in", info.mac_out, info.mac_in) });
                                row(ui, "Compression", info.compression.clone());
                                let reconnects = state.reconnects.load(Ordering::SeqCst);
                                if reconnects > 0 {
                                    row(ui, "Reconnected", format!("{reconnects} time(s)"));
                                }
                            });
                        },
                        None => {
                            ui.label(RichText::new("Not connected.").weak());
                        },
                    }
                },
                Page::Tunnels => {
                    ui.separator();
                    let rows = state.tunnels.rows();
                    if rows.is_empty() {
                        ui.label(RichText::new("No tunnels. Add one below, or save them with the site.").weak());
                    }
                    let mut close = None;
                    egui::Grid::new(egui::Id::unique(("mimir-ssh-tunnels", id))).num_columns(4).spacing([14.0, 4.0]).show(ui, |ui| {
                        for row in &rows {
                            ui.monospace(row.forward.text());
                            ui.label(row.forward.describe());
                            let color = if row.failed { ui.visuals().error_fg_color } else { ui.visuals().text_color() };
                            ui.label(RichText::new(format!("{}  ({} open, {} total)", row.state, row.open, row.total)).color(color));
                            if ui.small_button("Close").clicked() {
                                close = Some(row.id);
                            }
                            ui.end_row();
                        }
                    });
                    if let Some(tunnel) = close {
                        state.tunnels.close(tunnel, conn.as_ref());
                    }
                    ui.horizontal(|ui| {
                        let field = ui.add(egui::TextEdit::singleline(&mut self.text).hint_text("L:8080:localhost:80, R:9000:localhost:22 or D:1080").desired_width(300.0));
                        let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        if (ui.add_enabled(conn.is_some(), egui::Button::new("Add Tunnel")).clicked() || enter) && conn.is_some() {
                            match Forward::parse(&self.text) {
                                Ok(forward) => {
                                    if let Some(conn) = &conn {
                                        state.tunnels.start(conn, forward);
                                    }
                                    self.text.clear();
                                    self.error = None;
                                },
                                Err(error) => self.error = Some(error),
                            }
                        }
                    });
                    if let Some(error) = &self.error {
                        ui.label(RichText::new(error.as_str()).color(ui.visuals().error_fg_color));
                    }
                },
            }
            ui.add_space(2.0);
        });
        action
    }
}
