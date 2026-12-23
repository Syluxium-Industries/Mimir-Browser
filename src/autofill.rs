// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::extensions::Caller;

pub const SCRIPT: &str = include_str!("autofill.js");

struct Frame {
    tab: Option<String>,
    origin: String,
    queue: Vec<Value>,
    notify: Arc<Notify>,
    seen: Instant,
}

#[derive(Clone)]
pub struct Dropdown {
    pub token: String,
    pub tab: Option<String>,
    pub origin: String,
    pub rect: (f32, f32, f32, f32),
    pub top: bool,
    pub dpr: f32,
    pub logins: Vec<(u64, String)>,
}

#[derive(Clone)]
pub struct SavePrompt {
    pub id: u64,
    pub origin: String,
    pub username: String,
    pub update: bool,
    password: String,
    existing: Option<u64>,
}

#[derive(Default)]
struct State {
    frames: HashMap<String, Frame>,
    dropdown: Option<Dropdown>,
    prompts: Vec<SavePrompt>,
    next: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<T>(work: impl FnOnce(&mut State) -> T) -> T {
    let mut slot = STATE.lock().unwrap();
    work(slot.get_or_insert_with(State::default))
}

fn token() -> String {
    format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>())
}

pub fn site_label(origin: &str) -> String {
    url::Url::parse(origin).ok().and_then(|url| url.host_str().map(|host| host.trim_start_matches("www.").to_string())).unwrap_or_else(|| origin.to_string())
}

fn expire(state: &mut State) {
    let now = Instant::now();
    state.frames.retain(|_, frame| now.duration_since(frame.seen) < Duration::from_secs(90));
}

pub async fn call(method: &str, args: &Value, caller: &Caller) -> Value {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    match method {
        "autofill.hello" => {
            if crate::instance::private() {
                return json!({ "ok": false });
            }
            let Some(origin) = caller.origin.clone().filter(|origin| origin.starts_with("http://") || origin.starts_with("https://")) else {
                return json!({ "ok": false });
            };
            let token = token();
            with(|state| {
                expire(state);
                if state.frames.len() < 4096 {
                    state.frames.insert(token.clone(), Frame { tab: caller.tab.clone(), origin, queue: Vec::new(), notify: Arc::new(Notify::new()), seen: Instant::now() });
                }
            });
            json!({ "ok": true, "token": token })
        },
        "autofill.focus" => {
            let token = text("token");
            let Some((tab, origin)) = with(|state| state.frames.get_mut(&token).map(|frame| {
                frame.seen = Instant::now();
                (frame.tab.clone(), frame.origin.clone())
            })) else {
                return json!({});
            };
            let lookup = origin.clone();
            let logins = tokio::task::spawn_blocking(move || crate::passwords::logins_for(&lookup)).await.unwrap_or_default();
            let rect = args.get("rect").cloned().unwrap_or(Value::Null);
            let number = |key: &str| rect.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
            with(|state| {
                state.dropdown = (!logins.is_empty()).then(|| Dropdown {
                    token: token.clone(),
                    tab,
                    origin,
                    rect: (number("x"), number("y"), number("w"), number("h")),
                    top: args.get("top").and_then(Value::as_bool).unwrap_or(true),
                    dpr: args.get("dpr").and_then(Value::as_f64).unwrap_or(1.0) as f32,
                    logins,
                });
            });
            crate::extensions::wake();
            json!({})
        },
        "autofill.blur" => {
            let token = text("token");
            with(|state| {
                if state.dropdown.as_ref().is_some_and(|dropdown| dropdown.token == token) {
                    state.dropdown = None;
                }
            });
            crate::extensions::wake();
            json!({})
        },
        "autofill.submitted" => {
            let token = text("token");
            let username = text("username");
            let password = args.get("password").and_then(Value::as_str).unwrap_or_default().to_string();
            if password.is_empty() || password.len() > 4096 {
                return json!({});
            }
            let Some(origin) = with(|state| state.frames.get(&token).map(|frame| frame.origin.clone())) else {
                return json!({});
            };
            let (check_origin, check_user, check_password) = (origin.clone(), username.clone(), password.clone());
            let known = tokio::task::spawn_blocking(move || {
                if crate::passwords::never_save(&check_origin) {
                    return None;
                }
                Some(crate::passwords::compare(&check_origin, &check_user, &check_password))
            })
            .await
            .ok()
            .flatten();
            let existing = match known {
                None | Some(crate::passwords::Known::Same) => return json!({}),
                Some(crate::passwords::Known::Changed(id)) => Some(id),
                Some(crate::passwords::Known::New) => None,
            };
            with(|state| {
                state.next += 1;
                let id = state.next;
                state.prompts.retain(|prompt| prompt.origin != origin);
                state.prompts.push(SavePrompt { id, origin, username, update: existing.is_some(), password, existing });
            });
            crate::extensions::wake();
            json!({})
        },
        "autofill.wait" => {
            let token = text("token");
            let notify = with(|state| {
                let frame = state.frames.get_mut(&token)?;
                frame.seen = Instant::now();
                Some(frame.notify.clone())
            });
            let Some(notify) = notify else {
                return json!({ "gone": true });
            };
            let ready = with(|state| state.frames.get_mut(&token).map(|frame| std::mem::take(&mut frame.queue)).unwrap_or_default());
            if !ready.is_empty() {
                return json!({ "r": ready });
            }
            let _ = tokio::time::timeout(Duration::from_secs(20), notify.notified()).await;
            match with(|state| state.frames.get_mut(&token).map(|frame| std::mem::take(&mut frame.queue))) {
                Some(events) => json!({ "r": events }),
                None => json!({ "gone": true }),
            }
        },
        _ => json!({}),
    }
}

