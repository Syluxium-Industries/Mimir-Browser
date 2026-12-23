// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::HashSet;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use euclid::Scale;
use servo::{
    ColorPicker, ConsoleLogLevel, ContextMenu, Theme, CreateNewWebViewRequest, Cursor, EmbedderControl, EmbedderControlId, FilePicker,
    JSValue, SelectElement, WebResourceLoad, SimpleDialog, UserContentManager, UserScript, LoadStatus, NamedCursor, OffscreenRenderingContext,
    NavigationRequest, RenderingContext, Servo, WebView, WebViewBuilder, WebViewDelegate, WebViewId,
    AllowOrDenyRequest, ServoDelegate, ServoError, StorageType,
};
use url::Url;
use winit::window::{CursorIcon, Window};

use crate::chromium::{self, Page};
use crate::editor::Editor;
use crate::engine::{self, SiteEngines};
use crate::desktop::Desktop;
use crate::files::Files;
use crate::remote::Profile;
use crate::sitetheme::{self, Look, SiteTheme, SiteThemes};
use crate::terminal::Terminal;

pub enum Content {
    Web(WebView),
    Chromium(Box<Page>),
    Downloads,
    Editor(Box<Editor>),
    Settings,
    Terminal(Box<Terminal>),
    Files(Box<Files>),
    Desktop(Box<Desktop>),
    Internal(Internal),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Internal {
    History,
    Bookmarks,
    Shortcuts,
}

impl Internal {
    pub fn label(self) -> &'static str {
        match self {
            Internal::History => "History",
            Internal::Bookmarks => "Bookmarks",
            Internal::Shortcuts => "Keyboard Shortcuts",
        }
    }

    pub fn address(self) -> &'static str {
        match self {
            Internal::History => "about:history",
            Internal::Bookmarks => "about:bookmarks",
            Internal::Shortcuts => "about:shortcuts",
        }
    }

    pub fn from_address(text: &str) -> Option<Self> {
        match text.trim() {
            "about:history" | "mimir:history" => Some(Internal::History),
            "about:bookmarks" | "mimir:bookmarks" => Some(Internal::Bookmarks),
            "about:shortcuts" | "mimir:shortcuts" | "about:keys" => Some(Internal::Shortcuts),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct DevtoolsState {
    pub port: Cell<Option<u16>>,
    pub failed: Cell<bool>,
    pub requests: RefCell<Vec<AllowOrDenyRequest>>,
}

struct ServoEvents {
    state: Rc<DevtoolsState>,
    wake: chromium::Wake,
}

impl ServoDelegate for ServoEvents {
    fn notify_error(&self, error: ServoError) {
        if matches!(error, ServoError::DevtoolsFailedToStart) {
            self.state.failed.set(true);
        }
        (self.wake)();
    }

    fn notify_devtools_server_started(&self, port: u16, _token: String) {
        self.state.port.set(Some(port));
        (self.wake)();
    }

    fn request_devtools_connection(&self, request: AllowOrDenyRequest) {
        self.state.requests.borrow_mut().push(request);
        (self.wake)();
    }
}

pub enum Outcome {
    Done,
    NeedsChromium,
    Nothing,
}

pub struct Tab {
    pub content: Content,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Bottom,
    Right,
    Left,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::Bottom => "Bottom",
            Side::Right => "Right",
            Side::Left => "Left",
        }
    }
}

pub struct ExtPopup {
    pub host: String,
    pub webview: WebView,
    pub surface: Rc<OffscreenRenderingContext>,
    pub size: Rc<Cell<(f32, f32)>>,
    pub measured: Cell<u8>,
    pub next_measure: Cell<Option<Instant>>,
}

pub struct Docked {
    pub side: Side,
    pub content: Content,
    pub surface: Option<Rc<OffscreenRenderingContext>>,
}

pub enum Control {
    Select(SelectElement),
    Color(ColorPicker),
    Files(FilePicker),
    Dialog(SimpleDialog, String),
}

impl Control {
    fn id(&self) -> Option<EmbedderControlId> {
        match self {
            Control::Select(select) => Some(select.id()),
            Control::Color(picker) => Some(picker.id()),
            Control::Files(picker) => Some(picker.id()),
            Control::Dialog(..) => None,
        }
    }
}

pub struct TabInfo {
    pub label: String,
    pub loading: bool,
    pub chromium: bool,
}

#[derive(Clone, Default)]
pub struct PageHit {
    pub x: f32,
    pub y: f32,
    pub link: Option<Url>,
    pub image: Option<Url>,
    pub media: Option<Url>,
    pub selection: Option<String>,
    pub editable: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_cut: bool,
    pub can_copy: bool,
    pub can_paste: bool,
    pub chromium: bool,
}

pub struct PendingMenu {
    pub hit: PageHit,
    servo: Option<ContextMenu>,
    pub dock: Option<Side>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageCommand {
    OpenTab(Url),
    OpenBackground(Url),
    Save(Url),
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Back,
    Forward,
    Reload,
    SavePage,
    Print,
    ViewSource,
    OtherEngine,
    Dismiss,
}

#[derive(Default)]
pub struct PageState {
    pub url: Option<Url>,
    pub can_back: bool,
    pub can_forward: bool,
    pub loading: bool,
    pub zoom: f32,
    pub web: bool,
    pub chromium: bool,
}

pub struct Browser {
    user_content: Rc<UserContentManager>,
    pub servo: Servo,
    pub offscreen: Rc<OffscreenRenderingContext>,
    tabs: RefCell<Vec<Tab>>,
    active: Cell<usize>,
    next_id: Cell<u64>,
    crashed: RefCell<HashSet<WebViewId>>,
    closed: RefCell<Vec<Url>>,
    pub controls: RefCell<Vec<Control>>,
    pub find_status: Cell<Option<(usize, usize)>>,
    pub page_cursor: Cell<Option<CursorIcon>>,
    pub sites: RefCell<SiteEngines>,
    pub themes: RefCell<SiteThemes>,
    pub permissions: RefCell<crate::permissions::SitePermissions>,
    prompts: RefCell<Vec<(WebViewId, String, servo::PermissionRequest)>>,
    pending_scripts: Rc<RefCell<Vec<(WebView, String)>>>,
    ubo_bg: RefCell<Option<WebView>>,
    ext_bgs: RefCell<std::collections::HashMap<String, WebView>>,
    ext_loader: Cell<bool>,
    ext_started: Cell<bool>,
    ext_known: RefCell<HashSet<String>>,
    pub ext_popup: RefCell<Option<(String, String)>>,
    pub ext_popup_view: RefCell<Option<ExtPopup>>,
    pub ext_side: RefCell<Option<String>>,
    pub ext_captures: RefCell<Vec<(u64, String, u8)>>,
    ext_offscreen: RefCell<std::collections::HashMap<String, WebView>>,
    ubo_loads: RefCell<std::collections::HashMap<u64, WebResourceLoad>>,
    ubo_decisions: Arc<Mutex<Vec<(u64, crate::ubo::Decision)>>>,
    ubo_known: RefCell<HashSet<String>>,
    ubo_next: Cell<u64>,
    force_all: Cell<bool>,
    probes: RefCell<Vec<(WebViewId, Instant, bool)>>,
    pub switched: RefCell<std::collections::HashMap<String, String>>,
    chromium_wake: chromium::Wake,
    pump_due: Arc<Mutex<Option<Instant>>>,
    pub notices: RefCell<Vec<String>>,
    handoffs: RefCell<Vec<(WebViewId, Url)>>,
    pub page_menu: RefCell<Option<PendingMenu>>,
    pub docks: RefCell<Vec<Docked>>,
    pub devtools_panel: RefCell<Option<crate::devtools::DevTools>>,
    console_logs: RefCell<std::collections::HashMap<servo::WebViewId, Vec<crate::devtools::LogLine>>>,
    request_logs: RefCell<std::collections::HashMap<servo::WebViewId, Vec<crate::devtools::Request>>>,
    pub dock_shown: Cell<Option<Side>>,
    pub web_focus: Cell<Option<Side>>,
    fullscreen_request: Cell<Option<bool>>,
    pub page_fullscreen: Cell<bool>,
    pub autoscroll_request: Cell<bool>,
    page_dark: Cell<Option<bool>>,
    pub saves: RefCell<Vec<(String, String)>>,
    pub devtools: Rc<DevtoolsState>,
    me: RefCell<Weak<Browser>>,
    pub window: Window,
}

impl Browser {
    pub fn new(
        window: Window,
        servo: Servo,
        offscreen: Rc<OffscreenRenderingContext>,
        chromium_wake: chromium::Wake,
        pump_due: Arc<Mutex<Option<Instant>>>,
    ) -> Rc<Self> {
        let devtools = Rc::new(DevtoolsState::default());
        servo.set_delegate(Rc::new(ServoEvents { state: devtools.clone(), wake: chromium_wake.clone() }));
        let user_content = Rc::new(UserContentManager::new(&servo));
        user_content.add_script(Rc::new(UserScript::new(include_str!("compat.js").to_string(), None)));
        if !crate::instance::private() {
            user_content.add_script(Rc::new(UserScript::new(crate::autofill::SCRIPT.to_string(), Some(std::path::PathBuf::from("mimir:autofill")))));
        }
        if let Some(script) = crate::ubo::content_script() {
            user_content.add_script(Rc::new(UserScript::new(script, Some(std::path::PathBuf::from("mimir-ubo:content")))));
        }
        let browser = Rc::new(Self {
            user_content,
            window,
            servo,
            offscreen,
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(0),
            next_id: Cell::new(1),
            crashed: RefCell::new(HashSet::new()),
            closed: RefCell::new(Vec::new()),
            controls: RefCell::new(Vec::new()),
            find_status: Cell::new(None),
            page_cursor: Cell::new(Some(CursorIcon::Default)),
            sites: RefCell::new(SiteEngines::load()),
            themes: RefCell::new(SiteThemes::load()),
            permissions: RefCell::new(crate::permissions::SitePermissions::load()),
            prompts: RefCell::new(Vec::new()),
            pending_scripts: Rc::default(),
            ubo_bg: RefCell::new(None),
            ext_bgs: RefCell::new(std::collections::HashMap::new()),
            ext_loader: Cell::new(false),
            ext_started: Cell::new(false),
            ext_known: RefCell::new(HashSet::new()),
            ext_popup: RefCell::new(None),
            ext_popup_view: RefCell::new(None),
            ext_side: RefCell::new(None),
            ext_captures: RefCell::new(Vec::new()),
            ext_offscreen: RefCell::new(std::collections::HashMap::new()),
            ubo_loads: RefCell::new(std::collections::HashMap::new()),
            ubo_decisions: Arc::default(),
            ubo_known: RefCell::new(HashSet::new()),
            ubo_next: Cell::new(1),
            force_all: Cell::new(false),
            probes: RefCell::new(Vec::new()),
            switched: RefCell::new(std::collections::HashMap::new()),
            chromium_wake,
            pump_due,
            notices: RefCell::new(Vec::new()),
            handoffs: RefCell::new(Vec::new()),
            page_menu: RefCell::new(None),
            docks: RefCell::new(Vec::new()),
            devtools_panel: RefCell::new(None),
            console_logs: RefCell::new(std::collections::HashMap::new()),
            request_logs: RefCell::new(std::collections::HashMap::new()),
            dock_shown: Cell::new(None),
            web_focus: Cell::new(None),
            fullscreen_request: Cell::new(None),
            page_fullscreen: Cell::new(false),
            autoscroll_request: Cell::new(false),
            page_dark: Cell::new(None),
            saves: RefCell::new(Vec::new()),
            devtools,
            me: RefCell::new(Weak::new()),
        });
        *browser.me.borrow_mut() = Rc::downgrade(&browser);
        browser
    }

    fn me(&self) -> Rc<Browser> {
        self.me.borrow().upgrade().expect("browser is alive while it has tabs")
    }

    fn scale(&self) -> Scale<f32, servo::DeviceIndependentPixel, servo::DevicePixel> {
        Scale::new(self.window.scale_factor() as f32)
    }

    fn rendering_context(&self) -> Rc<dyn RenderingContext> {
        self.offscreen.clone()
    }

