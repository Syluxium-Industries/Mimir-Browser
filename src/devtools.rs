// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use egui::{Button, RichText};
use servo::{JSValue, WebView};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Elements,
    Console,
    Network,
    Storage,
    Sources,
}

struct Node {
    tag: String,
    attributes: Vec<(String, String)>,
    text: String,
    children: Vec<Node>,
    path: Vec<usize>,
}

enum Edit {
    SetAttribute(String, String),
    RemoveAttribute(String),
    SetStyle(String, String),
    RemoveStyle(String),
}

#[derive(Clone)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub kind: String,
    pub headers: Vec<(String, String)>,
    pub main_frame: bool,
}

#[derive(Clone)]
struct Response {
    status: String,
    headers: Vec<(String, String)>,
    body: String,
    source: String,
}

static LOCATION: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"((?:https?|file)://\S+?):(\d+):(\d+)").expect("location pattern"));

#[derive(Clone)]
pub struct LogLine {
    pub level: String,
    pub text: String,
}

#[derive(Default)]
struct Storage {
    cookies: Vec<(String, String)>,
    local: Vec<(String, String)>,
    session: Vec<(String, String)>,
}

#[derive(Default)]
struct Sources {
    scripts: Vec<(String, String)>,
    styles: Vec<String>,
    inline_styles: Vec<String>,
}

#[derive(Default)]
struct Shared {
    dom: Option<Node>,
    expanded: HashSet<Vec<usize>>,
    selected: Option<Vec<usize>>,
    styles: Vec<(String, String)>,
    rect: Option<[f64; 4]>,
    selected_attributes: Vec<(String, String)>,
    network: Vec<(String, String, f64, f64, u64)>,
    storage: Option<Storage>,
    sources: Option<Sources>,
    log: Vec<LogLine>,
    error: Option<String>,
    picked: Option<Vec<usize>>,
    inline_styles: Vec<(String, String)>,
    responses: std::collections::HashMap<String, Response>,
    loading: HashSet<String>,
}

pub struct DevTools {
    pub webview: WebView,
    shared: Rc<RefCell<Shared>>,
    tab: Tab,
    input: String,
    history: Vec<String>,
    style_filter: String,
    picking: bool,
    polled: Instant,
    seen: usize,
    fetched: Arc<Mutex<Vec<(String, String, Option<(usize, usize)>)>>>,
    fetched_responses: Arc<Mutex<Vec<(String, Response)>>>,
    pub open_requests: Vec<(String, String, &'static str, Option<(usize, usize)>)>,
    loaded: bool,
    new_attribute: String,
    new_style: String,
    focus_style: bool,
    net_filter: String,
    net_selected: Option<usize>,
    net_polled: Instant,
}

fn quote(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

fn path_js(path: &[usize]) -> String {
    format!("[{}]", path.iter().map(|index| index.to_string()).collect::<Vec<_>>().join(","))
}

const FIND: &str = "const __find = (p) => { let el = document.documentElement; for (const i of p) { if (!el) return null; el = Array.from(el.children).filter((c) => c.id !== '__mimir_highlight')[i]; } return el; };";

const DOM_SCRIPT: &str = r#"(() => {
  let count = 0;
  const walk = (el) => {
    count++;
    const node = { t: el.nodeName.toLowerCase(), a: [], c: [] };
    if (el.attributes) for (const attribute of el.attributes) node.a.push([attribute.name, String(attribute.value).slice(0, 300)]);
    if (count > 5000) { node.c.push({ t: '#more', x: 'more elements not shown' }); return node; }
    for (const child of el.childNodes) {
      if (child.nodeType === 1) { if (child.id !== '__mimir_highlight') node.c.push(walk(child)); }
      else if (child.nodeType === 3) { const text = child.textContent.trim(); if (text) node.c.push({ t: '#text', x: text.slice(0, 300) }); }
      else if (child.nodeType === 8) { node.c.push({ t: '#comment', x: child.textContent.trim().slice(0, 200) }); }
    }
    return node;
  };
  return JSON.stringify(walk(document.documentElement));
})()"#;

const HIGHLIGHT_OFF: &str = "(() => { const box = document.getElementById('__mimir_highlight'); if (box) box.remove(); return ''; })()";

const PICK_SCRIPT: &str = r#"(() => {
  if (window.__mimirPicking) return '';
  window.__mimirPicking = true;
  window.__mimirPicked = '';
  const pathOf = (el) => { const path = []; while (el && el !== document.documentElement && el.parentElement) { path.unshift(Array.from(el.parentElement.children).filter((c) => c.id !== '__mimir_highlight').indexOf(el)); el = el.parentElement; } return JSON.stringify(path); };
  const show = (el) => { let box = document.getElementById('__mimir_highlight'); if (!box) { box = document.createElement('div'); box.id = '__mimir_highlight'; box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;outline:2px solid #3b82f6;background:rgba(59,130,246,0.18)'; document.documentElement.appendChild(box); } const r = el.getBoundingClientRect(); box.style.left = r.left + 'px'; box.style.top = r.top + 'px'; box.style.width = r.width + 'px'; box.style.height = r.height + 'px'; };
  const move = (event) => { if (event.target && event.target.id !== '__mimir_highlight') show(event.target); };
  const click = (event) => { event.preventDefault(); event.stopPropagation(); window.__mimirPicked = pathOf(event.target); window.__mimirPicking = false; document.removeEventListener('mousemove', move, true); document.removeEventListener('click', click, true); };
  document.addEventListener('mousemove', move, true);
  document.addEventListener('click', click, true);
  return '';
})()"#;

const NETWORK_SCRIPT: &str = r#"(() => {
  const rows = [];
  try {
    for (const entry of performance.getEntriesByType('navigation')) rows.push([entry.name, 'document', entry.startTime || 0, entry.duration || 0, entry.transferSize || entry.encodedBodySize || 0]);
    for (const entry of performance.getEntriesByType('resource')) rows.push([entry.name, entry.initiatorType || 'other', entry.startTime || 0, entry.duration || 0, entry.transferSize || entry.encodedBodySize || 0]);
  } catch (error) {}
  return JSON.stringify(rows);
})()"#;

