// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cef::args::Args;
use cef::*;
use url::Url;
use winit::window::CursorIcon;

const SHIFT: u32 = 2;
const CONTROL: u32 = 4;
const ALT: u32 = 8;
const LEFT_BUTTON: u32 = 16;
const MIDDLE_BUTTON: u32 = 32;
const RIGHT_BUTTON: u32 = 64;

static STARTED: AtomicBool = AtomicBool::new(false);
static OPEN_BROWSERS: AtomicUsize = AtomicUsize::new(0);

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
struct MimirApp {
    pump_due: Arc<Mutex<Option<Instant>>>,
    wake: Option<Wake>,
}

wrap_app! {
    struct AppBuilder {
        app: MimirApp,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefStringUtf16>,
            command_line: Option<&mut CommandLine>,
        ) {
            if let Some(command_line) = command_line {
                for switch in ["no-startup-window", "noerrdialogs", "disable-background-networking", "use-mock-keychain"] {
                    command_line.append_switch(Some(&switch.into()));
                }
                command_line.append_switch_with_value(Some(&"enable-blink-features".into()), Some(&"MiddleClickAutoscroll".into()));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(PumpBuilder::new(self.app.clone()))
        }

        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(crate::ubo::cef::render_handler())
        }

        fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
            let mut registrar = registrar;
            crate::ubo::cef::register_scheme(registrar.as_deref_mut());
            crate::extensions::cef::register_scheme(registrar);
        }
    }
}

wrap_browser_process_handler! {
    struct PumpBuilder {
        app: MimirApp,
    }

    impl BrowserProcessHandler {
        fn on_schedule_message_pump_work(&self, delay_ms: i64) {
            let due = Instant::now() + Duration::from_millis(delay_ms.max(0) as u64);
            if let Ok(mut slot) = self.app.pump_due.lock() {
                if slot.is_none_or(|current| due < current) {
                    *slot = Some(due);
                }
            }
            if let Some(wake) = &self.app.wake {
                wake();
            }
        }
    }
}

pub fn run_subprocess() -> Option<i32> {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = Args::new();
    let mut app = AppBuilder::new(MimirApp { pump_due: Arc::default(), wake: None });
    let code = execute_process(Some(args.as_main_args()), Some(&mut app), std::ptr::null_mut());
    (code >= 0).then_some(code)
}

pub fn runtime_dir() -> Option<PathBuf> {
    let has_library = |dir: &PathBuf| dir.join(if cfg!(windows) { "libcef.dll" } else { "libcef.so" }).is_file();
    if let Some(dir) = std::env::var_os("MIMIR_CEF_DIR").map(PathBuf::from).filter(has_library) {
        return Some(dir);
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).filter(has_library) {
        return Some(dir);
    }
    option_env!("MIMIR_CEF_RUNTIME").map(PathBuf::from).filter(has_library)
}

pub fn start(pump_due: Arc<Mutex<Option<Instant>>>, wake: Wake) -> Result<(), String> {
    if STARTED.load(Ordering::SeqCst) {
        return Ok(());
    }
    let runtime = runtime_dir().ok_or("Chromium's files were not found next to Mimir")?;
    let cache = crate::instance::chromium_dir().ok_or("no folder for Chromium's data was found")?;
    std::fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let runtime = runtime.to_string_lossy().into_owned();
    let private = crate::instance::private();
    let profile = if private { String::new() } else { cache.join("default").to_string_lossy().into_owned() };
    let settings = Settings {
        windowless_rendering_enabled: true as _,
        external_message_pump: true as _,
        resources_dir_path: runtime.as_str().into(),
        locales_dir_path: format!("{runtime}/locales").as_str().into(),
        root_cache_path: cache.to_string_lossy().as_ref().into(),
        cache_path: profile.as_str().into(),
        persist_session_cookies: (!private) as _,
        log_severity: LogSeverity::ERROR,
        ..Default::default()
    };
    let args = Args::new();
    let mut app = AppBuilder::new(MimirApp { pump_due, wake: Some(wake) });
    if initialize(Some(args.as_main_args()), Some(&settings), Some(&mut app), std::ptr::null_mut()) != 1 {
        return Err("Chromium could not start".into());
    }
    STARTED.store(true, Ordering::SeqCst);
    crate::ubo::cef::register_factory();
    crate::extensions::cef::register_factory();
    Ok(())
}

pub fn set_color_scheme(dark: bool) {
    if !started() {
        return;
    }
    if let Some(context) = request_context_get_global_context() {
        context.set_chrome_color_scheme(if dark { ColorVariant::DARK } else { ColorVariant::LIGHT }, 0);
    }
}

pub fn started() -> bool {
    STARTED.load(Ordering::SeqCst)
}

pub fn pump() {
    if started() {
        do_message_loop_work();
        drop_old_scratch();
    }
}

pub fn stop() {
    if !started() {
        return;
    }
    SCRATCH.with_borrow_mut(|scratch| scratch.take());
    let deadline = Instant::now() + Duration::from_secs(2);
    while OPEN_BROWSERS.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
        do_message_loop_work();
        std::thread::sleep(Duration::from_millis(5));
    }
    shutdown();
    STARTED.store(false, Ordering::SeqCst);
}

#[derive(Default)]
struct Frame {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    popup: Option<(Rect, u32, u32, Vec<u8>)>,
    popup_rect: Option<Rect>,
    dirty: bool,
}

pub struct Shared {
    size: Cell<(i32, i32)>,
    scale: Cell<f32>,
    frame: RefCell<Frame>,
    pub title: RefCell<String>,
    pub url: RefCell<Option<Url>>,
    pub loading: Cell<bool>,
    pub container: RefCell<Option<String>>,
    pub can_back: Cell<bool>,
    pub can_forward: Cell<bool>,
    pub cursor: Cell<Option<CursorIcon>>,
    pub opened: RefCell<Vec<(Url, bool)>>,
    pub find: Cell<Option<(usize, usize)>>,
    pub source: RefCell<Option<String>>,
    pub fullscreen: Cell<Option<bool>>,
    pub hit: RefCell<Option<crate::browser::PageHit>>,
    browser: RefCell<Option<Browser>>,
    pub printed: RefCell<Option<Option<PathBuf>>>,
    redraw: Wake,
}