    pub fn next_id(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    fn build_webview(&self, url: Url) -> WebView {
        self.build_webview_on(url, self.rendering_context())
    }

    fn build_webview_on(&self, url: Url, surface: Rc<dyn RenderingContext>) -> WebView {
        self.build_webview_in(url, surface, None)
    }

    fn build_webview_in(&self, url: Url, surface: Rc<dyn RenderingContext>, container: Option<String>) -> WebView {
        let look = self.look_for(Some(&url));
        let webview = WebViewBuilder::new(&self.servo, surface)
            .url(url)
            .partition(container)
            .user_content_manager(self.user_content.clone())
            .hidpi_scale_factor(self.scale())
            .delegate(self.me())
            .build();
        crate::ubo::tab_opened(&servo_key(webview.id()));
        if let Some(look) = look {
            webview.notify_theme_change(if look.dark { Theme::Dark } else { Theme::Light });
        }
        webview
    }

    pub fn set_page_theme(&self, dark: bool, force_all: bool) {
        self.page_dark.set(Some(dark));
        self.force_all.set(force_all);
        chromium::set_color_scheme(dark);
        self.apply_looks();
    }

    fn look_for(&self, url: Option<&Url>) -> Option<Look> {
        let dark = self.page_dark.get()?;
        Some(self.themes.borrow().look(url, dark, self.force_all.get()))
    }

    fn apply_servo_look(&self, webview: &WebView) {
        if let Some(look) = self.look_for(webview.url().as_ref()) {
            webview.notify_theme_change(if look.dark { Theme::Dark } else { Theme::Light });
            webview.evaluate_javascript(sitetheme::force_script(look.force), |_| {});
        }
    }

    fn apply_looks(&self) {
        for tab in self.tabs.borrow().iter() {
            if let Content::Web(webview) = &tab.content {
                self.apply_servo_look(webview);
            }
        }
        self.window.request_redraw();
    }

    pub fn site_theme(&self) -> Option<Option<SiteTheme>> {
        let url = self.page_state().url?;
        url.host_str()?;
        Some(self.themes.borrow().rule(&url))
    }

    pub fn set_site_theme(&self, theme: Option<SiteTheme>) {
        let Some(url) = self.page_state().url else {
            return;
        };
        let result = self.themes.borrow_mut().set(&url, theme);
        if let Err(error) = result {
            self.notices.borrow_mut().push(format!("The site theme could not be saved: {error}"));
        }
        self.apply_looks();
    }

    pub fn remove_site_theme(&self, site: &str) {
        let _ = self.themes.borrow_mut().remove(site);
        self.apply_looks();
    }

    fn unknown_content(&self, id: WebViewId, mime: String) {
        let found = self.tabs.borrow().iter().enumerate().find_map(|(index, tab)| match &tab.content {
            Content::Web(webview) if webview.id() == id => Some((index, webview.clone())),
            _ => None,
        });
        let Some((index, webview)) = found else {
            return;
        };
        let Some(url) = webview.url() else {
            return;
        };
        if mime.starts_with("application/pdf") {
            if let Some(content) = self.new_chromium_page(&url) {
                if let Some(tab) = self.tabs.borrow_mut().get_mut(index) {
                    tab.content = content;
                }
                self.activate(self.active.get());
                return;
            }
        }
        let history = webview.can_go_back();
        crate::downloads::download(url, None);
        if history {
            webview.go_back(1);
        } else if self.count() > 1 {
            self.close_tab(index);
        } else {
            webview.load(blank());
        }
        self.window.request_redraw();
    }

    pub fn editor_documents(&self) -> Vec<(u64, String, String)> {
        let mut documents = Vec::new();
        self.with_editors(|editor| documents.push((editor.id, editor.title(), editor.text())));
        documents
    }

    pub fn activate_editor(&self, id: u64) -> bool {
        let docked = self.docks.borrow().iter().find(|dock| matches!(&dock.content, Content::Editor(editor) if editor.id == id)).map(|dock| dock.side);
        if let Some(side) = docked {
            self.dock_shown.set(Some(side));
            return true;
        }
        let index = self.tabs.borrow().iter().position(|tab| matches!(&tab.content, Content::Editor(editor) if editor.id == id));
        match index {
            Some(index) => {
                self.activate(index);
                true
            },
            None => false,
        }
    }

    pub fn activate_path(&self, path: &Path) -> bool {
        let wanted = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let docked = self.docks.borrow().iter().find(|dock| match &dock.content {
            Content::Editor(editor) => editor.path.as_ref().is_some_and(|own| std::fs::canonicalize(own).unwrap_or_else(|_| own.clone()) == wanted),
            _ => false,
        }).map(|dock| dock.side);
        if let Some(side) = docked {
            self.dock_shown.set(Some(side));
            return true;
        }
        let index = self.tabs.borrow().iter().position(|tab| match &tab.content {
            Content::Editor(editor) => editor.path.as_ref().is_some_and(|own| std::fs::canonicalize(own).unwrap_or_else(|_| own.clone()) == wanted),
            _ => false,
        });
        match index {
            Some(index) => {
                self.activate(index);
                true
            },
            None => false,
        }
    }

    pub fn autosave(&self, seconds: u64, now: bool) -> Vec<String> {
        let mut problems = Vec::new();
        let mut tabs = self.tabs.borrow_mut();
        let mut docks = self.docks.borrow_mut();
        for content in tabs.iter_mut().map(|tab| &mut tab.content).chain(docks.iter_mut().map(|dock| &mut dock.content)) {
            if let Content::Editor(editor) = content {
                let due = if now { editor.dirty && editor.path.is_some() } else { editor.autosave_due(seconds) };
                if due {
                    if let Err(error) = editor.autosave() {
                        problems.push(format!("Could not autosave {}: {error}", editor.title()));
                    }
                }
            }
        }
        problems
    }

    pub fn next_wake(&self) -> Option<Instant> {
        self.probes.borrow().iter().map(|(_, due, _)| *due).min()
    }

    pub fn reset_site_engine(&self) {
        let Some(url) = self.page_state().url else {
            return;
        };
        if let Some(site) = engine::site_of(&url) {
            if let Err(error) = self.sites.borrow_mut().reset(&site) {
                self.notices.borrow_mut().push(format!("Could not save the site engine: {error}"));
            }
            self.switched.borrow_mut().remove(&site);
        }
        let chromium = self.sites.borrow().wants_chromium(&url);
        if chromium != self.site_uses_chromium() {
            let content = if chromium { self.new_chromium_page(&url) } else { Some(Content::Web(self.build_webview(url))) };
            if let Some(content) = content {
                self.replace_active(content);
            }
        }
    }

    pub fn engine_reason(&self) -> Option<(engine::Engine, engine::Why)> {
        let url = self.page_state().url?;
        Some(self.sites.borrow().choose(&url))
    }

    fn auto_switch(&self, id: WebViewId, url: Url, reason: String) {
        if !self.sites.borrow().may_learn(&url) || chromium::runtime_dir().is_none() {
            return;
        }
        if let Err(error) = self.sites.borrow_mut().learn(&url, &reason) {
            self.notices.borrow_mut().push(format!("Could not save the site engine: {error}"));
        }
        if let Some(site) = engine::site_of(&url) {
            self.switched.borrow_mut().insert(site, reason);
        }
        self.probes.borrow_mut().retain(|(probe, _, _)| *probe != id);
        self.crashed.borrow_mut().remove(&id);
        self.handoffs.borrow_mut().push((id, url));
        self.window.request_redraw();
    }

    fn run_probes(&self) {
        let now = Instant::now();
        let due: Vec<(WebViewId, bool)> = {
            let mut probes = self.probes.borrow_mut();
            let ready: Vec<(WebViewId, bool)> = probes.iter().filter(|(_, at, _)| *at <= now).map(|(id, _, last)| (*id, *last)).collect();
            probes.retain(|(_, at, _)| *at > now);
            ready
        };
        for (id, last) in due {
            let webview = self.tabs.borrow().iter().find_map(|tab| match &tab.content {
                Content::Web(webview) if webview.id() == id => Some(webview.clone()),
                _ => None,
            });
            let Some(webview) = webview else {
                continue;
            };
            let Some(url) = webview.url() else {
                continue;
            };
            if !self.sites.borrow().may_learn(&url) {
                continue;
            }
            let me = self.me.borrow().clone();
            webview.evaluate_javascript(engine::PROBE_SCRIPT, move |result| {
                let (Ok(JSValue::String(raw)), Some(browser)) = (result, me.upgrade()) else {
                    return;
                };
                let Some(probe) = engine::Probe::parse(&raw) else {
                    return;
                };
                if std::env::var_os("MIMIR_PROBE_LOG").is_some() {
                    eprintln!("mimir probe {url}: text {} unsupported {} visual {} scripts {} errors {} messages {:?}", probe.text, probe.unsupported, probe.visual, probe.scripts, probe.errors, probe.messages);
                }
                if let Some(reason) = probe.verdict(last) {
                    browser.auto_switch(id, url, reason);
                }
            });
        }
    }

    pub fn open_downloads(&self) {
        let existing = self.tabs.borrow().iter().position(|tab| matches!(tab.content, Content::Downloads));
        match existing {
            Some(index) => self.activate(index),
            None => self.add(Content::Downloads),
        }
    }

    pub fn downloads_active(&self) -> bool {
        matches!(self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content), Some(Content::Downloads))
    }

    pub fn download(&self, url: Url) {
        if let Some(page) = self.active_chromium() {
            page.download(&url);
            return;
        }
        let referer = self.page_state().url;
        crate::downloads::download(url, referer);
    }

    pub fn page_command(&self, command: PageCommand) {
        let pending = self.page_menu.borrow_mut().take();
        let dock = pending.as_ref().and_then(|pending| pending.dock);
        let servo_menu = pending.and_then(|pending| pending.servo);
        if let Some(menu) = servo_menu {
            let wanted = match command {
                PageCommand::Cut => Some(servo::ContextMenuAction::Cut),
                PageCommand::Copy => Some(servo::ContextMenuAction::Copy),
                PageCommand::Paste => Some(servo::ContextMenuAction::Paste),
                PageCommand::SelectAll => Some(servo::ContextMenuAction::SelectAll),
                _ => None,
            };
            match wanted {
                Some(action) => {
                    menu.select(action);
                    return;
                },
                None => menu.dismiss(),
            }
        }
        let edit = |name: &str| {
            if let Some(side) = dock {
                if let Some(page) = self.dock_chromium(side) {
                    page.edit(name);
                }
            } else if let Some(page) = self.active_chromium() {
                page.edit(name);
            }
        };
        if let Some(side) = dock {
            match command {
                PageCommand::Back => return self.dock_navigate(side, -1),
                PageCommand::Forward => return self.dock_navigate(side, 1),
                PageCommand::Reload => return self.dock_navigate(side, 0),
                PageCommand::SavePage | PageCommand::Print | PageCommand::ViewSource | PageCommand::OtherEngine => return,
                _ => {},
            }
        }
        match command {
            PageCommand::OpenTab(url) => self.open_tab(url),
            PageCommand::OpenBackground(url) => self.open_tab_background(url),
            PageCommand::Save(url) => self.download(url),
            PageCommand::Undo => edit("undo"),
            PageCommand::Redo => edit("redo"),
            PageCommand::Cut => edit("cut"),
            PageCommand::Copy => edit("copy"),
            PageCommand::Paste => edit("paste"),
            PageCommand::SelectAll => edit("select_all"),
            PageCommand::Back => self.go_back(),
            PageCommand::Forward => self.go_forward(),
            PageCommand::Reload => self.reload_active(),
            PageCommand::SavePage => self.save_page(),
            PageCommand::Print => {
                self.print();
            },
            PageCommand::ViewSource => self.view_source(),
            PageCommand::OtherEngine => self.switch_engine(!self.site_uses_chromium()),
            PageCommand::Dismiss => {},
        }
        self.window.request_redraw();
    }

    pub fn take_fullscreen_request(&self) -> Option<bool> {
        let mut request = self.fullscreen_request.take();
        for tab in self.tabs.borrow().iter() {
            if let Content::Chromium(page) = &tab.content {
                if let Some(value) = page.shared.fullscreen.take() {
                    request = Some(value);
                }
            }
        }
        request
    }