const STORAGE_SCRIPT: &str = r#"(() => {
  const read = (store) => { const out = []; try { for (let i = 0; i < store.length; i++) { const key = store.key(i); out.push([key, String(store.getItem(key)).slice(0, 2000)]); } } catch (error) {} return out; };
  let cookies = [];
  try { cookies = document.cookie ? document.cookie.split(';').map((part) => { const at = part.indexOf('='); return at < 0 ? [part.trim(), ''] : [part.slice(0, at).trim(), part.slice(at + 1).trim()]; }) : []; } catch (error) {}
  let local = [], session = [];
  try { local = read(window.localStorage); } catch (error) {}
  try { session = read(window.sessionStorage); } catch (error) {}
  return JSON.stringify({ cookies, local, session });
})()"#;

const SOURCES_SCRIPT: &str = r#"(() => JSON.stringify({
  scripts: Array.from(document.scripts).map((script) => [script.src || '', script.src ? '' : script.textContent.slice(0, 500000)]),
  styles: Array.from(document.querySelectorAll('link[rel~=stylesheet]')).map((link) => link.href),
  inline: Array.from(document.querySelectorAll('style')).map((style) => style.textContent.slice(0, 500000))
}))()"#;

fn parse_node(value: &serde_json::Value, path: Vec<usize>) -> Node {
    let tag = value.get("t").and_then(|tag| tag.as_str()).unwrap_or("").to_string();
    let text = value.get("x").and_then(|text| text.as_str()).unwrap_or("").to_string();
    let attributes = value
        .get("a")
        .and_then(|list| list.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|pair| {
                    let pair = pair.as_array()?;
                    Some((pair.first()?.as_str()?.to_string(), pair.get(1)?.as_str()?.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut element_index = 0;
    let children = value
        .get("c")
        .and_then(|list| list.as_array())
        .map(|list| {
            list.iter()
                .map(|child| {
                    let is_element = child.get("t").and_then(|tag| tag.as_str()).is_some_and(|tag| !tag.starts_with('#'));
                    let mut child_path = path.clone();
                    if is_element {
                        child_path.push(element_index);
                        element_index += 1;
                    } else {
                        child_path.push(usize::MAX);
                    }
                    parse_node(child, child_path)
                })
                .collect()
        })
        .unwrap_or_default();
    Node { tag, attributes, text, children, path }
}

fn describe(value: &JSValue, depth: usize) -> String {
    match value {
        JSValue::Undefined => "undefined".into(),
        JSValue::Null => "null".into(),
        JSValue::Boolean(value) => value.to_string(),
        JSValue::Number(value) => {
            if value.fract() == 0.0 && value.abs() < 1e15 {
                format!("{}", *value as i64)
            } else {
                value.to_string()
            }
        },
        JSValue::String(text) => if depth == 0 { text.clone() } else { quote(text) },
        JSValue::Element(_) => "[element]".into(),
        JSValue::ShadowRoot(_) => "[shadow root]".into(),
        JSValue::Frame(_) => "[frame]".into(),
        JSValue::Window(_) => "[window]".into(),
        JSValue::Array(items) => {
            if depth > 2 {
                return format!("[{} items]", items.len());
            }
            let shown: Vec<String> = items.iter().take(50).map(|item| describe(item, depth + 1)).collect();
            let more = if items.len() > 50 { format!(", … {} more", items.len() - 50) } else { String::new() };
            format!("[{}{more}]", shown.join(", "))
        },
        JSValue::Object(map) => {
            if depth > 2 {
                return "{…}".into();
            }
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let shown: Vec<String> = keys.iter().take(40).map(|key| format!("{key}: {}", describe(&map[*key], depth + 1))).collect();
            format!("{{{}}}", shown.join(", "))
        },
    }
}

impl DevTools {
    pub fn new(webview: WebView) -> Self {
        Self {
            webview,
            shared: Rc::new(RefCell::new(Shared::default())),
            tab: Tab::Elements,
            input: String::new(),
            history: Vec::new(),
            style_filter: String::new(),
            picking: false,
            polled: Instant::now(),
            seen: 0,
            fetched: Arc::new(Mutex::new(Vec::new())),
            fetched_responses: Arc::new(Mutex::new(Vec::new())),
            open_requests: Vec::new(),
            loaded: false,
            new_attribute: String::new(),
            new_style: String::new(),
            focus_style: false,
            net_filter: String::new(),
            net_selected: None,
            net_polled: Instant::now(),
        }
    }

    pub fn label(&self) -> String {
        let title = self.webview.page_title().filter(|title| !title.trim().is_empty());
        let page = title.or_else(|| self.webview.url().map(|url| url.to_string())).unwrap_or_default();
        format!("Developer Tools: {page}")
    }

    fn run(&self, script: String, done: impl FnOnce(&mut Shared, Result<JSValue, String>) + 'static) {
        let shared = Rc::downgrade(&self.shared);
        self.webview.evaluate_javascript(script, move |result| {
            if let Some(shared) = shared.upgrade() {
                let result = result.map_err(|error| format!("{error:?}"));
                done(&mut shared.borrow_mut(), result);
            }
        });
    }

    fn refresh_dom(&self) {
        self.run(DOM_SCRIPT.into(), |shared, result| match result {
            Ok(JSValue::String(text)) => match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(value) => {
                    let root = parse_node(&value, Vec::new());
                    if shared.expanded.is_empty() {
                        shared.expanded.insert(Vec::new());
                        for (index, _) in root.children.iter().enumerate().filter(|(_, child)| child.tag == "body") {
                            shared.expanded.insert(vec![index]);
                        }
                    }
                    shared.dom = Some(root);
                    shared.error = None;
                },
                Err(error) => shared.error = Some(format!("Could not read the page: {error}")),
            },
            Ok(_) => shared.error = Some("The page did not answer".into()),
            Err(error) => shared.error = Some(format!("Could not read the page: {error}")),
        });
    }

    fn select(&self, path: Vec<usize>) {
        {
            let mut shared = self.shared.borrow_mut();
            shared.selected = Some(path.clone());
            let mut prefix = Vec::new();
            for index in &path {
                shared.expanded.insert(prefix.clone());
                prefix.push(*index);
            }
            shared.styles.clear();
            shared.rect = None;
        }
        let script = format!(
            r#"(() => {{ {FIND} const el = __find({path}); if (!el) return ''; el.scrollIntoView({{block: 'nearest'}});
  let box = document.getElementById('__mimir_highlight'); if (!box) {{ box = document.createElement('div'); box.id = '__mimir_highlight'; box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;outline:2px solid #3b82f6;background:rgba(59,130,246,0.18)'; document.documentElement.appendChild(box); }}
  const r = el.getBoundingClientRect(); box.style.left = r.left + 'px'; box.style.top = r.top + 'px'; box.style.width = r.width + 'px'; box.style.height = r.height + 'px';
  const styles = []; try {{ const cs = getComputedStyle(el); for (let i = 0; i < cs.length; i++) {{ const name = cs[i]; styles.push([name, cs.getPropertyValue(name)]); }} }} catch (error) {{}}
  const attributes = []; for (const a of el.attributes) attributes.push([a.name, a.value]);
  const inline = []; for (let i = 0; i < el.style.length; i++) {{ const name = el.style[i]; inline.push([name, el.style.getPropertyValue(name) + (el.style.getPropertyPriority(name) ? ' !important' : '')]); }}
  return JSON.stringify({{ rect: [r.left, r.top, r.width, r.height], styles, attributes, inline }}); }})()"#,
            path = path_js(&path)
        );
        self.run(script, |shared, result| {
            if let Ok(JSValue::String(text)) = result {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    let pairs = |key: &str| -> Vec<(String, String)> {
                        value
                            .get(key)
                            .and_then(|list| list.as_array())
                            .map(|list| {
                                list.iter()
                                    .filter_map(|pair| {
                                        let pair = pair.as_array()?;
                                        Some((pair.first()?.as_str()?.to_string(), pair.get(1)?.as_str()?.to_string()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                    let mut styles = pairs("styles");
                    styles.sort();
                    shared.styles = styles;
                    shared.selected_attributes = pairs("attributes");
                    shared.inline_styles = pairs("inline");
                    shared.rect = value.get("rect").and_then(|rect| rect.as_array()).and_then(|rect| {
                        Some([rect.first()?.as_f64()?, rect.get(1)?.as_f64()?, rect.get(2)?.as_f64()?, rect.get(3)?.as_f64()?])
                    });
                }
            }
        });
    }

    fn refresh_network(&self) {
        self.run(NET_HOOK.into(), |_, _| {});
        self.run("JSON.stringify((window.__mimirNet || []).splice(0))".into(), |shared, result| {
            if let Ok(JSValue::String(text)) = result {
                if let Ok(serde_json::Value::Array(entries)) = serde_json::from_str::<serde_json::Value>(&text) {
                    for entry in entries {
                        let Some(url) = entry.get("url").and_then(|url| url.as_str()) else {
                            continue;
                        };
                        let headers = entry
                            .get("headers")
                            .and_then(|list| list.as_array())
                            .map(|list| {
                                list.iter()
                                    .filter_map(|pair| {
                                        let pair = pair.as_array()?;
                                        Some((pair.first()?.as_str()?.to_string(), pair.get(1)?.as_str().unwrap_or("").to_string()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        shared.responses.insert(
                            url.to_string(),
                            Response {
                                status: entry.get("status").and_then(|status| status.as_str()).unwrap_or("").to_string(),
                                headers,
                                body: entry.get("body").and_then(|body| body.as_str()).unwrap_or("").to_string(),
                                source: "Recorded as the page received it".into(),
                            },
                        );
                    }
                }
            }
        });
        self.run(NETWORK_SCRIPT.into(), |shared, result| {
            if let Ok(JSValue::String(text)) = result {
                if let Ok(serde_json::Value::Array(rows)) = serde_json::from_str::<serde_json::Value>(&text) {
                    shared.network = rows
                        .iter()
                        .filter_map(|row| {
                            let row = row.as_array()?;
                            Some((
                                row.first()?.as_str()?.to_string(),
                                row.get(1)?.as_str()?.to_string(),
                                row.get(2)?.as_f64()?,
                                row.get(3)?.as_f64()?,
                                row.get(4)?.as_f64()? as u64,
                            ))
                        })
                        .collect();
                }
            }
        });
    }

    fn refresh_storage(&self) {
        self.run(STORAGE_SCRIPT.into(), |shared, result| {
            if let Ok(JSValue::String(text)) = result {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    let pairs = |key: &str| -> Vec<(String, String)> {
                        value
                            .get(key)
                            .and_then(|list| list.as_array())
                            .map(|list| {
                                list.iter()
                                    .filter_map(|pair| {
                                        let pair = pair.as_array()?;
                                        Some((pair.first()?.as_str()?.to_string(), pair.get(1)?.as_str().unwrap_or("").to_string()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                    shared.storage = Some(Storage { cookies: pairs("cookies"), local: pairs("local"), session: pairs("session") });
                }
            }
        });
    }

    fn refresh_sources(&self) {
        self.run(SOURCES_SCRIPT.into(), |shared, result| {
            if let Ok(JSValue::String(text)) = result {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    let scripts = value
                        .get("scripts")
                        .and_then(|list| list.as_array())
                        .map(|list| {
                            list.iter()
                                .filter_map(|pair| {
                                    let pair = pair.as_array()?;
                                    Some((pair.first()?.as_str()?.to_string(), pair.get(1)?.as_str().unwrap_or("").to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let strings = |key: &str| -> Vec<String> {
                        value.get(key).and_then(|list| list.as_array()).map(|list| list.iter().filter_map(|item| item.as_str().map(str::to_string)).collect()).unwrap_or_default()
                    };
                    shared.sources = Some(Sources { scripts, styles: strings("styles"), inline_styles: strings("inline") });
                }
            }
        });
    }

    fn refresh(&self) {
        match self.tab {
            Tab::Elements => self.refresh_dom(),
            Tab::Network => self.refresh_network(),
            Tab::Storage => self.refresh_storage(),
            Tab::Sources => self.refresh_sources(),
            Tab::Console => {},
        }
    }

    fn evaluate(&mut self) {
        let code = self.input.trim().to_string();
        if code.is_empty() {
            return;
        }
        self.history.push(code.clone());
        self.shared.borrow_mut().log.push(LogLine { level: "input".into(), text: code.clone() });
        self.input.clear();
        self.run(code, |shared, result| {
            let line = match result {
                Ok(value) => LogLine { level: "result".into(), text: describe(&value, 0) },
                Err(error) => LogLine { level: "error".into(), text: error },
            };
            shared.log.push(line);
        });
    }

    fn fetch_source(&self, url: String, at: Option<(usize, usize)>) {
        let fetched = self.fetched.clone();
        let _ = std::thread::Builder::new().name("mimir-devtools-fetch".into()).spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().into();
            let text = match agent.get(&url).call() {
                Ok(mut response) => response.body_mut().with_config().limit(32 * 1024 * 1024).read_to_string().unwrap_or_else(|error| format!("Could not read it: {error}")),
                Err(error) => format!("Could not load {url}: {error}"),
            };
            if let Ok(mut fetched) = fetched.lock() {
                fetched.push((url, text, at));
            }
        });
    }

    pub fn close(&self) {
        self.webview.evaluate_javascript(HIGHLIGHT_OFF.to_string(), |_| {});
    }

    pub fn show(&mut self, ui: &mut egui::Ui, console: &[LogLine], requests: &[Request]) {
        if !self.loaded {
            self.loaded = true;
            self.refresh_dom();
            self.run(NET_HOOK.into(), |_, _| {});
        }
        if let Ok(mut fetched) = self.fetched_responses.lock() {
            let mut shared = self.shared.borrow_mut();
            for (url, response) in fetched.drain(..) {
                shared.loading.remove(&url);
                shared.responses.insert(url, response);
            }
        }
        if !self.shared.borrow().loading.is_empty() {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        if console.len() > self.seen {
            let fresh: Vec<LogLine> = console[self.seen..].to_vec();
            self.seen = console.len();
            self.shared.borrow_mut().log.extend(fresh);
        } else if console.len() < self.seen {
            self.seen = console.len();
        }
        if let Ok(mut fetched) = self.fetched.lock() {
            for (url, text, at) in fetched.drain(..) {
                let (name, kind) = source_name(&url);
                self.open_requests.push((name, text, kind, at));
            }
        }
        if self.picking && self.polled.elapsed() >= Duration::from_millis(250) {
            self.polled = Instant::now();
            self.run("String(window.__mimirPicked || '')".into(), |shared, result| {
                if let Ok(JSValue::String(text)) = result {
                    if let Ok(path) = serde_json::from_str::<Vec<usize>>(&text) {
                        shared.picked = Some(path);
                    }
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let picked = self.shared.borrow_mut().picked.take();
        if let Some(path) = picked {
            self.picking = false;
            self.run("(() => { window.__mimirPicked = ''; return ''; })()".into(), |_, _| {});
            self.tab = Tab::Elements;
            self.select(path);
            self.refresh_dom();
        }
        let pal = crate::toolstyle::pal(ui);
        crate::toolstyle::apply(ui, &pal);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (tab, name) in [(Tab::Elements, "Elements"), (Tab::Console, "Console"), (Tab::Network, "Network"), (Tab::Storage, "Storage"), (Tab::Sources, "Sources")] {
                let count = if tab == Tab::Console {
                    let errors = self.shared.borrow().log.iter().filter(|line| line.level == "error").count();
                    if errors > 0 { format!("{name} ({errors})") } else { name.to_string() }
                } else {
                    name.to_string()
                };
                if ui.selectable_label(self.tab == tab, count).clicked() && self.tab != tab {
                    self.tab = tab;
                    self.refresh();
                }
            }
            ui.separator();
            if ui.button(if self.picking { "Click an Element on the Page..." } else { "Pick an Element" }).clicked() {
                self.picking = !self.picking;
                if self.picking {
                    self.run(PICK_SCRIPT.into(), |_, _| {});
                }
            }
            if ui.button("Refresh").clicked() {
                self.refresh();
            }
            if let Some(error) = self.shared.borrow().error.clone() {
                ui.label(RichText::new(error).small().color(pal.danger));
            }
        });
        ui.add_space(2.0);
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, pal.stroke));
        ui.add_space(4.0);
        match self.tab {
            Tab::Elements => self.elements(ui),
            Tab::Console => self.console(ui),
            Tab::Network => self.network(ui, requests),
            Tab::Storage => self.storage(ui),
            Tab::Sources => self.sources(ui),
        }
    }

    fn elements(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        let mut toggled = None;
        let mut edits: Vec<Edit> = Vec::new();
        let mut selected_path: Option<Vec<usize>> = None;
        let width = ui.available_width();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width((width * 0.58).max(200.0));
                egui::ScrollArea::both().id_salt("mimir-devtools-tree").auto_shrink([false, false]).show(ui, |ui| {
                    let shared = self.shared.borrow();
                    match &shared.dom {
                        Some(root) => {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            draw_node(ui, root, 0, &shared.expanded, shared.selected.as_ref(), &mut chosen, &mut toggled);
                        },
                        None => {
                            ui.label("Reading the page...");
                        },
                    }
                });
            });
            ui.separator();
            ui.vertical(|ui| {
                egui::ScrollArea::vertical().id_salt("mimir-devtools-styles").auto_shrink([false, false]).show(ui, |ui| {
                    let mut shared = self.shared.borrow_mut();
                    let Some(path) = shared.selected.clone() else {
                        ui.label(RichText::new("Select an element in the tree, or use Pick an Element.").weak());
                        return;
                    };
                    if let Some([x, y, w, h]) = shared.rect {
                        ui.label(RichText::new("Box").strong());
                        ui.label(RichText::new(format!("{w:.0} × {h:.0} at {x:.0}, {y:.0}")).monospace());
                        ui.add_space(6.0);
                    }
                    let field_width = (ui.available_width() - 190.0).clamp(140.0, 460.0);
                    ui.label(RichText::new("Attributes").strong());
                    egui::Grid::new("mimir-devtools-attributes").num_columns(3).spacing([8.0, 2.0]).show(ui, |ui| {
                        for (name, value) in shared.selected_attributes.iter_mut() {
                            ui.label(RichText::new(name.as_str()).monospace().size(12.0).color(ui.visuals().hyperlink_color));
                            let field = ui.add_sized([field_width, 20.0], egui::TextEdit::singleline(value).font(egui::TextStyle::Monospace));
                            if field.lost_focus() && field.changed() || field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                                edits.push(Edit::SetAttribute(name.clone(), value.clone()));
                            }
                            if ui.small_button("Remove").clicked() {
                                edits.push(Edit::RemoveAttribute(name.clone()));
                            }
                            ui.end_row();
                        }
                    });
                    ui.horizontal(|ui| {
                        let field = ui.add(egui::TextEdit::singleline(&mut self.new_attribute).font(egui::TextStyle::Monospace).hint_text("new attribute: name=value").desired_width(230.0));
                        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        if (entered || ui.small_button("Add").clicked()) && !self.new_attribute.trim().is_empty() {
                            let text = std::mem::take(&mut self.new_attribute);
                            let (name, value) = text.split_once('=').unwrap_or((text.as_str(), ""));
                            edits.push(Edit::SetAttribute(name.trim().to_string(), value.trim().trim_matches('"').to_string()));
                        }
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new("Inline styles").strong());
                    if shared.inline_styles.is_empty() {
                        ui.label(RichText::new("None. Add a property below, or click a computed style to change it.").small().weak());
                    }
                    egui::Grid::new("mimir-devtools-inline").num_columns(3).spacing([8.0, 2.0]).show(ui, |ui| {
                        for (name, value) in shared.inline_styles.iter_mut() {
                            ui.label(RichText::new(name.as_str()).monospace().size(12.0).color(ui.visuals().hyperlink_color));
                            let field = ui.add_sized([field_width, 20.0], egui::TextEdit::singleline(value).font(egui::TextStyle::Monospace));
                            if field.lost_focus() && field.changed() || field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                                edits.push(Edit::SetStyle(name.clone(), value.clone()));
                            }
                            if ui.small_button("Remove").clicked() {
                                edits.push(Edit::RemoveStyle(name.clone()));
                            }
                            ui.end_row();
                        }
                    });
                    ui.horizontal(|ui| {
                        let field = ui.add(egui::TextEdit::singleline(&mut self.new_style).font(egui::TextStyle::Monospace).hint_text("new property: name: value").desired_width(230.0));
                        if self.focus_style {
                            field.request_focus();
                            self.focus_style = false;
                        }
                        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        if (entered || ui.small_button("Add").clicked()) && !self.new_style.trim().is_empty() {
                            let text = std::mem::take(&mut self.new_style);
                            let (name, value) = text.split_once(':').unwrap_or((text.as_str(), ""));
                            edits.push(Edit::SetStyle(name.trim().to_string(), value.trim().trim_end_matches(';').to_string()));
                        }
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new("Computed styles").strong());
                    ui.add(egui::TextEdit::singleline(&mut self.style_filter).hint_text("Filter, for example color or margin").desired_width(f32::INFINITY));
                    let filter = self.style_filter.to_lowercase();
                    egui::Grid::new("mimir-devtools-style-grid").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                        for (name, value) in shared.styles.iter().filter(|(name, value)| filter.is_empty() || name.contains(&filter) || value.to_lowercase().contains(&filter)) {
                            let label = ui.add(Button::new(RichText::new(name).monospace().size(12.0).color(ui.visuals().hyperlink_color)).frame_when_inactive(false)).on_hover_text("Change this property");
                            if label.clicked() {
                                self.new_style = format!("{name}: {value}");
                                self.focus_style = true;
                            }
                            ui.label(RichText::new(value).monospace().size(12.0));
                            ui.end_row();
                        }
                    });
                    selected_path = Some(path);
                });
            });
        });
        if let Some(path) = toggled {
            let mut shared = self.shared.borrow_mut();
            if !shared.expanded.remove(&path) {
                shared.expanded.insert(path);
            }
        }
        if let (Some(path), false) = (selected_path, edits.is_empty()) {
            for change in edits {
                let body = match change {
                    Edit::SetAttribute(name, value) => format!("el.setAttribute({}, {});", quote(&name), quote(&value)),
                    Edit::RemoveAttribute(name) => format!("el.removeAttribute({});", quote(&name)),
                    Edit::SetStyle(name, value) => {
                        let (value, priority) = match value.strip_suffix("!important") {
                            Some(rest) => (rest.trim().to_string(), "important"),
                            None => (value, ""),
                        };
                        format!("el.style.setProperty({}, {}, {});", quote(&name), quote(&value), quote(priority))
                    },
                    Edit::RemoveStyle(name) => format!("el.style.removeProperty({});", quote(&name)),
                };
                self.run(format!("(() => {{ {FIND} const el = __find({}); if (!el) return ''; {body} return ''; }})()", path_js(&path)), |_, _| {});
            }
            self.select(path);
            self.refresh_dom();
        }
        if let Some(path) = chosen {
            self.select(path);
        }
    }

    fn console(&mut self, ui: &mut egui::Ui) {
        let mut go_source = None;
        let height = ui.available_height() - 34.0;
        egui::ScrollArea::vertical().id_salt("mimir-devtools-console").max_height(height.max(60.0)).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            let shared = self.shared.borrow();
            if shared.log.is_empty() {
                ui.label(RichText::new("Messages from the page appear here. Type JavaScript below to run it in the page.").weak());
            }
            for line in &shared.log {
                let (prefix, color) = match line.level.as_str() {
                    "error" => ("x ", ui.visuals().error_fg_color),
                    "warn" => ("! ", ui.visuals().warn_fg_color),
                    "input" => ("> ", ui.visuals().hyperlink_color),
                    "result" => ("< ", ui.visuals().weak_text_color()),
                    _ => ("  ", ui.visuals().text_color()),
                };
                match LOCATION.captures(&line.text) {
                    Some(found) => {
                        let whole = found.get(0).map(|m| (m.start(), m.end())).unwrap_or((0, 0));
                        let url = found[1].to_string();
                        let row: usize = found[2].parse().unwrap_or(1);
                        let column: usize = found[3].parse().unwrap_or(1);
                        let name = url.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or(&url).split('?').next().unwrap_or("").to_string();
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.label(RichText::new(format!("{prefix}{}", &line.text[..whole.0])).monospace().size(12.0).color(color));
                            if ui.link(RichText::new(format!("{name}:{row}:{column}")).monospace().size(12.0)).on_hover_text(format!("Open {url} at line {row}")).clicked() {
                                go_source = Some((url.clone(), row, column));
                            }
                            ui.label(RichText::new(&line.text[whole.1..]).monospace().size(12.0).color(color));
                        });
                    },
                    None => {
                        ui.label(RichText::new(format!("{prefix}{}", line.text)).monospace().size(12.0).color(color));
                    },
                }
            }
        });
        if let Some((url, row, column)) = go_source {
            self.fetch_source(url, Some((row, column)));
        }
        ui.horizontal(|ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut self.input).font(egui::TextStyle::Monospace).hint_text("JavaScript, then Enter").desired_width(ui.available_width() - 130.0));
            let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if field.has_focus() && ui.input(|input| input.key_pressed(egui::Key::ArrowUp)) {
                if let Some(last) = self.history.last() {
                    self.input = last.clone();
                }
            }
            if entered || ui.button("Run").clicked() {
                self.evaluate();
                field.request_focus();
            }
            if ui.button("Clear").clicked() {
                self.shared.borrow_mut().log.clear();
            }
        });
    }

    fn network(&mut self, ui: &mut egui::Ui, requests: &[Request]) {
        if self.net_polled.elapsed() >= Duration::from_secs(2) {
            self.net_polled = Instant::now();
            self.refresh_network();
        }
        ui.ctx().request_repaint_after(Duration::from_secs(2));
        if requests.is_empty() {
            ui.label(RichText::new("No requests yet. Reload the page to see everything it loads.").weak());
            return;
        }
        let mut load: Option<Request> = None;
        let mut open: Option<(String, String)> = None;
        {
            let shared = self.shared.borrow();
            let timing: std::collections::HashMap<&str, (f64, u64)> = shared.network.iter().map(|row| (row.0.as_str(), (row.3, row.4))).collect();
            let total: u64 = shared.network.iter().map(|row| row.4).sum();
            ui.horizontal(|ui| {
                ui.label(RichText::new(if total > 0 { format!("{} requests · {} transferred", requests.len(), crate::downloads::size(total)) } else { format!("{} requests", requests.len()) }).small());
                ui.add(egui::TextEdit::singleline(&mut self.net_filter).hint_text("Filter addresses").desired_width(220.0));
            });
            let filter = self.net_filter.to_lowercase();
            let width = ui.available_width();
            let showing = self.net_selected.and_then(|index| requests.get(index)).cloned();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(if showing.is_some() { (width * 0.5).max(260.0) } else { width });
                    egui::ScrollArea::both().id_salt("mimir-devtools-network").auto_shrink([false, false]).show(ui, |ui| {
                        egui::Grid::new("mimir-devtools-network-grid").num_columns(5).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
                            for heading in ["Method", "Address", "Type", "Time", "Size"] {
                                ui.label(RichText::new(heading).small().strong());
                            }
                            ui.end_row();
                            for (index, request) in requests.iter().enumerate().filter(|(_, request)| filter.is_empty() || request.url.to_lowercase().contains(&filter)) {
                                ui.label(RichText::new(&request.method).size(12.0));
                                let limit = if self.net_selected.is_some() { 46 } else { 90 };
                                let short = if request.url.chars().count() > limit { format!("{}…", request.url.chars().take(limit - 2).collect::<String>()) } else { request.url.clone() };
                                if ui.selectable_label(self.net_selected == Some(index), RichText::new(short).monospace().size(12.0)).on_hover_text(&request.url).clicked() {
                                    self.net_selected = if self.net_selected == Some(index) { None } else { Some(index) };
                                }
                                ui.label(RichText::new(&request.kind).size(12.0));
                                match timing.get(request.url.as_str()) {
                                    Some((duration, size)) => {
                                        ui.label(RichText::new(if *duration >= 0.0 { format!("{duration:.0} ms") } else { String::new() }).size(12.0));
                                        ui.label(RichText::new(if *size > 0 { crate::downloads::size(*size) } else { String::new() }).size(12.0));
                                    },
                                    None => {
                                        ui.label("");
                                        ui.label("");
                                    },
                                }
                                ui.end_row();
                            }
                        });
                    });
                });
                let Some(request) = showing else {
                    return;
                };
                ui.separator();
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical().id_salt("mimir-devtools-request").auto_shrink([false, false]).show(ui, |ui| {
                        ui.label(RichText::new("Request").strong());
                        ui.add(egui::Label::new(RichText::new(format!("{} {}", request.method, request.url)).monospace().size(12.0)).wrap());
                        ui.label(RichText::new(format!("Type: {}{}", request.kind, if request.main_frame { " (the page itself)" } else { "" })).small());
                        ui.add_space(4.0);
                        ui.label(RichText::new("Request headers").strong());
                        header_grid(ui, "mimir-devtools-request-headers", &request.headers);
                        ui.add_space(8.0);
                        ui.label(RichText::new("Response").strong());
                        match shared.responses.get(&request.url) {
                            Some(response) => {
                                ui.label(RichText::new(&response.status).monospace());
                                ui.label(RichText::new(&response.source).small().weak());
                                ui.add_space(4.0);
                                ui.label(RichText::new("Response headers").strong());
                                header_grid(ui, "mimir-devtools-response-headers", &response.headers);
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Body").strong());
                                    if ui.small_button("Open in Editor").clicked() {
                                        open = Some((request.url.clone(), response.body.clone()));
                                    }
                                    if ui.small_button("Load Again").clicked() {
                                        load = Some(request.clone());
                                    }
                                });
                                let mut body: &str = &response.body;
                                ui.add(egui::TextEdit::multiline(&mut body).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).desired_rows(10));
                            },
                            None if shared.loading.contains(&request.url) => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label("Loading the response...");
                                });
                            },
                            None => {
                                if ui.button("Load the Response").on_hover_text("Requests this address again with the same headers and shows the status, headers and body the server sends back").clicked() {
                                    load = Some(request.clone());
                                }
                            },
                        }
                    });
                });
            });
        }
        if let Some(request) = load {
            self.load_response(request);
        }
        if let Some((url, body)) = open {
            let (name, kind) = source_name(&url);
            self.open_requests.push((name, body, kind, None));
        }
    }

    fn load_response(&self, request: Request) {
        self.shared.borrow_mut().loading.insert(request.url.clone());
        let fetched = self.fetched_responses.clone();
        let _ = std::thread::Builder::new().name("mimir-devtools-response".into()).spawn(move || {
            let response = repeat_request(&request);
            if let Ok(mut fetched) = fetched.lock() {
                fetched.push((request.url, response));
            }
        });
    }

    fn storage(&mut self, ui: &mut egui::Ui) {
        let mut remove: Option<(&'static str, String)> = None;
        {
            let shared = self.shared.borrow();
            let Some(storage) = shared.storage.as_ref() else {
                ui.label(RichText::new("Reading storage...").weak());
                return;
            };
            egui::ScrollArea::vertical().id_salt("mimir-devtools-storage").auto_shrink([false, false]).show(ui, |ui| {
                for (title, kind, rows) in [("Cookies", "cookie", &storage.cookies), ("Local storage", "local", &storage.local), ("Session storage", "session", &storage.session)] {
                    ui.label(RichText::new(format!("{title} ({})", rows.len())).strong());
                    if rows.is_empty() {
                        ui.label(RichText::new("Empty").small().weak());
                    }
                    egui::Grid::new(("mimir-devtools-storage", kind)).num_columns(3).striped(true).spacing([12.0, 2.0]).show(ui, |ui| {
                        for (key, value) in rows.iter() {
                            ui.label(RichText::new(key).monospace().size(12.0));
                            let shown: String = value.chars().take(120).collect();
                            ui.label(RichText::new(shown).monospace().size(12.0)).on_hover_text(value);
                            if ui.small_button("Delete").clicked() {
                                remove = Some((kind, key.clone()));
                            }
                            ui.end_row();
                        }
                    });
                    ui.add_space(8.0);
                }
            });
        }
        if let Some((kind, key)) = remove {
            let script = match kind {
                "cookie" => format!("(() => {{ document.cookie = {} + '=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/'; return ''; }})()", quote(&key)),
                "local" => format!("(() => {{ localStorage.removeItem({}); return ''; }})()", quote(&key)),
                _ => format!("(() => {{ sessionStorage.removeItem({}); return ''; }})()", quote(&key)),
            };
            self.run(script, |_, _| {});
            self.refresh_storage();
        }
    }

    fn sources(&mut self, ui: &mut egui::Ui) {
        let mut open: Vec<(String, String, &'static str, Option<(usize, usize)>)> = Vec::new();
        let mut fetch: Vec<String> = Vec::new();
        {
            let shared = self.shared.borrow();
            let Some(sources) = shared.sources.as_ref() else {
                ui.label(RichText::new("Reading the page's files...").weak());
                return;
            };
            egui::ScrollArea::vertical().id_salt("mimir-devtools-sources").auto_shrink([false, false]).show(ui, |ui| {
                ui.label(RichText::new(format!("Scripts ({})", sources.scripts.len())).strong());
                for (index, (src, inline)) in sources.scripts.iter().enumerate() {
                    let label = if src.is_empty() { format!("Inline script {} ({} characters)", index + 1, inline.chars().count()) } else { src.clone() };
                    if ui.add(Button::new(RichText::new(label).monospace().size(12.0)).frame_when_inactive(false)).on_hover_text("Open in the code editor").clicked() {
                        if src.is_empty() {
                            open.push((format!("inline-script-{}.js", index + 1), inline.clone(), "js", None));
                        } else {
                            fetch.push(src.clone());
                        }
                    }
                }
                ui.add_space(8.0);
                ui.label(RichText::new(format!("Style sheets ({})", sources.styles.len() + sources.inline_styles.len())).strong());
                for href in &sources.styles {
                    if ui.add(Button::new(RichText::new(href).monospace().size(12.0)).frame_when_inactive(false)).clicked() {
                        fetch.push(href.clone());
                    }
                }
                for (index, text) in sources.inline_styles.iter().enumerate() {
                    if ui.add(Button::new(RichText::new(format!("Inline style {} ({} characters)", index + 1, text.chars().count())).monospace().size(12.0)).frame_when_inactive(false)).clicked() {
                        open.push((format!("inline-style-{}.css", index + 1), text.clone(), "css", None));
                    }
                }
            });
        }
        self.open_requests.extend(open);
        for url in fetch {
            self.fetch_source(url, None);
        }
    }
}

const NET_HOOK: &str = r#"(() => {
  if (window.__mimirNetHooked) return '';
  window.__mimirNetHooked = true;
  window.__mimirNet = [];
  const keep = (entry) => { window.__mimirNet.push(entry); if (window.__mimirNet.length > 200) window.__mimirNet.shift(); };
  const listOf = (headers) => { const out = []; try { headers.forEach((value, key) => out.push([key, value])); } catch (error) {} return out; };
  const original = window.fetch;
  if (original) window.fetch = function (input, init) {
    let url = '';
    try { url = new URL(typeof input === 'string' ? input : (input && input.url) || String(input), location.href).href; } catch (error) {}
    return original.apply(this, arguments).then((response) => {
      try { response.clone().text().then((body) => keep({ url, status: response.status + ' ' + response.statusText, headers: listOf(response.headers), body: body.slice(0, 200000) })).catch(() => {}); } catch (error) {}
      return response;
    });
  };
  const open = XMLHttpRequest.prototype.open;
  const send = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function (method, url) { try { this.__mimirUrl = new URL(url, location.href).href; } catch (error) {} return open.apply(this, arguments); };
  XMLHttpRequest.prototype.send = function () {
    this.addEventListener('loadend', () => {
      const headers = (this.getAllResponseHeaders() || '').trim().split(/[\r\n]+/).filter(Boolean).map((line) => { const at = line.indexOf(':'); return [line.slice(0, at).trim(), line.slice(at + 1).trim()]; });
      let body = '';
      try { body = (this.responseType === '' || this.responseType === 'text') ? this.responseText : '[' + this.responseType + ' data]'; } catch (error) {}
      keep({ url: this.__mimirUrl || '', status: this.status + ' ' + this.statusText, headers, body: String(body).slice(0, 200000) });
    });
    return send.apply(this, arguments);
  };
  return '';
})()"#;

