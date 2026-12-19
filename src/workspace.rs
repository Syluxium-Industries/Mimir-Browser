// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use egui::{Key, RichText};

const SKIPPED: [&str; 6] = [".git", "node_modules", "target", "target-servo", ".hg", ".svn"];

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: String,
    dir: bool,
}

enum Prompt {
    NewFile(PathBuf, String),
    NewFolder(PathBuf, String),
    Rename(PathBuf, String),
    Delete(PathBuf),
}

pub struct Workspace {
    pub root: PathBuf,
    expanded: HashSet<PathBuf>,
    listing: HashMap<PathBuf, Vec<Entry>>,
    hidden: bool,
    prompt: Option<Prompt>,
    pub error: Option<String>,
    files: Option<Vec<PathBuf>>,
}

pub enum Request {
    Open(PathBuf),
    FindIn(PathBuf),
}

impl Workspace {
    pub fn new(root: PathBuf) -> Self {
        let mut expanded = HashSet::new();
        expanded.insert(root.clone());
        Self { root, expanded, listing: HashMap::new(), hidden: false, prompt: None, error: None, files: None }
    }

    pub fn refresh(&mut self) {
        self.listing.clear();
        self.files = None;
    }

    fn list(&mut self, dir: &Path) -> Vec<Entry> {
        if let Some(entries) = self.listing.get(dir) {
            return entries.clone();
        }
        let mut entries: Vec<Entry> = std::fs::read_dir(dir)
            .map(|read| {
                read.flatten()
                    .filter_map(|entry| {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if !self.hidden && name.starts_with('.') {
                            return None;
                        }
                        let dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) || entry.path().is_dir();
                        Some(Entry { path: entry.path(), name, dir })
                    })
                    .collect()
            })
            .unwrap_or_default();
        entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        self.listing.insert(dir.to_path_buf(), entries.clone());
        entries
    }

    pub fn all_files(&mut self) -> &[PathBuf] {
        if self.files.is_none() {
            let mut files = Vec::new();
            let mut pending = vec![self.root.clone()];
            while let Some(dir) = pending.pop() {
                let Ok(read) = std::fs::read_dir(&dir) else {
                    continue;
                };
                for entry in read.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') && !self.hidden {
                        continue;
                    }
                    let path = entry.path();
                    match entry.file_type() {
                        Ok(kind) if kind.is_dir() => {
                            if !SKIPPED.contains(&name.as_str()) {
                                pending.push(path);
                            }
                        },
                        Ok(kind) if kind.is_file() => files.push(path),
                        _ => {},
                    }
                    if files.len() >= 100_000 {
                        break;
                    }
                }
                if files.len() >= 100_000 {
                    break;
                }
            }
            files.sort();
            self.files = Some(files);
        }
        self.files.as_deref().unwrap_or(&[])
    }

    fn node(&mut self, ui: &mut egui::Ui, entry: &Entry, depth: usize, active: Option<&Path>, requests: &mut Vec<Request>) {
        let indent = depth as f32 * 14.0;
        let open = self.expanded.contains(&entry.path);
        let selected = active.is_some_and(|path| path == entry.path);
        let response = ui
            .horizontal(|ui| {
                ui.add_space(indent);
                let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::click());
                let visuals = ui.visuals();
                if selected {
                    ui.painter().rect_filled(rect, 3.0, visuals.selection.bg_fill.gamma_multiply(0.45));
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 3.0, visuals.widgets.hovered.weak_bg_fill);
                }
                let color = visuals.text_color();
                let weak = visuals.weak_text_color();
                let icon = egui::Rect::from_min_size(rect.min + egui::vec2(2.0, 4.0), egui::vec2(12.0, 12.0));
                if entry.dir {
                    let c = icon.center();
                    let stroke = egui::Stroke::new(1.4, weak);
                    if open {
                        ui.painter().line_segment([c + egui::vec2(-4.0, -2.0), c + egui::vec2(0.0, 2.0)], stroke);
                        ui.painter().line_segment([c + egui::vec2(0.0, 2.0), c + egui::vec2(4.0, -2.0)], stroke);
                    } else {
                        ui.painter().line_segment([c + egui::vec2(-2.0, -4.0), c + egui::vec2(2.0, 0.0)], stroke);
                        ui.painter().line_segment([c + egui::vec2(2.0, 0.0), c + egui::vec2(-2.0, 4.0)], stroke);
                    }
                } else {
                    let page = icon.shrink2(egui::vec2(2.0, 0.5));
                    ui.painter().rect_stroke(page, 1.0, egui::Stroke::new(1.0, weak), egui::StrokeKind::Inside);
                }
                ui.painter().text(
                    rect.min + egui::vec2(18.0, 10.0),
                    egui::Align2::LEFT_CENTER,
                    &entry.name,
                    egui::FontId::proportional(13.0),
                    if entry.dir { color } else { color.gamma_multiply(0.92) },
                );
                response
            })
            .inner;
        let response = response.on_hover_text(entry.path.display().to_string());
        if response.clicked() || response.double_clicked() {
            if entry.dir {
                if !self.expanded.remove(&entry.path) {
                    self.expanded.insert(entry.path.clone());
                }
            } else {
                requests.push(Request::Open(entry.path.clone()));
            }
        }
        response.context_menu(|ui| {
            let folder = if entry.dir { entry.path.clone() } else { entry.path.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone()) };
            if !entry.dir && ui.button("Open").clicked() {
                requests.push(Request::Open(entry.path.clone()));
                ui.close();
            }
            if ui.button("New File...").clicked() {
                self.prompt = Some(Prompt::NewFile(folder.clone(), String::new()));
                ui.close();
            }
            if ui.button("New Folder...").clicked() {
                self.prompt = Some(Prompt::NewFolder(folder.clone(), String::new()));
                ui.close();
            }
            ui.separator();
            if ui.button("Rename...").clicked() {
                self.prompt = Some(Prompt::Rename(entry.path.clone(), entry.name.clone()));
                ui.close();
            }
            if ui.button("Delete...").clicked() {
                self.prompt = Some(Prompt::Delete(entry.path.clone()));
                ui.close();
            }
            ui.separator();
            if ui.button("Copy Path").clicked() {
                ui.ctx().copy_text(entry.path.display().to_string());
                ui.close();
            }
            if ui.button("Find in Folder...").clicked() {
                requests.push(Request::FindIn(folder.clone()));
                ui.close();
            }
            if ui.button("Show in File Manager").clicked() {
                crate::downloads::show_in_folder(&entry.path);
                ui.close();
            }
        });
        if entry.dir && open {
            for child in self.list(&entry.path) {
                self.node(ui, &child, depth + 1, active, requests);
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, active: Option<&Path>) -> (Vec<Request>, bool) {
        let mut requests = Vec::new();
        let mut close = false;
        ui.horizontal(|ui| {
            let name = self.root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| self.root.display().to_string());
            ui.label(RichText::new(name.to_uppercase()).small().strong()).on_hover_text(self.root.display().to_string());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Close").on_hover_text("Close the folder").clicked() {
                    close = true;
                }
                if ui.small_button("Refresh").clicked() {
                    self.refresh();
                }
                let mut hidden = self.hidden;
                if ui.checkbox(&mut hidden, "").on_hover_text("Show hidden files").changed() {
                    self.hidden = hidden;
                    self.refresh();
                }
            });
        });
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let root = self.root.clone();
            let entries = self.list(&root);
            if entries.is_empty() {
                ui.label(RichText::new("This folder is empty.").small().weak());
            }
            for entry in entries {
                self.node(ui, &entry, 0, active, &mut requests);
            }
        });
        self.prompts(ui.ctx());
        (requests, close)
    }

    fn prompts(&mut self, ctx: &egui::Context) {
        let Some(prompt) = self.prompt.as_mut() else {
            return;
        };
        let mut done = false;
        let mut confirm = false;
        let title = match prompt {
            Prompt::NewFile(..) => "New File",
            Prompt::NewFolder(..) => "New Folder",
            Prompt::Rename(..) => "Rename",
            Prompt::Delete(..) => "Delete",
        };
        egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 120.0)).show(ctx, |ui| {
            match prompt {
                Prompt::NewFile(_, name) | Prompt::NewFolder(_, name) | Prompt::Rename(_, name) => {
                    let field = ui.add(egui::TextEdit::singleline(name).desired_width(280.0));
                    field.request_focus();
                    if ui.input(|input| input.key_pressed(Key::Enter)) {
                        confirm = true;
                    }
                },
                Prompt::Delete(path) => {
                    let what = if path.is_dir() { "the folder and everything in it" } else { "the file" };
                    ui.label(format!("Delete {what}?\n{}", path.display()));
                },
            }
            ui.horizontal(|ui| {
                if ui.button(if matches!(prompt, Prompt::Delete(_)) { "Delete" } else { "OK" }).clicked() {
                    confirm = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|input| input.key_pressed(Key::Escape)) {
                    done = true;
                }
            });
        });
        if confirm {
            let result = match prompt {
                Prompt::NewFile(dir, name) => valid(name).and_then(|name| {
                    let path = dir.join(name);
                    if path.exists() {
                        return Err(format!("{} already exists", path.display()));
                    }
                    std::fs::write(&path, "").map_err(|error| error.to_string())?;
                    self.expanded.insert(dir.clone());
                    Ok(())
                }),
                Prompt::NewFolder(dir, name) => valid(name).and_then(|name| {
                    std::fs::create_dir(dir.join(name)).map_err(|error| error.to_string())?;
                    self.expanded.insert(dir.clone());
                    Ok(())
                }),
                Prompt::Rename(path, name) => valid(name).and_then(|name| {
                    let target = path.with_file_name(name);
                    if target.exists() {
                        return Err(format!("{} already exists", target.display()));
                    }
                    std::fs::rename(&*path, target).map_err(|error| error.to_string())
                }),
                Prompt::Delete(path) => {
                    if path.is_dir() {
                        std::fs::remove_dir_all(&*path).map_err(|error| error.to_string())
                    } else {
                        std::fs::remove_file(&*path).map_err(|error| error.to_string())
                    }
                },
            };
            self.error = result.err();
            done = true;
            self.refresh();
        }
        if done {
            self.prompt = None;
        }
    }
}

