// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use egui::RichText;
use serde_json::{Value, json};

pub const HELPER: &str = r#"import json
import sys
import time

_protocol = sys.stdout
sys.stdout = sys.stderr


def _call(message, reply=False):
    _protocol.write(json.dumps(message) + "\n")
    _protocol.flush()
    if reply:
        line = sys.stdin.readline()
        if not line:
            raise SystemExit(0)
        return json.loads(line)
    return None


def _bytes(data):
    if isinstance(data, str):
        return data.encode("utf-8")
    return bytes(data)


def send(data):
    _call({"op": "send", "hex": _bytes(data).hex()})


def send_hex(text):
    send(bytes.fromhex(text))


def read(timeout=1.0, size=None, until=None):
    message = {"op": "read", "timeout": float(timeout)}
    if size is not None:
        message["size"] = int(size)
    if until is not None:
        message["until"] = _bytes(until).hex()
    return bytes.fromhex(_call(message, reply=True).get("hex", ""))


def read_line(timeout=1.0):
    return read(timeout, until=b"\n")


def read_text(timeout=1.0, until=None):
    return read(timeout, until=until).decode("utf-8", "replace")


def expect(text, timeout=5.0):
    data = read(timeout, until=text)
    return _bytes(text) in data


def sleep(seconds):
    _call({"op": "sleep", "seconds": float(seconds)}, reply=True)


def log(*parts):
    _call({"op": "log", "text": " ".join(str(part) for part in parts)})
"#;

pub const EXAMPLE: &str = r#"import mimir

mimir.log("Asking for the version")
mimir.send("ver\r\n")
answer = mimir.read_line(timeout=2)
mimir.log("Device said:", answer.decode(errors="replace").strip())
for number in range(3):
    mimir.send_hex("01 03 00 %02X 00 01" % number)
    mimir.sleep(0.5)
"#;

#[derive(Default)]
struct Shared {
    rx: VecDeque<u8>,
    stopped: bool,
}