fn source_name(url: &str) -> (String, &'static str) {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("page.html").to_string();
    let lower = name.to_lowercase();
    let kind = if lower.ends_with(".css") {
        "css"
    } else if lower.ends_with(".js") || lower.ends_with(".mjs") {
        "js"
    } else if lower.ends_with(".json") {
        "json"
    } else if lower.ends_with(".svg") || lower.ends_with(".xml") {
        "xml"
    } else {
        "html"
    };
    (name, kind)
}

fn header_grid(ui: &mut egui::Ui, id: &str, headers: &[(String, String)]) {
    if headers.is_empty() {
        ui.label(RichText::new("None").small().weak());
        return;
    }
    egui::Grid::new(id).num_columns(2).striped(true).spacing([12.0, 2.0]).show(ui, |ui| {
        for (name, value) in headers {
            ui.label(RichText::new(name).monospace().size(12.0).color(ui.visuals().hyperlink_color));
            ui.add(egui::Label::new(RichText::new(value).monospace().size(12.0)).wrap());
            ui.end_row();
        }
    });
}

fn repeat_request(request: &Request) -> Response {
    let method = request.method.to_uppercase();
    if method != "GET" && method != "HEAD" {
        return Response {
            status: "Not repeated".into(),
            headers: Vec::new(),
            body: String::new(),
            source: format!("Mimir only repeats GET and HEAD requests, so this {method} request was not sent again."),
        };
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(Duration::from_secs(20))).build().into();
    let skip = ["host", "content-length", "connection", "accept-encoding", "transfer-encoding"];
    let result = if method == "HEAD" {
        let mut call = agent.head(&request.url);
        for (name, value) in request.headers.iter().filter(|(name, _)| !skip.contains(&name.to_lowercase().as_str())) {
            call = call.header(name.as_str(), value.as_str());
        }
        call.call()
    } else {
        let mut call = agent.get(&request.url);
        for (name, value) in request.headers.iter().filter(|(name, _)| !skip.contains(&name.to_lowercase().as_str())) {
            call = call.header(name.as_str(), value.as_str());
        }
        call.call()
    };
    match result {
        Ok(mut response) => {
            let status = response.status();
            let headers = response.headers().iter().map(|(name, value)| (name.as_str().to_string(), value.to_str().unwrap_or("(not text)").to_string())).collect();
            let bytes = if method == "HEAD" { Vec::new() } else { response.body_mut().with_config().limit(8 * 1024 * 1024).read_to_vec().unwrap_or_default() };
            let body = match String::from_utf8(bytes) {
                Ok(text) => text,
                Err(error) => format!("{} of binary data", crate::downloads::size(error.into_bytes().len() as u64)),
            };
            Response {
                status: format!("{} {}", status.as_u16(), status.canonical_reason().unwrap_or("")),
                headers,
                body,
                source: "Loaded again with the same request headers".into(),
            }
        },
        Err(error) => Response { status: "Failed".into(), headers: Vec::new(), body: String::new(), source: format!("The request failed: {error}") },
    }
}