    pub fn exit_page_fullscreen(&self) {
        match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Web(webview)) => webview.exit_fullscreen(),
            Some(Content::Chromium(page)) => page.exit_fullscreen(),
            _ => {},
        }
        self.fullscreen_request.set(Some(false));
    }

    fn chromium_page(&self, url: &Url) -> Option<Content> {
        let pdf = url.path().to_lowercase().ends_with(".pdf");
        if !pdf && !self.sites.borrow().wants_chromium(url) && !matches!(url.scheme(), "view-source" | "devtools" | "chrome") {
            return None;
        }
        self.new_chromium_page(url)
    }

    fn new_chromium_page(&self, url: &Url) -> Option<Content> {
        if let Err(error) = chromium::start(self.pump_due.clone(), self.chromium_wake.clone()) {
            self.notices.borrow_mut().push(format!("Chromium is not available, so Servo opened the page: {error}"));
            return None;
        }
        if let Some(dark) = self.page_dark.get() {
            chromium::set_color_scheme(dark);
        }
        match Page::new(url, self.window.scale_factor() as f32, self.chromium_wake.clone()) {
            Ok(page) => Some(Content::Chromium(Box::new(page))),
            Err(error) => {
                self.notices.borrow_mut().push(format!("Chromium could not open the page, so Servo did: {error}"));
                None
            },
        }
    }

    fn new_container_page(&self, url: &Url, id: &str) -> Option<Content> {
        if !self.sites.borrow().wants_chromium(url) {
            return Some(Content::Web(self.build_webview_in(url.clone(), self.rendering_context(), Some(id.to_string()))));
        }
        self.new_container_chromium(url, id)
    }

    fn new_container_chromium(&self, url: &Url, id: &str) -> Option<Content> {
        if let Err(error) = chromium::start(self.pump_due.clone(), self.chromium_wake.clone()) {
            self.notices.borrow_mut().push(format!("Container tabs need Chromium, which is not available: {error}"));
            return None;
        }
        if let Some(dark) = self.page_dark.get() {
            chromium::set_color_scheme(dark);
        }
        match Page::new_in(url, self.window.scale_factor() as f32, self.chromium_wake.clone(), Some(id)) {
            Ok(page) => Some(Content::Chromium(Box::new(page))),
            Err(error) => {
                self.notices.borrow_mut().push(format!("The container tab could not open: {error}"));
                None
            },
        }
    }

    pub fn open_tab_in(&self, url: Url, container: Option<String>, background: bool) {
        let container = container.filter(|id| id != crate::containers::DEFAULT_STORE && crate::containers::get(id).is_some());
        let Some(id) = container else {
            if background { self.open_tab_background(url) } else { self.open_plain_tab(url) }
            return;
        };
        match self.new_container_page(&url, &id) {
            Some(content) => {
                if background {
                    let active = self.active.get();
                    self.tabs.borrow_mut().push(Tab { content });
                    self.activate(active);
                } else {
                    self.add(content);
                }
            },
            None => self.open_plain_tab(url),
        }
    }

    pub fn container_at(&self, index: usize) -> Option<String> {
        match &self.tabs.borrow().get(index)?.content {
            Content::Chromium(page) => page.shared.container.borrow().clone(),
            Content::Web(view) => view.partition().filter(|id| !id.is_empty()),
            _ => None,
        }
    }

    pub fn active_container(&self) -> Option<String> {
        self.container_at(self.active.get())
    }

    pub fn container_for_key(&self, key: &str) -> Option<String> {
        self.tabs.borrow().iter().find_map(|tab| match &tab.content {
            Content::Chromium(page) if page.blocker_key().as_deref() == Some(key) => page.shared.container.borrow().clone(),
            Content::Web(view) if servo_key(view.id()) == key => view.partition().filter(|id| !id.is_empty()),
            _ => None,
        })
    }

    pub fn open_tab(&self, url: Url) {
        if let Some(id) = crate::containers::rule_for(&url) {
            self.open_tab_in(url, Some(id), false);
            return;
        }
        self.open_plain_tab(url);
    }

    fn open_plain_tab(&self, url: Url) {
        match self.chromium_page(&url) {
            Some(content) => self.add(content),
            None => {
                let webview = self.build_webview(url);
                self.add(Content::Web(webview));
            },
        }
    }

    fn replace_active(&self, content: Content) {
        let index = self.active.get();
        if let Some(tab) = self.tabs.borrow_mut().get_mut(index) {
            tab.content = content;
        }
        self.activate(index);
    }

    pub fn focus_side(&self) -> Option<Side> {
        self.web_focus.get().filter(|side| self.dock_is_web(*side))
    }

    pub fn focused_title(&self) -> String {
        match self.focus_side() {
            Some(side) => self.dock_label(side),
            None => self.title_at(self.active.get()),
        }
    }

    pub fn move_tab(&self, from: usize, to: usize) {
        let mut tabs = self.tabs.borrow_mut();
        if from >= tabs.len() || from == to {
            return;
        }
        let active = self.active.get();
        let tab = tabs.remove(from);
        let to = to.min(tabs.len());
        tabs.insert(to, tab);
        let new_active = if active == from {
            to
        } else if from < active && to >= active {
            active - 1
        } else if from > active && to <= active {
            active + 1
        } else {
            active
        };
        drop(tabs);
        self.active.set(new_active);
        self.window.request_redraw();
    }

    pub fn load_active(&self, url: Url) {
        if let Some(side) = self.focus_side() {
            if let Some((webview, _)) = self.dock_web(side) {
                webview.load(url);
                webview.set_focused(true);
            } else if let Some(page) = self.dock_chromium(side) {
                page.load(&url);
                page.focus();
            }
            self.window.request_redraw();
            return;
        }
        if self.active_chromium().is_none() && crate::downloads::looks_like_download(&url) {
            crate::downloads::download(url, self.page_state().url);
            return;
        }
        if let Some(id) = crate::containers::rule_for(&url) {
            if self.active_container().as_deref() != Some(id.as_str()) {
                let fresh = self.page_state().url.is_none_or(|current| current.scheme() == "about" || current.as_str() == blank().as_str());
                if fresh {
                    if let Some(content) = self.new_container_page(&url, &id) {
                        self.replace_active(content);
                        return;
                    }
                }
                self.open_tab_in(url, Some(id), false);
                return;
            }
        }
        let wants_chromium = self.sites.borrow().wants_chromium(&url);
        let page = self.active_chromium().is_some();
        if page {
            if let Some(page) = self.active_chromium() {
                page.load(&url);
                page.focus();
            }
            return;
        }
        match self.active() {
            Some(webview) => {
                if wants_chromium {
                    let made = match self.active_container() {
                        Some(container) => self.new_container_chromium(&url, &container),
                        None => self.new_chromium_page(&url),
                    };
                    if let Some(content) = made {
                        self.replace_active(content);
                        return;
                    }
                }
                webview.load(url);
                webview.set_focused(true);
            },
            None => self.open_tab(url),
        }
    }

    pub fn site_uses_chromium(&self) -> bool {
        self.active_chromium().is_some()
    }

    pub fn switch_engine(&self, chromium: bool) {
        let Some(url) = self.page_state().url else {
            return;
        };
        if let Err(error) = self.sites.borrow_mut().set(&url, chromium) {
            self.notices.borrow_mut().push(format!("Could not save the site engine: {error}"));
        }
        if chromium == self.site_uses_chromium() {
            return;
        }
        let container = self.active_container();
        let content = if chromium {
            let made = match &container {
                Some(id) => self.new_container_chromium(&url, id),
                None => self.new_chromium_page(&url),
            };
            match made {
                Some(content) => content,
                None => return,
            }
        } else {
            Content::Web(self.build_webview_in(url, self.rendering_context(), container))
        };
        self.replace_active(content);
    }

    pub fn page_state(&self) -> PageState {
        if let Some(side) = self.focus_side() {
            if let Some((webview, _)) = self.dock_web(side) {
                return PageState {
                    url: webview.url().filter(|url| url.as_str() != "about:blank"),
                    can_back: webview.can_go_back(),
                    can_forward: webview.can_go_forward(),
                    loading: is_loading(&webview),
                    zoom: webview.page_zoom(),
                    web: true,
                    chromium: false,
                };
            }
            if let Some(page) = self.dock_chromium(side) {
                return PageState {
                    url: page.url().filter(|url| url.as_str() != "about:blank"),
                    can_back: page.shared.can_back.get(),
                    can_forward: page.shared.can_forward.get(),
                    loading: page.shared.loading.get(),
                    zoom: page.zoom(),
                    web: true,
                    chromium: true,
                };
            }
        }
        match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Web(webview)) => PageState {
                url: webview.url().filter(|url| url.as_str() != "about:blank"),
                can_back: webview.can_go_back(),
                can_forward: webview.can_go_forward(),
                loading: is_loading(webview),
                zoom: webview.page_zoom(),
                web: true,
                chromium: false,
            },
            Some(Content::Chromium(page)) => PageState {
                url: page.url().filter(|url| url.as_str() != "about:blank"),
                can_back: page.shared.can_back.get(),
                can_forward: page.shared.can_forward.get(),
                loading: page.shared.loading.get(),
                zoom: page.zoom(),
                web: true,
                chromium: true,
            },
            _ => PageState { zoom: 1.0, ..Default::default() },
        }
    }

    pub fn go_back(&self) {
        if let Some(side) = self.focus_side() {
            return self.dock_navigate(side, -1);
        }
        match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Web(webview)) => {
                webview.go_back(1);
            },
            Some(Content::Chromium(page)) => page.back(),
            _ => {},
        }
    }

    pub fn go_forward(&self) {
        if let Some(side) = self.focus_side() {
            return self.dock_navigate(side, 1);
        }
        match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Web(webview)) => {
                webview.go_forward(1);
            },
            Some(Content::Chromium(page)) => page.forward(),
            _ => {},
        }
    }

    pub fn reload_active(&self) {
        if let Some(side) = self.focus_side() {
            return self.dock_navigate(side, 0);
        }
        self.reload_at(self.active.get());
    }

    pub fn stop_active(&self) {
        if let Some(side) = self.focus_side() {
            if let Some(page) = self.dock_chromium(side) {
                page.stop();
            }
            return;
        }
        if let Some(page) = self.active_chromium() {
            page.stop();
        }
    }

    pub fn active_chromium(&self) -> Option<Ref<'_, Page>> {
        let index = self.active.get();
        Ref::filter_map(self.tabs.borrow(), |tabs| match tabs.get(index).map(|tab| &tab.content) {
            Some(Content::Chromium(page)) => Some(page.as_ref()),
            _ => None,
        })
        .ok()
    }

    fn servo_views(&self) -> Vec<WebView> {
        let mut views: Vec<WebView> = self.tabs.borrow().iter().filter_map(|tab| match &tab.content {
            Content::Web(view) => Some(view.clone()),
            _ => None,
        }).collect();
        views.extend(self.docks.borrow().iter().filter_map(|dock| match &dock.content {
            Content::Web(view) => Some(view.clone()),
            _ => None,
        }));
        views
    }

    fn is_ubo_background(&self, webview: &WebView) -> bool {
        self.ubo_bg.borrow().as_ref().is_some_and(|bg| bg.id() == webview.id())
            || self.ext_bgs.borrow().values().any(|bg| bg.id() == webview.id())
            || self.ext_popup_view.borrow().as_ref().is_some_and(|popup| popup.webview.id() == webview.id())
            || self.ext_offscreen.borrow().values().any(|view| view.id() == webview.id())
    }

    pub fn active_tab_key(&self) -> Option<String> {
        if let Some(view) = self.active() {
            return Some(servo_key(view.id()));
        }
        self.active_chromium().and_then(|page| page.blocker_key())
    }

    pub fn open_extension_popup(&self, host: &str, url: &str, surface: Rc<OffscreenRenderingContext>) {
        let Ok(url) = Url::parse(url) else {
            return;
        };
        self.close_extension_popup();
        let webview = WebViewBuilder::new(&self.servo, surface.clone()).url(url).hidpi_scale_factor(self.scale()).delegate(self.me()).build();
        webview.show();
        webview.set_focused(true);
        if let Some(dark) = self.page_dark.get() {
            webview.notify_theme_change(if dark { Theme::Dark } else { Theme::Light });
        }
        *self.ext_popup_view.borrow_mut() = Some(ExtPopup { host: host.to_string(), webview, surface, size: Rc::new(Cell::new((360.0, 120.0))), measured: Cell::new(0), next_measure: Cell::new(None) });
        self.window.request_redraw();
    }

    pub fn close_extension_popup(&self) {
        let popup = self.ext_popup_view.borrow_mut().take();
        drop(popup);
        self.window.request_redraw();
    }

    pub fn extension_popup(&self) -> Option<(String, WebView, Rc<OffscreenRenderingContext>, (f32, f32))> {
        let popup = self.ext_popup_view.borrow();
        let popup = popup.as_ref()?;
        let due = popup.next_measure.get().is_none_or(|when| Instant::now() >= when);
        if due && !is_loading(&popup.webview) {
            popup.next_measure.set(Some(Instant::now() + std::time::Duration::from_millis(if popup.measured.get() < 3 { 150 } else { 700 })));
            popup.measured.set(popup.measured.get().saturating_add(1));
            self.window.request_redraw();
            let size = popup.size.clone();
            let me = self.me.borrow().clone();
            let script = "JSON.stringify([Math.max(document.documentElement.scrollWidth, document.body ? document.body.scrollWidth : 0, document.body ? document.body.offsetWidth : 0), Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0, document.body ? document.body.offsetHeight : 0)])".to_string();
            popup.webview.evaluate_javascript(script, move |result| {
                if let Ok(JSValue::String(text)) = result {
                    if let Ok(serde_json::Value::Array(parts)) = serde_json::from_str::<serde_json::Value>(&text) {
                        let width = parts.first().and_then(|value| value.as_f64()).unwrap_or(360.0) as f32;
                        let height = parts.get(1).and_then(|value| value.as_f64()).unwrap_or(480.0) as f32;
                        size.set((width.clamp(120.0, 800.0), height.clamp(40.0, 600.0)));
                        if let Some(browser) = me.upgrade() {
                            browser.window.request_redraw();
                        }
                    }
                }
            });
        }
        Some((popup.host.clone(), popup.webview.clone(), popup.surface.clone(), popup.size.get()))
    }

    fn ensure_extension_loader(&self) {
        if self.ext_loader.get() || !crate::extensions::any_enabled() {
            return;
        }
        self.ext_loader.set(true);
        self.user_content.add_script(Rc::new(UserScript::new(crate::extensions::loader_script(), Some(std::path::PathBuf::from("mimir-ubo:extensions")))));
    }

    fn start_extension_background(&self, host: &str) {
        let Some(ext) = crate::extensions::find(host).filter(|ext| ext.enabled) else {
            return;
        };
        self.ensure_extension_loader();
        if ext.manifest.get("background").is_none() || self.ext_bgs.borrow().contains_key(host) {
            return;
        }
        if let Ok(url) = Url::parse(&crate::extensions::background_url(host)) {
            let webview = WebViewBuilder::new(&self.servo, self.rendering_context()).url(url).hidpi_scale_factor(self.scale()).delegate(self.me()).build();
            webview.hide();
            self.ext_bgs.borrow_mut().insert(host.to_string(), webview);
        }
    }

    fn clear_removed_containers(&self) {
        for id in crate::containers::take_removed() {
            let manager = self.servo.site_data_manager();
            let sites: Vec<String> = manager.site_data_in_partition(servo::StorageType::all(), Some(&id)).iter().map(|site| site.name()).collect();
            let names: Vec<&str> = sites.iter().map(String::as_str).collect();
            if !names.is_empty() {
                manager.clear_site_data_in_partition(&names, servo::StorageType::all(), Some(&id));
            }
            manager.clear_cookies_in_partition(Some(&id), None);
        }
    }

    fn poll_extensions(&self) {
        self.clear_removed_containers();
        if crate::extensions::runtime().is_none() {
            return;
        }
        if !self.ext_started.get() {
            self.ext_started.set(true);
            for ext in crate::extensions::enabled_list() {
                self.start_extension_background(&ext.host);
            }
        }
        let views = self.servo_views();
        let mut keys: HashSet<String> = views.iter().map(|view| servo_key(view.id())).collect();
        let mut pages = Vec::new();
        for tab in self.tabs.borrow().iter() {
            if let Content::Chromium(page) = &tab.content {
                if let Some(key) = page.blocker_key() {
                    keys.insert(key.clone());
                    pages.push((key, page.url().map(|url| url.to_string()), page.title(), page.shared.loading.get()));
                }
            }
        }
        {
            let mut known = self.ext_known.borrow_mut();
            for key in keys.difference(&known.clone()) {
                crate::extensions::tab_opened_in(key, self.container_for_key(key));
                if let Some(view) = views.iter().find(|view| servo_key(view.id()) == *key) {
                    let url = view.url().map(|url| url.to_string());
                    crate::extensions::tab_updated(key, url.as_deref(), view.page_title().as_deref(), Some(is_loading(view)));
                }
            }
            for key in known.difference(&keys) {
                crate::extensions::tab_closed(key);
            }
            *known = keys;
        }
        for view in &views {
            let url = view.url().map(|url| url.to_string());
            crate::extensions::tab_updated(&servo_key(view.id()), url.as_deref(), view.page_title().as_deref(), Some(is_loading(view)));
        }
        for (key, url, title, loading) in &pages {
            crate::extensions::tab_container(key, self.container_for_key(key));
            crate::extensions::tab_updated(key, url.as_deref(), Some(title.as_str()).filter(|title| !title.is_empty()), Some(*loading));
        }
        if let Some(active) = self.active() {
            crate::extensions::tab_activated(&servo_key(active.id()));
        } else if let Some(key) = self.active_chromium().and_then(|page| page.blocker_key()) {
            crate::extensions::tab_activated(&key);
        }
        let find_tab = |id: i64| -> Option<usize> {
            let key = crate::extensions::tab_key(id)?;
            self.tabs.borrow().iter().position(|tab| match &tab.content {
                Content::Web(view) => servo_key(view.id()) == key,
                Content::Chromium(page) => page.blocker_key().as_deref() == Some(key.as_str()),
                _ => false,
            })
        };
        for request in crate::extensions::take_requests() {
            match request {
                crate::extensions::HostRequest::OpenTab(url, _active) => {
                    if let Ok(url) = Url::parse(&url) {
                        self.open_tab(url);
                    }
                },
                crate::extensions::HostRequest::OpenTabIn(url, active, container) => {
                    if let Ok(url) = Url::parse(&url) {
                        if container.is_some() {
                            self.open_tab_in(url, container, !active);
                        } else if active {
                            self.open_tab(url);
                        } else {
                            self.open_tab_background(url);
                        }
                    }
                },
                crate::extensions::HostRequest::Navigate(id, url) => {
                    let key = crate::extensions::tab_key(id);
                    if let (Some(view), Ok(url)) = (views.iter().find(|view| Some(servo_key(view.id())) == key), Url::parse(&url)) {
                        view.load(url);
                    }
                },
                crate::extensions::HostRequest::Reload(id) => {
                    let key = crate::extensions::tab_key(id);
                    if let Some(view) = views.iter().find(|view| Some(servo_key(view.id())) == key) {
                        view.reload();
                    }
                },
                crate::extensions::HostRequest::Close(id) => {
                    if let Some(index) = find_tab(id) {
                        self.close_tab(index);
                    }
                },
                crate::extensions::HostRequest::Activate(id) => {
                    if let Some(index) = find_tab(id) {
                        self.activate(index);
                    }
                },
                crate::extensions::HostRequest::OpenPopup(target) => {
                    let (host, url) = match target.split_once('|') {
                        Some((host, url)) => (host.to_string(), url.to_string()),
                        None => {
                            let popup = crate::extensions::find(&target).and_then(|ext| ext.action_popup()).unwrap_or_default();
                            (target.clone(), crate::extensions::ext_url(&target, &popup))
                        },
                    };
                    *self.ext_popup.borrow_mut() = Some((host, url));
                },
                crate::extensions::HostRequest::Notify(_, _, title, message) => {
                    let _ = std::process::Command::new("notify-send").arg("--app-name=Mimir").arg(title).arg(message).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
                },
                crate::extensions::HostRequest::StartBackground(host) => self.start_extension_background(&host),
                crate::extensions::HostRequest::OpenSidePanel(url) => *self.ext_side.borrow_mut() = Some(url),
                crate::extensions::HostRequest::StartOffscreen(host, url) => {
                    if let Ok(url) = Url::parse(&url) {
                        let webview = WebViewBuilder::new(&self.servo, self.rendering_context()).url(url).hidpi_scale_factor(self.scale()).delegate(self.me()).build();
                        webview.hide();
                        self.ext_offscreen.borrow_mut().insert(host, webview);
                    }
                },
                crate::extensions::HostRequest::Capture(id, format, quality) => {
                    self.ext_captures.borrow_mut().push((id, format, quality));
                    self.window.request_redraw();
                },
                crate::extensions::HostRequest::Cookies(id, op, details) if details.get("storeId").and_then(|value| value.as_str()).is_some_and(|store| store != "0" && store != crate::containers::DEFAULT_STORE) => {
                    let store = details.get("storeId").and_then(|value| value.as_str()).unwrap_or_default().to_string();
                    let text = |key: &str| details.get(key).and_then(|value| value.as_str()).map(str::to_string);
                    match op.as_str() {
                        "get" | "getAll" => {
                            let urls: Vec<String> = text("url").into_iter().chain(text("domain").map(|domain| format!("https://{}/", domain.trim_start_matches('.')))).collect();
                            let name = text("name");
                            let single = op == "get";
                            let mut servo_list: Vec<serde_json::Value> = Vec::new();
                            for url in urls.iter().filter_map(|url| Url::parse(url).ok()) {
                                for cookie in self.servo.site_data_manager().cookies_for_url_in_partition(url.clone(), servo::CookieSource::HTTP, Some(&store)) {
                                    let mut value = cookie_json(&cookie, &url);
                                    value["storeId"] = serde_json::json!(store);
                                    servo_list.push(value);
                                }
                            }
                            chromium::visit_cookies_in(urls, Some(&store), Box::new(move |list| {
                                let mut merged = servo_list;
                                for cookie in list {
                                    if !merged.iter().any(|known| known["name"] == cookie["name"] && known["path"] == cookie["path"]) {
                                        merged.push(cookie);
                                    }
                                }
                                let list: Vec<serde_json::Value> = merged.into_iter().filter(|cookie| name.as_ref().is_none_or(|name| cookie["name"] == name.as_str())).collect();
                                crate::extensions::finish_request(id, if single { serde_json::json!({ "r": list.into_iter().next() }) } else { serde_json::json!({ "r": list }) });
                            }));
                        },
                        "set" | "remove" => {
                            let url = text("url").unwrap_or_default();
                            let name = text("name").unwrap_or_default();
                            let value = text("value").unwrap_or_default();
                            chromium::mirror_cookie_in(chromium::CookieChange {
                                url: &url,
                                name: &name,
                                value: &value,
                                domain: text("domain").as_deref(),
                                path: text("path").as_deref().unwrap_or("/"),
                                secure: details.get("secure").and_then(|value| value.as_bool()).unwrap_or(false),
                                http_only: details.get("httpOnly").and_then(|value| value.as_bool()).unwrap_or(false),
                                expires: details.get("expirationDate").and_then(|value| value.as_f64()),
                                remove: op == "remove",
                            }, Some(&store));
                            if let Ok(parsed) = Url::parse(&url) {
                                let mut built = cookie::Cookie::build((name.clone(), if op == "remove" { String::new() } else { value.clone() })).path(text("path").unwrap_or_else(|| "/".into()));
                                if let Some(domain) = text("domain") {
                                    built = built.domain(domain);
                                }
                                if op == "remove" {
                                    built = built.max_age(cookie::time::Duration::seconds(-1));
                                } else if let Some(seconds) = details.get("expirationDate").and_then(|value| value.as_f64()) {
                                    if let Ok(time) = cookie::time::OffsetDateTime::from_unix_timestamp(seconds as i64) {
                                        built = built.expires(time);
                                    }
                                }
                                self.servo.site_data_manager().set_cookie_for_url_in_partition(parsed, built.build().into_owned(), Some(&store), None);
                            }
                            let cookie = serde_json::json!({ "name": name, "value": value, "domain": url::Url::parse(&url).ok().and_then(|url| url.host_str().map(str::to_string)).unwrap_or_default(), "path": text("path").unwrap_or_else(|| "/".into()), "storeId": store });
                            crate::extensions::cookie_changed(None, cookie.clone(), op == "remove", "explicit");
                            crate::extensions::finish_request(id, serde_json::json!({ "r": if op == "remove" { serde_json::json!({ "url": url, "name": name, "storeId": store }) } else { cookie } }));
                        },
                        _ => crate::extensions::finish_request(id, extension_cookies(&self.servo, &op, &details)),
                    }
                },
                crate::extensions::HostRequest::Cookies(id, op, details) => {
                    let result = extension_cookies(&self.servo, &op, &details);
                    if op == "get" || op == "getAll" {
                        let urls: Vec<String> = match details.get("url").and_then(|value| value.as_str()) {
                            Some(url) => vec![url.to_string()],
                            None => details.get("domain").and_then(|value| value.as_str()).map(|domain| vec![format!("https://{}/", domain.trim_start_matches('.')), format!("http://{}/", domain.trim_start_matches('.'))]).unwrap_or_default(),
                        };
                        let name = details.get("name").and_then(|value| value.as_str()).map(str::to_string);
                        chromium::visit_cookies(urls, Box::new(move |extra| {
                            let mut result = result;
                            let extra: Vec<serde_json::Value> = extra.into_iter().filter(|cookie| name.as_ref().is_none_or(|name| cookie["name"] == name.as_str())).collect();
                            if op == "get" {
                                if result["r"].is_null() {
                                    if let Some(first) = extra.into_iter().next() {
                                        result["r"] = first;
                                    }
                                }
                            } else if let Some(list) = result["r"].as_array_mut() {
                                for cookie in extra {
                                    if !list.iter().any(|known| known["name"] == cookie["name"] && known["domain"].as_str().map(|domain| domain.trim_start_matches('.')) == cookie["domain"].as_str().map(|domain| domain.trim_start_matches('.')) && known["path"] == cookie["path"]) {
                                        list.push(cookie);
                                    }
                                }
                            }
                            crate::extensions::finish_request(id, result);
                        }));
                    } else {
                        crate::extensions::finish_request(id, result);
                    }
                },
                crate::extensions::HostRequest::StopOffscreen(host) => {
                    drop(self.ext_offscreen.borrow_mut().remove(&host));
                },
                crate::extensions::HostRequest::StopBackground(host) => {
                    drop(self.ext_bgs.borrow_mut().remove(&host));
                    drop(self.ext_offscreen.borrow_mut().remove(&host));
                    crate::extensions::background_stopped(&host);
                },
                crate::extensions::HostRequest::Download(url, _) => {
                    if let Ok(url) = Url::parse(&url) {
                        self.open_tab(url);
                    }
                },
            }
        }
    }

    pub fn location_prompt(&self) -> Option<String> {
        let active = self.active()?.id();
        let views: HashSet<WebViewId> = self.servo_views().iter().map(|view| view.id()).collect();
        let mut prompts = self.prompts.borrow_mut();
        prompts.retain(|(id, _, _)| views.contains(id));
        prompts.iter().find(|(id, _, _)| *id == active).map(|(_, site, _)| site.clone())
    }

    pub fn answer_location(&self, allow: bool) {
        let Some(active) = self.active().map(|view| view.id()) else {
            return;
        };
        let answered: Vec<(WebViewId, String, servo::PermissionRequest)> = {
            let mut prompts = self.prompts.borrow_mut();
            let Some(site) = prompts.iter().find(|(id, _, _)| *id == active).map(|(_, site, _)| site.clone()) else {
                return;
            };
            let (matching, rest): (Vec<_>, Vec<_>) = prompts.drain(..).partition(|(_, known, _)| *known == site);
            *prompts = rest;
            if let Err(error) = self.permissions.borrow_mut().set_location(&site, allow) {
                self.notices.borrow_mut().push(format!("The location choice could not be saved: {error}"));
            }
            matching
        };
        for (_, _, request) in answered {
            if allow {
                request.allow();
            } else {
                request.deny();
            }
        }
        self.window.request_redraw();
    }

    pub fn apply_blocker_decisions(&self) {
        let decisions: Vec<(u64, crate::ubo::Decision)> = std::mem::take(&mut *self.ubo_decisions.lock().unwrap());
        for (id, decision) in decisions {
            let Some(load) = self.ubo_loads.borrow_mut().remove(&id) else {
                continue;
            };
            finish_load(load, decision);
        }
    }

    fn poll_ubo(&self) {
        if !crate::ubo::available() {
            return;
        }
        if crate::ubo::enabled() && self.ubo_bg.borrow().is_none() && crate::ubo::mark_started() {
            if let Ok(url) = Url::parse(crate::ubo::BACKGROUND_URL) {
                let webview = WebViewBuilder::new(&self.servo, self.rendering_context()).url(url).hidpi_scale_factor(self.scale()).delegate(self.me()).build();
                webview.hide();
                *self.ubo_bg.borrow_mut() = Some(webview);
            }
        }
        self.apply_blocker_decisions();
        let views = self.servo_views();
        let mut keys: HashSet<String> = views.iter().map(|view| servo_key(view.id())).collect();
        let mut pages = Vec::new();
        for tab in self.tabs.borrow().iter() {
            if let Content::Chromium(page) = &tab.content {
                if let Some(key) = page.blocker_key() {
                    keys.insert(key.clone());
                    pages.push((key, page.url().map(|url| url.to_string()), page.title(), page.shared.loading.get()));
                }
            }
        }
        {
            let mut known = self.ubo_known.borrow_mut();
            for key in keys.difference(&known.clone()) {
                crate::ubo::tab_opened(key);
                if let Some(view) = views.iter().find(|view| servo_key(view.id()) == *key) {
                    let url = view.url().map(|url| url.to_string());
                    crate::ubo::tab_updated(key, url.as_deref(), view.page_title().as_deref(), Some(is_loading(view)));
                }
            }
            for key in known.difference(&keys) {
                crate::ubo::tab_closed(key);
            }
            *known = keys;
        }
        for (key, url, title, loading) in &pages {
            crate::ubo::tab_updated(key, url.as_deref(), Some(title.as_str()).filter(|title| !title.is_empty()), Some(*loading));
        }
        if let Some(active) = self.active() {
            crate::ubo::tab_activated(&servo_key(active.id()));
        } else if let Some(key) = self.active_chromium().and_then(|page| page.blocker_key()) {
            crate::ubo::tab_activated(&key);
        }
        for request in crate::ubo::take_requests() {
            match request {
                crate::ubo::HostRequest::OpenTab(url) => {
                    if let Ok(url) = Url::parse(&url) {
                        self.open_tab(url);
                    }
                },
                crate::ubo::HostRequest::Navigate(id, url) => {
                    let key = crate::ubo::tab_key(id);
                    if let (Some(view), Ok(url)) = (views.iter().find(|view| Some(servo_key(view.id())) == key), Url::parse(&url)) {
                        view.load(url);
                    }
                },
                crate::ubo::HostRequest::Reload(id) => {
                    let key = crate::ubo::tab_key(id);
                    if let Some(view) = views.iter().find(|view| Some(servo_key(view.id())) == key) {
                        view.reload();
                    }
                },
                crate::ubo::HostRequest::Close(id) => {
                    let key = crate::ubo::tab_key(id);
                    let index = self.tabs.borrow().iter().position(|tab| match &tab.content {
                        Content::Web(view) => Some(servo_key(view.id())) == key,
                        Content::Chromium(page) => page.blocker_key().is_some() && page.blocker_key() == key,
                        _ => false,
                    });
                    if let Some(index) = index {
                        self.close_tab(index);
                    }
                },
            }
        }
    }

    pub fn poll_chromium(&self) {
        self.poll_ubo();
        self.poll_extensions();
        let scripts: Vec<(WebView, String)> = self.pending_scripts.borrow_mut().drain(..).collect();
        for (webview, script) in scripts {
            webview.evaluate_javascript(script, |_| {});
        }
        self.run_probes();
        let mut opened = Vec::new();
        let mut sources = Vec::new();
        for tab in self.tabs.borrow().iter() {
            if let Content::Chromium(page) = &tab.content {
                page.apply_site_zoom();
                if let Some(look) = self.look_for(page.url().as_ref()) {
                    page.apply_look(look);
                }
                if page.print_pending.get() && page.ready() && !page.shared.loading.get() {
                    page.print_pending.set(false);
                    page.print();
                }
                if let Some(printed) = page.shared.printed.borrow_mut().take() {
                    match printed {
                        Some(path) => {
                            if std::env::var_os("MIMIR_TEST").is_none() {
                                crate::downloads::open(&path);
                            }
                            self.notices.borrow_mut().push(format!(
                                "Mimir made a PDF of the page and opened it in your PDF viewer; print it from there. The file is {}.",
                                path.display()
                            ));
                        },
                        None => self.notices.borrow_mut().push("Chromium could not prepare the page for printing.".into()),
                    }
                }
                let container = page.shared.container.borrow().clone();
                opened.extend(page.shared.opened.borrow_mut().drain(..).map(|(url, background)| (url, background, container.clone())));
                if let Some(text) = page.shared.source.borrow_mut().take() {
                    let label = page.url().map(|url| format!("Source of {}", display_url(&url))).unwrap_or_else(|| "Page source".into());
                    sources.push((text, label));
                }
            }
        }
        let hit = self.active_chromium().and_then(|page| page.shared.hit.borrow_mut().take());
        if let Some(hit) = hit {
            *self.page_menu.borrow_mut() = Some(PendingMenu { hit, servo: None, dock: None });
        }
        for side in self.dock_sides() {
            let hit = self.dock_chromium(side).and_then(|page| page.shared.hit.borrow_mut().take());
            if let Some(hit) = hit {
                *self.page_menu.borrow_mut() = Some(PendingMenu { hit, servo: None, dock: Some(side) });
            }
        }
        for (url, background, container) in opened {
            if container.is_some() {
                self.open_tab_in(url, container, background);
            } else if background {
                self.open_tab_background(url);
            } else {
                self.open_tab(url);
            }
        }
        for (text, label) in sources {
            let editor = Editor::from_text(self.next_id(), text, "html", label);
            self.open_editor(editor);
        }
        let handoffs: Vec<(WebViewId, Url)> = self.handoffs.borrow_mut().drain(..).collect();
        for (id, url) in handoffs {
            let index = self
                .tabs
                .borrow()
                .iter()
                .position(|tab| matches!(&tab.content, Content::Web(webview) if webview.id() == id));
            if let Some(index) = index {
                let made = match self.container_at(index) {
                    Some(container) => self.new_container_chromium(&url, &container),
                    None => self.new_chromium_page(&url),
                };
                if let Some(content) = made {
                    if let Some(tab) = self.tabs.borrow_mut().get_mut(index) {
                        tab.content = content;
                    }
                    self.activate(self.active.get());
                }
            }
        }
    }

    pub fn open_settings(&self) {
        let existing = self.tabs.borrow().iter().position(|tab| matches!(tab.content, Content::Settings));
        match existing {
            Some(index) => self.activate(index),
            None => self.add(Content::Settings),
        }
    }

    pub fn settings_active(&self) -> bool {
        matches!(self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content), Some(Content::Settings))
    }

    pub fn session_state(&self) -> (Vec<Url>, usize) {
        let active = self.active.get();
        let mut urls = Vec::new();
        let mut chosen = 0;
        for (index, tab) in self.tabs.borrow().iter().enumerate() {
            let url = match &tab.content {
                Content::Web(webview) => webview.url(),
                Content::Chromium(page) => page.url(),
                _ => None,
            };
            if let Some(url) = url.filter(|url| url.as_str() != "about:blank") {
                if index <= active {
                    chosen = urls.len();
                }
                urls.push(url);
            }
        }
        (urls, chosen)
    }

    pub fn open_internal(&self, page: Internal) {
        let existing = self.tabs.borrow().iter().position(|tab| matches!(tab.content, Content::Internal(kind) if kind == page));
        match existing {
            Some(index) => self.activate(index),
            None => self.add(Content::Internal(page)),
        }
    }

    pub fn special_address(&self) -> Option<&'static str> {
        match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Settings) => Some("about:settings"),
            Some(Content::Downloads) => Some("about:downloads"),
            _ => None,
        }
    }

    pub fn internal_active(&self) -> Option<Internal> {
        match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Internal(page)) => Some(*page),
            _ => None,
        }
    }

    pub fn web_tabs(&self) -> Vec<(String, Url)> {
        let infos = self.infos();
        (0..self.count())
            .filter_map(|index| {
                let url = self.url_at(index)?;
                history_url(&url).then(|| (infos.get(index).map(|info| info.label.clone()).unwrap_or_default(), url))
            })
            .collect()
    }

    pub fn save_page(&self) {
        if let Some(page) = self.active_chromium() {
            if let Some(url) = page.url() {
                crate::downloads::ask_once();
                page.download(&url);
            }
            return;
        }
        let Some(webview) = self.active() else {
            return;
        };
        let Some(url) = webview.url().filter(|url| url.as_str() != "about:blank") else {
            return;
        };
        let title = webview.page_title().filter(|title| !title.trim().is_empty());
        let base = title.unwrap_or_else(|| crate::downloads::name_from_url(&url));
        let mut name = crate::downloads::clean_name(&base);
        let lower = name.to_lowercase();
        if !lower.ends_with(".html") && !lower.ends_with(".htm") {
            name.push_str(".html");
        }
        let me = self.me();
        webview.evaluate_javascript(SOURCE_SCRIPT, move |result| {
            match result {
                Ok(JSValue::String(text)) => me.saves.borrow_mut().push((text, name)),
                _ => me.notices.borrow_mut().push("The page could not be read for saving.".into()),
            }
            me.window.request_redraw();
        });
    }

    pub fn print(&self) -> Outcome {
        if let Some(page) = self.active_chromium() {
            page.print();
            return Outcome::Done;
        }
        if self.active().is_some() && self.page_state().url.is_some() {
            return Outcome::NeedsChromium;
        }
        Outcome::Nothing
    }

    pub fn print_in_chromium(&self) {
        let Some(url) = self.page_state().url else {
            return;
        };
        if let Some(content) = self.new_chromium_page(&url) {
            if let Content::Chromium(page) = &content {
                page.print_pending.set(true);
            }
            self.add_next(content);
        }
    }

    pub fn focused_web(&self) -> Option<WebView> {
        if let Some(side) = self.focus_side() {
            if let Some((webview, _)) = self.dock_web(side) {
                return Some(webview);
            }
            if self.dock_chromium(side).is_some() {
                return None;
            }
        }
        self.active()
    }

    pub fn requests_for(&self, webview: &WebView) -> Vec<crate::devtools::Request> {
        self.request_logs.borrow().get(&webview.id()).cloned().unwrap_or_default()
    }

    pub fn console_for(&self, webview: &WebView) -> Vec<crate::devtools::LogLine> {
        self.console_logs.borrow().get(&webview.id()).cloned().unwrap_or_default()
    }

    pub fn open_devtools(&self) -> Outcome {
        let chromium = match self.focus_side() {
            Some(side) => self.dock_chromium(side).map(|page| page.show_devtools()),
            None => None,
        }
        .or_else(|| self.active_chromium().map(|page| page.show_devtools()));
        match chromium {
            Some(true) => return Outcome::Done,
            Some(false) => {
                self.notices.borrow_mut().push("Chromium could not open its developer tools for this tab.".into());
                return Outcome::Nothing;
            },
            None => {},
        }
        let mut panel = self.devtools_panel.borrow_mut();
        if let Some(tools) = panel.take() {
            tools.close();
            return Outcome::Done;
        }
        match self.focused_web() {
            Some(webview) => {
                *panel = Some(crate::devtools::DevTools::new(webview));
                Outcome::Done
            },
            None => Outcome::Nothing,
        }
    }

    pub fn inspect_in_chromium(&self) {
        let Some(url) = self.page_state().url else {
            return;
        };
        if let Some(content) = self.new_chromium_page(&url) {
            self.add_next(content);
            self.open_devtools();
        }
    }

    fn add_next(&self, content: Content) {
        let index = {
            let mut tabs = self.tabs.borrow_mut();
            let at = (self.active.get() + 1).min(tabs.len());
            tabs.insert(at, Tab { content });
            at
        };
        self.activate(index);
    }

    fn any_chromium_page(&self, work: impl FnOnce(&Page)) -> bool {
        let tabs = self.tabs.borrow();
        let page = tabs.iter().find_map(|tab| match &tab.content {
            Content::Chromium(page) if page.ready() => Some(page),
            _ => None,
        });
        match page {
            Some(page) => {
                work(page);
                true
            },
            None => {
                drop(tabs);
                chromium::with_scratch_page(self.chromium_wake.clone(), work)
            },
        }
    }

    fn start_chromium(&self) -> bool {
        chromium::runtime_dir().is_some() && chromium::start(self.pump_due.clone(), self.chromium_wake.clone()).is_ok()
    }

    pub fn clear_browsing_data(&self, since: Option<u64>, cookies: bool, cache: bool, origins: &[String]) -> Vec<String> {
        let mut problems = Vec::new();
        if cookies {
            let manager = self.servo.site_data_manager();
            manager.clear_cookies(None);
            let sites: Vec<String> = manager.site_data(StorageType::all()).iter().map(|site| site.name()).collect();
            let names: Vec<&str> = sites.iter().map(String::as_str).collect();
            manager.clear_site_data(&names, StorageType::all());
        }
        if cache {
            self.servo.network_manager().clear_cache();
        }
        if !cookies && !cache {
            return problems;
        }
        if !chromium::started() && since.is_none() {
            if let Some(profile) = crate::instance::chromium_dir() {
                let mut names: Vec<&str> = Vec::new();
                if cookies {
                    names.extend(["Default/Cookies", "Default/Cookies-journal", "Default/Local Storage", "Default/Session Storage", "Default/IndexedDB", "Default/Service Worker", "Default/WebStorage", "Default/shared_proto_db"]);
                }
                if cache {
                    names.extend(["Default/Cache", "Default/Code Cache", "Default/GPUCache", "Default/DawnGraphiteCache", "Default/DawnWebGPUCache", "GrShaderCache", "ShaderCache", "GraphiteDawnCache"]);
                }
                for name in names {
                    let path = profile.join(name);
                    let result = if path.is_dir() { std::fs::remove_dir_all(&path) } else if path.exists() { std::fs::remove_file(&path) } else { Ok(()) };
                    if let Err(error) = result {
                        problems.push(format!("{}: {error}", path.display()));
                    }
                }
            }
            return problems;
        }
        if !self.start_chromium() {
            return problems;
        }
        if cookies && !chromium::clear_cookies(since, None) {
            problems.push("Chromium's cookies could not be cleared".into());
        }
        let origins = origins.to_vec();
        let worked = self.any_chromium_page(move |page| {
            if cache {
                page.devtools_method("Network.clearBrowserCache", &[]);
            }
            if cookies {
                for origin in &origins {
                    page.devtools_method("Storage.clearDataForOrigin", &[("origin", origin), ("storageTypes", SITE_STORAGE)]);
                }
            }
        });
        if !worked {
            problems.push("Chromium's cache and site storage could not be reached".into());
        }
        problems
    }

    pub fn clear_site_cookies(&self) -> Option<String> {
        let url = self.page_state().url?;
        let host = url.host_str()?.to_lowercase();
        let site = host.strip_prefix("www.").unwrap_or(&host).to_string();
        let labels: Vec<&str> = host.split('.').collect();
        let candidates: Vec<String> = (0..labels.len().saturating_sub(1)).map(|start| labels[start..].join(".")).collect();
        let names: Vec<&str> = candidates.iter().map(String::as_str).collect();
        self.servo.site_data_manager().clear_site_data(&names, StorageType::all());
        if self.start_chromium() {
            chromium::clear_cookies(None, Some(site.clone()));
            let origin = url.origin().ascii_serialization();
            self.any_chromium_page(move |page| {
                page.devtools_method("Storage.clearDataForOrigin", &[("origin", &origin), ("storageTypes", "all")]);
            });
        }
        Some(site)
    }

    pub fn open_tab_background(&self, url: Url) {
        let content = match self.chromium_page(&url) {
            Some(content) => content,
            None => {
                let webview = self.build_webview(url);
                webview.hide();
                Content::Web(webview)
            },
        };
        let active = self.active.get();
        self.tabs.borrow_mut().push(Tab { content });
        self.activate(active);
    }

    pub fn zoom(&self, step: i32) {
        let current = self.page_state().zoom;
        let next = if step == 0 {
            1.0
        } else if step > 0 {
            ZOOM_STEPS.iter().copied().find(|level| *level > current + 0.001).unwrap_or(current)
        } else {
            ZOOM_STEPS.iter().rev().copied().find(|level| *level < current - 0.001).unwrap_or(current)
        };
        let side = self.focus_side();
        if let Some(page) = side.and_then(|side| self.dock_chromium(side)) {
            page.set_zoom(next);
        } else if let Some((webview, _)) = side.and_then(|side| self.dock_web(side)) {
            webview.set_page_zoom(next);
        } else if let Some(page) = self.active_chromium() {
            page.set_zoom(next);
        } else if let Some(webview) = self.active() {
            webview.set_page_zoom(next);
        } else {
            return;
        }
        if let Some(url) = self.page_state().url {
            crate::zoom::set(&url, next);
        }
        self.window.request_redraw();
    }

    pub fn find(&self, query: &str, direction: i32, match_case: bool) {
        if let Some(page) = self.active_chromium() {
            page.find(query, direction >= 0, match_case);
            return;
        }
        let Some(webview) = self.active() else {
            return;
        };
        let script = format!(
            "{}({},{},{})",
            FIND_SCRIPT,
            js_string(query),
            direction,
            if match_case { "true" } else { "false" }
        );
        let me = self.me();
        webview.evaluate_javascript(script, move |result| {
            let status = match result {
                Ok(JSValue::Array(values)) => match values.as_slice() {
                    [JSValue::Number(current), JSValue::Number(total)] => Some((*current as usize, *total as usize)),
                    _ => None,
                },
                _ => None,
            };
            me.find_status.set(status);
            me.window.request_redraw();
        });
    }

    pub fn find_result(&self) -> Option<(usize, usize)> {
        match self.active_chromium() {
            Some(page) => page.shared.find.get(),
            None => self.find_status.get(),
        }
    }

    pub fn end_find(&self) {
        if let Some(page) = self.active_chromium() {
            page.end_find();
            return;
        }
        self.find_status.set(None);
        if let Some(webview) = self.active() {
            webview.evaluate_javascript(
                "(function(){var s=window.getSelection();if(s){s.removeAllRanges();}window.__mimirFind=undefined;return null;})()",
                |_| {},
            );
        }
    }

    pub fn link_at(&self, x: f32, y: f32, then: impl FnOnce(&Browser, Option<Url>) + 'static) {
        let Some(webview) = self.active() else {
            return;
        };
        let scale = self.window.scale_factor() as f32 * webview.page_zoom();
        let script = format!(
            "(function(x,y){{var e=document.elementFromPoint(x,y);var a=e&&e.closest?e.closest('a[href]'):null;return a?a.href:null;}})({},{})",
            x / scale,
            y / scale
        );
        let me = self.me();
        webview.evaluate_javascript(script, move |result| {
            let url = match result {
                Ok(JSValue::String(href)) => Url::parse(&href).ok(),
                _ => None,
            };
            then(&me, url);
        });
    }

    pub fn view_source(&self) {
        if let Some(page) = self.active_chromium() {
            page.request_source();
            return;
        }
        let Some(webview) = self.active() else {
            return;
        };
        let label = webview.url().map(|url| format!("Source of {}", display_url(&url))).unwrap_or_else(|| "Page source".into());
        let me = self.me();
        webview.evaluate_javascript(
            "(function(){try{var x=new XMLHttpRequest();x.open('GET',location.href,false);x.send();return x.responseText;}catch(e){return document.documentElement.outerHTML;}})()",
            move |result| {
                let text = match result {
                    Ok(JSValue::String(text)) => text,
                    _ => "The page source could not be read.".into(),
                };
                let editor = Editor::from_text(me.next_id(), text, "html", label);
                me.open_editor(editor);
            },
        );
    }

    fn add_tool(&self, content: Content) {
        let blank = match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Web(webview)) => webview.url().is_none_or(|url| url.as_str() == "about:blank") && !webview.can_go_back(),
            _ => false,
        };
        if blank {
            self.replace_active(content);
        } else {
            self.add(content);
        }
    }

    pub fn open_terminal(&self, profile: Option<Profile>, password: Option<String>) {
        let terminal = Terminal::new(self.next_id(), profile, password);
        self.add_tool(Content::Terminal(Box::new(terminal)));
    }

    pub fn open_local_terminal(&self) {
        let terminal = Terminal::local(self.next_id());
        self.add_tool(Content::Terminal(Box::new(terminal)));
    }

    pub fn open_files(&self, profile: Option<Profile>, password: Option<String>) {
        let files = Files::new(self.next_id(), profile, password);
        self.add_tool(Content::Files(Box::new(files)));
    }

    pub fn open_desktop(&self, profile: Option<Profile>, password: Option<String>) {
        let desktop = Desktop::new(self.next_id(), profile, password);
        self.add_tool(Content::Desktop(Box::new(desktop)));
    }

    pub fn active_desktop(&self) -> Option<RefMut<'_, Desktop>> {
        let index = self.active.get();
        RefMut::filter_map(self.tabs.borrow_mut(), |tabs| match tabs.get_mut(index).map(|tab| &mut tab.content) {
            Some(Content::Desktop(desktop)) => Some(desktop.as_mut()),
            _ => None,
        })
        .ok()
    }

    pub fn active_terminal(&self) -> Option<RefMut<'_, Terminal>> {
        let index = self.active.get();
        RefMut::filter_map(self.tabs.borrow_mut(), |tabs| match tabs.get_mut(index).map(|tab| &mut tab.content) {
            Some(Content::Terminal(terminal)) => Some(terminal.as_mut()),
            _ => None,
        })
        .ok()
    }

    pub fn active_files(&self) -> Option<RefMut<'_, Files>> {
        let index = self.active.get();
        RefMut::filter_map(self.tabs.borrow_mut(), |tabs| match tabs.get_mut(index).map(|tab| &mut tab.content) {
            Some(Content::Files(files)) => Some(files.as_mut()),
            _ => None,
        })
        .ok()
    }

    pub fn tool_address(&self) -> Option<String> {
        match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Terminal(terminal)) => Some(terminal.address()),
            Some(Content::Files(files)) => Some(files.address()),
            Some(Content::Desktop(desktop)) => Some(desktop.address()),
            _ => None,
        }
    }

    pub fn zoom_tool(&self, step: i32) -> bool {
        match self.active_terminal() {
            Some(mut terminal) => {
                terminal.zoom(step);
                true
            },
            None => false,
        }
    }

    pub fn poll_tools(&self, ctx: &egui::Context) {
        let mut opens = Vec::new();
        let mut terminal_opens = Vec::new();
        let mut file_tabs = Vec::new();
        let mut tabs = self.tabs.borrow_mut();
        let mut docks = self.docks.borrow_mut();
        for content in tabs.iter_mut().map(|tab| &mut tab.content).chain(docks.iter_mut().map(|dock| &mut dock.content)) {
            match content {
                Content::Terminal(terminal) => {
                    terminal.poll(ctx);
                    terminal_opens.append(&mut terminal.opens);
                    file_tabs.extend(terminal.take_open_files());
                },
                Content::Files(files) => {
                    files.poll();
                    opens.extend(files.take_opens());
                },
                Content::Desktop(desktop) => desktop.poll(ctx),
                _ => {},
            }
        }
        let finished_tabs: Vec<usize> = tabs.iter().enumerate().filter(|(_, tab)| matches!(&tab.content, Content::Terminal(terminal) if terminal.finished)).map(|(index, _)| index).collect();
        let finished_docks: Vec<Side> = docks.iter().filter(|dock| matches!(&dock.content, Content::Terminal(terminal) if terminal.finished)).map(|dock| dock.side).collect();
        drop(tabs);
        drop(docks);
        for index in finished_tabs.into_iter().rev() {
            self.close_tab(index);
        }
        for side in finished_docks {
            self.close_dock(side);
        }
        for profile in terminal_opens {
            self.open_terminal(Some(profile), None);
        }
        for profile in file_tabs {
            self.open_files(Some(profile), None);
        }
        for path in opens {
            if !self.activate_path(&path) {
                if let Err(error) = self.open_path(&path) {
                    self.notices.borrow_mut().push(error);
                }
            }
        }
    }

    pub fn dockable(&self, index: usize) -> bool {
        matches!(
            self.tabs.borrow().get(index).map(|tab| &tab.content),
            Some(Content::Editor(_) | Content::Terminal(_) | Content::Files(_) | Content::Web(_) | Content::Chromium(_))
        )
    }

    pub fn is_servo_tab(&self, index: usize) -> bool {
        matches!(self.tabs.borrow().get(index).map(|tab| &tab.content), Some(Content::Web(_)))
    }

    fn take_tab(&self, index: usize) -> Option<Content> {
        let (content, remaining) = {
            let mut tabs = self.tabs.borrow_mut();
            if index >= tabs.len() {
                return None;
            }
            let tab = tabs.remove(index);
            (tab.content, tabs.len())
        };
        if remaining == 0 {
            self.open_tab(blank());
        } else {
            let active = self.active.get();
            let next = if active > index || active >= remaining { active.saturating_sub(1) } else { active };
            self.activate(next.min(remaining - 1));
        }
        Some(content)
    }

    pub fn dock(&self, index: usize, side: Side, surface: Option<Rc<OffscreenRenderingContext>>) {
        if !self.dockable(index) {
            return;
        }
        if self.docks.borrow().iter().any(|dock| dock.side == side) {
            self.undock(side);
        }
        let index = index.min(self.tabs.borrow().len().saturating_sub(1));
        if let Some(content) = self.take_tab(index) {
            let (content, surface) = match content {
                Content::Web(webview) => match (surface, webview.url()) {
                    (Some(surface), Some(url)) => {
                        let docked = self.build_webview_on(url, surface.clone());
                        docked.show();
                        (Content::Web(docked), Some(surface))
                    },
                    _ => (Content::Web(webview), None),
                },
                Content::Chromium(page) => {
                    page.set_visible(true);
                    (Content::Chromium(page), None)
                },
                other => (other, None),
            };
            self.docks.borrow_mut().push(Docked { side, content, surface });
            self.dock_shown.set(Some(side));
        }
        self.window.request_redraw();
    }

    pub fn dock_url(&self, url: Url, side: Side, surface: Rc<OffscreenRenderingContext>) {
        if self.docks.borrow().iter().any(|dock| dock.side == side) {
            self.undock(side);
        }
        let webview = self.build_webview_on(url, surface.clone());
        webview.show();
        self.docks.borrow_mut().push(Docked { side, content: Content::Web(webview), surface: Some(surface) });
        self.dock_shown.set(Some(side));
        self.window.request_redraw();
    }

    pub fn undock(&self, side: Side) {
        let position = self.docks.borrow().iter().position(|dock| dock.side == side);
        if let Some(position) = position {
            let dock = self.docks.borrow_mut().remove(position);
            let content = match dock.content {
                Content::Web(webview) if dock.surface.is_some() => match webview.url() {
                    Some(url) => Content::Web(self.build_webview(url)),
                    None => Content::Web(webview),
                },
                other => other,
            };
            self.add(content);
        }
    }

    pub fn move_dock(&self, from: Side, to: Side) {
        let mut docks = self.docks.borrow_mut();
        for dock in docks.iter_mut() {
            if dock.side == from {
                dock.side = to;
            } else if dock.side == to {
                dock.side = from;
            }
        }
        drop(docks);
        self.dock_shown.set(Some(to));
    }

    pub fn close_dock(&self, side: Side) -> bool {
        let dirty = self.docks.borrow().iter().any(|dock| dock.side == side && matches!(&dock.content, Content::Editor(editor) if editor.dirty));
        if dirty {
            self.undock(side);
            return false;
        }
        self.docks.borrow_mut().retain(|dock| dock.side != side);
        self.window.request_redraw();
        true
    }

    pub fn dock_sides(&self) -> Vec<Side> {
        let mut sides: Vec<Side> = self.docks.borrow().iter().map(|dock| dock.side).collect();
        sides.sort_by_key(|side| *side as u8);
        sides
    }

    pub fn dock_label(&self, side: Side) -> String {
        self.docks
            .borrow()
            .iter()
            .find(|dock| dock.side == side)
            .map(|dock| match &dock.content {
                Content::Web(webview) => web_label(webview),
                Content::Chromium(page) => {
                    let title = page.title();
                    if title.trim().is_empty() { page.url().map(|url| display_url(&url)).unwrap_or_default() } else { title }
                },
                Content::Editor(editor) => editor.title(),
                Content::Terminal(terminal) => terminal.label(),
                Content::Files(files) => files.label(),
                _ => String::new(),
            })
            .unwrap_or_default()
    }

    pub fn dock_web(&self, side: Side) -> Option<(WebView, Rc<OffscreenRenderingContext>)> {
        self.docks.borrow().iter().find(|dock| dock.side == side).and_then(|dock| match (&dock.content, &dock.surface) {
            (Content::Web(webview), Some(surface)) => Some((webview.clone(), surface.clone())),
            _ => None,
        })
    }

    pub fn dock_chromium(&self, side: Side) -> Option<Ref<'_, Page>> {
        Ref::filter_map(self.docks.borrow(), |docks| {
            docks.iter().find(|dock| dock.side == side).and_then(|dock| match &dock.content {
                Content::Chromium(page) => Some(page.as_ref()),
                _ => None,
            })
        })
        .ok()
    }

    pub fn dock_is_web(&self, side: Side) -> bool {
        self.docks.borrow().iter().any(|dock| dock.side == side && matches!(dock.content, Content::Web(_) | Content::Chromium(_)))
    }

    pub fn dock_navigate(&self, side: Side, step: i8) {
        if let Some((webview, _)) = self.dock_web(side) {
            match step {
                -1 => {
                    webview.go_back(1);
                },
                1 => {
                    webview.go_forward(1);
                },
                _ => webview.reload(),
            }
        } else if let Some(page) = self.dock_chromium(side) {
            match step {
                -1 => page.back(),
                1 => page.forward(),
                _ => page.reload(),
            }
        }
        self.window.request_redraw();
    }

    pub fn dock_editor(&self, side: Side) -> Option<RefMut<'_, Editor>> {
        RefMut::filter_map(self.docks.borrow_mut(), |docks| {
            docks.iter_mut().find(|dock| dock.side == side).and_then(|dock| match &mut dock.content {
                Content::Editor(editor) => Some(editor.as_mut()),
                _ => None,
            })
        })
        .ok()
    }

    pub fn dock_terminal(&self, side: Side) -> Option<RefMut<'_, Terminal>> {
        RefMut::filter_map(self.docks.borrow_mut(), |docks| {
            docks.iter_mut().find(|dock| dock.side == side).and_then(|dock| match &mut dock.content {
                Content::Terminal(terminal) => Some(terminal.as_mut()),
                _ => None,
            })
        })
        .ok()
    }

    pub fn dock_files(&self, side: Side) -> Option<RefMut<'_, Files>> {
        RefMut::filter_map(self.docks.borrow_mut(), |docks| {
            docks.iter_mut().find(|dock| dock.side == side).and_then(|dock| match &mut dock.content {
                Content::Files(files) => Some(files.as_mut()),
                _ => None,
            })
        })
        .ok()
    }

    pub fn open_editor(&self, editor: Editor) {
        self.add(Content::Editor(Box::new(editor)));
    }

    pub fn editor_by_id(&self, id: u64) -> Option<RefMut<'_, Editor>> {
        let docked = RefMut::filter_map(self.docks.borrow_mut(), |docks| {
            docks.iter_mut().find_map(|dock| match &mut dock.content {
                Content::Editor(editor) if editor.id == id => Some(editor.as_mut()),
                _ => None,
            })
        });
        if let Ok(editor) = docked {
            return Some(editor);
        }
        RefMut::filter_map(self.tabs.borrow_mut(), |tabs| {
            tabs.iter_mut().find_map(|tab| match &mut tab.content {
                Content::Editor(editor) if editor.id == id => Some(editor.as_mut()),
                _ => None,
            })
        })
        .ok()
    }

    pub fn editor_list(&self) -> Vec<(u64, String)> {
        let mut list = Vec::new();
        self.with_editors(|editor| list.push((editor.id, editor.title())));
        list
    }

    pub fn open_editor_background(&self, editor: Editor) {
        self.tabs.borrow_mut().push(Tab { content: Content::Editor(Box::new(editor)) });
    }

    pub fn with_editors(&self, mut visit: impl FnMut(&Editor)) {
        for tab in self.tabs.borrow().iter() {
            if let Content::Editor(editor) = &tab.content {
                visit(editor);
            }
        }
        for dock in self.docks.borrow().iter() {
            if let Content::Editor(editor) = &dock.content {
                visit(editor);
            }
        }
    }

    pub fn editor_stamp(&self) -> u64 {
        let mut stamp = 0u64;
        self.with_editors(|editor| {
            stamp = stamp.wrapping_mul(1_000_003).wrapping_add(editor.id).wrapping_add(editor.view.version << 20).wrapping_add(editor.view.cursor.line as u64);
        });
        stamp
    }

    fn add(&self, content: Content) {
        let index = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.push(Tab { content });
            tabs.len() - 1
        };
        self.activate(index);
    }

    pub fn activate(&self, index: usize) {
        let tabs = self.tabs.borrow();
        if index >= tabs.len() {
            return;
        }
        self.active.set(index);
        for (i, tab) in tabs.iter().enumerate() {
            match &tab.content {
                Content::Web(webview) => {
                    if i == index {
                        webview.show();
                        webview.set_focused(true);
                    } else {
                        webview.set_focused(false);
                        webview.hide();
                    }
                },
                Content::Chromium(page) => page.set_visible(i == index),
                _ => {},
            }
        }
        self.window.request_redraw();
    }

    pub fn cycle(&self, step: isize) {
        let count = self.tabs.borrow().len() as isize;
        if count > 1 {
            let next = (self.active.get() as isize + step).rem_euclid(count);
            self.activate(next as usize);
        }
    }

    pub fn close_tab(&self, index: usize) {
        let remaining = {
            let mut tabs = self.tabs.borrow_mut();
            if index >= tabs.len() {
                return;
            }
            let tab = tabs.remove(index);
            let closed_url = match &tab.content {
                Content::Web(webview) => {
                    self.crashed.borrow_mut().remove(&webview.id());
                    webview.url()
                },
                Content::Chromium(page) => page.url(),
                _ => None,
            };
            {
                if let Some(url) = closed_url.filter(|url| url.as_str() != "about:blank") {
                    let mut closed = self.closed.borrow_mut();
                    closed.push(url);
                    if closed.len() > 25 {
                        closed.remove(0);
                    }
                }
            }
            tabs.len()
        };
        if remaining == 0 {
            self.open_tab(blank());
            return;
        }
        let active = self.active.get();
        let next = if active > index || active >= remaining { active.saturating_sub(1) } else { active };
        self.activate(next.min(remaining - 1));
    }

    pub fn shut_down(&self) {
        self.controls.borrow_mut().clear();
        drop(self.devtools_panel.borrow_mut().take());
        self.console_logs.borrow_mut().clear();
        self.request_logs.borrow_mut().clear();
        let docks = std::mem::take(&mut *self.docks.borrow_mut());
        drop(docks);
        let tabs = std::mem::take(&mut *self.tabs.borrow_mut());
        drop(tabs);
        crate::ubo::shutdown();
        crate::extensions::shutdown();
        self.ubo_loads.borrow_mut().clear();
        drop(self.ubo_bg.borrow_mut().take());
        self.ext_bgs.borrow_mut().clear();
        self.servo.spin_event_loop();
        chromium::stop();
        crate::torrent::shutdown();
    }

    pub fn has_closed(&self) -> bool {
        !self.closed.borrow().is_empty()
    }

    pub fn reopen_closed(&self) {
        let url = self.closed.borrow_mut().pop();
        if let Some(url) = url {
            self.open_tab(url);
        }
    }

    pub fn url_at(&self, index: usize) -> Option<Url> {
        match self.tabs.borrow().get(index).map(|tab| &tab.content) {
            Some(Content::Web(webview)) => webview.url().filter(|url| url.as_str() != "about:blank"),
            Some(Content::Chromium(page)) => page.url().filter(|url| url.as_str() != "about:blank"),
            _ => None,
        }
    }

    pub fn title_at(&self, index: usize) -> String {
        self.infos().get(index).map(|info| info.label.clone()).unwrap_or_default()
    }

    pub fn is_web(&self, index: usize) -> bool {
        matches!(self.tabs.borrow().get(index).map(|tab| &tab.content), Some(Content::Web(_) | Content::Chromium(_)))
    }

    pub fn reload_at(&self, index: usize) {
        match self.tabs.borrow().get(index).map(|tab| &tab.content) {
            Some(Content::Web(webview)) => webview.reload(),
            Some(Content::Chromium(page)) => page.reload(),
            _ => {},
        }
    }

    pub fn duplicate(&self, index: usize) {
        if let Some(url) = self.url_at(index) {
            self.open_tab(url);
        }
    }

    pub fn close_where(&self, keep: impl Fn(usize) -> bool) -> usize {
        let count = self.count();
        let mut skipped = 0;
        for index in (0..count).rev() {
            if keep(index) {
                continue;
            }
            if self.editor_at(index).is_some_and(|editor| editor.dirty) {
                skipped += 1;
                continue;
            }
            self.close_tab(index);
        }
        skipped
    }

    pub fn count(&self) -> usize {
        self.tabs.borrow().len()
    }

    pub fn active_index(&self) -> usize {
        self.active.get()
    }

    pub fn infos(&self) -> Vec<TabInfo> {
        self.tabs
            .borrow()
            .iter()
            .map(|tab| match &tab.content {
                Content::Web(webview) => TabInfo { label: web_label(webview), loading: is_loading(webview), chromium: false },
                Content::Chromium(page) => {
                    let title = page.title();
                    let label = if !title.trim().is_empty() {
                        title
                    } else {
                        page.url().map(|url| display_url(&url)).filter(|text| !text.is_empty()).unwrap_or_else(|| "New Tab".into())
                    };
                    TabInfo { label, loading: page.shared.loading.get(), chromium: true }
                },
                Content::Editor(editor) => TabInfo { label: editor.title(), loading: false, chromium: false },
                Content::Settings => TabInfo { label: "Settings".into(), loading: false, chromium: false },
                Content::Internal(page) => TabInfo { label: page.label().into(), loading: false, chromium: false },
                Content::Downloads => TabInfo { label: "Downloads".into(), loading: false, chromium: false },
                Content::Terminal(terminal) => TabInfo { label: terminal.label(), loading: false, chromium: false },
                Content::Files(files) => TabInfo { label: files.label(), loading: false, chromium: false },
                Content::Desktop(desktop) => TabInfo { label: desktop.label(), loading: false, chromium: false },
            })
            .collect()
    }

    pub fn active(&self) -> Option<WebView> {
        match self.tabs.borrow().get(self.active.get()).map(|tab| &tab.content) {
            Some(Content::Web(webview)) => Some(webview.clone()),
            _ => None,
        }
    }

    pub fn active_editor(&self) -> Option<RefMut<'_, Editor>> {
        let index = self.active.get();
        RefMut::filter_map(self.tabs.borrow_mut(), |tabs| match tabs.get_mut(index).map(|tab| &mut tab.content) {
            Some(Content::Editor(editor)) => Some(editor.as_mut()),
            _ => None,
        })
        .ok()
    }

    pub fn editor_at(&self, index: usize) -> Option<RefMut<'_, Editor>> {
        RefMut::filter_map(self.tabs.borrow_mut(), |tabs| match tabs.get_mut(index).map(|tab| &mut tab.content) {
            Some(Content::Editor(editor)) => Some(editor.as_mut()),
            _ => None,
        })
        .ok()
    }

    pub fn dirty_editors(&self) -> usize {
        let mut count = 0;
        self.with_editors(|editor| {
            if editor.dirty {
                count += 1;
            }
        });
        count
    }

    pub fn active_label(&self) -> String {
        self.infos().get(self.active.get()).map(|info| info.label.clone()).unwrap_or_default()
    }

    pub fn active_crashed(&self) -> bool {
        self.active().is_some_and(|webview| self.crashed.borrow().contains(&webview.id()))
    }

    pub fn recover_active(&self) {
        let index = self.active.get();
        let Some(webview) = self.active() else {
            return;
        };
        let url = webview.url().unwrap_or_else(blank);
        self.crashed.borrow_mut().remove(&webview.id());
        let replacement = self.build_webview(url);
        if let Some(tab) = self.tabs.borrow_mut().get_mut(index) {
            tab.content = Content::Web(replacement);
        }
        self.activate(index);
    }

    pub fn open_path(&self, path: &Path) -> Result<(), String> {
        let extension = path.extension().map(|extension| extension.to_string_lossy().to_lowercase()).unwrap_or_default();
        if crate::torrent::is_torrent_file(path) && crate::torrent::enabled() {
            return crate::torrent::add_file(path, &crate::downloads::folder()).map(|_| ());
        }
        if extension == "pdf" {
            let url = Url::from_file_path(path).map_err(|_| format!("{} is not a usable path", path.display()))?;
            match self.new_chromium_page(&url) {
                Some(content) => {
                    self.add(content);
                    return Ok(());
                },
                None => {
                    return Err(format!(
                        "{} is a PDF. PDFs open in Chromium, which is not available here.",
                        path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
                    ));
                },
            }
        }
        if matches!(extension.as_str(), "html" | "htm" | "xhtml" | "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "avif") {
            let url = Url::from_file_path(path).map_err(|_| format!("{} is not a usable path", path.display()))?;
            self.open_tab(url);
        } else {
            let editor = Editor::open(self.next_id(), path)?;
            self.open_editor(editor);
        }
        Ok(())
    }
}