pub struct Running {
    child: Child,
    shared: Arc<(Mutex<Shared>, Condvar)>,
    sends: mpsc::Receiver<Vec<u8>>,
    logs: mpsc::Receiver<String>,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared.0.lock() {
            shared.stopped = true;
        }
        self.shared.1.notify_all();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Script {
    pub path: String,
    pub running: Option<Running>,
    pub log: VecDeque<String>,
    python: Option<Result<String, String>>,
}

impl Default for Script {
    fn default() -> Self {
        Self { path: String::new(), running: None, log: VecDeque::new(), python: None }
    }
}

fn helper_dir() -> Result<PathBuf, String> {
    let base = crate::settings::config_dir().unwrap_or_else(std::env::temp_dir);
    let dir = base.join("python");
    std::fs::create_dir_all(&dir).map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    let path = dir.join("mimir.py");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(HELPER) {
        std::fs::write(&path, HELPER).map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    }
    Ok(dir)
}

fn find_python() -> Result<String, String> {
    match Command::new("python3").arg("--version").stdin(Stdio::null()).output() {
        Ok(output) if output.status.success() => Ok(String::from_utf8_lossy(&output.stdout).trim().to_string()),
        Ok(_) => Err("python3 did not start correctly.".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err("python3 was not found. Install Python 3 to run scripts.".into()),
        Err(error) => Err(format!("python3 could not be started: {error}")),
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).filter_map(|index| u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Script {
    fn push_log(&mut self, line: String) {
        self.log.push_back(line);
        while self.log.len() > 500 {
            self.log.pop_front();
        }
    }

    pub fn python(&mut self) -> &Result<String, String> {
        self.python.get_or_insert_with(find_python)
    }

    pub fn start(&mut self) {
        self.running = None;
        if let Err(error) = self.python().clone() {
            self.push_log(error);
            return;
        }
        let path = crate::remote::expand_home(self.path.trim());
        if !path.is_file() {
            self.push_log(format!("{} is not a file.", path.display()));
            return;
        }
        let helper = match helper_dir() {
            Ok(dir) => dir,
            Err(error) => {
                self.push_log(error);
                return;
            },
        };
        let mut command = Command::new("python3");
        command.arg("-u").arg(&path).env("PYTHONPATH", &helper).env("PYTHONIOENCODING", "utf-8").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(dir) = path.parent() {
            command.current_dir(dir);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                self.push_log(format!("Could not start python3: {error}"));
                return;
            },
        };
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            return;
        };
        let shared: Arc<(Mutex<Shared>, Condvar)> = Arc::new((Mutex::new(Shared::default()), Condvar::new()));
        let (send_tx, sends) = mpsc::channel();
        let (log_tx, logs) = mpsc::channel();
        let error_log = log_tx.clone();
        let _ = std::thread::Builder::new().name("mimir-script-err".into()).spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else {
                    break;
                };
                if error_log.send(line).is_err() {
                    break;
                }
                crate::remote::wake();
            }
        });
        let thread_shared = shared.clone();
        let _ = std::thread::Builder::new().name("mimir-script".into()).spawn(move || {
            let mut stdin = stdin;
            let shared = thread_shared;
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                let message: Value = match serde_json::from_str(&line) {
                    Ok(message) => message,
                    Err(_) => {
                        let _ = log_tx.send(line);
                        crate::remote::wake();
                        continue;
                    },
                };
                let op = message.get("op").and_then(Value::as_str).unwrap_or_default();
                match op {
                    "send" => {
                        let bytes = unhex(message.get("hex").and_then(Value::as_str).unwrap_or_default());
                        let _ = send_tx.send(bytes);
                        crate::remote::wake();
                    },
                    "log" => {
                        let _ = log_tx.send(message.get("text").and_then(Value::as_str).unwrap_or_default().to_string());
                        crate::remote::wake();
                    },
                    "sleep" => {
                        let seconds = message.get("seconds").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 86_400.0);
                        let until = Instant::now() + Duration::from_secs_f64(seconds);
                        let (lock, wake) = &*shared;
                        let mut state = match lock.lock() {
                            Ok(state) => state,
                            Err(_) => break,
                        };
                        while !state.stopped && Instant::now() < until {
                            state = match wake.wait_timeout(state, until.saturating_duration_since(Instant::now())) {
                                Ok((state, _)) => state,
                                Err(_) => return,
                            };
                        }
                        drop(state);
                        if writeln!(stdin, "{{}}").and_then(|_| stdin.flush()).is_err() {
                            break;
                        }
                    },
                    "read" => {
                        let timeout = message.get("timeout").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0, 86_400.0);
                        let size = message.get("size").and_then(Value::as_u64).map(|size| size as usize);
                        let until_bytes = message.get("until").and_then(Value::as_str).map(unhex).filter(|bytes| !bytes.is_empty());
                        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
                        let (lock, wake) = &*shared;
                        let mut state = match lock.lock() {
                            Ok(state) => state,
                            Err(_) => break,
                        };
                        let taken: Vec<u8> = loop {
                            let available: Vec<u8> = state.rx.iter().copied().collect();
                            if let Some(needle) = &until_bytes {
                                if let Some(at) = available.windows(needle.len()).position(|window| window == &needle[..]) {
                                    let end = at + needle.len();
                                    state.rx.drain(..end);
                                    break available[..end].to_vec();
                                }
                            } else if let Some(size) = size {
                                if available.len() >= size {
                                    state.rx.drain(..size);
                                    break available[..size].to_vec();
                                }
                            }
                            let now = Instant::now();
                            if state.stopped || now >= deadline {
                                let count = size.unwrap_or(available.len()).min(available.len());
                                state.rx.drain(..count);
                                break available[..count].to_vec();
                            }
                            state = match wake.wait_timeout(state, deadline - now) {
                                Ok((state, _)) => state,
                                Err(_) => return,
                            };
                        };
                        drop(state);
                        let reply = json!({ "hex": hex(&taken) });
                        if writeln!(stdin, "{reply}").and_then(|_| stdin.flush()).is_err() {
                            break;
                        }
                    },
                    _ => {
                        let _ = log_tx.send(format!("Unknown request from the script: {line}"));
                    },
                }
            }
            let _ = log_tx.send("The script finished.".into());
            crate::remote::wake();
        });
        self.push_log(format!("Started {}", path.display()));
        self.running = Some(Running { child, shared, sends, logs });
    }

    pub fn stop(&mut self) {
        if self.running.take().is_some() {
            self.push_log("Stopped.".into());
        }
    }

    pub fn receive(&mut self, bytes: &[u8]) {
        if let Some(running) = &self.running {
            if let Ok(mut shared) = running.shared.0.lock() {
                shared.rx.extend(bytes.iter().copied());
                while shared.rx.len() > 1 << 20 {
                    shared.rx.pop_front();
                }
            }
            running.shared.1.notify_all();
        }
    }

    pub fn take(&mut self) -> Vec<Vec<u8>> {
        let mut sends = Vec::new();
        let mut lines = Vec::new();
        let mut finished = false;
        if let Some(running) = self.running.as_mut() {
            while let Ok(bytes) = running.sends.try_recv() {
                sends.push(bytes);
            }
            while let Ok(line) = running.logs.try_recv() {
                lines.push(line);
            }
            if let Ok(Some(status)) = running.child.try_wait() {
                while let Ok(line) = running.logs.try_recv() {
                    lines.push(line);
                }
                if !status.success() {
                    lines.push(format!("python3 exited with {status}."));
                }
                finished = true;
            }
        }
        for line in lines {
            self.push_log(line);
        }
        if finished {
            self.running = None;
        }
        sends
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Run a Python 3 script against this connection. Scripts import mimir and use send, read, read_line, expect, sleep and log.").small().weak());
        let python = self.python().clone();
        match &python {
            Ok(version) => {
                ui.label(RichText::new(format!("Uses {version}.")).small().weak());
            },
            Err(error) => {
                ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
            },
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.path).hint_text("script.py").desired_width(ui.available_width() - 80.0));
            if ui.button("Browse...").clicked() {
                if let Some(path) = rfd::FileDialog::new().set_title("Choose a Python Script").add_filter("Python", &["py"]).pick_file() {
                    self.path = path.display().to_string();
                }
            }
        });
        ui.horizontal(|ui| {
            if self.running.is_some() {
                if ui.button("Stop").clicked() {
                    self.stop();
                }
                ui.spinner();
            } else if ui.add_enabled(python.is_ok() && !self.path.trim().is_empty(), egui::Button::new("Run")).clicked() {
                self.start();
            }
            if ui.button("Copy Example").on_hover_text("Copies a small example script").clicked() {
                ui.ctx().copy_text(EXAMPLE.to_string());
            }
            if ui.button("Copy Helper").on_hover_text("The mimir module that scripts import").clicked() {
                ui.ctx().copy_text(HELPER.to_string());
            }
            if ui.button("Clear").clicked() {
                self.log.clear();
            }
        });
        egui::ScrollArea::vertical().id_salt("mimir-script-log").max_height(240.0).stick_to_bottom(true).show(ui, |ui| {
            for line in &self.log {
                ui.label(RichText::new(line).monospace().small());
            }
        });
    }
}