fn valid(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err("Enter a plain name without slashes".into());
    }
    Ok(name)
}

pub struct QuickOpen {
    pub text: String,
    selected: usize,
    focus: bool,
}

impl Default for QuickOpen {
    fn default() -> Self {
        Self { text: String::new(), selected: 0, focus: true }
    }
}

fn score(candidate: &str, query: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let lower = candidate.to_lowercase();
    let name_start = lower.rfind('/').map(|index| index + 1).unwrap_or(0);
    let mut total = 0i64;
    let mut position = 0usize;
    let mut previous: Option<usize> = None;
    for wanted in query.to_lowercase().chars() {
        if wanted == ' ' {
            continue;
        }
        let found = lower[position..].find(wanted)? + position;
        total += 10;
        if found >= name_start {
            total += 8;
        }
        if previous.is_some_and(|previous| previous + 1 == found) {
            total += 15;
        }
        if found == name_start || lower[..found].ends_with(['/', '_', '-', '.', ' ']) {
            total += 12;
        }
        previous = Some(found);
        position = found + wanted.len_utf8();
    }
    Some(total * 1000 - candidate.len() as i64)
}

pub fn quick_open(ctx: &egui::Context, state: &mut QuickOpen, workspace: &mut Workspace) -> (Option<PathBuf>, bool) {
    let root = workspace.root.clone();
    let files: Vec<PathBuf> = workspace.all_files().to_vec();
    let mut ranked: Vec<(i64, &PathBuf, String)> = files
        .iter()
        .filter_map(|path| {
            let relative = path.strip_prefix(&root).unwrap_or(path).to_string_lossy().into_owned();
            score(&relative, &state.text).map(|score| (score, path, relative))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    ranked.truncate(14);
    let mut chosen = None;
    let mut close = false;
    if state.selected >= ranked.len() {
        state.selected = ranked.len().saturating_sub(1);
    }
    egui::Window::new("Go to File")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 70.0))
        .fixed_size(egui::vec2(520.0, 0.0))
        .show(ctx, |ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut state.text).desired_width(f32::INFINITY).hint_text(format!("Go to a file in {}", root.display())));
            if state.focus {
                field.request_focus();
                state.focus = false;
            }
            if field.changed() {
                state.selected = 0;
            }
            if ui.input(|input| input.key_pressed(Key::ArrowDown)) {
                state.selected = (state.selected + 1).min(ranked.len().saturating_sub(1));
            }
            if ui.input(|input| input.key_pressed(Key::ArrowUp)) {
                state.selected = state.selected.saturating_sub(1);
            }
            if ui.input(|input| input.key_pressed(Key::Enter)) {
                chosen = ranked.get(state.selected).map(|(_, path, _)| (*path).clone());
            }
            if ui.input(|input| input.key_pressed(Key::Escape)) {
                close = true;
            }
            ui.add_space(4.0);
            if ranked.is_empty() {
                ui.label(RichText::new("No matching files").weak());
            }
            for (index, (_, path, relative)) in ranked.iter().enumerate() {
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                let folder = relative.strip_suffix(&name).unwrap_or("").trim_end_matches('/');
                let text = if folder.is_empty() { name.clone() } else { format!("{name}    {folder}") };
                if ui.add(egui::Button::selectable(index == state.selected, text)).clicked() {
                    chosen = Some((*path).clone());
                }
            }
        });
    let done = close || chosen.is_some();
    (chosen, done)
}