impl WebViewDelegate for Browser {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.window.request_redraw();
    }

    fn request_permission(&self, webview: WebView, request: servo::PermissionRequest) {
        if !matches!(request.feature(), servo::PermissionFeature::Geolocation) {
            request.deny();
            return;
        }
        let Some(site) = webview.url().as_ref().and_then(engine::site_of) else {
            request.deny();
            return;
        };
        match self.permissions.borrow().location_for(&site) {
            Some(true) => return request.allow(),
            Some(false) => return request.deny(),
            None => {},
        }
        let mut prompts = self.prompts.borrow_mut();
        prompts.retain(|(id, known, _)| !(*id == webview.id() && *known == site));
        prompts.push((webview.id(), site, request));
        self.window.request_redraw();
    }

    fn notify_url_changed(&self, webview: WebView, url: Url) {
        let site = engine::site_of(&url);
        self.prompts.borrow_mut().retain(|(id, known, _)| *id != webview.id() || Some(known) == site.as_ref());
        if self.is_ubo_background(&webview) {
            return;
        }
        crate::ubo::tab_updated(&servo_key(webview.id()), Some(url.as_str()), None, None);
        crate::autofill::dismiss_tab(&servo_key(webview.id()));
        crate::history::visit(&url, None);
        self.apply_servo_look(&webview);
        let wanted = crate::zoom::get(&url);
        if (webview.page_zoom() - wanted).abs() > 0.001 {
            webview.set_page_zoom(wanted);
        }
        self.window.request_redraw();
    }

    fn notify_page_title_changed(&self, webview: WebView, title: Option<String>) {
        if let Some(title) = &title {
            crate::ubo::tab_updated(&servo_key(webview.id()), None, Some(title), None);
        }
        if let (Some(url), Some(title)) = (webview.url(), title) {
            crate::history::title(&url, &title);
        }
        self.window.request_redraw();
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        if self.is_ubo_background(&webview) {
            return;
        }
        self.window.request_redraw();
        crate::ubo::tab_updated(&servo_key(webview.id()), webview.url().as_ref().map(Url::as_str), None, Some(status != LoadStatus::Complete));
        if status != LoadStatus::Complete {
            return;
        }
        if self.look_for(webview.url().as_ref()).is_some_and(|look| look.force) {
            self.apply_servo_look(&webview);
        }
        if webview.url().is_some_and(|url| self.sites.borrow().may_learn(&url)) {
            let id = webview.id();
            let now = Instant::now();
            let mut probes = self.probes.borrow_mut();
            probes.retain(|(probe, _, _)| *probe != id);
            probes.push((id, now + std::time::Duration::from_millis(3000), false));
            probes.push((id, now + std::time::Duration::from_millis(9000), true));
        }
        let me = self.me.borrow().clone();
        let id = webview.id();
        webview.evaluate_javascript(UNKNOWN_CONTENT_SCRIPT, move |result| {
            let (Ok(JSValue::String(mime)), Some(browser)) = (result, me.upgrade()) else {
                return;
            };
            if !mime.is_empty() {
                browser.unknown_content(id, mime);
            }
        });
    }

    fn notify_history_changed(&self, _: WebView, _: Vec<Url>, _: usize) {
        self.window.request_redraw();
    }

    fn notify_cursor_changed(&self, webview: WebView, cursor: Cursor) {
        if self.active().is_some_and(|active| active.id() == webview.id()) {
            self.page_cursor.set(cursor_icon(cursor));
            self.window.request_redraw();
        }
    }

    fn notify_fullscreen_state_changed(&self, _webview: WebView, is_fullscreen: bool) {
        self.fullscreen_request.set(Some(is_fullscreen));
        self.window.request_redraw();
    }

    fn notify_crashed(&self, webview: WebView, reason: String, _backtrace: Option<String>) {
        eprintln!("mimir: page crashed: {reason}");
        self.crashed.borrow_mut().insert(webview.id());
        if let Some(url) = webview.url() {
            self.auto_switch(webview.id(), url, "Servo crashed on this page".into());
        }
        self.window.request_redraw();
    }

    fn notify_closed(&self, webview: WebView) {
        let index = self
            .tabs
            .borrow()
            .iter()
            .position(|tab| matches!(&tab.content, Content::Web(view) if view.id() == webview.id()));
        if let Some(index) = index {
            self.close_tab(index);
        }
    }

    fn load_web_resource(&self, webview: WebView, load: WebResourceLoad) {
        if self.is_ubo_background(&webview) {
            return;
        }
        let request = &load.request;
        let mut logs = self.request_logs.borrow_mut();
        let lines = logs.entry(webview.id()).or_default();
        if request.is_for_main_frame && !request.is_redirect {
            lines.clear();
        }
        let kind = format!("{:?}", request.destination).to_lowercase();
        lines.push(crate::devtools::Request {
            method: request.method.as_str().to_string(),
            url: request.url.as_str().to_string(),
            kind: if kind == "none" { "fetch".into() } else { kind },
            headers: request.headers.iter().map(|(name, value)| (name.as_str().to_string(), value.to_str().unwrap_or("(not text)").to_string())).collect(),
            main_frame: request.is_for_main_frame,
        });
        if lines.len() > 2000 {
            lines.drain(..500);
        }
        drop(logs);
        if !(crate::ubo::enabled() || crate::extensions::blocking_active()) || request.url.scheme() == crate::ubo::SCHEME || request.url.scheme() == crate::extensions::SCHEME {
            return;
        }
        {
            let kind = if request.is_for_main_frame { "main_frame" } else { ubo_request_kind(&format!("{:?}", request.destination).to_lowercase()) };
            let initiator = request.referrer_url.as_ref().map(|url| url.to_string()).or_else(|| webview.url().map(|url| url.to_string()));
            let info = crate::ubo::RequestInfo {
                tab: servo_key(webview.id()),
                url: request.url.to_string(),
                method: request.method.as_str().to_string(),
                kind,
                main_frame: request.is_for_main_frame,
                initiator,
            };
            let id = self.ubo_next.get();
            self.ubo_next.set(id + 1);
            let decisions = self.ubo_decisions.clone();
            let wake = self.chromium_wake.clone();
            let callback: Box<dyn FnOnce(crate::ubo::Decision) + Send> = Box::new(move |decision| {
                decisions.lock().unwrap().push((id, decision));
                wake();
            });
            if crate::ubo::check_request(info, callback).is_none() {
                self.ubo_loads.borrow_mut().insert(id, load);
            }
        }
    }

    fn show_console_message(&self, webview: WebView, level: ConsoleLogLevel, message: String) {
        {
            let mut logs = self.console_logs.borrow_mut();
            let lines = logs.entry(webview.id()).or_default();
            let level_name = match level {
                ConsoleLogLevel::Error => "error",
                ConsoleLogLevel::Warn => "warn",
                ConsoleLogLevel::Debug | ConsoleLogLevel::Trace => "debug",
                _ => "log",
            };
            lines.push(crate::devtools::LogLine { level: level_name.into(), text: message.clone() });
            if lines.len() > 3000 {
                lines.drain(..1000);
            }
        }
        if self.devtools_panel.borrow().is_some() {
            self.window.request_redraw();
        }
        if std::env::var_os("MIMIR_CONSOLE").is_some() || matches!(level, ConsoleLogLevel::Error) {
            let page = webview.url().map(|url| url.to_string()).unwrap_or_default();
            eprintln!("mimir console {level:?} [{page}]: {message}");
        }
    }

    fn show_embedder_control(&self, _webview: WebView, control: EmbedderControl) {
        let control = match control {
            EmbedderControl::ContextMenu(menu) => {
                let position = menu.position();
                let info = menu.element_info();
                let flags = info.flags;
                let enabled = |wanted: servo::ContextMenuAction| {
                    menu.items().iter().any(|item| matches!(item, servo::ContextMenuItem::Item { action, enabled: true, .. } if *action == wanted))
                };
                let hit = PageHit {
                    x: position.min.x as f32,
                    y: position.min.y as f32,
                    link: info.link_url.clone(),
                    image: info.image_url.clone(),
                    media: None,
                    selection: None,
                    editable: flags.contains(servo::ContextMenuElementInformationFlags::EditableText),
                    can_undo: false,
                    can_redo: false,
                    can_cut: enabled(servo::ContextMenuAction::Cut),
                    can_copy: enabled(servo::ContextMenuAction::Copy),
                    can_paste: enabled(servo::ContextMenuAction::Paste),
                    chromium: false,
                };
                let wants_selection = flags.contains(servo::ContextMenuElementInformationFlags::Selection);
                let dock = self.docks.borrow().iter().find(|dock| matches!(&dock.content, Content::Web(view) if view.id() == _webview.id())).map(|dock| dock.side);
                if let Some(old) = self.page_menu.borrow_mut().replace(PendingMenu { hit, servo: Some(menu), dock }) {
                    if let Some(menu) = old.servo {
                        menu.dismiss();
                    }
                }
                if wants_selection {
                    let me = self.me.borrow().clone();
                    _webview.evaluate_javascript("String(window.getSelection())", move |result| {
                        if let (Ok(JSValue::String(text)), Some(browser)) = (result, me.upgrade()) {
                            if let Some(pending) = browser.page_menu.borrow_mut().as_mut() {
                                if !text.trim().is_empty() {
                                    pending.hit.selection = Some(text);
                                }
                            }
                            browser.window.request_redraw();
                        }
                    });
                }
                self.window.request_redraw();
                return;
            },
            EmbedderControl::SelectElement(select) => Control::Select(select),
            EmbedderControl::ColorPicker(picker) => Control::Color(picker),
            EmbedderControl::FilePicker(picker) => Control::Files(picker),
            EmbedderControl::SimpleDialog(dialog) => {
                let value = match &dialog {
                    SimpleDialog::Prompt(prompt) => prompt.current_value().to_string(),
                    _ => String::new(),
                };
                Control::Dialog(dialog, value)
            },
            _ => return,
        };
        self.controls.borrow_mut().push(control);
        self.window.request_redraw();
    }

    fn hide_embedder_control(&self, _webview: WebView, id: EmbedderControlId) {
        let matches = self.page_menu.borrow().as_ref().and_then(|pending| pending.servo.as_ref()).is_some_and(|menu| menu.id() == id);
        if matches {
            self.page_menu.borrow_mut().take();
        }
        self.controls.borrow_mut().retain(|control| control.id() != Some(id));
        self.window.request_redraw();
    }

    fn request_navigation(&self, webview: WebView, request: NavigationRequest) {
        if request.url.scheme() == "magnet" {
            if crate::torrent::enabled() {
                crate::downloads::download(request.url.clone(), webview.url());
            } else {
                self.notices.borrow_mut().push("This is a BitTorrent link. Turn on BitTorrent in Settings > Downloads to open it.".into());
            }
            request.deny();
            self.window.request_redraw();
            return;
        }
        if crate::downloads::looks_like_download(&request.url) {
            crate::downloads::download(request.url.clone(), webview.url());
            request.deny();
            self.window.request_redraw();
            return;
        }
        let pdf = request.url.path().to_lowercase().ends_with(".pdf");
        if (pdf || self.sites.borrow().wants_chromium(&request.url)) && chromium::runtime_dir().is_some() {
            self.handoffs.borrow_mut().push((webview.id(), request.url.clone()));
            request.deny();
            self.window.request_redraw();
        } else {
            request.allow();
        }
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.rendering_context())
            .user_content_manager(self.user_content.clone())
            .hidpi_scale_factor(self.scale())
            .delegate(self.me())
            .build();
        self.add(Content::Web(webview));
    }
}