#[derive(Clone)]
struct Handlers {
    shared: Rc<Shared>,
}

wrap_render_handler! {
    struct RenderBuilder {
        handlers: Handlers,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                let (width, height) = self.handlers.shared.size.get();
                rect.x = 0;
                rect.y = 0;
                rect.width = width.max(1);
                rect.height = height.max(1);
            }
        }

        fn screen_info(&self, _browser: Option<&mut Browser>, screen_info: Option<&mut ScreenInfo>) -> ::std::os::raw::c_int {
            match screen_info {
                Some(info) => {
                    info.device_scale_factor = self.handlers.shared.scale.get();
                    true as _
                },
                None => false as _,
            }
        }

        fn on_popup_show(&self, _browser: Option<&mut Browser>, show: ::std::os::raw::c_int) {
            let mut frame = self.handlers.shared.frame.borrow_mut();
            if show == 0 {
                frame.popup = None;
                frame.popup_rect = None;
            }
            frame.dirty = true;
            (self.handlers.shared.redraw)();
        }

        fn on_popup_size(&self, _browser: Option<&mut Browser>, rect: Option<&Rect>) {
            if let Some(rect) = rect {
                self.handlers.shared.frame.borrow_mut().popup_rect = Some(rect.clone());
            }
        }

        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            type_: PaintElementType,
            _dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: ::std::os::raw::c_int,
            height: ::std::os::raw::c_int,
        ) {
            if buffer.is_null() || width <= 0 || height <= 0 {
                return;
            }
            let bytes = unsafe { std::slice::from_raw_parts(buffer, width as usize * height as usize * 4) };
            let mut frame = self.handlers.shared.frame.borrow_mut();
            if type_ == PaintElementType::POPUP {
                if let Some(rect) = frame.popup_rect.clone() {
                    frame.popup = Some((rect, width as u32, height as u32, bytes.to_vec()));
                }
            } else {
                frame.width = width as u32;
                frame.height = height as u32;
                frame.pixels.clear();
                frame.pixels.extend_from_slice(bytes);
            }
            frame.dirty = true;
            drop(frame);
            (self.handlers.shared.redraw)();
        }
    }
}

wrap_display_handler! {
    struct DisplayBuilder {
        handlers: Handlers,
    }

    impl DisplayHandler {
        fn on_address_change(&self, browser: Option<&mut Browser>, frame: Option<&mut cef::Frame>, url: Option<&CefString>) {
            let main = frame.map(|frame| frame.is_main() != 0).unwrap_or(true);
            if main {
                if let Some(browser) = browser {
                    crate::autofill::dismiss_tab(&crate::ubo::cef::tab_key(browser));
                }
                let parsed = url.and_then(|url| Url::parse(&url.to_string()).ok());
                if let Some(address) = &parsed {
                    crate::history::visit(address, None);
                }
                *self.handlers.shared.url.borrow_mut() = parsed;
                (self.handlers.shared.redraw)();
            }
        }

        fn on_console_message(
            &self,
            _browser: Option<&mut Browser>,
            _level: LogSeverity,
            message: Option<&CefString>,
            _source: Option<&CefString>,
            _line: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            let text = message.map(|message| message.to_string()).unwrap_or_default();
            if std::env::var_os("MIMIR_CONSOLE").is_some() {
                eprintln!("mimir chromium console: {}", text.chars().take(300).collect::<String>());
            }
            0
        }

        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: ::std::os::raw::c_int) {
            self.handlers.shared.fullscreen.set(Some(fullscreen != 0));
            (self.handlers.shared.redraw)();
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title = title.map(|title| title.to_string()).unwrap_or_default();
            if let Some(url) = self.handlers.shared.url.borrow().as_ref() {
                crate::history::title(url, &title);
            }
            *self.handlers.shared.title.borrow_mut() = title;
            (self.handlers.shared.redraw)();
        }

        fn on_cursor_change(
            &self,
            _browser: Option<&mut Browser>,
            _cursor: ::std::os::raw::c_ulong,
            type_: CursorType,
            _custom_cursor_info: Option<&CursorInfo>,
        ) -> ::std::os::raw::c_int {
            let icon = if type_ == CursorType::HAND {
                CursorIcon::Pointer
            } else if type_ == CursorType::IBEAM {
                CursorIcon::Text
            } else if type_ == CursorType::WAIT {
                CursorIcon::Wait
            } else if type_ == CursorType::CROSS {
                CursorIcon::Crosshair
            } else if type_ == CursorType::HELP {
                CursorIcon::Help
            } else {
                CursorIcon::Default
            };
            self.handlers.shared.cursor.set(Some(icon));
            (self.handlers.shared.redraw)();
            true as _
        }
    }
}

wrap_load_handler! {
    struct LoadBuilder {
        handlers: Handlers,
    }

    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            is_loading: ::std::os::raw::c_int,
            can_go_back: ::std::os::raw::c_int,
            can_go_forward: ::std::os::raw::c_int,
        ) {
            let shared = &self.handlers.shared;
            shared.loading.set(is_loading != 0);
            shared.can_back.set(can_go_back != 0);
            shared.can_forward.set(can_go_forward != 0);
            (shared.redraw)();
        }
    }
}

wrap_life_span_handler! {
    struct LifeSpanBuilder {
        handlers: Handlers,
    }

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut cef::Frame>,
            _popup_id: ::std::os::raw::c_int,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            if let Some(url) = target_url.and_then(|url| Url::parse(&url.to_string()).ok()) {
                let background = target_disposition == WindowOpenDisposition::NEW_BACKGROUND_TAB;
                self.handlers.shared.opened.borrow_mut().push((url, background));
                (self.handlers.shared.redraw)();
            }
            true as _
        }

        fn on_after_created(&self, _browser: Option<&mut Browser>) {
            OPEN_BROWSERS.fetch_add(1, Ordering::SeqCst);
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            OPEN_BROWSERS.fetch_sub(1, Ordering::SeqCst);
            self.handlers.shared.browser.borrow_mut().take();
        }
    }
}

