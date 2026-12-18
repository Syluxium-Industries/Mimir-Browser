// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::cell::{Cell, RefCell, RefMut};
use std::collections::HashSet;
use std::path::Path;
use std::rc::{Rc, Weak};

use euclid::Scale;
use servo::{
    ColorPicker, ConsoleLogLevel, CreateNewWebViewRequest, Cursor, EmbedderControl, EmbedderControlId, FilePicker,
    SelectElement, SimpleDialog, UserContentManager, UserScript, LoadStatus, NamedCursor, OffscreenRenderingContext,
    RenderingContext, Servo, WebView, WebViewBuilder, WebViewDelegate, WebViewId,
};
use url::Url;
use winit::window::{CursorIcon, Window};

use crate::editor::Editor;

pub enum Content {
    Web(WebView),
    Editor(Box<Editor>),
    Settings,
}

pub struct Tab {
    pub content: Content,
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
    pub page_cursor: Cell<Option<CursorIcon>>,
    me: RefCell<Weak<Browser>>,
    pub window: Window,
}

impl Browser {
    pub fn new(window: Window, servo: Servo, offscreen: Rc<OffscreenRenderingContext>) -> Rc<Self> {
        let user_content = Rc::new(UserContentManager::new(&servo));
        user_content.add_script(Rc::new(UserScript::new(include_str!("compat.js").to_string(), None)));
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
            .user_content_manager(self.user_content.clone())
            .hidpi_scale_factor(self.scale())
            .delegate(self.me())
            .build()
    }

    pub fn open_tab(&self, url: Url) {
        let webview = self.build_webview(url);
        self.add(Content::Web(webview));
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

    pub fn session(&self) -> Vec<Url> {
        self.tabs
            .borrow()
            .iter()
            .filter_map(|tab| match &tab.content {
                Content::Web(webview) => webview.url().filter(|url| url.as_str() != "about:blank"),
                _ => None,
            })
            .collect()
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
                if let Some(url) = webview.url().filter(|url| url.as_str() != "about:blank") {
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
        let tabs = std::mem::take(&mut *self.tabs.borrow_mut());
        drop(tabs);
        self.servo.spin_event_loop();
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
            _ => None,
        }
    }

    pub fn title_at(&self, index: usize) -> String {
        self.infos().get(index).map(|info| info.label.clone()).unwrap_or_default()
    }

    pub fn is_web(&self, index: usize) -> bool {
        matches!(self.tabs.borrow().get(index).map(|tab| &tab.content), Some(Content::Web(_)))
    }

    pub fn reload_at(&self, index: usize) {
        if let Some(Content::Web(webview)) = self.tabs.borrow().get(index).map(|tab| &tab.content) {
            webview.reload();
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
                Content::Web(webview) => TabInfo { label: web_label(webview), loading: is_loading(webview) },
                Content::Editor(editor) => TabInfo { label: editor.title(), loading: false },
                Content::Settings => TabInfo { label: "Settings".into(), loading: false },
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
        if extension == "pdf" {
            return Err(format!(
                "{} is a PDF. Mimir cannot show PDFs yet; a PDF viewer is planned.",
                path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
            ));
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

    fn show_embedder_control(&self, _webview: WebView, control: EmbedderControl) {
        let control = match control {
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
        self.controls.borrow_mut().retain(|control| control.id() != Some(id));
        self.window.request_redraw();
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

pub fn blank() -> Url {
    Url::parse("about:blank").expect("about:blank is a valid URL")
}

pub fn address_to_url(text: &str, search: &str) -> Option<Url> {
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
    let query: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
    Url::parse(&search.replace("%s", &query)).ok()
}