fn web_label(webview: &WebView) -> String {
    match (webview.page_title(), webview.url()) {
        (Some(title), _) if !title.trim().is_empty() => title,
        (_, Some(url)) if url.as_str() != "about:blank" => display_url(&url),
        _ => "New Tab".into(),
    }
}

pub fn is_loading(webview: &WebView) -> bool {
    matches!(webview.load_status(), LoadStatus::Started | LoadStatus::HeadParsed)
}

pub fn display_url(url: &Url) -> String {
    if url.as_str() == "about:blank" {
        return String::new();
    }
    percent_encoding::percent_decode_str(url.as_str())
        .decode_utf8()
        .map(|text| text.into_owned())
        .unwrap_or_else(|_| url.to_string())
}

fn cursor_icon(cursor: Cursor) -> Option<CursorIcon> {
    let Cursor::Named(named) = cursor else {
        return Some(CursorIcon::Default);
    };
    Some(match named {
        NamedCursor::None => return None,
        NamedCursor::Default => CursorIcon::Default,
        NamedCursor::Pointer => CursorIcon::Pointer,
        NamedCursor::ContextMenu => CursorIcon::ContextMenu,
        NamedCursor::Help => CursorIcon::Help,
        NamedCursor::Progress => CursorIcon::Progress,
        NamedCursor::Wait => CursorIcon::Wait,
        NamedCursor::Cell => CursorIcon::Cell,
        NamedCursor::Crosshair => CursorIcon::Crosshair,
        NamedCursor::Text => CursorIcon::Text,
        NamedCursor::VerticalText => CursorIcon::VerticalText,
        NamedCursor::Alias => CursorIcon::Alias,
        NamedCursor::Copy => CursorIcon::Copy,
        NamedCursor::Move => CursorIcon::Move,
        NamedCursor::NoDrop => CursorIcon::NoDrop,
        NamedCursor::NotAllowed => CursorIcon::NotAllowed,
        NamedCursor::Grab => CursorIcon::Grab,
        NamedCursor::Grabbing => CursorIcon::Grabbing,
        NamedCursor::EResize => CursorIcon::EResize,
        NamedCursor::NResize => CursorIcon::NResize,
        NamedCursor::NeResize => CursorIcon::NeResize,
        NamedCursor::NwResize => CursorIcon::NwResize,
        NamedCursor::SResize => CursorIcon::SResize,
        NamedCursor::SeResize => CursorIcon::SeResize,
        NamedCursor::SwResize => CursorIcon::SwResize,
        NamedCursor::WResize => CursorIcon::WResize,
        NamedCursor::EwResize => CursorIcon::EwResize,
        NamedCursor::NsResize => CursorIcon::NsResize,
        NamedCursor::NeswResize => CursorIcon::NeswResize,
        NamedCursor::NwseResize => CursorIcon::NwseResize,
        NamedCursor::ColResize => CursorIcon::ColResize,
        NamedCursor::RowResize => CursorIcon::RowResize,
        NamedCursor::AllScroll => CursorIcon::AllScroll,
        NamedCursor::ZoomIn => CursorIcon::ZoomIn,
        NamedCursor::ZoomOut => CursorIcon::ZoomOut,
    })
}

