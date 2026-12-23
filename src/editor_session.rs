// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::browser::Browser;
use crate::editor::Editor;

static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);

fn folder() -> Option<PathBuf> {
    crate::bookmarks::data_dir().map(|dir| dir.join("editor-backup"))
}

fn clean(field: &str) -> String {
    field.replace(['\t', '\n', '\r'], " ")
}

pub fn save(browser: &Browser) {
    save_with(browser, false);
}

pub fn append(browser: &Browser) {
    save_with(browser, true);
}

fn save_with(browser: &Browser, append: bool) {
    let Some(dir) = folder() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let mut lines = Vec::new();
    let mut kept = Vec::new();
    let mut index = 0;
    let prefix = if append { format!("w{}-", std::process::id()) } else { String::new() };
    if append {
        let earlier = std::fs::read_to_string(dir.join("session.tsv")).unwrap_or_default();
        for line in earlier.lines().filter(|line| !line.is_empty()) {
            if let Some(name) = line.split('\t').nth(1).filter(|name| !name.is_empty()) {
                kept.push(name.to_string());
            }
            lines.push(line.to_string());
        }
    }
    browser.with_editors(|editor| {
        if editor.is_label_only() {
            return;
        }
        index += 1;
        let backup = if editor.dirty || (editor.path.is_none() && !editor.view.lines.iter().all(|line| line.is_empty())) {
            let name = format!("{prefix}{index}.txt");
            let path = dir.join(&name);
            let temporary = dir.join(format!("{name}.tmp"));
            if std::fs::write(&temporary, editor.text()).is_ok() && std::fs::rename(&temporary, &path).is_ok() {
                kept.push(name.clone());
                name
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        if editor.path.is_none() && backup.is_empty() {
            return;
        }
        lines.push(format!(
            "{}\t{}\t{}\t{}\t{}",
            editor.path.as_ref().map(|path| clean(&path.display().to_string())).unwrap_or_default(),
            backup,
            editor.view.cursor.line,
            editor.view.cursor.col,
            clean(editor.language_name()),
        ));
    });
    if let Ok(read) = std::fs::read_dir(&dir) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !kept.contains(&name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let list = dir.join("session.tsv");
    let temporary = dir.join("session.tsv.part");
    if std::fs::write(&temporary, lines.join("\n")).is_ok() {
        let _ = std::fs::rename(&temporary, &list);
    }
}

pub fn maybe_save(browser: &Browser) {
    let stamp = browser.editor_stamp();
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let due = match *last {
        Some((when, previous)) => previous != stamp && when.elapsed() >= Duration::from_secs(20),
        None => true,
    };
    if due {
        *last = Some((Instant::now(), stamp));
        drop(last);
        save(browser);
    }
}

pub fn restore(browser: &Browser, skip: Option<&Path>) -> usize {
    let Some(dir) = folder() else {
        return 0;
    };
    let Ok(text) = std::fs::read_to_string(dir.join("session.tsv")) else {
        return 0;
    };
    let skip = skip.and_then(|path| std::fs::canonicalize(path).ok());
    let mut restored = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 5 {
            continue;
        }
        let path = (!fields[0].is_empty()).then(|| PathBuf::from(fields[0]));
        if let (Some(path), Some(skip)) = (&path, &skip) {
            if std::fs::canonicalize(path).ok().as_ref() == Some(skip) {
                continue;
            }
        }
        let backup = (!fields[1].is_empty()).then(|| std::fs::read_to_string(dir.join(fields[1])).ok()).flatten();
        let line_number = fields[2].parse().unwrap_or(0);
        let col = fields[3].parse().unwrap_or(0);
        let editor = match (&path, backup) {
            (Some(path), backup) if path.exists() => Editor::open(browser.next_id(), path).ok().map(|mut editor| {
                if let Some(text) = backup {
                    editor.restore_unsaved(&text);
                }
                editor
            }),
            (Some(path), Some(text)) => {
                let mut editor = Editor::empty(browser.next_id());
                editor.restore_unsaved(&text);
                editor.path = Some(path.clone());
                Some(editor)
            },
            (None, Some(text)) => {
                let mut editor = Editor::empty(browser.next_id());
                editor.restore_unsaved(&text);
                Some(editor)
            },
            _ => None,
        };
        if let Some(mut editor) = editor {
            if !fields[4].is_empty() && fields[4] != "Normal text" {
                editor.set_language(fields[4]);
            }
            editor.go_to(line_number, col, 0);
            browser.open_editor_background(editor);
            restored += 1;
        }
    }
    restored
}