fn opening(node: &Node) -> String {
    let mut text = format!("<{}", node.tag);
    for (name, value) in node.attributes.iter().take(6) {
        let value: String = value.chars().take(60).collect();
        text.push_str(&format!(" {name}=\"{value}\""));
    }
    if node.attributes.len() > 6 {
        text.push_str(" …");
    }
    text.push('>');
    text
}

fn draw_node(ui: &mut egui::Ui, node: &Node, depth: usize, expanded: &HashSet<Vec<usize>>, selected: Option<&Vec<usize>>, chosen: &mut Option<Vec<usize>>, toggled: &mut Option<Vec<usize>>) {
    let indent = depth as f32 * 14.0;
    if node.tag.starts_with('#') {
        ui.horizontal(|ui| {
            ui.add_space(indent + 16.0);
            let color = if node.tag == "#comment" { ui.visuals().weak_text_color() } else { ui.visuals().text_color() };
            let text = if node.tag == "#comment" { format!("<!-- {} -->", node.text) } else { format!("\"{}\"", node.text) };
            ui.label(RichText::new(text).monospace().size(12.0).color(color));
        });
        return;
    }
    let open = expanded.contains(&node.path);
    let has_children = !node.children.is_empty();
    let is_selected = selected.is_some_and(|path| *path == node.path);
    ui.horizontal(|ui| {
        ui.add_space(indent);
        if has_children {
            let (rect, response) = ui.allocate_exact_size(egui::vec2(14.0, 16.0), egui::Sense::click());
            let c = rect.center();
            let stroke = egui::Stroke::new(1.3, ui.visuals().weak_text_color());
            if open {
                ui.painter().line_segment([c + egui::vec2(-3.5, -1.5), c + egui::vec2(0.0, 2.0)], stroke);
                ui.painter().line_segment([c + egui::vec2(0.0, 2.0), c + egui::vec2(3.5, -1.5)], stroke);
            } else {
                ui.painter().line_segment([c + egui::vec2(-1.5, -3.5), c + egui::vec2(2.0, 0.0)], stroke);
                ui.painter().line_segment([c + egui::vec2(2.0, 0.0), c + egui::vec2(-1.5, 3.5)], stroke);
            }
            if response.clicked() {
                *toggled = Some(node.path.clone());
            }
        } else {
            ui.add_space(16.0);
        }
        let color = ui.visuals().hyperlink_color;
        let label = egui::Button::selectable(is_selected, RichText::new(opening(node)).monospace().size(12.0).color(if is_selected { ui.visuals().strong_text_color() } else { color }));
        let response = ui.add(label);
        if response.clicked() {
            *chosen = Some(node.path.clone());
        }
        if response.double_clicked() && has_children {
            *toggled = Some(node.path.clone());
        }
    });
    if open {
        for child in &node.children {
            draw_node(ui, child, depth + 1, expanded, selected, chosen, toggled);
        }
        ui.horizontal(|ui| {
            ui.add_space(indent + 16.0);
            ui.label(RichText::new(format!("</{}>", node.tag)).monospace().size(12.0).color(ui.visuals().hyperlink_color));
        });
    }
}