wrap_find_handler! {
    struct FindBuilder {
        handlers: Handlers,
    }

    impl FindHandler {
        fn on_find_result(
            &self,
            browser: Option<&mut Browser>,
            _identifier: ::std::os::raw::c_int,
            count: ::std::os::raw::c_int,
            selection_rect: Option<&Rect>,
            active_match_ordinal: ::std::os::raw::c_int,
            final_update: ::std::os::raw::c_int,
        ) {
            if let (true, Some(rect), Some(frame)) = (final_update != 0 && active_match_ordinal > 0, selection_rect, browser.and_then(|browser| browser.main_frame())) {
                if rect.width > 0 || rect.height > 0 {
                    let script = format!(
                        "(function(x,y,w,h,s){{var z=devicePixelRatio/s;x/=z;y/=z;w/=z;h/=z;var dx=(x<0||x+w>innerWidth)?x-innerWidth/3:0;var dy=(y<0||y+h>innerHeight)?y-innerHeight/3:0;if(dx||dy)scrollBy(dx,dy);}})({},{},{},{},{})",
                        rect.x, rect.y, rect.width, rect.height, self.handlers.shared.scale.get()
                    );
                    frame.execute_java_script(Some(&script.as_str().into()), None, 0);
                }
            }
            self.handlers.shared.find.set(Some((active_match_ordinal.max(0) as usize, count.max(0) as usize)));
            (self.handlers.shared.redraw)();
        }
    }
}

fn text(value: CefStringUserfree) -> String {
    CefString::from(&value).to_string()
}

fn url_of(value: CefStringUserfree) -> Option<Url> {
    let value = text(value);
    if value.is_empty() { None } else { Url::parse(&value).ok() }
}

wrap_context_menu_handler! {
    struct MenuBuilder {
        handlers: Handlers,
    }

    impl ContextMenuHandler {
        fn run_context_menu(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut cef::Frame>,
            params: Option<&mut ContextMenuParams>,
            _model: Option<&mut MenuModel>,
            callback: Option<&mut RunContextMenuCallback>,
        ) -> ::std::os::raw::c_int {
            if let Some(callback) = callback {
                callback.cancel();
            }
            let Some(params) = params else {
                return true as _;
            };
            let flags: sys::cef_context_menu_edit_state_flags_t = params.edit_state_flags().into();
            let flags = flags.0;
            let media = params.media_type();
            let source = url_of(params.source_url());
            let scale = self.handlers.shared.scale.get();
            let selection = text(params.selection_text());
            *self.handlers.shared.hit.borrow_mut() = Some(crate::browser::PageHit {
                x: params.xcoord() as f32 * scale,
                y: params.ycoord() as f32 * scale,
                link: url_of(params.link_url()),
                image: if media == ContextMenuMediaType::IMAGE { source.clone() } else { None },
                media: if media == ContextMenuMediaType::VIDEO || media == ContextMenuMediaType::AUDIO { source } else { None },
                selection: if selection.trim().is_empty() { None } else { Some(selection) },
                editable: params.is_editable() != 0,
                can_undo: flags & 1 != 0,
                can_redo: flags & 2 != 0,
                can_cut: flags & 4 != 0,
                can_copy: flags & 8 != 0,
                can_paste: flags & 16 != 0,
                chromium: true,
            });
            (self.handlers.shared.redraw)();
            true as _
        }
    }
}

thread_local! {
    static DOWNLOADS: RefCell<std::collections::HashMap<u32, DownloadItemCallback>> = RefCell::new(std::collections::HashMap::new());
}

pub fn cancel_download(id: u32) {
    DOWNLOADS.with_borrow(|downloads| {
        if let Some(callback) = downloads.get(&id) {
            callback.cancel();
        }
    });
}

pub fn pause_download(id: u32, paused: bool) {
    DOWNLOADS.with_borrow(|downloads| {
        if let Some(callback) = downloads.get(&id) {
            if paused { callback.pause() } else { callback.resume() }
        }
    });
}

wrap_download_handler! {
    struct DownloadBuilder {
        handlers: Handlers,
    }

    impl DownloadHandler {
        fn can_download(&self, _browser: Option<&mut Browser>, _url: Option<&CefString>, _method: Option<&CefString>) -> ::std::os::raw::c_int {
            true as _
        }

        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> ::std::os::raw::c_int {
            let (Some(item), Some(callback)) = (item, callback) else {
                return false as _;
            };
            let url = url_of(item.url()).or_else(|| url_of(item.original_url())).unwrap_or_else(crate::browser::blank);
            let suggested = suggested_name.map(|name| name.to_string()).filter(|name| !name.is_empty()).unwrap_or_else(|| crate::downloads::name_from_url(&url));
            let name = crate::downloads::clean_name(&suggested);
            let Some(path) = crate::downloads::choose_path(&name) else {
                return true as _;
            };
            let total = Some(item.total_bytes()).filter(|total| *total > 0).map(|total| total as u64);
            crate::downloads::chromium_begin(item.id(), url, name, path.clone(), total);
            callback.cont(Some(&path.to_string_lossy().as_ref().into()), false as _);
            (self.handlers.shared.redraw)();
            true as _
        }

        fn on_download_updated(&self, _browser: Option<&mut Browser>, item: Option<&mut DownloadItem>, callback: Option<&mut DownloadItemCallback>) {
            let Some(item) = item else {
                return;
            };
            let id = item.id();
            let state = if item.is_complete() != 0 {
                Some(crate::downloads::State::Done)
            } else if item.is_canceled() != 0 {
                Some(crate::downloads::State::Cancelled)
            } else if item.is_interrupted() != 0 {
                Some(crate::downloads::State::Failed("the download was interrupted".into()))
            } else {
                None
            };
            DOWNLOADS.with_borrow_mut(|downloads| {
                if state.is_some() {
                    downloads.remove(&id);
                } else if let Some(callback) = callback {
                    downloads.insert(id, callback.clone());
                }
            });
            let path = text(item.full_path());
            crate::downloads::chromium_update(
                id,
                item.received_bytes().max(0) as u64,
                Some(item.total_bytes()).filter(|total| *total > 0).map(|total| total as u64),
                item.current_speed().max(0) as u64,
                (!path.is_empty()).then(|| PathBuf::from(path)),
                state,
            );
        }
    }
}

