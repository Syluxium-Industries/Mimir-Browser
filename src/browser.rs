// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use euclid::Scale;
use servo::{
    ConsoleLogLevel, CreateNewWebViewRequest, LoadStatus, OffscreenRenderingContext, RenderingContext, Servo, WebView,
    WebViewBuilder, WebViewDelegate,
};
use url::Url;
use winit::window::Window;

pub struct Browser {
    pub window: Window,
    pub servo: Servo,
    pub offscreen: Rc<OffscreenRenderingContext>,
    tabs: RefCell<Vec<WebView>>,
    active: Cell<usize>,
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

    pub fn open_tab(&self, url: Url) {
        let webview = WebViewBuilder::new(&self.servo, self.rendering_context())
            .url(url)
            .hidpi_scale_factor(self.scale())
            .delegate(self.me())
            .build();
        self.add_tab(webview);
    }

    fn add_tab(&self, webview: WebView) {
        let index = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.push(webview);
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
        for (i, webview) in tabs.iter().enumerate() {
            if i == index {
                webview.show();
                webview.set_focused(true);
            } else {
                webview.set_focused(false);
                webview.hide();
            }
        }
        self.window.request_redraw();
    }

    pub fn close_tab(&self, index: usize) {
        let remaining = {
            let mut tabs = self.tabs.borrow_mut();
            if index >= tabs.len() {
                return;
            }
            tabs.remove(index);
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

    pub fn tabs(&self) -> Vec<WebView> {
        self.tabs.borrow().clone()
    }

    pub fn active_index(&self) -> usize {
        self.active.get()
    }

    pub fn active(&self) -> Option<WebView> {
        self.tabs.borrow().get(self.active.get()).cloned()
    }

    pub fn tab_label(webview: &WebView) -> String {
        match (webview.page_title(), webview.url()) {
            (Some(title), _) if !title.trim().is_empty() => title,
            (_, Some(url)) if url.as_str() != "about:blank" => url.to_string(),
            _ => "New Tab".into(),
        }
    }

    pub fn is_loading(webview: &WebView) -> bool {
        matches!(webview.load_status(), LoadStatus::Started | LoadStatus::HeadParsed)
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

    fn notify_closed(&self, webview: WebView) {
        let index = self.tabs.borrow().iter().position(|tab| tab.id() == webview.id());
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
        self.add_tab(webview);
    }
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