const ZOOM_STEPS: [f32; 16] = [0.3, 0.5, 0.67, 0.8, 0.9, 1.0, 1.1, 1.2, 1.33, 1.5, 1.7, 2.0, 2.4, 3.0, 4.0, 5.0];

const FIND_SCRIPT: &str = "(function(q,dir,cs){var st=window.__mimirFind||(window.__mimirFind={q:'',cs:false,i:-1});\
if(st.q!==q||st.cs!==cs){st.q=q;st.cs=cs;st.i=-1;}var root=document.body||document.documentElement;\
var sel=window.getSelection();if(!q||!root){if(sel){sel.removeAllRanges();}return [0,0];}\
var needle=cs?q:q.toLowerCase();var found=[];var walker=document.createTreeWalker(root,NodeFilter.SHOW_TEXT,null);var node;\
while((node=walker.nextNode())){var parent=node.parentElement;if(parent&&/^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE)$/.test(parent.tagName)){continue;}\
var text=cs?node.data:node.data.toLowerCase();var at=text.indexOf(needle);while(at!==-1){found.push([node,at]);at=text.indexOf(needle,at+needle.length);}}\
if(!found.length){st.i=-1;if(sel){sel.removeAllRanges();}return [0,0];}\
st.i=dir<0?(st.i-1+found.length)%found.length:(st.i+1)%found.length;\
var range=document.createRange();range.setStart(found[st.i][0],found[st.i][1]);range.setEnd(found[st.i][0],found[st.i][1]+q.length);\
if(sel){sel.removeAllRanges();sel.addRange(range);}var element=found[st.i][0].parentElement;\
if(element&&element.scrollIntoView){element.scrollIntoView({block:'center'});}return [st.i+1,found.length];})";