wrap_request_handler! {
    struct RequestBuilder {
        handlers: Handlers,
    }

    impl RequestHandler {
        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut cef::Frame>,
            target_url: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            let new_tab = matches!(target_disposition, WindowOpenDisposition::NEW_BACKGROUND_TAB | WindowOpenDisposition::NEW_FOREGROUND_TAB | WindowOpenDisposition::NEW_WINDOW | WindowOpenDisposition::NEW_POPUP);
            if !new_tab {
                return 0;
            }
            if let Some(url) = target_url.and_then(|url| Url::parse(&url.to_string()).ok()) {
                let background = target_disposition == WindowOpenDisposition::NEW_BACKGROUND_TAB;
                self.handlers.shared.opened.borrow_mut().push((url, background));
                (self.handlers.shared.redraw)();
            }
            1
        }

        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut cef::Frame>,
            _request: Option<&mut cef::Request>,
            _is_navigation: ::std::os::raw::c_int,
            _is_download: ::std::os::raw::c_int,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut ::std::os::raw::c_int>,
        ) -> Option<ResourceRequestHandler> {
            (crate::ubo::enabled() || crate::extensions::blocking_active()).then(crate::ubo::cef::request_handler)
        }
    }
}

wrap_client! {
    struct ClientBuilder {
        render: RenderHandler,
        display: DisplayHandler,
        load: LoadHandler,
        life_span: LifeSpanHandler,
        find: FindHandler,
        menu: ContextMenuHandler,
        download: DownloadHandler,
        request: RequestHandler,
    }

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            Some(self.render.clone())
        }

        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(self.display.clone())
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(self.load.clone())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(self.life_span.clone())
        }

        fn find_handler(&self) -> Option<FindHandler> {
            Some(self.find.clone())
        }

        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(self.menu.clone())
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(self.download.clone())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(self.request.clone())
        }
    }
}

#[derive(Clone)]
struct SourceVisitor {
    shared: Rc<Shared>,
}

wrap_string_visitor! {
    struct SourceBuilder {
        visitor: SourceVisitor,
    }

    impl CefStringVisitor {
        fn visit(&self, string: Option<&CefString>) {
            *self.visitor.shared.source.borrow_mut() = Some(string.map(|text| text.to_string()).unwrap_or_default());
            (self.visitor.shared.redraw)();
        }
    }
}

#[derive(Clone)]
struct CookieRule {
    since: Option<i64>,
    site: Option<String>,
}

wrap_cookie_visitor! {
    struct CookieSweeper {
        rule: CookieRule,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&Cookie>,
            _count: ::std::os::raw::c_int,
            _total: ::std::os::raw::c_int,
            delete_cookie: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let (Some(cookie), Some(delete)) = (cookie, delete_cookie) else {
                return true as _;
            };
            let recent = self.rule.since.is_none_or(|since| cookie.creation.val >= since);
            let matches = match &self.rule.site {
                None => true,
                Some(site) => {
                    let domain = cookie.domain.to_string().trim_start_matches('.').to_lowercase();
                    domain == *site || domain.ends_with(&format!(".{site}")) || site.ends_with(&format!(".{domain}"))
                },
            };
            if recent && matches {
                *delete = true as _;
            }
            true as _
        }
    }
}

const WINDOWS_EPOCH_OFFSET: i64 = 11_644_473_600;

pub fn clear_cookies(since: Option<u64>, site: Option<String>) -> bool {
    if !started() {
        return false;
    }
    let Some(manager) = cookie_manager_get_global_manager(None) else {
        return false;
    };
    let since = since.map(|seconds| (seconds as i64 + WINDOWS_EPOCH_OFFSET) * 1_000_000);
    let mut visitor = CookieSweeper::new(CookieRule { since, site });
    let started = manager.visit_all_cookies(Some(&mut visitor)) != 0;
    manager.flush_store(None);
    started
}

thread_local! {
    static SCRATCH: RefCell<Option<(Page, Instant)>> = const { RefCell::new(None) };
}

pub fn with_scratch_page(redraw: Wake, work: impl FnOnce(&Page)) -> bool {
    if !started() {
        return false;
    }
    let existing = SCRATCH.with_borrow(|scratch| scratch.is_some());
    if !existing {
        let Some(blank) = Url::parse("about:blank").ok() else {
            return false;
        };
        match Page::new(&blank, 1.0, redraw) {
            Ok(page) => SCRATCH.with_borrow_mut(|scratch| *scratch = Some((page, Instant::now()))),
            Err(_) => return false,
        }
    }
    SCRATCH.with_borrow_mut(|scratch| {
        if let Some((page, when)) = scratch.as_mut() {
            *when = Instant::now();
            work(page);
        }
    });
    true
}

fn drop_old_scratch() {
    let old = SCRATCH.with_borrow(|scratch| scratch.as_ref().is_some_and(|(_, when)| when.elapsed() > Duration::from_secs(10)));
    if old {
        let page = SCRATCH.with_borrow_mut(|scratch| scratch.take());
        drop(page);
    }
}

wrap_pdf_print_callback! {
    struct PrintedBuilder {
        visitor: SourceVisitor,
    }

    impl PdfPrintCallback {
        fn on_pdf_print_finished(&self, path: Option<&CefString>, ok: ::std::os::raw::c_int) {
            let done = path.map(|path| PathBuf::from(path.to_string())).filter(|_| ok != 0);
            *self.visitor.shared.printed.borrow_mut() = Some(done);
            (self.visitor.shared.redraw)();
        }
    }
}