pub fn dropdown() -> Option<Dropdown> {
    with(|state| state.dropdown.clone())
}

pub fn dismiss() {
    with(|state| state.dropdown = None);
}

pub fn dismiss_tab(tab: &str) {
    with(|state| {
        if state.dropdown.as_ref().is_some_and(|dropdown| dropdown.tab.as_deref() == Some(tab)) {
            state.dropdown = None;
        }
    });
}

fn send_fill(targets: Vec<String>, username: String, password: String) {
    with(|state| {
        for token in targets {
            if let Some(frame) = state.frames.get_mut(&token) {
                frame.queue.push(json!({ "t": "fill", "username": username, "password": password }));
                frame.notify.notify_one();
            }
        }
    });
}

fn fill_after_unlock(origin: String, id: u64, targets: Vec<String>) {
    crate::passwords::unlock_for_filling(move |ok| {
        if !ok {
            return;
        }
        if let Some((username, password)) = crate::passwords::secret_for(id, &origin) {
            send_fill(targets, username, password);
        }
    });
}

pub fn pick(token: &str, id: u64) {
    let origin = with(|state| {
        state.dropdown = None;
        state.frames.get(token).map(|frame| frame.origin.clone())
    });
    if let Some(origin) = origin {
        fill_after_unlock(origin, id, vec![token.to_string()]);
    }
}

pub fn pick_for_tab(tab: &str, origin: &str, id: u64) {
    let targets: Vec<String> = with(|state| state.frames.iter().filter(|(_, frame)| frame.tab.as_deref() == Some(tab) && frame.origin == origin).map(|(token, _)| token.clone()).collect());
    if !targets.is_empty() {
        fill_after_unlock(origin.to_string(), id, targets);
    }
}

pub fn save_prompt() -> Option<SavePrompt> {
    with(|state| state.prompts.first().cloned())
}

pub enum Answer {
    Save,
    Never,
    NotNow,
}

pub fn answer(id: u64, answer: Answer) -> Result<(), String> {
    let Some(prompt) = with(|state| {
        let index = state.prompts.iter().position(|prompt| prompt.id == id)?;
        Some(state.prompts.remove(index))
    }) else {
        return Ok(());
    };
    match answer {
        Answer::Save => crate::passwords::store_from_page(&prompt.origin, &prompt.username, &prompt.password, prompt.existing),
        Answer::Never => {
            crate::passwords::add_never(&prompt.origin);
            Ok(())
        },
        Answer::NotNow => Ok(()),
    }
}
