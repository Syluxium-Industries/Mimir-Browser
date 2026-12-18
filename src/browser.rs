// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::cell::{Cell, RefCell, RefMut};
use std::collections::HashSet;
use std::path::Path;
use std::rc::{Rc, Weak};

use euclid::Scale;
use servo::{
    ConsoleLogLevel, CreateNewWebViewRequest, Cursor, LoadStatus, NamedCursor, OffscreenRenderingContext,
    RenderingContext, Servo, WebView, WebViewBuilder, WebViewDelegate, WebViewId,
};
use url::Url;
use winit::window::{CursorIcon, Window};

use crate::editor::Editor;

pub enum Content {
    Web(WebView),
    Editor(Box<Editor>),
}

pub struct Tab {
    pub content: Content,
}

pub struct TabInfo {
    pub label: String,
    pub loading: bool,
}

pub struct Browser {
    pub window: Window,
    pub servo: Servo,
    pub offscreen: Rc<OffscreenRenderingContext>,
    tabs: RefCell<Vec<Tab>>,
    active: Cell<usize>,
    next_id: Cell<u64>,
    crashed: RefCell<HashSet<WebViewId>>,
    pub page_cursor: Cell<Option<CursorIcon>>,
    me: RefCell<Weak<Browser>>,
}

impl Browser {
    pub fn new(window: Window, servo: Servo, offscreen: Rc<OffscreenRenderingContext>) -> Rc<Self> {
        let browser = Rc::new(Self {
            window,
            servo,
            offscreen,
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(0),
            next_id: Cell::new(1),
            crashed: RefCell::new(HashSet::new()),
            page_cursor: Cell::new(Some(CursorIcon::Default)),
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
        WebViewBuilder::new(&self.servo, self.rendering_context())
            .url(url)
            .hidpi_scale_factor(self.scale())
            .delegate(self.me())
            .build()
    }

    pub fn open_tab(&self, url: Url) {
        let webview = self.build_webview(url);
        self.add(Content::Web(webview));
    }

    pub fn open_editor(&self, editor: Editor) {
        self.add(Content::Editor(Box::new(editor)));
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
            if let Content::Web(webview) = &tab.content {
                if i == index {
                    webview.show();
                    webview.set_focused(true);
                } else {
                    webview.set_focused(false);
                    webview.hide();
                }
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
            if let Content::Web(webview) = &tab.content {
                self.crashed.borrow_mut().remove(&webview.id());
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
                Content::Web(webview) => TabInfo { label: web_label(webview), loading: is_loading(webview) },
                Content::Editor(editor) => TabInfo { label: editor.title(), loading: false },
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
        self.tabs
            .borrow()
            .iter()
            .filter(|tab| matches!(&tab.content, Content::Editor(editor) if editor.dirty))
            .count()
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
        if matches!(extension.as_str(), "html" | "htm" | "xhtml" | "pdf" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp") {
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

    fn notify_url_changed(&self, _: WebView, _: Url) {
        self.window.request_redraw();
    }

    fn notify_page_title_changed(&self, _: WebView, _: Option<String>) {
        self.window.request_redraw();
    }

    fn notify_load_status_changed(&self, _: WebView, _: LoadStatus) {
        self.window.request_redraw();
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

    fn notify_crashed(&self, webview: WebView, reason: String, _backtrace: Option<String>) {
        eprintln!("mimir: page crashed: {reason}");
        self.crashed.borrow_mut().insert(webview.id());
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

    fn show_console_message(&self, webview: WebView, level: ConsoleLogLevel, message: String) {
        if std::env::var_os("MIMIR_CONSOLE").is_some() || matches!(level, ConsoleLogLevel::Error) {
            let page = webview.url().map(|url| url.to_string()).unwrap_or_default();
            eprintln!("mimir console {level:?} [{page}]: {message}");
        }
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let webview = request
            .builder(self.rendering_context())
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

pub fn blank() -> Url {
    Url::parse("about:blank").expect("about:blank is a valid URL")
}

pub fn address_to_url(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(url) = Url::parse(text) {
        if matches!(url.scheme(), "http" | "https" | "file" | "about" | "data") {
            return Some(url);
        }
    }
    if !text.contains(char::is_whitespace) && (text.contains('.') || text.starts_with("localhost")) {
        if let Ok(url) = Url::parse(&format!("https://{text}")) {
            return Some(url);
        }
    }
    Url::parse_with_params("https://duckduckgo.com/", &[("q", text)]).ok()
}