pub struct Page {
    pub shared: Rc<Shared>,
    texture: RefCell<Option<egui::TextureHandle>>,
    zoom: Cell<f32>,
    zoom_site: RefCell<Option<String>>,
    look: RefCell<Option<(Option<String>, crate::sitetheme::Look)>>,
    buttons: Cell<u32>,
    pub print_pending: Cell<bool>,
}

fn new_shared(url: &Url, scale: f32, redraw: Wake) -> Rc<Shared> {
    Rc::new(Shared {
            size: Cell::new((1024, 700)),
            scale: Cell::new(scale),
            frame: RefCell::default(),
            title: RefCell::default(),
            url: RefCell::new(Some(url.clone())),
            loading: Cell::new(true),
            container: RefCell::new(None),
            can_back: Cell::new(false),
            can_forward: Cell::new(false),
            cursor: Cell::new(None),
            opened: RefCell::default(),
            find: Cell::new(None),
            source: RefCell::new(None),
            fullscreen: Cell::new(None),
            hit: RefCell::new(None),
            browser: RefCell::new(None),
            printed: RefCell::new(None),
            redraw,
        })
}

fn new_client(shared: &Rc<Shared>) -> Client {
    let handlers = Handlers { shared: shared.clone() };
    ClientBuilder::new(
        RenderBuilder::new(handlers.clone()),
        DisplayBuilder::new(handlers.clone()),
        LoadBuilder::new(handlers.clone()),
        LifeSpanBuilder::new(handlers.clone()),
        FindBuilder::new(handlers.clone()),
        MenuBuilder::new(handlers.clone()),
        DownloadBuilder::new(handlers.clone()),
        RequestBuilder::new(handlers),
    )
}

impl Page {
    pub fn new(url: &Url, scale: f32, redraw: Wake) -> Result<Self, String> {
        Self::new_in(url, scale, redraw, None)
    }

    pub fn new_in(url: &Url, scale: f32, redraw: Wake, container: Option<&str>) -> Result<Self, String> {
        let shared = new_shared(url, scale, redraw);
        *shared.container.borrow_mut() = container.map(str::to_string);
        let mut context = container.and_then(container_context);
        let mut client = new_client(&shared);
        let window_info = WindowInfo { windowless_rendering_enabled: true as _, ..Default::default() };
        let settings = BrowserSettings { windowless_frame_rate: 60, background_color: 0xFFFF_FFFF, ..Default::default() };
        let mut extra = crate::ubo::cef::extra_info();
        let browser = browser_host_create_browser_sync(
            Some(&window_info),
            Some(&mut client),
            Some(&url.as_str().into()),
            Some(&settings),
            extra.as_mut(),
            context.as_mut(),
        )
        .ok_or("Chromium could not open the page")?;
        crate::ubo::tab_opened(&crate::ubo::cef::tab_key(&browser));
        crate::extensions::tab_opened(&crate::ubo::cef::tab_key(&browser));
        *shared.browser.borrow_mut() = Some(browser);
        Ok(Self { shared, texture: RefCell::new(None), zoom: Cell::new(1.0), zoom_site: RefCell::new(None), look: RefCell::new(None), buttons: Cell::new(0), print_pending: Cell::new(false) })
    }

