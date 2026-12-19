// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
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
    fetched: Arc<Mutex<Vec<(String, String)>>>,
    pub open_requests: Vec<(String, String, &'static str)>,
    loaded: bool,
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
            open_requests: Vec::new(),
            loaded: false,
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
  return JSON.stringify({{ rect: [r.left, r.top, r.width, r.height], styles, attributes }}); }})()"#,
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
                    shared.rect = value.get("rect").and_then(|rect| rect.as_array()).and_then(|rect| {
                        Some([rect.first()?.as_f64()?, rect.get(1)?.as_f64()?, rect.get(2)?.as_f64()?, rect.get(3)?.as_f64()?])
                    });
                }
            }
        });
    }

    fn refresh_network(&self) {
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

    fn fetch_source(&self, url: String) {
        let fetched = self.fetched.clone();
        let _ = std::thread::Builder::new().name("mimir-devtools-fetch".into()).spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().into();
            let text = match agent.get(&url).call() {
                Ok(mut response) => response.body_mut().with_config().limit(32 * 1024 * 1024).read_to_string().unwrap_or_else(|error| format!("Could not read it: {error}")),
                Err(error) => format!("Could not load {url}: {error}"),
            };
            if let Ok(mut fetched) = fetched.lock() {
                fetched.push((url, text));
            }
        });
    }

    pub fn close(&self) {
        self.webview.evaluate_javascript(HIGHLIGHT_OFF.to_string(), |_| {});
    }

    pub fn show(&mut self, ui: &mut egui::Ui, console: &[LogLine]) {
        if !self.loaded {
            self.loaded = true;
            self.refresh_dom();
        }
        if console.len() > self.seen {
            let fresh: Vec<LogLine> = console[self.seen..].to_vec();
            self.seen = console.len();
            self.shared.borrow_mut().log.extend(fresh);
        } else if console.len() < self.seen {
            self.seen = console.len();
        }
        if let Ok(mut fetched) = self.fetched.lock() {
            for (url, text) in fetched.drain(..) {
                let kind = if url.to_lowercase().contains(".css") { "css" } else { "js" };
                let name = url.rsplit('/').next().unwrap_or(&url).split('?').next().unwrap_or("source").to_string();
                self.open_requests.push((name, text, kind));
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
        ui.horizontal(|ui| {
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
                ui.label(RichText::new(error).small().color(ui.visuals().error_fg_color));
            }
        });
        ui.separator();
        match self.tab {
            Tab::Elements => self.elements(ui),
            Tab::Console => self.console(ui),
            Tab::Network => self.network(ui),
            Tab::Storage => self.storage(ui),
            Tab::Sources => self.sources(ui),
        }
    }

    fn elements(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        let mut toggled = None;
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
                    let shared = self.shared.borrow();
                    if shared.selected.is_none() {
                        ui.label(RichText::new("Select an element in the tree, or use Pick an Element.").weak());
                        return;
                    }
                    if let Some([x, y, w, h]) = shared.rect {
                        ui.label(RichText::new("Box").strong());
                        ui.label(RichText::new(format!("{w:.0} × {h:.0} at {x:.0}, {y:.0}")).monospace());
                        ui.add_space(6.0);
                    }
                    if !shared.selected_attributes.is_empty() {
                        ui.label(RichText::new("Attributes").strong());
                        for (name, value) in &shared.selected_attributes {
                            ui.label(RichText::new(format!("{name} = {value}")).monospace().size(12.0));
                        }
                        ui.add_space(6.0);
                    }
                    ui.label(RichText::new("Computed styles").strong());
                    drop(shared);
                    ui.add(egui::TextEdit::singleline(&mut self.style_filter).hint_text("Filter, for example color or margin").desired_width(f32::INFINITY));
                    let shared = self.shared.borrow();
                    let filter = self.style_filter.to_lowercase();
                    egui::Grid::new("mimir-devtools-style-grid").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                        for (name, value) in shared.styles.iter().filter(|(name, value)| filter.is_empty() || name.contains(&filter) || value.to_lowercase().contains(&filter)) {
                            ui.label(RichText::new(name).monospace().size(12.0).color(ui.visuals().hyperlink_color));
                            ui.label(RichText::new(value).monospace().size(12.0));
                            ui.end_row();
                        }
                    });
                });
            });
        });
        if let Some(path) = toggled {
            let mut shared = self.shared.borrow_mut();
            if !shared.expanded.remove(&path) {
                shared.expanded.insert(path);
            }
        }
        if let Some(path) = chosen {
            self.select(path);
        }
    }

    fn console(&mut self, ui: &mut egui::Ui) {
        let height = ui.available_height() - 34.0;
        egui::ScrollArea::vertical().id_salt("mimir-devtools-console").max_height(height.max(60.0)).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            let shared = self.shared.borrow();
            if shared.log.is_empty() {
                ui.label(RichText::new("Messages from the page appear here. Type JavaScript below to run it in the page.").weak());
            }
            for line in &shared.log {
                let (prefix, color) = match line.level.as_str() {
                    "error" => ("✕ ", ui.visuals().error_fg_color),
                    "warn" => ("! ", ui.visuals().warn_fg_color),
                    "input" => ("> ", ui.visuals().hyperlink_color),
                    "result" => ("< ", ui.visuals().weak_text_color()),
                    _ => ("  ", ui.visuals().text_color()),
                };
                let prefix = if prefix == "✕ " { "x " } else { prefix };
                ui.label(RichText::new(format!("{prefix}{}", line.text)).monospace().size(12.0).color(color));
            }
        });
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

    fn network(&mut self, ui: &mut egui::Ui) {
        let shared = self.shared.borrow();
        if shared.network.is_empty() {
            ui.label(RichText::new("No requests recorded yet. Press Refresh after the page has loaded.").weak());
            return;
        }
        let total: u64 = shared.network.iter().map(|row| row.4).sum();
        ui.label(RichText::new(format!("{} requests · {}", shared.network.len(), crate::downloads::size(total))).small());
        egui::ScrollArea::both().id_salt("mimir-devtools-network").auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("mimir-devtools-network-grid").num_columns(5).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
                for heading in ["Address", "Type", "Start", "Time", "Size"] {
                    ui.label(RichText::new(heading).small().strong());
                }
                ui.end_row();
                for (name, kind, start, duration, size) in &shared.network {
                    let short = if name.len() > 90 { format!("{}…", &name[..name.char_indices().nth(88).map(|(index, _)| index).unwrap_or(name.len())]) } else { name.clone() };
                    ui.label(RichText::new(short).monospace().size(12.0)).on_hover_text(name);
                    ui.label(RichText::new(kind).size(12.0));
                    ui.label(RichText::new(format!("{start:.0} ms")).size(12.0));
                    ui.label(RichText::new(format!("{duration:.0} ms")).size(12.0));
                    ui.label(RichText::new(if *size > 0 { crate::downloads::size(*size) } else { "cached".into() }).size(12.0));
                    ui.end_row();
                }
            });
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
        let mut open: Vec<(String, String, &'static str)> = Vec::new();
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
                            open.push((format!("inline-script-{}.js", index + 1), inline.clone(), "js"));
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
                        open.push((format!("inline-style-{}.css", index + 1), text.clone(), "css"));
                    }
                }
            });
        }
        self.open_requests.extend(open);
        for url in fetch {
            self.fetch_source(url);
        }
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