fn js_string(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn history_url(url: &Url) -> bool {
    crate::history::recordable(url)
}

const SOURCE_SCRIPT: &str = "(function(){try{var x=new XMLHttpRequest();x.open('GET',location.href,false);x.send();return x.responseText;}catch(e){return document.documentElement.outerHTML;}})()";

const SITE_STORAGE: &str = "local_storage,indexeddb,websql,cache_storage,service_workers,file_systems,shader_cache";

pub fn blank() -> Url {
    Url::parse("about:blank").expect("about:blank is a valid URL")
}

pub fn address_to_url(text: &str, search: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text.starts_with('/') || text.starts_with("~/") {
        let expanded = match text.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(rest)).unwrap_or_else(|| text.into()),
            None => std::path::PathBuf::from(text),
        };
        if let Ok(url) = Url::from_file_path(&expanded) {
            return Some(url);
        }
    }
    if let Ok(url) = Url::parse(text) {
        if matches!(url.scheme(), "http" | "https" | "file" | "about" | "data" | "mimir-ext") {
            return Some(url);
        }
    }
    if !text.contains(char::is_whitespace) && (text.contains('.') || text.starts_with("localhost")) {
        let host = text.split(['/', '?', '#']).next().unwrap_or_default();
        let bare = host.rsplit_once(':').filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit())).map(|(name, _)| name).unwrap_or(host);
        let local = bare == "localhost"
            || bare.ends_with(".localhost")
            || bare.ends_with(".local")
            || bare.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback() || ip.is_private() || ip.is_link_local());
        let scheme = if local { "http" } else { "https" };
        if let Ok(url) = Url::parse(&format!("{scheme}://{text}")) {
            return Some(url);
        }
    }
    let query: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
    Url::parse(&search.replace("%s", &query)).ok()
}