    pub fn show_devtools(&self) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        let window_info = WindowInfo { window_name: "Mimir Developer Tools".into(), ..Default::default() };
        host.show_dev_tools(Some(&window_info), None, None, None);
        true
    }

    fn browser(&self) -> Option<Browser> {
        self.shared.browser.borrow().clone()
    }

    fn host(&self) -> Option<BrowserHost> {
        self.browser()?.host()
    }

    pub fn ready(&self) -> bool {
        self.shared.browser.borrow().is_some()
    }

    pub fn blocker_key(&self) -> Option<String> {
        self.browser().map(|browser| crate::ubo::cef::tab_key(&browser))
    }


    pub fn apply_site_zoom(&self) {
        let Some(url) = self.url() else {
            return;
        };
        let site = url.host_str().map(str::to_lowercase);
        if *self.zoom_site.borrow() == site {
            return;
        }
        *self.zoom_site.borrow_mut() = site;
        self.set_zoom(crate::zoom::get(&url));
    }

    pub fn apply_look(&self, look: crate::sitetheme::Look) {
        let key = (self.url().map(|url| url.to_string()), look);
        if self.look.borrow().as_ref() == Some(&key) {
            return;
        }
        let Some(host) = self.host() else {
            return;
        };
        let scheme = if look.dark { "dark" } else { "light" };
        let messages = [
            format!(r#"{{"id":9001,"method":"Emulation.setEmulatedMedia","params":{{"features":[{{"name":"prefers-color-scheme","value":"{scheme}"}}]}}}}"#),
            format!(r#"{{"id":9002,"method":"Emulation.setAutoDarkModeOverride","params":{{"enabled":{}}}}}"#, look.force),
        ];
        for message in messages {
            host.send_dev_tools_message(Some(message.as_bytes()));
        }
        *self.look.borrow_mut() = Some(key);
    }

    pub fn devtools_method(&self, method: &str, params: &[(&str, &str)]) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        let mut dictionary = dictionary_value_create();
        if let Some(dictionary) = dictionary.as_mut() {
            for (key, value) in params {
                dictionary.set_string(Some(&(*key).into()), Some(&(*value).into()));
            }
        }
        host.execute_dev_tools_method(0, Some(&method.into()), dictionary.as_mut()) != 0
    }

    pub fn print_to_pdf(&self, path: &std::path::Path) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        let settings = PdfPrintSettings { print_background: true as _, ..Default::default() };
        let mut callback = PrintedBuilder::new(SourceVisitor { shared: self.shared.clone() });
        host.print_to_pdf(Some(&path.to_string_lossy().as_ref().into()), Some(&settings), Some(&mut callback));
        true
    }

    pub fn url(&self) -> Option<Url> {
        self.shared.url.borrow().clone()
    }

    pub fn title(&self) -> String {
        self.shared.title.borrow().clone()
    }

    pub fn load(&self, url: &Url) {
        if let Some(frame) = self.browser().and_then(|browser| browser.main_frame()) {
            frame.load_url(Some(&url.as_str().into()));
        }
    }

    pub fn back(&self) {
        if let Some(browser) = self.browser() {
            browser.go_back();
        }
    }

    pub fn forward(&self) {
        if let Some(browser) = self.browser() {
            browser.go_forward();
        }
    }

    pub fn reload(&self) {
        if let Some(browser) = self.browser() {
            browser.reload();
        }
    }

    pub fn scale(&self) -> f32 {
        self.shared.scale.get()
    }

    pub fn edit(&self, command: &str) {
        let Some(frame) = self.browser().and_then(|browser| browser.focused_frame().or_else(|| browser.main_frame())) else {
            return;
        };
        match command {
            "undo" => frame.undo(),
            "redo" => frame.redo(),
            "cut" => frame.cut(),
            "copy" => frame.copy(),
            "paste" => frame.paste(),
            "delete" => frame.del(),
            "select_all" => frame.select_all(),
            _ => {},
        }
    }

    pub fn download(&self, url: &Url) {
        if let Some(host) = self.host() {
            host.start_download(Some(&url.as_str().into()));
        }
    }

    pub fn print(&self) {
        let dir = std::env::temp_dir().join("mimir-print");
        let _ = std::fs::create_dir_all(&dir);
        let title = self.title();
        let base = if title.trim().is_empty() { "page".to_string() } else { crate::downloads::clean_name(&title) };
        let path = crate::downloads::unique_path(&dir, &format!("{base}.pdf"));
        if !self.print_to_pdf(&path) {
            *self.shared.printed.borrow_mut() = Some(None);
        }
    }

    pub fn exit_fullscreen(&self) {
        if let Some(host) = self.host() {
            host.exit_fullscreen(true as _);
        }
    }

    pub fn stop(&self) {
        if let Some(browser) = self.browser() {
            browser.stop_load();
        }
    }

    pub fn zoom(&self) -> f32 {
        self.zoom.get()
    }

    pub fn set_zoom(&self, factor: f32) {
        self.zoom.set(factor);
        if let Some(host) = self.host() {
            host.set_zoom_level((factor as f64).ln() / 1.2f64.ln());
        }
    }

    pub fn set_visible(&self, visible: bool) {
        if let Some(host) = self.host() {
            host.was_hidden((!visible) as _);
            host.set_focus(visible as _);
        }
    }

    pub fn focus(&self) {
        if let Some(host) = self.host() {
            host.set_focus(true as _);
        }
    }

    pub fn find(&self, text: &str, forward: bool, match_case: bool) {
        if let Some(host) = self.host() {
            if text.is_empty() {
                host.stop_finding(true as _);
                self.shared.find.set(None);
            } else {
                host.find(Some(&text.into()), forward as _, match_case as _, true as _);
            }
        }
    }

    pub fn end_find(&self) {
        if let Some(host) = self.host() {
            host.stop_finding(true as _);
        }
        self.shared.find.set(None);
    }

    pub fn request_source(&self) {
        if let Some(frame) = self.browser().and_then(|browser| browser.main_frame()) {
            let mut visitor = SourceBuilder::new(SourceVisitor { shared: self.shared.clone() });
            frame.source(Some(&mut visitor));
        }
    }

    pub fn resize(&self, width: i32, height: i32, scale: f32) {
        let size = (width.max(1), height.max(1));
        let scale_changed = (self.shared.scale.get() - scale).abs() > 0.001;
        if self.shared.size.get() != size || scale_changed {
            self.shared.size.set(size);
            self.shared.scale.set(scale);
            if let Some(host) = self.host() {
                if scale_changed {
                    host.notify_screen_info_changed();
                }
                host.was_resized();
            }
        }
    }

    pub fn texture(&self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let mut frame = self.shared.frame.borrow_mut();
        if frame.dirty && frame.width > 0 {
            frame.dirty = false;
            let (width, height) = (frame.width as usize, frame.height as usize);
            let mut rgba = frame.pixels.clone();
            if let Some((rect, popup_width, popup_height, popup)) = &frame.popup {
                let scale = self.shared.scale.get();
                let left = (rect.x as f32 * scale).round() as isize;
                let top = (rect.y as f32 * scale).round() as isize;
                for row in 0..*popup_height as isize {
                    let y = top + row;
                    if y < 0 || y >= height as isize {
                        continue;
                    }
                    for column in 0..*popup_width as isize {
                        let x = left + column;
                        if x < 0 || x >= width as isize {
                            continue;
                        }
                        let source = ((row * *popup_width as isize + column) * 4) as usize;
                        let target = ((y * width as isize + x) * 4) as usize;
                        rgba[target..target + 4].copy_from_slice(&popup[source..source + 4]);
                    }
                }
            }
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            let image = egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
            let mut texture = self.texture.borrow_mut();
            match texture.as_mut() {
                Some(handle) => handle.set(image, egui::TextureOptions::LINEAR),
                None => *texture = Some(ctx.load_texture("mimir-chromium-page", image, egui::TextureOptions::LINEAR)),
            }
        }
        self.texture.borrow().clone()
    }

    fn mouse(&self, x: f32, y: f32, modifiers: u32) -> MouseEvent {
        let scale = self.shared.scale.get();
        MouseEvent { x: (x / scale) as i32, y: (y / scale) as i32, modifiers }
    }

    pub fn mouse_move(&self, x: f32, y: f32, modifiers: u32) {
        if let Some(host) = self.host() {
            host.send_mouse_move_event(Some(&self.mouse(x, y, modifiers | self.buttons.get())), false as _);
        }
    }

    pub fn dragging(&self) -> bool {
        self.buttons.get() != 0
    }

    pub fn mouse_leave(&self) {
        if let Some(host) = self.host() {
            host.send_mouse_move_event(Some(&self.mouse(0.0, 0.0, 0)), true as _);
        }
    }

    pub fn mouse_button(&self, x: f32, y: f32, button: u8, down: bool, clicks: i32, modifiers: u32) {
        let (kind, flag) = match button {
            1 => (MouseButtonType::MIDDLE, MIDDLE_BUTTON),
            2 => (MouseButtonType::RIGHT, RIGHT_BUTTON),
            _ => (MouseButtonType::LEFT, LEFT_BUTTON),
        };
        if let Some(host) = self.host() {
            if down {
                host.set_focus(true as _);
            }
            if down {
                self.buttons.set(self.buttons.get() | flag);
            } else {
                self.buttons.set(self.buttons.get() & !flag);
            }
            let modifiers = modifiers | self.buttons.get() | if down { flag } else { 0 };
            host.send_mouse_click_event(Some(&self.mouse(x, y, modifiers)), kind, (!down) as _, clicks);
        }
    }

    pub fn wheel(&self, x: f32, y: f32, dx: f64, dy: f64, modifiers: u32) {
        if let Some(host) = self.host() {
            host.send_mouse_wheel_event(Some(&self.mouse(x, y, modifiers)), dx as i32, dy as i32);
        }
    }

    pub fn type_text(&self, text: &str) {
        let Some(host) = self.host() else {
            return;
        };
        for c in text.chars() {
            let (code, unit) = if c == '\n' { (13, 13u16) } else { (c.to_ascii_uppercase() as i32, c as u16) };
            let base = KeyEvent { size: std::mem::size_of::<sys::cef_key_event_t>(), type_: KeyEventType::RAWKEYDOWN, windows_key_code: code, ..Default::default() };
            host.send_key_event(Some(&base));
            host.send_key_event(Some(&KeyEvent { type_: KeyEventType::CHAR, character: unit, unmodified_character: unit, windows_key_code: unit as i32, ..base.clone() }));
            host.send_key_event(Some(&KeyEvent { type_: KeyEventType::KEYUP, ..base.clone() }));
        }
    }

    pub fn key(&self, event: &winit::event::KeyEvent, modifiers: u32) {
        let Some(host) = self.host() else {
            return;
        };
        let code = windows_key_code(event);
        let native = {
            use winit::platform::scancode::PhysicalKeyExtScancode;
            event.physical_key.to_scancode().map(|scancode| scancode as i32 + 8).unwrap_or(0)
        };
        let pressed = event.state.is_pressed();
        let base = KeyEvent {
            size: std::mem::size_of::<sys::cef_key_event_t>(),
            type_: if pressed { KeyEventType::RAWKEYDOWN } else { KeyEventType::KEYUP },
            modifiers,
            windows_key_code: code,
            native_key_code: native,
            ..Default::default()
        };
        host.send_key_event(Some(&base));
        if pressed && modifiers & (CONTROL | ALT) == 0 {
            let text = match &event.logical_key {
                winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter) => Some("\r".to_string()),
                _ => event.text.as_ref().map(|text| text.to_string()),
            };
            if let Some(text) = text {
                for unit in text.encode_utf16() {
                    let character = KeyEvent {
                        type_: KeyEventType::CHAR,
                        character: unit,
                        unmodified_character: unit,
                        windows_key_code: unit as i32,
                        ..base.clone()
                    };
                    host.send_key_event(Some(&character));
                }
            }
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        if let Some(host) = self.host() {
            host.close_browser(true as _);
        }
    }
}

pub fn modifiers(state: winit::keyboard::ModifiersState) -> u32 {
    let mut flags = 0;
    if state.shift_key() {
        flags |= SHIFT;
    }
    if state.control_key() {
        flags |= CONTROL;
    }
    if state.alt_key() {
        flags |= ALT;
    }
    flags
}

fn windows_key_code(event: &winit::event::KeyEvent) -> i32 {
    use winit::keyboard::{KeyCode, NamedKey, PhysicalKey};
    if let winit::keyboard::Key::Named(named) = &event.logical_key {
        let code = match named {
            NamedKey::Backspace => 0x08,
            NamedKey::Tab => 0x09,
            NamedKey::Enter => 0x0D,
            NamedKey::Shift => 0x10,
            NamedKey::Control => 0x11,
            NamedKey::Alt => 0x12,
            NamedKey::Pause => 0x13,
            NamedKey::CapsLock => 0x14,
            NamedKey::Escape => 0x1B,
            NamedKey::Space => 0x20,
            NamedKey::PageUp => 0x21,
            NamedKey::PageDown => 0x22,
            NamedKey::End => 0x23,
            NamedKey::Home => 0x24,
            NamedKey::ArrowLeft => 0x25,
            NamedKey::ArrowUp => 0x26,
            NamedKey::ArrowRight => 0x27,
            NamedKey::ArrowDown => 0x28,
            NamedKey::Insert => 0x2D,
            NamedKey::Delete => 0x2E,
            NamedKey::F1 => 0x70,
            NamedKey::F2 => 0x71,
            NamedKey::F3 => 0x72,
            NamedKey::F4 => 0x73,
            NamedKey::F5 => 0x74,
            NamedKey::F6 => 0x75,
            NamedKey::F7 => 0x76,
            NamedKey::F8 => 0x77,
            NamedKey::F9 => 0x78,
            NamedKey::F10 => 0x79,
            NamedKey::F11 => 0x7A,
            NamedKey::F12 => 0x7B,
            NamedKey::Super => 0x5B,
            _ => 0,
        };
        if code != 0 {
            return code;
        }
    }
    let PhysicalKey::Code(code) = event.physical_key else {
        return 0;
    };
    let letters = [
        KeyCode::KeyA, KeyCode::KeyB, KeyCode::KeyC, KeyCode::KeyD, KeyCode::KeyE, KeyCode::KeyF, KeyCode::KeyG,
        KeyCode::KeyH, KeyCode::KeyI, KeyCode::KeyJ, KeyCode::KeyK, KeyCode::KeyL, KeyCode::KeyM, KeyCode::KeyN,
        KeyCode::KeyO, KeyCode::KeyP, KeyCode::KeyQ, KeyCode::KeyR, KeyCode::KeyS, KeyCode::KeyT, KeyCode::KeyU,
        KeyCode::KeyV, KeyCode::KeyW, KeyCode::KeyX, KeyCode::KeyY, KeyCode::KeyZ,
    ];
    if let Some(index) = letters.iter().position(|letter| *letter == code) {
        return 0x41 + index as i32;
    }
    let digits = [
        KeyCode::Digit0, KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4,
        KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8, KeyCode::Digit9,
    ];
    if let Some(index) = digits.iter().position(|digit| *digit == code) {
        return 0x30 + index as i32;
    }
    match code {
        KeyCode::Semicolon => 0xBA,
        KeyCode::Equal => 0xBB,
        KeyCode::Comma => 0xBC,
        KeyCode::Minus => 0xBD,
        KeyCode::Period => 0xBE,
        KeyCode::Slash => 0xBF,
        KeyCode::Backquote => 0xC0,
        KeyCode::BracketLeft => 0xDB,
        KeyCode::Backslash => 0xDC,
        KeyCode::BracketRight => 0xDD,
        KeyCode::Quote => 0xDE,
        _ => 0,
    }
}