const UNKNOWN_CONTENT_SCRIPT: &str = "(() => { const b = document.body; if (!b || document.title || b.children.length !== 1) return ''; const m = /^Unknown content type \\((.+)\\)\\.$/.exec(b.innerText.trim()); return m ? m[1] : ''; })()";

fn cookie_json(cookie: &cookie::Cookie<'static>, url: &Url) -> serde_json::Value {
    let host = url.host_str().unwrap_or_default().to_string();
    let domain = cookie.domain().map(|domain| if domain.starts_with('.') { domain.to_string() } else { format!(".{domain}") });
    let expires = cookie.expires_datetime().map(|time| time.unix_timestamp() as f64);
    serde_json::json!({
        "name": cookie.name(), "value": cookie.value(),
        "domain": domain.clone().unwrap_or(host), "hostOnly": domain.is_none(),
        "path": cookie.path().unwrap_or("/"), "secure": cookie.secure().unwrap_or(false), "httpOnly": cookie.http_only().unwrap_or(false),
        "sameSite": match cookie.same_site() { Some(cookie::SameSite::Strict) => "strict", Some(cookie::SameSite::Lax) => "lax", Some(cookie::SameSite::None) => "no_restriction", None => "unspecified" },
        "session": expires.is_none(), "expirationDate": expires, "storeId": crate::containers::DEFAULT_STORE,
    })
}

fn extension_cookies(servo: &Servo, op: &str, details: &serde_json::Value) -> serde_json::Value {
    use serde_json::json;
    let manager = servo.site_data_manager();
    let text = |key: &str| details.get(key).and_then(|value| value.as_str()).map(str::to_string);
    let urls: Vec<Url> = match (text("url"), text("domain")) {
        (Some(url), _) => Url::parse(&url).into_iter().collect(),
        (None, Some(domain)) => {
            let domain = domain.trim_start_matches('.');
            ["https", "http"].iter().filter_map(|scheme| Url::parse(&format!("{scheme}://{domain}/")).ok()).collect()
        },
        (None, None) => manager.site_data(servo::StorageType::Cookies).iter().flat_map(|site| ["https", "http"].iter().filter_map(|scheme| Url::parse(&format!("{scheme}://{}/", site.name())).ok()).collect::<Vec<_>>()).collect(),
    };
    let collect = |urls: &[Url]| -> Vec<serde_json::Value> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for url in urls {
            for cookie in manager.cookies_for_url(url.clone(), servo::CookieSource::HTTP) {
                let value = cookie_json(&cookie, url);
                let key = format!("{}|{}|{}", value["name"], value["domain"], value["path"]);
                if seen.insert(key) {
                    out.push(value);
                }
            }
        }
        out
    };
    match op {
        "get" => {
            let name = text("name").unwrap_or_default();
            json!({ "r": collect(&urls).into_iter().find(|cookie| cookie["name"] == name.as_str()) })
        },
        "getAll" => {
            let name = text("name");
            let path = text("path");
            let list: Vec<serde_json::Value> = collect(&urls)
                .into_iter()
                .filter(|cookie| name.as_ref().is_none_or(|name| cookie["name"] == name.as_str()))
                .filter(|cookie| path.as_ref().is_none_or(|path| cookie["path"] == path.as_str()))
                .filter(|cookie| details.get("secure").and_then(|value| value.as_bool()).is_none_or(|secure| cookie["secure"] == secure))
                .filter(|cookie| details.get("session").and_then(|value| value.as_bool()).is_none_or(|session| cookie["session"] == session))
                .collect();
            json!({ "r": list })
        },
        "set" | "remove" => {
            let Some(url) = urls.first().cloned() else {
                return json!({ "error": "A valid url is required." });
            };
            let name = text("name").unwrap_or_default();
            let mut built = cookie::Cookie::build((name.clone(), if op == "set" { text("value").unwrap_or_default() } else { String::new() }));
            built = built.path(text("path").unwrap_or_else(|| "/".into()));
            if let Some(domain) = text("domain") {
                built = built.domain(domain);
            }
            if details.get("secure").and_then(|value| value.as_bool()) == Some(true) {
                built = built.secure(true);
            }
            if details.get("httpOnly").and_then(|value| value.as_bool()) == Some(true) {
                built = built.http_only(true);
            }
            match text("sameSite").as_deref() {
                Some("strict") => built = built.same_site(cookie::SameSite::Strict),
                Some("lax") => built = built.same_site(cookie::SameSite::Lax),
                Some("no_restriction") => built = built.same_site(cookie::SameSite::None),
                _ => {},
            }
            if op == "remove" {
                built = built.max_age(cookie::time::Duration::seconds(-1));
            } else if let Some(seconds) = details.get("expirationDate").and_then(|value| value.as_f64()) {
                if let Ok(time) = cookie::time::OffsetDateTime::from_unix_timestamp(seconds as i64) {
                    built = built.expires(time);
                }
            }
            let made = built.build().into_owned();
            let value = cookie_json(&made, &url);
            manager.set_cookie_for_url(url.clone(), made, None);
            chromium::mirror_cookie(chromium::CookieChange {
                url: url.as_str(),
                name: &name,
                value: value["value"].as_str().unwrap_or_default(),
                domain: text("domain").as_deref(),
                path: value["path"].as_str().unwrap_or("/"),
                secure: value["secure"].as_bool().unwrap_or(false),
                http_only: value["httpOnly"].as_bool().unwrap_or(false),
                expires: details.get("expirationDate").and_then(|value| value.as_f64()),
                remove: op == "remove",
            });
            crate::extensions::cookie_changed(None, value.clone(), op == "remove", "explicit");
            if op == "remove" {
                json!({ "r": { "url": url.as_str(), "name": name, "storeId": "0" } })
            } else {
                json!({ "r": value })
            }
        },
        "stores" => {
            let mut stores = vec![json!({ "id": crate::containers::DEFAULT_STORE, "tabIds": [] })];
            stores.extend(crate::containers::list().iter().map(|container| json!({ "id": container.id, "tabIds": [] })));
            json!({ "r": stores })
        },
        _ => json!({ "error": format!("cookies.{op} is not supported in Mimir yet.") }),
    }
}

fn servo_key(id: WebViewId) -> String {
    format!("s{id:?}")
}

fn ubo_request_kind(destination: &str) -> &'static str {
    match destination {
        "iframe" | "frame" | "document" => "sub_frame",
        "script" | "worker" | "sharedworker" | "serviceworker" | "audioworklet" | "paintworklet" | "json" => "script",
        "style" => "stylesheet",
        "image" => "image",
        "font" => "font",
        "audio" | "video" | "track" => "media",
        "object" | "embed" => "object",
        "none" | "" => "xmlhttprequest",
        "report" => "csp_report",
        _ => "other",
    }
}

fn finish_load(load: WebResourceLoad, decision: crate::ubo::Decision) {
    let url = load.request.url.clone().into_url();
    if let Some(target) = decision.redirect.as_deref() {
        if let Some((body, mime)) = crate::ubo::redirect_body(target) {
            let mut headers = http::HeaderMap::new();
            if let Ok(value) = http::HeaderValue::from_str(mime) {
                headers.insert(http::header::CONTENT_TYPE, value);
            }
            let mut intercepted = load.intercept(servo::WebResourceResponse::new(url).headers(headers));
            intercepted.send_body_data(body);
            intercepted.finish();
            return;
        }
        if let Ok(target) = Url::parse(target) {
            load.intercept(servo::WebResourceResponse::new(url).status_code(http::StatusCode::FOUND).headers({
                let mut headers = http::HeaderMap::new();
                if let Ok(value) = http::HeaderValue::from_str(target.as_str()) {
                    headers.insert(http::header::LOCATION, value);
                }
                headers
            })).finish();
            return;
        }
    }
    if decision.cancel {
        load.intercept(servo::WebResourceResponse::new(url)).cancel();
    }
}