pub struct CookieChange<'a> {
    pub url: &'a str,
    pub name: &'a str,
    pub value: &'a str,
    pub domain: Option<&'a str>,
    pub path: &'a str,
    pub secure: bool,
    pub http_only: bool,
    pub expires: Option<f64>,
    pub remove: bool,
}

pub fn mirror_cookie(change: CookieChange) {
    mirror_cookie_in(change, None);
}

pub fn mirror_cookie_in(change: CookieChange, store: Option<&str>) {
    if !STARTED.load(Ordering::SeqCst) {
        return;
    }
    let manager = match store {
        Some(store) => container_cookie_manager(store),
        None => cookie_manager_get_global_manager(None),
    };
    let Some(manager) = manager else {
        return;
    };
    if change.remove {
        manager.delete_cookies(Some(&change.url.into()), Some(&change.name.into()), None);
        return;
    }
    let mut cookie = Cookie::default();
    cookie.name = change.name.into();
    cookie.value = change.value.into();
    cookie.domain = change.domain.unwrap_or_default().into();
    cookie.path = change.path.into();
    cookie.secure = change.secure as _;
    cookie.httponly = change.http_only as _;
    if let Some(seconds) = change.expires {
        cookie.has_expires = 1;
        cookie.expires = Basetime { val: ((seconds as i64) + 11_644_473_600) * 1_000_000 };
    }
    manager.set_cookie(Some(&change.url.into()), Some(&cookie), None);
}

wrap_cookie_visitor! {
    struct CookieCollector {
        found: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
        store: String,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&Cookie>,
            _count: ::std::os::raw::c_int,
            _total: ::std::os::raw::c_int,
            _delete_cookie: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            if let Some(cookie) = cookie {
                let domain = cookie.domain.to_string();
                let expires = (cookie.has_expires != 0).then(|| (cookie.expires.val / 1_000_000 - 11_644_473_600) as f64);
                self.found.lock().unwrap().push(serde_json::json!({
                    "name": cookie.name.to_string(),
                    "value": cookie.value.to_string(),
                    "domain": domain, "hostOnly": !domain.starts_with('.'),
                    "path": cookie.path.to_string(),
                    "secure": cookie.secure != 0, "httpOnly": cookie.httponly != 0,
                    "sameSite": "unspecified", "session": expires.is_none(), "expirationDate": expires, "storeId": self.store.clone(),
                }));
            }
            1
        }
    }
}

pub fn visit_cookies(urls: Vec<String>, done: Box<dyn FnOnce(Vec<serde_json::Value>) + Send>) {
    visit_cookies_in(urls, None, done);
}

pub fn visit_cookies_in(urls: Vec<String>, store: Option<&str>, done: Box<dyn FnOnce(Vec<serde_json::Value>) + Send>) {
    let manager = STARTED.load(Ordering::SeqCst).then(|| match store {
        Some(store) => container_cookie_manager(store),
        None => cookie_manager_get_global_manager(None),
    }).flatten();
    let Some(manager) = manager else {
        done(Vec::new());
        return;
    };
    let found = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    if urls.is_empty() {
        let mut visitor = CookieCollector::new(found.clone(), store.unwrap_or(crate::containers::DEFAULT_STORE).to_string());
        manager.visit_all_cookies(Some(&mut visitor));
    }
    for url in &urls {
        let mut visitor = CookieCollector::new(found.clone(), store.unwrap_or(crate::containers::DEFAULT_STORE).to_string());
        manager.visit_url_cookies(Some(&url.as_str().into()), 1, Some(&mut visitor));
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let list = std::mem::take(&mut *found.lock().unwrap());
        done(list);
    });
}

thread_local! {
    static CONTEXTS: RefCell<std::collections::HashMap<String, RequestContext>> = RefCell::new(std::collections::HashMap::new());
}

pub fn container_context(id: &str) -> Option<RequestContext> {
    if !STARTED.load(Ordering::SeqCst) || crate::instance::private() {
        return None;
    }
    if let Some(found) = CONTEXTS.with(|map| map.borrow().get(id).cloned()) {
        return Some(found);
    }
    let folder = crate::instance::chromium_dir()?.join("containers").join(id);
    std::fs::create_dir_all(&folder).ok()?;
    let settings = RequestContextSettings { cache_path: folder.to_string_lossy().as_ref().into(), persist_session_cookies: 1, ..Default::default() };
    let context = request_context_create_context(Some(&settings), None)?;
    crate::ubo::cef::register_factory_on(&context);
    crate::extensions::cef::register_factory_on(&context);
    CONTEXTS.with(|map| map.borrow_mut().insert(id.to_string(), context.clone()));
    Some(context)
}

pub fn container_cookie_manager(id: &str) -> Option<CookieManager> {
    if id == crate::containers::DEFAULT_STORE {
        return cookie_manager_get_global_manager(None);
    }
    container_context(id)?.cookie_manager(None)
}
