// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui_glow::{CallbackFn, EguiGlow};
use euclid::{Point2D, Rect, Size2D};
use servo::{
    DevicePoint, EventLoopWaker, InputEvent, MouseButton, MouseButtonAction, MouseButtonEvent,
    MouseLeftViewportEvent, MouseMoveEvent, RenderingContext, ServoBuilder, WheelDelta, WheelEvent, WheelMode,
    WindowRenderingContext,
};
use tracing::warn;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Fullscreen, Window, WindowId};

use crate::bookmarks::Bookmarks;
use crate::browser::{self, Browser, Control};
use crate::chromium;
use crate::theme;
use crate::editor::Editor;
use crate::keys;
use crate::settings::{self, NewTab, Settings, Startup};
use crate::ui::{self, Action, UiState};

pub enum Wake {
    Servo,
    Chromium,
}

#[derive(Clone)]
pub struct Waker(EventLoopProxy<Wake>);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        if self.0.send_event(Wake::Servo).is_err() {
            warn!("could not wake the event loop");
        }
    }
}

pub struct Running {
    #[cfg(target_os = "linux")]
    drops: Option<std::sync::mpsc::Receiver<crate::waylanddrop::DropEvent>>,
    #[cfg(target_os = "linux")]
    dragger: Option<crate::waylanddrop::Dragger>,
    dragged_tab: Option<usize>,
    exit_requested: bool,
    egui: EguiGlow,
    browser: Rc<Browser>,
    window_context: Rc<WindowRenderingContext>,
    ui: UiState,
    top_px: f32,
    page_rect: egui::Rect,
    page_visible: bool,
    mouse: PhysicalPosition<f64>,
    mouse_in_page: bool,
    frameless: bool,
    modifiers: ModifiersState,
    title: String,
    started: std::time::Instant,
    snapshot: Option<String>,
    alt_alone: bool,
    pump_due: Arc<Mutex<Option<Instant>>>,
    system_theme: Arc<std::sync::atomic::AtomicU8>,
    fullscreen_before: Option<bool>,
    last_click: Option<(Instant, PhysicalPosition<f64>, u8, i32)>,
    held_link_click: Option<MouseButton>,
    autoscroll: Option<(PhysicalPosition<f64>, Instant)>,
    left_held: bool,
    right_held: bool,
    deferred_right: bool,
    chord: Option<f64>,
    test_steps: Vec<String>,
    test_pause: Option<Instant>,
    test_events: Vec<WindowEvent>,
    repaint_at: Arc<Mutex<Option<Instant>>>,
    settings_stamp: Option<std::time::SystemTime>,
    test_shot: Option<String>,
}

impl Drop for Running {
    fn drop(&mut self) {
        crate::downloads::save_all();
        if !crate::instance::private() {
            let (urls, active) = self.browser.session_state();
            let leaving = profile_leaving();
            if leaving && !crate::instance::primary() {
                let until = Instant::now() + Duration::from_secs(12);
                while !crate::instance::primary_free() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            if crate::instance::primary() {
                settings::save_session(&urls, active);
            } else if crate::instance::primary_free() {
                settings::append_session(&urls);
            }
            if leaving {
                if crate::instance::primary() {
                    crate::editor_session::save(&self.browser);
                } else if crate::instance::primary_free() {
                    crate::editor_session::append(&self.browser);
                }
                if let Some(dir) = crate::bookmarks::data_dir() {
                    let _ = std::fs::write(dir.join("resume-session"), b"1");
                }
            } else if self.ui.settings.remember_files && crate::instance::primary() {
                crate::editor_session::save(&self.browser);
            }
        }
        let _ = self.browser.offscreen.make_current();
        self.egui.destroy();
        self.browser.shut_down();
    }
}

pub enum App {
    Starting(Waker, Option<String>, bool),
    Running(Box<Running>),
    Done,
}

impl App {
    pub fn new(event_loop: &EventLoop<Wake>, start: Option<String>, fresh: bool) -> Self {
        App::Starting(Waker(event_loop.create_proxy()), start, fresh)
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let App::Starting(waker, start, fresh) = std::mem::replace(self, App::Done) else {
            return;
        };
        let resuming = take_resume();
        let mut attributes = Window::default_attributes()
            .with_window_icon(window_icon())
            .with_title(if crate::instance::private() { "Mimir Private Browsing" } else { "Mimir" })
            .with_inner_size(LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(LogicalSize::new(480.0, 320.0));
        #[cfg(target_os = "linux")]
        {
            use winit::platform::wayland::WindowAttributesExtWayland;
            attributes = attributes.with_name("mimir", "mimir");
        }
        if let Some((x, y)) = std::env::var("MIMIR_POSITION")
            .ok()
            .and_then(|value| value.split_once(',').map(|(x, y)| (x.trim().parse::<i32>(), y.trim().parse::<i32>())))
            .and_then(|(x, y)| Some((x.ok()?, y.ok()?)))
        {
            attributes = attributes.with_position(winit::dpi::PhysicalPosition::new(x, y));
        }
        let window = event_loop.create_window(attributes).expect("could not create the window");
        let display = event_loop.display_handle().expect("no display handle");
        let handle = window.window_handle().expect("no window handle");
        let window_context = Rc::new(
            WindowRenderingContext::new(display, handle, window.inner_size())
                .expect("could not create the window's rendering context"),
        );
        let _ = window_context.make_current();
        let offscreen = Rc::new(window_context.offscreen_context(window.inner_size()));
        let _ = offscreen.make_current();

        let repaint_proxy = Mutex::new(waker.0.clone());
        let self_proxy = waker.0.clone();
        let loaded_settings = Settings::load();
        crate::ubo::set_enabled(loaded_settings.block_ads);
        let mut builder = ServoBuilder::default().event_loop_waker(Box::new(waker));
        if let Some((storage, cache)) = crate::instance::servo_dirs() {
            let known: Vec<String> = crate::containers::list().into_iter().map(|container| container.id).collect();
            for base in [storage.join("partitions"), cache.join("partitions")] {
                for entry in std::fs::read_dir(&base).into_iter().flatten().flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with("firefox-container-") && !known.contains(&name) {
                        let _ = std::fs::remove_dir_all(entry.path());
                    }
                }
            }
            if std::fs::create_dir_all(&storage).is_ok() && std::fs::create_dir_all(&cache).is_ok() {
                let mut opts = servo::Opts::default();
                opts.storage_directory = Some(storage);
                opts.cache_directory = Some(cache);
                builder = builder.opts(opts);
            }
        }
        let mut preferences = servo::Preferences::default();
        preferences.dom_webgl2_enabled = true;
        preferences.dom_geolocation_enabled = true;
        preferences.dom_indexeddb_enabled = true;
        preferences.dom_offscreen_canvas_enabled = true;
        preferences.dom_intersection_observer_enabled = true;
        preferences.dom_storage_manager_api_enabled = true;
        preferences.dom_composition_event_enabled = true;
        preferences.dom_adoptedstylesheet_enabled = true;
        if std::env::var_os("MIMIR_GEOLOCATION_TEST").is_some() {
            preferences.dom_geolocation_test_position_enabled = true;
            preferences.dom_geolocation_test_latitude = 35.4676;
            preferences.dom_geolocation_test_longitude = -97.5164;
            preferences.dom_geolocation_test_accuracy = 25.0;
        }
        if std::env::var_os("MIMIR_REMOTE_DEVTOOLS").is_some() {
            preferences.devtools_server_enabled = true;
            preferences.devtools_server_listen_address = format!("127.0.0.1:{}", crate::instance::devtools_port());
        }
        builder = builder.preferences(preferences);
        {
            let mut protocols = servo::protocol_handler::ProtocolRegistry::default();
            if crate::ubo::available() {
                let _ = protocols.register(crate::ubo::SCHEME, crate::ubo::protocol::UboProtocol);
            }
            if crate::extensions::runtime().is_some() {
                let _ = protocols.register(crate::extensions::SCHEME, crate::extensions::protocol::ExtensionProtocol);
            }
            builder = builder.protocol_registry(protocols);
        }
        let servo = builder.build();
        servo.setup_logging();
        crate::extensions::install_header_hooks();

        let egui = EguiGlow::new(event_loop, offscreen.glow_gl_api(), None, None, false);
        {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("mimir-bold".into(), std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/Inter-SemiBold.ttf"))));
            let mut bold = vec!["mimir-bold".to_string()];
            bold.extend(fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default());
            fonts.families.insert(egui::FontFamily::Name("bold".into()), bold);
            egui.egui_ctx.set_fonts(fonts);
        }
        egui.egui_ctx.all_styles_mut(|style| {
            style.interaction.resize_grab_radius_side = 9.0;
        });
        egui.egui_ctx.options_mut(|options| {
            options.zoom_with_keyboard = false;
            options.fallback_theme = egui::Theme::Light;
        });
        let repaint_at: Arc<Mutex<Option<Instant>>> = Arc::default();
        let pending = repaint_at.clone();
        egui.egui_ctx.set_request_repaint_callback(move |info| {
            let due = Instant::now() + info.delay;
            if let Ok(mut slot) = pending.lock() {
                if slot.is_none_or(|current| due < current) {
                    *slot = Some(due);
                }
            }
            if info.delay.is_zero() {
                if let Ok(proxy) = repaint_proxy.lock() {
                    let _ = proxy.send_event(Wake::Servo);
                }
            }
        });

        let pump_due: Arc<Mutex<Option<Instant>>> = Arc::default();
        let chromium_proxy = Mutex::new(self_proxy.clone());
        let chromium_wake: chromium::Wake = Arc::new(move || {
            if let Ok(proxy) = chromium_proxy.lock() {
                let _ = proxy.send_event(Wake::Chromium);
            }
        });
        #[cfg(target_os = "linux")]
        let (drops, dragger) = match (display.as_raw(), handle.as_raw()) {
            (winit::raw_window_handle::RawDisplayHandle::Wayland(display), winit::raw_window_handle::RawWindowHandle::Wayland(surface)) => {
                let drop_proxy = Mutex::new(self_proxy.clone());
                crate::waylanddrop::start(
                    display.display.as_ptr(),
                    surface.surface.as_ptr(),
                    Arc::new(move || {
                        if let Ok(proxy) = drop_proxy.lock() {
                            let _ = proxy.send_event(Wake::Chromium);
                        }
                    }),
                )
                .map(|(drops, dragger)| (Some(drops), Some(dragger)))
                .unwrap_or((None, None))
            },
            _ => (None, None),
        };
        let theme_proxy = Mutex::new(self_proxy.clone());
        let system_theme = theme::watch(Arc::new(move || {
            if let Ok(proxy) = theme_proxy.lock() {
                let _ = proxy.send_event(Wake::Chromium);
            }
        }));
        let ubo_proxy = Mutex::new(self_proxy.clone());
        crate::ubo::set_wake(Arc::new(move || {
            if let Ok(proxy) = ubo_proxy.lock() {
                let _ = proxy.send_event(Wake::Chromium);
            }
        }));
        let extension_proxy = Mutex::new(self_proxy.clone());
        crate::extensions::set_wake(Arc::new(move || {
            if let Ok(proxy) = extension_proxy.lock() {
                let _ = proxy.send_event(Wake::Chromium);
            }
        }));
        let download_proxy = Mutex::new(self_proxy.clone());
        let syntax_proxy = Mutex::new(self_proxy.clone());
        crate::highlight::warm(Arc::new(move || {
            if let Ok(proxy) = syntax_proxy.lock() {
                let _ = proxy.send_event(Wake::Chromium);
            }
        }));
        let remote_proxy = Mutex::new(self_proxy.clone());
        crate::remote::init(Arc::new(move || {
            if let Ok(proxy) = remote_proxy.lock() {
                let _ = proxy.send_event(Wake::Chromium);
            }
        }));
        crate::downloads::init(Arc::new(move || {
            if let Ok(proxy) = download_proxy.lock() {
                let _ = proxy.send_event(Wake::Chromium);
            }
        }));
        let torrent_proxy = Mutex::new(self_proxy.clone());
        crate::torrent::init(Arc::new(move || {
            if let Ok(proxy) = torrent_proxy.lock() {
                let _ = proxy.send_event(Wake::Chromium);
            }
        }));
        crate::torrent::set_seed_after_finish(loaded_settings.seed_after_finish);
        crate::torrent::set_enabled(loaded_settings.torrents_enabled);
        let browser = Browser::new(window, servo, offscreen, chromium_wake, pump_due.clone());
        let mut ui = UiState::default();
        #[cfg(target_os = "linux")]
        {
            ui.tab_drag_between_windows = dragger.is_some();
        }
        ui.bookmarks = Bookmarks::load();
        ui.settings = loaded_settings;
        let settings_stamp = settings::stamp();
        let search = ui.settings.search_template();
        let start_path = start.as_deref().map(PathBuf::from).filter(|path| path.is_file());
        if let Some(path) = start_path {
            if let Err(error) = browser.open_path(&path) {
                ui.notice = Some(error);
                browser.open_tab(browser::blank());
            }
        } else if start.as_deref().is_some_and(|text| open_special(&browser, text)) {
        } else if let Some((profile, password)) = start.as_deref().and_then(crate::remote::Profile::from_url) {
            if profile.protocol.is_desktop() {
                browser.open_desktop(Some(profile), password);
            } else if profile.protocol.is_files() {
                browser.open_files(Some(profile), password);
            } else {
                browser.open_terminal(Some(profile), password);
            }
        } else if let Some(first) = start.as_deref().and_then(|text| browser::address_to_url(text, &search)) {
            browser.open_tab(first);
        } else {
            let (restored, active) = if (ui.settings.startup == Startup::Restore || std::env::var_os("MIMIR_RESTORE").is_some() || resuming) && !fresh { settings::load_session() } else { (Vec::new(), 0) };
            if restored.is_empty() {
                if ui.settings.startup == Startup::Blank {
                    ui.focus_location = true;
                    browser.open_tab(browser::blank());
                } else {
                    browser.open_tab(ui.settings.home_url());
                }
            } else {
                for url in restored {
                    browser.open_tab(url);
                }
                browser.activate(active);
            }
        }

        if (ui.settings.remember_files || resuming) && crate::instance::primary() && !crate::instance::private() {
            let active = browser.active_index();
            if crate::editor_session::restore(&browser, start_path_for_restore(start.as_deref()).as_deref()) > 0 {
                browser.activate(active);
            }
        }
        let folder = ui.settings.workspace.trim().to_string();
        if !folder.is_empty() && std::path::Path::new(&folder).is_dir() {
            ui.workspace = Some(crate::workspace::Workspace::new(PathBuf::from(folder)));
        }

        *self = App::Running(Box::new(Running {
            browser,
            window_context,
            egui,
            ui,
            top_px: 0.0,
            page_rect: egui::Rect::NOTHING,
            page_visible: true,
            mouse: PhysicalPosition::new(0.0, 0.0),
            mouse_in_page: false,
            frameless: false,
            modifiers: ModifiersState::empty(),
            title: String::new(),
            started: std::time::Instant::now(),
            snapshot: std::env::var("MIMIR_SNAPSHOT").ok(),
            alt_alone: false,
            pump_due,
            system_theme,
            #[cfg(target_os = "linux")]
            drops,
            #[cfg(target_os = "linux")]
            dragger,
            dragged_tab: None,
            exit_requested: false,
            fullscreen_before: None,
            last_click: None,
            held_link_click: None,
            autoscroll: None,
            left_held: false,
            right_held: false,
            deferred_right: false,
            chord: None,
            test_pause: None,
            test_events: Vec::new(),
            test_steps: std::env::var("MIMIR_TEST").map(|steps| steps.split(';').map(str::to_string).collect()).unwrap_or_default(),
            repaint_at,
            settings_stamp,
            test_shot: None,
        }));
    }

    fn user_event(&mut self, _: &ActiveEventLoop, wake: Wake) {
        if let App::Running(running) = self {
            match wake {
                Wake::Servo => running.browser.servo.spin_event_loop(),
                Wake::Chromium => {
                    running.browser.apply_blocker_decisions();
                    running.browser.servo.spin_event_loop();
                    running.browser.window.request_redraw();
                },
            }
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        *self = App::Done;
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let App::Running(running) = self else {
            return;
        };
        #[cfg(target_os = "linux")]
        running.poll_drops();
        let events = std::mem::take(&mut running.test_events);
        if !events.is_empty() {
            let id = running.browser.window.id();
            for event in events {
                self.window_event(event_loop, id, event);
            }
        }
        let App::Running(running) = self else {
            return;
        };
        let now = Instant::now();
        let mut wait_until: Option<Instant> = None;
        if let Some(due) = running.browser.next_wake() {
            if due <= now {
                running.browser.window.request_redraw();
            } else {
                wait_until = Some(due);
            }
        }
        if chromium::started() {
            let pump = running.pump_due.lock().ok().and_then(|slot| *slot);
            if pump.is_none_or(|due| due <= now + Duration::from_millis(1)) {
                if let Ok(mut slot) = running.pump_due.lock() {
                    *slot = None;
                }
                chromium::pump();
            }
            let next_pump = running.pump_due.lock().ok().and_then(|slot| *slot).unwrap_or(now + Duration::from_millis(33));
            wait_until = Some(next_pump.min(now + Duration::from_millis(33)));
        }
        let due = running.repaint_at.lock().ok().and_then(|slot| *slot);
        if let Some(due) = due {
            if due <= now + Duration::from_millis(1) {
                if let Ok(mut slot) = running.repaint_at.lock() {
                    *slot = None;
                }
                running.browser.window.request_redraw();
            } else {
                wait_until = Some(wait_until.map_or(due, |current| current.min(due)));
            }
        }
        if !running.test_steps.is_empty() {
            let step_due = running.test_pause.unwrap_or(now + Duration::from_millis(100)).max(now + Duration::from_millis(20));
            if step_due <= now + Duration::from_millis(25) {
                running.browser.window.request_redraw();
            }
            wait_until = Some(wait_until.map_or(step_due, |current| current.min(step_due)));
        }
        #[cfg(target_os = "linux")]
        if crate::profiles::setup_requested() {
            running.browser.window.set_visible(false);
            event_loop.exit();
            return;
        }
        #[cfg(target_os = "linux")]
        if crate::profiles::active() {
            if crate::profiles::tick() {
                running.browser.window.set_visible(false);
                event_loop.exit();
                return;
            }
            let poll = now + Duration::from_secs(1);
            wait_until = Some(wait_until.map_or(poll, |current| current.min(poll)));
        }
        match wait_until {
            Some(due) => event_loop.set_control_flow(ControlFlow::WaitUntil(due)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let App::Running(running) = self else {
            return;
        };
        running.browser.servo.spin_event_loop();
        #[cfg(target_os = "linux")]
        if matches!(event, WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::CursorMoved { .. } | WindowEvent::Touch(_)) {
            crate::profiles::note_input();
        }
        let response = running.egui.on_window_event(&running.browser.window, &event);
        if response.repaint && !matches!(event, WindowEvent::RedrawRequested) {
            running.browser.window.request_redraw();
        }

        match event {
            WindowEvent::CloseRequested => {
                if (running.browser.dirty_editors() > 0 && !running.ui.settings.remember_files) || crate::downloads::running() > 0 {
                    running.ui.confirm = Some(ui::Confirm::Quit);
                    running.browser.window.request_redraw();
                } else {
                    running.browser.window.set_visible(false);
                    event_loop.exit();
                }
            },
            WindowEvent::RedrawRequested => {
                if running.redraw() {
                    running.browser.window.set_visible(false);
                    event_loop.exit();
                }
            },
            WindowEvent::HoveredFile(_) => {
                running.ui.drop_hover = true;
                running.browser.window.request_redraw();
            },
            WindowEvent::HoveredFileCancelled => {
                running.ui.drop_hover = false;
                running.browser.window.request_redraw();
            },
            WindowEvent::DroppedFile(path) => running.dropped(vec![path]),
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    running.window_context.resize(size);
                }
                running.browser.window.request_redraw();
            },
            WindowEvent::ModifiersChanged(modifiers) => running.modifiers = modifiers.state(),
            WindowEvent::Focused(true) => {
                let stamp = settings::stamp();
                if stamp != running.settings_stamp {
                    running.settings_stamp = stamp;
                    running.ui.settings = Settings::load();
                }
                running.ui.bookmarks.reload();
                running.browser.window.request_redraw();
            },
            WindowEvent::Focused(false) if running.ui.settings.autosave_leave => {
                for problem in running.browser.autosave(0, true) {
                    running.ui.notice = Some(problem);
                }
                running.browser.window.request_redraw();
            },
            WindowEvent::CursorMoved { position, .. } => {
                running.mouse = position;
                if let Some(edge) = resize_edge(&running.browser.window, position, running.frameless) {
                    running.browser.window.set_cursor(edge_cursor(edge));
                    return;
                }
                if let Some(anchor) = running.chord {
                    let steps = ((position.x - anchor) / 60.0).trunc() as i32;
                    if steps != 0 {
                        for _ in 0..steps.abs() {
                            running.browser.zoom(steps.signum());
                        }
                        running.chord = Some(anchor + steps as f64 * 60.0);
                        running.browser.window.request_redraw();
                    }
                    return;
                }
                if running.autoscroll.is_some() {
                    running.browser.window.request_redraw();
                    return;
                }
                if let (Some((x, y)), Some((_, popup, ..))) = (running.popup_point(), running.browser.extension_popup()) {
                    popup.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(DevicePoint::new(x, y).into())));
                    return;
                }
                if let Some((side, x, y)) = running.dock_point() {
                    if let Some(page) = running.browser.dock_chromium(side) {
                        let scale = page.scale();
                        page.mouse_move(x / scale, y / scale, chromium::modifiers(running.modifiers));
                    } else if let Some((webview, _)) = running.browser.dock_web(side) {
                        webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(DevicePoint::new(x, y).into())));
                    }
                    return;
                }
                if let Some(page) = running.browser.active_chromium() {
                    match running.page_point() {
                        Some(point) => {
                            running.mouse_in_page = true;
                            page.mouse_move(point.x, point.y, chromium::modifiers(running.modifiers));
                        },
                        None if page.dragging() => {
                            let point = running.page_point_unclamped();
                            page.mouse_move(point.x, point.y, chromium::modifiers(running.modifiers));
                        },
                        None if running.mouse_in_page => {
                            running.mouse_in_page = false;
                            page.mouse_leave();
                        },
                        None => {},
                    }
                    return;
                }
                let Some(webview) = running.browser.active() else {
                    return;
                };
                match running.page_point() {
                    Some(point) => {
                        running.mouse_in_page = true;
                        webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point.into())));
                    },
                    None if running.mouse_in_page => {
                        running.mouse_in_page = false;
                        webview.notify_input_event(InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()));
                    },
                    None => {},
                }
            },
            WindowEvent::CursorLeft { .. } => {
                if running.mouse_in_page {
                    running.mouse_in_page = false;
                    if let Some(page) = running.browser.active_chromium() {
                        page.mouse_leave();
                    }
                    if let Some(webview) = running.browser.active() {
                        webview.notify_input_event(InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()));
                    }
                }
            },
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Pressed && button == winit::event::MouseButton::Left {
                    if let Some(edge) = resize_edge(&running.browser.window, running.mouse, running.frameless) {
                        let _ = running.browser.window.drag_resize_window(edge);
                        return;
                    }
                }
                if running.autoscroll.is_some() {
                    if state == ElementState::Pressed {
                        running.stop_autoscroll();
                    }
                    return;
                }
                if let Some((_, popup, ..)) = running.browser.extension_popup() {
                    match running.popup_point() {
                        Some((x, y)) => {
                            let mapped = match button {
                                winit::event::MouseButton::Left => MouseButton::Primary,
                                winit::event::MouseButton::Right => MouseButton::Secondary,
                                winit::event::MouseButton::Middle => MouseButton::Auxiliary,
                                winit::event::MouseButton::Back => MouseButton::Back,
                                winit::event::MouseButton::Forward => MouseButton::Forward,
                                winit::event::MouseButton::Other(value) => MouseButton::Other(value),
                            };
                            let action = if state == ElementState::Pressed { MouseButtonAction::Down } else { MouseButtonAction::Up };
                            if state == ElementState::Pressed {
                                running.egui.egui_ctx.memory_mut(|memory| {
                                    if let Some(id) = memory.focused() {
                                        memory.surrender_focus(id);
                                    }
                                });
                                popup.set_focused(true);
                                running.ui.popup_focus = true;
                            }
                            popup.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, mapped, DevicePoint::new(x, y).into())));
                            return;
                        },
                        None if state == ElementState::Pressed && !running.on_popup_anchor() => {
                            running.browser.close_extension_popup();
                            running.ui.popup_rect = None;
                            running.ui.popup_focus = false;
                        },
                        None => {},
                    }
                }
                if let Some((side, x, y)) = running.dock_point() {
                    let down = state == ElementState::Pressed;
                    if let Some(page) = running.browser.dock_chromium(side) {
                        let scale = page.scale();
                        let code = match button {
                            winit::event::MouseButton::Middle => Some(1),
                            winit::event::MouseButton::Right => Some(2),
                            winit::event::MouseButton::Left => Some(0),
                            _ => None,
                        };
                        if let Some(code) = code {
                            page.mouse_button(x / scale, y / scale, code, down, 1, chromium::modifiers(running.modifiers));
                        }
                    } else if let Some((webview, _)) = running.browser.dock_web(side) {
                        let button = match button {
                            winit::event::MouseButton::Left => MouseButton::Primary,
                            winit::event::MouseButton::Right => MouseButton::Secondary,
                            winit::event::MouseButton::Middle => MouseButton::Auxiliary,
                            winit::event::MouseButton::Back => MouseButton::Back,
                            winit::event::MouseButton::Forward => MouseButton::Forward,
                            winit::event::MouseButton::Other(value) => MouseButton::Other(value),
                        };
                        if down {
                            running.egui.egui_ctx.memory_mut(|memory| {
                                if let Some(id) = memory.focused() {
                                    memory.surrender_focus(id);
                                }
                            });
                            webview.set_focused(true);
                        }
                        let action = if down { MouseButtonAction::Down } else { MouseButtonAction::Up };
                        webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, DevicePoint::new(x, y).into())));
                    }
                    return;
                }
                if state == ElementState::Released && running.page_point().is_none() {
                    if let Some(page) = running.browser.active_chromium().filter(|page| page.dragging()) {
                        let point = running.page_point_unclamped();
                        let code = match button {
                            winit::event::MouseButton::Middle => 1,
                            winit::event::MouseButton::Right => 2,
                            _ => 0,
                        };
                        page.mouse_button(point.x, point.y, code, false, 1, chromium::modifiers(running.modifiers));
                        return;
                    }
                }
                if response.consumed {
                    if state == ElementState::Released {
                        match button {
                            winit::event::MouseButton::Left => running.left_held = false,
                            winit::event::MouseButton::Right => {
                                running.right_held = false;
                                running.deferred_right = false;
                            },
                            _ => {},
                        }
                        if !running.left_held && !running.right_held {
                            running.chord = None;
                        }
                    }
                    return;
                }
                let chord_point = running.page_point().or_else(|| (running.chord.is_some() || running.deferred_right).then(|| running.page_point_unclamped()));
                if let Some(point) = chord_point {
                    if running.chord_button(button, state, point) {
                        return;
                    }
                }
                if let (Some(point), Some(page)) = (running.page_point(), running.browser.active_chromium()) {
                    let code = match button {
                        winit::event::MouseButton::Middle => 1,
                        winit::event::MouseButton::Right => 2,
                        winit::event::MouseButton::Left => 0,
                        winit::event::MouseButton::Back => {
                            if state == ElementState::Pressed {
                                page.back();
                            }
                            return;
                        },
                        winit::event::MouseButton::Forward => {
                            if state == ElementState::Pressed {
                                page.forward();
                            }
                            return;
                        },
                        _ => return,
                    };
                    let down = state == ElementState::Pressed;
                    let clicks = if down {
                        let now = Instant::now();
                        let count = match running.last_click {
                            Some((when, at, previous, count))
                                if previous == code
                                    && now.duration_since(when) < Duration::from_millis(500)
                                    && (at.x - running.mouse.x).abs() < 5.0
                                    && (at.y - running.mouse.y).abs() < 5.0 =>
                            {
                                count + 1
                            },
                            _ => 1,
                        };
                        running.last_click = Some((now, running.mouse, code, count));
                        count
                    } else {
                        running.last_click.map(|(_, _, _, count)| count).unwrap_or(1)
                    };
                    if down {
                        running.egui.egui_ctx.memory_mut(|memory| {
                            if let Some(id) = memory.focused() {
                                memory.surrender_focus(id);
                            }
                        });
                    }
                    page.mouse_button(point.x, point.y, code, down, clicks, chromium::modifiers(running.modifiers));
                    return;
                }
                let (Some(point), Some(webview)) = (running.page_point(), running.browser.active()) else {
                    return;
                };
                let button = match button {
                    winit::event::MouseButton::Left => MouseButton::Primary,
                    winit::event::MouseButton::Right => MouseButton::Secondary,
                    winit::event::MouseButton::Middle => MouseButton::Auxiliary,
                    winit::event::MouseButton::Back => MouseButton::Back,
                    winit::event::MouseButton::Forward => MouseButton::Forward,
                    winit::event::MouseButton::Other(value) => MouseButton::Other(value),
                };
                let action = match state {
                    ElementState::Pressed => MouseButtonAction::Down,
                    ElementState::Released => MouseButtonAction::Up,
                };
                let link_click = button == MouseButton::Auxiliary || (button == MouseButton::Primary && running.modifiers.control_key());
                if link_click {
                    match state {
                        ElementState::Pressed => {
                            running.held_link_click = Some(button);
                            return;
                        },
                        ElementState::Released if running.held_link_click == Some(button) => {
                            running.held_link_click = None;
                            let replay = webview.clone();
                            running.browser.link_at(point.x, point.y, move |browser, url| match url {
                                Some(url) => browser.open_tab_background(url),
                                None => {
                                    for action in [MouseButtonAction::Down, MouseButtonAction::Up] {
                                        replay.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, point.into())));
                                    }
                                    if button == MouseButton::Auxiliary {
                                        browser.autoscroll_request.set(true);
                                        browser.window.request_redraw();
                                    }
                                },
                            });
                            return;
                        },
                        ElementState::Released => {},
                    }
                }
                if state == ElementState::Pressed {
                    running.egui.egui_ctx.memory_mut(|memory| {
                        if let Some(id) = memory.focused() {
                            memory.surrender_focus(id);
                        }
                    });
                    webview.set_focused(true);
                }
                webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, point.into())));
            },
            WindowEvent::MouseWheel { delta, .. } => {
                if running.popup_point().is_none() && running.pointer_over_overlay() {
                    running.browser.window.request_redraw();
                    return;
                }
                if let (Some((x, y)), Some((_, popup, ..))) = (running.popup_point(), running.browser.extension_popup()) {
                    let (dx, dy) = match delta {
                        MouseScrollDelta::LineDelta(dx, dy) => ((dx * 76.0) as f64, (dy * 76.0) as f64),
                        MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
                    };
                    popup.notify_input_event(InputEvent::Wheel(WheelEvent::new(WheelDelta { x: dx, y: dy, z: 0.0, mode: WheelMode::DeltaPixel }, DevicePoint::new(x, y).into(), keys::modifiers(running.modifiers))));
                    return;
                }
                if let Some((side, x, y)) = running.dock_point() {
                    if let Some(page) = running.browser.dock_chromium(side) {
                        let scale = page.scale();
                        let (dx, dy) = match delta {
                            MouseScrollDelta::LineDelta(dx, dy) => ((dx * 120.0) as f64, (dy * 120.0) as f64),
                            MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
                        };
                        page.wheel(x / scale, y / scale, dx, dy, chromium::modifiers(running.modifiers));
                    } else if let Some((webview, _)) = running.browser.dock_web(side) {
                        let (dx, dy) = match delta {
                            MouseScrollDelta::LineDelta(dx, dy) => ((dx * 76.0) as f64, (dy * 76.0) as f64),
                            MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
                        };
                        webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                            WheelDelta { x: dx, y: dy, z: 0.0, mode: WheelMode::DeltaPixel },
                            DevicePoint::new(x, y).into(),
                            keys::modifiers(running.modifiers),
                        )));
                    }
                    return;
                }
                let Some(point) = running.page_point() else {
                    return;
                };
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(dx, dy) => ((dx * 76.0) as f64, (dy * 76.0) as f64),
                    MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
                };
                if running.modifiers.control_key() {
                    if y.abs() > 0.5 {
                        running.browser.zoom(if y > 0.0 { 1 } else { -1 });
                    }
                    return;
                }
                if let Some(page) = running.browser.active_chromium() {
                    let (dx, dy) = match delta {
                        MouseScrollDelta::LineDelta(dx, dy) => ((dx * 120.0) as f64, (dy * 120.0) as f64),
                        MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
                    };
                    page.wheel(point.x, point.y, dx, dy, chromium::modifiers(running.modifiers));
                    return;
                }
                let Some(webview) = running.browser.active() else {
                    return;
                };
                webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                    WheelDelta { x, y, z: 0.0, mode: WheelMode::DeltaPixel },
                    point.into(),
                    keys::modifiers(running.modifiers),
                )));
            },
            WindowEvent::KeyboardInput { event, .. } => {
                if running.autoscroll.is_some() {
                    if event.state == ElementState::Pressed {
                        running.stop_autoscroll();
                    }
                    return;
                }
                let is_alt = matches!(event.logical_key, winit::keyboard::Key::Named(winit::keyboard::NamedKey::Alt));
                if event.state.is_pressed() {
                    running.alt_alone = is_alt && !event.repeat;
                } else if is_alt && running.alt_alone {
                    running.alt_alone = false;
                    if !running.ui.settings.menu_bar {
                        running.ui.menu_peek = !running.ui.menu_peek;
                        running.browser.window.request_redraw();
                    }
                }
                if running.browser.page_fullscreen.get()
                    && event.state.is_pressed()
                    && matches!(event.logical_key, winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape))
                {
                    running.browser.exit_page_fullscreen();
                    running.browser.window.request_redraw();
                    return;
                }
                if event.state.is_pressed() && !event.repeat {
                    if let Some((host, command)) = crate::extensionsui::match_shortcut(&event.logical_key, running.modifiers) {
                        if command.starts_with("_execute_") && command.ends_with("action") {
                            crate::extensionsui::queue_click(&host);
                        } else if command == "_execute_sidebar_action" {
                            crate::extensions::open_side_panel(&host);
                        } else {
                            crate::extensions::command(&host, &command, running.browser.active_tab_key().as_deref());
                        }
                        running.browser.window.request_redraw();
                        return;
                    }
                }
                if running.ui.popup_focus {
                    if let Some((_, popup, ..)) = running.browser.extension_popup() {
                        if event.state.is_pressed() && matches!(event.logical_key, winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)) {
                            running.browser.close_extension_popup();
                            running.ui.popup_rect = None;
                            running.ui.popup_focus = false;
                            return;
                        }
                        if !running.egui.egui_ctx.egui_wants_keyboard_input() {
                            if let Some(key_event) = keys::to_servo(&event, running.modifiers) {
                                popup.notify_input_event(InputEvent::Keyboard(key_event));
                            }
                            return;
                        }
                    } else {
                        running.ui.popup_focus = false;
                    }
                }
                if let Some(side) = running.ui.dock_focus.filter(|side| running.browser.dock_is_web(*side)) {
                    if running.egui.egui_ctx.egui_wants_keyboard_input() || is_browser_shortcut(&event, running.modifiers) {
                        return;
                    }
                    if let Some(page) = running.browser.dock_chromium(side) {
                        page.key(&event, chromium::modifiers(running.modifiers));
                    } else if let (Some((webview, _)), Some(key_event)) = (running.browser.dock_web(side), keys::to_servo(&event, running.modifiers)) {
                        webview.notify_input_event(InputEvent::Keyboard(key_event));
                    }
                    return;
                }
                if !running.page_visible
                    || running.egui.egui_ctx.egui_wants_keyboard_input()
                    || is_browser_shortcut(&event, running.modifiers)
                {
                    return;
                }
                if let Some(page) = running.browser.active_chromium() {
                    page.key(&event, chromium::modifiers(running.modifiers));
                    return;
                }
                if let (Some(webview), Some(key_event)) = (running.browser.active(), keys::to_servo(&event, running.modifiers)) {
                    webview.notify_input_event(InputEvent::Keyboard(key_event));
                }
            },
            _ => {},
        }
    }
}

impl Running {
    fn dropped(&mut self, paths: Vec<PathBuf>) {
        self.ui.drop_hover = false;
        let uploaded = self.browser.active_files().is_some_and(|mut files| files.drop_files(paths.clone()));
        if !uploaded {
            for path in &paths {
                if let Err(error) = self.browser.open_path(path) {
                    self.ui.notice = Some(error);
                }
            }
        }
        self.browser.window.request_redraw();
    }

    #[cfg(target_os = "linux")]
    fn poll_drops(&mut self) {
        let events: Vec<_> = self.drops.as_ref().map(|drops| drops.try_iter().collect()).unwrap_or_default();
        for event in events {
            match event {
                crate::waylanddrop::DropEvent::Hover => {
                    self.ui.drop_hover = true;
                    self.browser.window.request_redraw();
                },
                crate::waylanddrop::DropEvent::Cancel => {
                    self.ui.drop_hover = false;
                    self.browser.window.request_redraw();
                },
                crate::waylanddrop::DropEvent::Dropped(paths) => self.dropped(paths),
                crate::waylanddrop::DropEvent::Links(links) => {
                    self.ui.drop_hover = false;
                    for link in links {
                        if let Ok(url) = url::Url::parse(&link) {
                            self.browser.open_tab(url);
                        }
                    }
                    self.browser.window.request_redraw();
                },
                crate::waylanddrop::DropEvent::TabDropped(payload, x) => {
                    let place = self.ui.tab_rects.iter().filter(|rect| (rect.center().x as f64) < x).count();
                    self.ui.drop_hover = false;
                    let target = serde_json::from_str::<serde_json::Value>(&payload).ok().and_then(|value| value.get("target").and_then(|target| target.as_str()).map(str::to_string));
                    if let Some(target) = target {
                        if std::path::Path::new(&target).is_absolute() {
                            self.dropped(vec![PathBuf::from(target)]);
                        } else if let Ok(url) = url::Url::parse(&target) {
                            self.browser.open_tab(url);
                            let last = self.browser.count().saturating_sub(1);
                            if place < last {
                                self.browser.move_tab(last, place);
                            }
                        }
                    }
                    self.browser.window.request_redraw();
                },
                crate::waylanddrop::DropEvent::DragFinished => {
                    if let Some(index) = self.dragged_tab.take() {
                        if self.browser.count() <= 1 {
                            self.exit_requested = true;
                        } else {
                            self.browser.close_tab(index);
                        }
                        self.browser.window.request_redraw();
                    }
                },
                crate::waylanddrop::DropEvent::DragCancelled => {
                    if let Some(index) = self.dragged_tab.take() {
                        if self.browser.count() > 1 {
                            tab_to_window(&self.browser, &mut self.ui, index);
                        } else if let Ok(target) = movable_target(&self.browser, index) {
                            match crate::instance::spawn_with(crate::instance::private(), Some(target)) {
                                Ok(()) => self.exit_requested = true,
                                Err(error) => self.ui.notice = Some(format!("Could not move the window: {error}")),
                            }
                        }
                        self.browser.window.request_redraw();
                    }
                },
            }
        }
    }

    fn pointer_over_overlay(&self) -> bool {
        let ppp = self.egui.egui_ctx.pixels_per_point();
        let point = egui::pos2(self.mouse.x as f32 / ppp, self.mouse.y as f32 / ppp);
        self.egui.egui_ctx.layer_id_at(point).is_some_and(|layer| matches!(layer.order, egui::Order::Middle | egui::Order::Foreground | egui::Order::Tooltip | egui::Order::Debug))
    }

    fn popup_point(&self) -> Option<(f32, f32)> {
        let rect = self.ui.popup_rect?;
        let ppp = self.egui.egui_ctx.pixels_per_point();
        let point = egui::pos2(self.mouse.x as f32, self.mouse.y as f32);
        let physical = egui::Rect::from_min_max((rect.min.to_vec2() * ppp).to_pos2(), (rect.max.to_vec2() * ppp).to_pos2());
        physical.contains(point).then(|| (point.x - physical.min.x, point.y - physical.min.y))
    }

    fn on_popup_anchor(&self) -> bool {
        let ppp = self.egui.egui_ctx.pixels_per_point();
        let point = egui::pos2(self.mouse.x as f32 / ppp, self.mouse.y as f32 / ppp);
        self.ui.popup_anchor.is_some_and(|rect| rect.contains(point))
    }

    fn dock_point(&self) -> Option<(crate::browser::Side, f32, f32)> {
        let ppp = self.egui.egui_ctx.pixels_per_point();
        let point = egui::pos2(self.mouse.x as f32, self.mouse.y as f32);
        self.ui.dock_web_rects.iter().find_map(|(side, rect)| {
            let physical = egui::Rect::from_min_max((rect.min.to_vec2() * ppp).to_pos2(), (rect.max.to_vec2() * ppp).to_pos2());
            physical.contains(point).then(|| (*side, point.x - physical.min.x, point.y - physical.min.y))
        })
    }

    fn stop_autoscroll(&mut self) {
        self.autoscroll = None;
        self.ui.autoscroll_at = None;
        self.browser.window.request_redraw();
    }

    fn tick_autoscroll(&mut self) {
        if self.browser.autoscroll_request.take() {
            if self.browser.active().is_some() {
                self.autoscroll = Some((self.mouse, Instant::now()));
                self.ui.autoscroll_at = Some(egui::pos2(self.mouse.x as f32, self.mouse.y as f32));
            }
        }
        let Some((origin, last)) = self.autoscroll else {
            return;
        };
        let (Some(webview), Some(point)) = (self.browser.active(), self.page_point().or_else(|| Some(self.page_point_unclamped()))) else {
            self.stop_autoscroll();
            return;
        };
        let now = Instant::now();
        let elapsed = now.duration_since(last).as_secs_f64().min(0.1);
        self.autoscroll = Some((origin, now));
        let speed = |distance: f64| {
            let beyond = distance.abs() - 12.0;
            if beyond <= 0.0 { 0.0 } else { beyond * 7.0 * distance.signum() }
        };
        let dx = speed(self.mouse.x - origin.x) * elapsed;
        let dy = speed(self.mouse.y - origin.y) * elapsed;
        if dx != 0.0 || dy != 0.0 {
            webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                WheelDelta { x: -dx, y: -dy, z: 0.0, mode: WheelMode::DeltaPixel },
                point.into(),
                keys::modifiers(self.modifiers),
            )));
        }
        self.browser.window.request_redraw();
    }

    fn send_page_button(&self, point: DevicePoint, button: MouseButton, down: bool) {
        if let Some(page) = self.browser.active_chromium() {
            let code = match button {
                MouseButton::Secondary => 2,
                MouseButton::Auxiliary => 1,
                _ => 0,
            };
            page.mouse_button(point.x, point.y, code, down, 1, chromium::modifiers(self.modifiers));
        } else if let Some(webview) = self.browser.active() {
            let action = if down { MouseButtonAction::Down } else { MouseButtonAction::Up };
            webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, point.into())));
        }
    }

    fn chord_button(&mut self, button: winit::event::MouseButton, state: ElementState, point: DevicePoint) -> bool {
        use winit::event::MouseButton as Pressed;
        let down = state == ElementState::Pressed;
        match (button, down) {
            (Pressed::Left, true) => {
                self.left_held = true;
                if self.right_held {
                    self.deferred_right = false;
                    self.chord = Some(self.mouse.x);
                    return true;
                }
                false
            },
            (Pressed::Right, true) => {
                self.right_held = true;
                if self.left_held {
                    self.send_page_button(point, MouseButton::Primary, false);
                    self.chord = Some(self.mouse.x);
                } else {
                    self.deferred_right = true;
                }
                true
            },
            (Pressed::Right, false) => {
                self.right_held = false;
                if self.chord.is_some() {
                    if !self.left_held {
                        self.chord = None;
                    }
                    return true;
                }
                if std::mem::take(&mut self.deferred_right) {
                    self.send_page_button(point, MouseButton::Secondary, true);
                    self.send_page_button(point, MouseButton::Secondary, false);
                    return true;
                }
                false
            },
            (Pressed::Left, false) => {
                self.left_held = false;
                if self.chord.is_some() {
                    if !self.right_held {
                        self.chord = None;
                    }
                    return true;
                }
                false
            },
            _ => false,
        }
    }

    fn page_point_unclamped(&self) -> DevicePoint {
        DevicePoint::new(self.mouse.x as f32 - self.page_rect.min.x, self.mouse.y as f32 - self.page_rect.min.y)
    }

    fn page_point(&self) -> Option<DevicePoint> {
        if !self.page_visible {
            return None;
        }
        let point = egui::pos2(self.mouse.x as f32, self.mouse.y as f32);
        if !self.page_rect.contains(point) {
            return None;
        }
        Some(DevicePoint::new(point.x - self.page_rect.min.x, point.y - self.page_rect.min.y))
    }

    fn redraw(&mut self) -> bool {
        if self.exit_requested {
            return true;
        }
        self.tick_autoscroll();
        let frameless = !self.ui.settings.menu_bar && !self.browser.page_fullscreen.get();
        if frameless != self.frameless {
            self.frameless = frameless;
            self.browser.window.set_decorations(!frameless);
        }
        self.ui.window_maximized = self.browser.window.is_maximized();
        state_theme(&self.system_theme, &mut self.ui);
        if let Some(on) = self.browser.take_fullscreen_request() {
            let window = &self.browser.window;
            if on {
                if self.fullscreen_before.is_none() {
                    self.fullscreen_before = Some(window.fullscreen().is_some());
                }
                window.set_fullscreen(Some(Fullscreen::Borderless(None)));
            } else if let Some(before) = self.fullscreen_before.take() {
                if !before {
                    window.set_fullscreen(None);
                }
            }
            self.browser.page_fullscreen.set(on);
            self.ui.page_fullscreen = on;
        }
        let Running { browser, window_context, egui, ui: state, top_px, page_rect, page_visible, title, started, snapshot, mouse, test_steps, test_pause, test_shot, dragged_tab, test_events, .. } = self;
        #[cfg(target_os = "linux")]
        let dragger = &self.dragger;
        browser.poll_chromium();
        if state.settings.auto_update
            && crate::update::system_managed().is_none()
            && crate::instance::primary()
            && !crate::instance::private()
            && crate::update::due(Duration::from_secs(24 * 3600), Duration::from_secs(12), *started)
        {
            let wake = egui.egui_ctx.clone();
            crate::update::check(false, Arc::new(move || wake.request_repaint()));
        }
        browser.poll_tools(&egui.egui_ctx);
        if let Some(mut desktop) = browser.active_desktop() {
            if desktop.wants_clipboard() {
                desktop.local_clipboard(egui.egui_winit.clipboard_text());
            }
        }
        if state.settings.remember_files && crate::instance::primary() && !crate::instance::private() {
            crate::editor_session::maybe_save(browser);
        }
        if state.settings.autosave > 0 {
            for problem in browser.autosave(state.settings.autosave, false) {
                state.notice = Some(problem);
            }
        }
        if state.notice.is_none() {
            if let Some(notice) = browser.notices.borrow_mut().pop() {
                state.notice = Some(notice);
            }
        }
        let _ = browser.offscreen.make_current();
        let mut frame = None;
        egui.run(&browser.window, |root| {
            let drawn = ui::draw(root, browser, state);
            let ctx = root.ctx().clone();
            let pixels_per_point = ctx.pixels_per_point();
            *top_px = drawn.top * pixels_per_point;
            *page_visible = drawn.page_visible;
            let page = root.available_rect_before_wrap();
            state.page_origin = Some(page.min);
            *page_rect = egui::Rect::from_min_max((page.min.to_vec2() * pixels_per_point).to_pos2(), (page.max.to_vec2() * pixels_per_point).to_pos2());
            let chromium_page = browser.active_chromium();
            if drawn.page_visible && chromium_page.is_some() {
                if let Some(chromium_page) = chromium_page.as_ref() {
                    let scale = browser.window.scale_factor() as f32;
                    let physical = page.size() * pixels_per_point;
                    chromium_page.resize((physical.x / scale).round() as i32, (physical.y / scale).round() as i32, scale);
                    match chromium_page.texture(&ctx) {
                        Some(texture) => {
                            ctx.layer_painter(egui::LayerId::background()).image(
                                texture.id(),
                                page,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                egui::Color32::WHITE,
                            );
                        },
                        None => {
                            ctx.layer_painter(egui::LayerId::background()).rect_filled(page, 0.0, egui::Color32::WHITE);
                        },
                    }
                }
            } else if drawn.page_visible {
                if let Some(webview) = browser.active() {
                    let wanted = Size2D::new(page.width(), page.height()) * pixels_per_point;
                    if wanted != webview.size() && wanted.width >= 1.0 && wanted.height >= 1.0 {
                        webview.resize(PhysicalSize::new(wanted.width as u32, wanted.height as u32));
                    }
                    webview.paint();
                }
                if let Some(blit) = browser.offscreen.render_to_parent_callback() {
                    ctx.layer_painter(egui::LayerId::background()).add(egui::PaintCallback {
                        rect: page,
                        callback: Arc::new(CallbackFn::new(move |info, painter| {
                            let clip = info.viewport_in_pixels();
                            blit(
                                painter.gl(),
                                Rect::new(
                                    Point2D::new(clip.left_px, clip.from_bottom_px),
                                    Size2D::new(clip.width_px, clip.height_px),
                                ),
                            );
                        })),
                    });
                }
            }
            for (side, rect) in state.dock_web_rects.clone() {
                let Some((webview, surface)) = browser.dock_web(side) else {
                    continue;
                };
                let wanted = Size2D::new(rect.width(), rect.height()) * pixels_per_point;
                if wanted.width >= 1.0 && wanted.height >= 1.0 && wanted != webview.size() {
                    webview.resize(PhysicalSize::new(wanted.width as u32, wanted.height as u32));
                }
                let _ = surface.make_current();
                webview.paint();
                if let Some(blit) = surface.render_to_parent_callback() {
                    ctx.layer_painter(egui::LayerId::background()).add(egui::PaintCallback {
                        rect,
                        callback: Arc::new(CallbackFn::new(move |info, painter| {
                            let clip = info.viewport_in_pixels();
                            blit(painter.gl(), Rect::new(Point2D::new(clip.left_px, clip.from_bottom_px), Size2D::new(clip.width_px, clip.height_px)));
                        })),
                    });
                }
            }
            if let Some(url) = browser.ext_side.borrow_mut().take() {
                let open = browser.docks.borrow().iter().position(|dock| dock.side == browser::Side::Right && matches!(&dock.content, browser::Content::Web(view) if view.url().is_some_and(|known| known.as_str() == url)));
                if open.is_some() {
                    browser.close_dock(browser::Side::Right);
                } else if let Ok(parsed) = url::Url::parse(&url) {
                    let surface = Rc::new(window_context.offscreen_context(browser.window.inner_size()));
                    browser.dock_url(parsed, browser::Side::Right, surface);
                }
            }
            if let Some((host, url)) = browser.ext_popup.borrow_mut().take() {
                let surface = Rc::new(window_context.offscreen_context(browser.window.inner_size()));
                browser.open_extension_popup(&host, &url, surface);
                state.popup_focus = true;
            }
            state.popup_rect = None;
            if let Some((_, webview, surface, (width, height))) = browser.extension_popup() {
                let screen = ctx.content_rect();
                let anchor = state.popup_anchor.unwrap_or(egui::Rect::from_min_size(egui::pos2(screen.right() - 40.0, 64.0), egui::vec2(28.0, 26.0)));
                let size = egui::vec2(width.min(screen.width() - 16.0), height.min(screen.height() - anchor.bottom() - 16.0).max(40.0));
                let left = (anchor.right() - size.x).clamp(8.0, (screen.right() - size.x - 8.0).max(8.0));
                let rect = egui::Rect::from_min_size(egui::pos2(left, anchor.bottom() + 4.0), size);
                state.popup_rect = Some(rect);
                let wanted = Size2D::new(rect.width(), rect.height()) * pixels_per_point;
                if wanted.width >= 1.0 && wanted.height >= 1.0 && wanted != webview.size() {
                    webview.resize(PhysicalSize::new(wanted.width as u32, wanted.height as u32));
                }
                let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("mimir-extension-popup"));
                let painter = ctx.layer_painter(layer);
                painter.rect_filled(rect.expand(6.0).translate(egui::vec2(0.0, 3.0)), 10.0, egui::Color32::from_black_alpha(60));
                painter.rect_filled(rect.expand(1.0), 6.0, ctx.global_style().visuals.window_stroke.color);
                painter.rect_filled(rect, 4.0, egui::Color32::WHITE);
                let _ = surface.make_current();
                webview.paint();
                if let Some(blit) = surface.render_to_parent_callback() {
                    painter.add(egui::PaintCallback {
                        rect,
                        callback: Arc::new(CallbackFn::new(move |info, painter| {
                            let clip = info.viewport_in_pixels();
                            blit(painter.gl(), Rect::new(Point2D::new(clip.left_px, clip.from_bottom_px), Size2D::new(clip.width_px, clip.height_px)));
                        })),
                    });
                }
            }
            let _ = browser.offscreen.make_current();
            frame = Some(drawn.actions);
        });
        let _ = browser.offscreen.make_current();
        window_context.prepare_for_rendering();
        egui.paint(&browser.window);
        let due_shot = if started.elapsed().as_secs()
            >= std::env::var("MIMIR_SNAPSHOT_AFTER").ok().and_then(|value| value.parse().ok()).unwrap_or(8)
        {
            snapshot.take()
        } else {
            None
        };
        let captures: Vec<(u64, String, u8)> = std::mem::take(&mut *browser.ext_captures.borrow_mut());
        if !captures.is_empty() {
            let size = window_context.size();
            let rect = servo::DeviceIntRect::from_size(servo::DeviceIntSize::new(size.width as i32, size.height as i32));
            let image = window_context.read_to_image(rect);
            for (id, format, quality) in captures {
                let result = image.as_ref().and_then(|image| {
                    let area = *page_rect;
                    let x = area.min.x.max(0.0) as u32;
                    let y = area.min.y.max(0.0) as u32;
                    let width = (area.width() as u32).min(image.width().saturating_sub(x));
                    let height = (area.height() as u32).min(image.height().saturating_sub(y));
                    if width == 0 || height == 0 {
                        return None;
                    }
                    let cropped = image::imageops::crop_imm(image, x, y, width, height).to_image();
                    let mut bytes = Vec::new();
                    let mime = if format == "jpeg" {
                        let rgb = image::DynamicImage::ImageRgba8(cropped).to_rgb8();
                        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut std::io::Cursor::new(&mut bytes), quality).encode_image(&rgb).ok()?;
                        "image/jpeg"
                    } else {
                        cropped.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).ok()?;
                        "image/png"
                    };
                    use base64::Engine;
                    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
                });
                crate::extensions::finish_request(id, match result {
                    Some(data) => serde_json::json!({ "r": data }),
                    None => serde_json::json!({ "error": "The tab could not be captured." }),
                });
            }
        }
        if let Some(path) = test_shot.take().or(due_shot) {
            {
                let size = window_context.size();
                let rect = servo::DeviceIntRect::from_size(servo::DeviceIntSize::new(size.width as i32, size.height as i32));
                match window_context.read_to_image(rect) {
                    Some(image) => {
                        if let Err(error) = image.save(&path) {
                            warn!("could not save the snapshot: {error}");
                        }
                    },
                    None => warn!("could not read the window for a snapshot"),
                }
            }
        }
        if snapshot.is_some() {
            browser.window.request_redraw();
        }
        window_context.present();

        if let Some(edge) = resize_edge(&browser.window, *mouse, !state.settings.menu_bar && !browser.page_fullscreen.get()) {
            browser.window.set_cursor_visible(true);
            browser.window.set_cursor(edge_cursor(edge));
        } else if *page_visible && page_rect.contains(egui::pos2(mouse.x as f32, mouse.y as f32)) {
            let cursor = match browser.active_chromium() {
                Some(page) => page.shared.cursor.get().or(Some(winit::window::CursorIcon::Default)),
                None => browser.page_cursor.get(),
            };
            match cursor {
                Some(icon) => {
                    browser.window.set_cursor_visible(true);
                    browser.window.set_cursor(icon);
                },
                None => browser.window.set_cursor_visible(false),
            }
        } else {
            browser.window.set_cursor_visible(true);
        }

        let wanted_title = if crate::instance::private() {
            format!("{} - Mimir Private Browsing", browser.active_label())
        } else {
            format!("{} - Mimir", browser.active_label())
        };
        if *title != wanted_title {
            browser.window.set_title(&wanted_title);
            *title = wanted_title;
        }

        let mut quit = std::env::var("MIMIR_QUIT_AFTER")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|seconds| started.elapsed().as_secs() >= seconds);
        if quit {
            eprintln!("mimir: quit requested at {:.3}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0));
        }
        if std::env::var_os("MIMIR_QUIT_AFTER").is_some() {
            browser.window.request_redraw();
        }
        if std::env::var_os("MIMIR_SCROLL_TEST").is_some() && (6..12).contains(&started.elapsed().as_secs()) {
            if let Some(webview) = browser.active() {
                webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                    WheelDelta { x: 0.0, y: -76.0, z: 0.0, mode: WheelMode::DeltaPixel },
                    DevicePoint::new(600.0, 400.0).into(),
                    keys::modifiers(ModifiersState::empty()),
                )));
            }
            browser.window.request_redraw();
        }
        let mut actions = frame.unwrap_or_default();
        if !test_steps.is_empty() {
            let due = started.elapsed().as_secs() >= 6 && test_pause.is_none_or(|until| Instant::now() >= until);
            if due {
                *test_pause = None;
                let step = test_steps.remove(0);
                match step.split_once(':') {
                    Some(("shot", path)) => *test_shot = Some(path.to_string()),
                    Some(("wait", millis)) => {
                        *test_pause = millis.parse::<u64>().ok().map(|millis| Instant::now() + Duration::from_millis(millis));
                    },
                    Some(("find", text)) => {
                        state.find_open = true;
                        state.find_text = text.to_string();
                        actions.push(Action::Find(1));
                    },
                    Some(("go", text)) => actions.push(Action::Go(text.to_string())),
                    Some(("gocom", text)) => actions.push(Action::GoWith(text.to_string(), ".com")),
                    Some(("findfiles", spec)) => {
                        if let Some((pattern, dir)) = spec.rsplit_once('|') {
                            let wake = egui.egui_ctx.clone();
                            let _ = crate::search::find_in_files(
                                crate::search::FilesSearch {
                                    query: crate::search::Query { text: pattern.into(), regex: true, ..Default::default() },
                                    dir: PathBuf::from(dir),
                                    filters: "*.rs".into(),
                                    subfolders: true,
                                    hidden: false,
                                },
                                Arc::new(move || wake.request_repaint()),
                            );
                        }
                    },
                    Some(("findtabs", pattern)) => actions.push(Action::FindAllTabs(crate::search::Query { text: pattern.into(), ..Default::default() })),
                    Some(("kbd", text)) => {
                        let input = egui.egui_winit.egui_input_mut();
                        let mut rest = text.replace("\\n", "\n");
                        let mut expanded: Vec<Result<char, egui::Key>> = Vec::new();
                        while !rest.is_empty() {
                            if let Some(after) = rest.strip_prefix('{') {
                                if let Some(close) = after.find('}') {
                                    let key = match &after[..close] {
                                        "down" => Some(egui::Key::ArrowDown),
                                        "up" => Some(egui::Key::ArrowUp),
                                        "left" => Some(egui::Key::ArrowLeft),
                                        "right" => Some(egui::Key::ArrowRight),
                                        "home" => Some(egui::Key::Home),
                                        "end" => Some(egui::Key::End),
                                        "tab" => Some(egui::Key::Tab),
                                        "backspace" => Some(egui::Key::Backspace),
                                        _ => None,
                                    };
                                    if let Some(key) = key {
                                        expanded.push(Err(key));
                                        rest = after[close + 1..].to_string();
                                        continue;
                                    }
                                }
                            }
                            let c = rest.chars().next().unwrap_or(' ');
                            expanded.push(Ok(c));
                            rest = rest[c.len_utf8()..].to_string();
                        }
                        for item in expanded {
                            let c = match item {
                                Err(key) => {
                                    for pressed in [true, false] {
                                        input.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
                                    }
                                    continue;
                                },
                                Ok(c) => c,
                            };
                            if c == '\n' {
                                for pressed in [true, false] {
                                    input.events.push(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
                                }
                            } else {
                                input.events.push(egui::Event::Text(c.to_string()));
                            }
                        }
                        browser.window.request_redraw();
                    },
                    Some((kind @ ("dockclick" | "dockrclick"), place)) => {
                        let button = if kind == "dockrclick" { MouseButton::Secondary } else { MouseButton::Primary };
                        if let Some((x, y)) = place.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
                            let ppp = egui.egui_ctx.pixels_per_point();
                            for (side, rect) in state.dock_web_rects.clone() {
                                let physical = egui::Rect::from_min_max((rect.min.to_vec2() * ppp).to_pos2(), (rect.max.to_vec2() * ppp).to_pos2());
                                if physical.contains(egui::pos2(x, y)) {
                                    let point = DevicePoint::new(x - physical.min.x, y - physical.min.y);
                                    if let Some((webview, _)) = browser.dock_web(side) {
                                        webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point.into())));
                                        for action in [MouseButtonAction::Down, MouseButtonAction::Up] {
                                            webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, point.into())));
                                        }
                                    }
                                }
                            }
                        }
                    },
                    Some(("files", command)) => {
                        if let Some(mut files) = browser.active_files() {
                            files.test(command);
                        }
                    },
                    Some(("rd", command)) => {
                        if let Some(mut desktop) = browser.active_desktop() {
                            eprintln!("mimir rd: {}", desktop.test(command));
                        } else {
                            eprintln!("mimir rd: no remote desktop tab");
                        }
                    },
                    Some(("rdopen", address)) => match crate::remote::Profile::from_url(address) {
                        Some((profile, password)) => browser.open_desktop(Some(profile), password),
                        None => eprintln!("mimir rd: not a remote desktop address {address}"),
                    },
                    Some(("rdtype", text)) => {
                        let input = egui.egui_winit.egui_input_mut();
                        for c in text.replace("\\n", "\n").chars() {
                            let key = match c {
                                '\n' => Some(egui::Key::Enter),
                                ' ' => Some(egui::Key::Space),
                                _ => egui::Key::from_name(&c.to_ascii_uppercase().to_string()),
                            };
                            let shift = c.is_ascii_uppercase();
                            let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
                            if let Some(key) = key {
                                input.events.push(egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers });
                            }
                            if c != '\n' {
                                input.events.push(egui::Event::Text(c.to_string()));
                            }
                            if let Some(key) = key {
                                input.events.push(egui::Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers });
                            }
                        }
                    },
                    Some(("rdkey", name)) => {
                        let mut modifiers = egui::Modifiers::NONE;
                        let mut last = name;
                        for part in name.split('+') {
                            match part {
                                "ctrl" => modifiers = modifiers | egui::Modifiers::COMMAND,
                                "shift" => modifiers = modifiers | egui::Modifiers::SHIFT,
                                "alt" => modifiers = modifiers | egui::Modifiers::ALT,
                                other => last = other,
                            }
                        }
                        let input = egui.egui_winit.egui_input_mut();
                        match (last, modifiers.command && !modifiers.shift && !modifiers.alt) {
                            ("c", true) => input.events.push(egui::Event::Copy),
                            ("x", true) => input.events.push(egui::Event::Cut),
                            ("v", true) => {
                                let text = egui.egui_winit.clipboard_text().unwrap_or_default();
                                egui.egui_winit.egui_input_mut().events.push(egui::Event::Paste(text));
                            },
                            _ => {
                                let key = match last {
                                    "enter" => Some(egui::Key::Enter),
                                    "escape" => Some(egui::Key::Escape),
                                    "delete" => Some(egui::Key::Delete),
                                    "backspace" => Some(egui::Key::Backspace),
                                    "tab" => Some(egui::Key::Tab),
                                    "home" => Some(egui::Key::Home),
                                    "end" => Some(egui::Key::End),
                                    other => egui::Key::from_name(&other.to_uppercase()),
                                };
                                if let Some(key) = key {
                                    for pressed in [true, false] {
                                        input.events.push(egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers });
                                    }
                                }
                            },
                        }
                    },
                    Some(("setclip", text)) => egui.egui_winit.set_clipboard_text(text.replace("\\n", "\n")),
                    Some(("getclip", _)) => eprintln!("mimir clip: {:?}", egui.egui_winit.clipboard_text()),
                    Some(("term", page)) => {
                        if let Some(mut terminal) = browser.active_terminal() {
                            terminal.ssh_test(page);
                        }
                    },
                    Some(("dl", "list")) => {
                        for item in crate::downloads::items() {
                            eprintln!("mimir dl: {} {} [{}] {} | {}", item.id, item.name, item.status(), item.path.display(), item.url);
                        }
                    },
                    Some(("dl", "retryall")) => {
                        for item in crate::downloads::items().into_iter().filter(|item| matches!(item.state, crate::downloads::State::Failed(_))) {
                            crate::downloads::retry(item.id, &crate::downloads::folder());
                        }
                    },
                    Some(("dl", "pauseall")) => crate::downloads::pause_all(true),
                    Some(("dl", "resumeall")) => crate::downloads::pause_all(false),
                    Some(("extinstall", path)) => match crate::extensions::install_file(std::path::Path::new(path)) {
                        Ok(ext) => eprintln!("mimir test: installed {} {} as {}", ext.name, ext.version, ext.host),
                        Err(error) => eprintln!("mimir test: install failed: {error}"),
                    },
                    Some(("extlink", link)) => match crate::extensions::install_url(link) {
                        Ok(ext) => eprintln!("mimir test: installed {} {} as {}", ext.name, ext.version, ext.host),
                        Err(error) => eprintln!("mimir test: install failed: {error}"),
                    },
                    Some(("extupdate", _)) => {
                        let report = crate::extensions::updates::check_now();
                        eprintln!("mimir test: update check {} checked, updated {:?}, failed {:?}", report.checked, report.updated, report.failed);
                    },
                    Some(("notice", text)) => state.notice = Some(text.to_string()),
                    Some(("pwadd", spec)) => {
                        let mut parts = spec.splitn(3, ',');
                        let (site, user, password) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
                        eprintln!("mimir test: password add {:?}", crate::passwords::add(site, user, password, "").map(|_| ()));
                    },
                    Some(("winclick", spec)) => {
                        let parts: Vec<f64> = spec.split(',').filter_map(|part| part.parse().ok()).collect();
                        if let [x, y, ..] = parts[..] {
                            test_events.push(WindowEvent::CursorMoved { device_id: winit::event::DeviceId::dummy(), position: winit::dpi::PhysicalPosition::new(x, y) });
                            test_steps.insert(0, format!("winbutton:{spec}"));
                            *test_pause = Some(Instant::now() + Duration::from_millis(120));
                        }
                    },
                    Some(("winwheel", spec)) => {
                        let parts: Vec<f64> = spec.split(',').filter_map(|part| part.parse().ok()).collect();
                        if let [x, y, lines] = parts[..] {
                            let device_id = winit::event::DeviceId::dummy();
                            test_events.push(WindowEvent::CursorMoved { device_id, position: winit::dpi::PhysicalPosition::new(x, y) });
                            test_events.push(WindowEvent::MouseWheel { device_id, delta: winit::event::MouseScrollDelta::LineDelta(0.0, lines as f32), phase: winit::event::TouchPhase::Moved });
                        }
                    },
                    Some(("winbutton", spec)) => {
                        let parts: Vec<f64> = spec.split(',').filter_map(|part| part.parse().ok()).collect();
                        if let [x, y, ..] = parts[..] {
                            let button = match parts.get(2) {
                                Some(&2.0) => winit::event::MouseButton::Right,
                                Some(&3.0) => winit::event::MouseButton::Middle,
                                _ => winit::event::MouseButton::Left,
                            };
                            let device_id = winit::event::DeviceId::dummy();
                            test_events.push(WindowEvent::CursorMoved { device_id, position: winit::dpi::PhysicalPosition::new(x, y) });
                            test_events.push(WindowEvent::MouseInput { device_id, state: ElementState::Pressed, button });
                            test_events.push(WindowEvent::MouseInput { device_id, state: ElementState::Released, button });
                        }
                    },
                    Some(("dump", label)) => {
                        let infos = browser.infos();
                        for (index, info) in infos.iter().enumerate() {
                            let mark = if index == browser.active_index() { "*" } else { " " };
                            let url = browser.url_at(index).map(|url| url.to_string()).unwrap_or_default();
                            eprintln!("mimir dump {label}: {mark}{index} [{}] {} | {url}", if info.chromium { "C" } else { "S" }, info.label);
                        }
                        eprintln!("mimir dump {label}: location={} docks={:?}", state.location, browser.dock_sides());
                    },
                    Some(("ptype", text)) => {
                        let text = text.replace("\\n", "\n");
                        if let Some(page) = browser.active_chromium() {
                            page.type_text(&text);
                        } else if let Some(webview) = browser.active() {
                            for c in text.chars() {
                                let key = if c == '\n' { servo::Key::Named(servo::NamedKey::Enter) } else { servo::Key::Character(c.to_string()) };
                                for state in [servo::KeyState::Down, servo::KeyState::Up] {
                                    webview.notify_input_event(InputEvent::Keyboard(servo::KeyboardEvent::from_state_and_key(state, key.clone())));
                                }
                            }
                        }
                    },
                    Some(("ubofilters", text)) => {
                        let sent = crate::ubo::request(
                            "dashboard",
                            serde_json::json!({ "what": "writeUserFilters", "content": text.replace("\\n", "\n"), "enabled": true, "trusted": false }),
                            Box::new(|reply| {
                                eprintln!("mimir test: user filters {reply}");
                                crate::ubo::request("dashboard", serde_json::json!({ "what": "reloadAllFilters" }), Box::new(|reply| eprintln!("mimir test: filters reloaded {reply}")));
                            }),
                        );
                        eprintln!("mimir test: user filters sent {sent}");
                    },
                    Some(("pwunlock", _)) => crate::passwords::test_unlock_fill(),
                    #[cfg(target_os = "linux")]
                    #[cfg(target_os = "linux")]
                    Some(("profile", "manage")) => {
                        crate::settingsui::show_profiles_section(&egui.egui_ctx);
                        actions.push(Action::OpenSettings);
                    },
                    #[cfg(target_os = "linux")]
                    Some(("profile", kind)) => eprintln!("mimir test: profile request {kind} {:?}", crate::profiles::request(kind)),
                    Some(("pwlist", _)) => {
                        for summary in crate::passwords::list().into_iter().flatten() {
                            eprintln!("mimir test: saved {} {}", summary.url, summary.username);
                        }
                    },
                    Some(("pwsave", _)) => {
                        if let Some(prompt) = crate::autofill::save_prompt() {
                            eprintln!("mimir test: save prompt {} update={}", prompt.origin, prompt.update);
                            eprintln!("mimir test: save {:?}", crate::autofill::answer(prompt.id, crate::autofill::Answer::Save));
                        } else {
                            eprintln!("mimir test: no save prompt");
                        }
                    },
                    Some(("cdelete", name)) => {
                        if let Some(container) = crate::containers::list().into_iter().find(|container| container.name == name) {
                            crate::containers::remove(&container.id);
                        }
                    },
                    Some(("bmexport", path)) => {
                        let _ = std::fs::write(path, state.bookmarks.export_html());
                    },
                    Some(("bmimport", path)) => {
                        let text = std::fs::read_to_string(path).unwrap_or_default();
                        eprintln!("mimir test: bookmark import {:?}", state.bookmarks.import_html(&text));
                    },
                    Some(("towindow", index)) => {
                        if let Ok(index) = index.parse::<usize>() {
                            actions.push(Action::TabToWindow(index));
                        }
                    },
                    Some(("dock", side)) => {
                        let side = match side {
                            "right" => browser::Side::Right,
                            "left" => browser::Side::Left,
                            _ => browser::Side::Bottom,
                        };
                        actions.push(Action::Dock(browser.active_index(), side));
                    },
                    Some(("comm", command)) => {
                        if let Some(mut terminal) = browser.active_terminal() {
                            match terminal.test(command) {
                                Ok(text) if !text.is_empty() => eprintln!("comm: {text}"),
                                Ok(_) => {},
                                Err(error) => eprintln!("comm error: {error}"),
                            }
                        }
                    },
                    Some(("ui", "quickopen")) => state.quick_open_now(),
                    Some(("ui", "about")) => state.about_open = true,
                    Some(("ui", "compare")) => state.compare_with_first_other(browser),
                    Some(("ui", "newtext")) => browser.open_editor(Editor::empty(browser.next_id())),
                    Some(("ui", "files")) => browser.open_files(None, None),
                    Some(("ui", "terminal")) => browser.open_terminal(None, None),
                    Some(("sleep", millis)) => {
                        *test_pause = millis.parse().ok().map(|millis| Instant::now() + Duration::from_millis(millis));
                    },
                    Some((kind @ ("press" | "move" | "release"), place)) => {
                        if let Some((x, y)) = place.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
                            let ppp = egui.egui_ctx.pixels_per_point();
                            let pos = egui::pos2(x / ppp, y / ppp);
                            let input = egui.egui_winit.egui_input_mut();
                            input.events.push(egui::Event::PointerMoved(pos));
                            if kind != "move" {
                                input.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: kind == "press", modifiers: egui::Modifiers::NONE });
                            }
                        }
                    },
                    Some(("wheel", spec)) => {
                        let parts: Vec<f32> = spec.split(',').filter_map(|part| part.parse().ok()).collect();
                        if let [x, y, lines] = parts[..] {
                            let ppp = egui.egui_ctx.pixels_per_point();
                            let pos = egui::pos2(x / ppp, y / ppp);
                            let input = egui.egui_winit.egui_input_mut();
                            input.events.push(egui::Event::PointerMoved(pos));
                            input.events.push(egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Line,
                                delta: egui::vec2(0.0, lines),
                                phase: egui::TouchPhase::Move,
                                source: egui::MouseWheelSource::Unknown,
                                modifiers: egui::Modifiers::NONE,
                            });
                        }
                    },
                    Some(("tap", place)) => {
                        if let Some((x, y)) = place.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
                            let ppp = egui.egui_ctx.pixels_per_point();
                            let pos = egui::pos2(x / ppp, y / ppp);
                            let input = egui.egui_winit.egui_input_mut();
                            input.events.push(egui::Event::PointerMoved(pos));
                            for pressed in [true, false] {
                                input.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                            }
                        }
                    },
                    Some(("ed", command)) => {
                        if let Some(mut editor) = browser.active_editor() {
                            editor.command(command);
                        }
                    },
                    Some(("type", text)) => {
                        if let Some(mut editor) = browser.active_editor() {
                            editor.view.insert(&text.replace("\\n", "\n"));
                            if command_wants_completion(text) {
                                editor.view.open_completion(false);
                            }
                        }
                    },
                    Some(("line", number)) => {
                        if let (Some(mut editor), Ok(number)) = (browser.active_editor(), number.parse::<usize>()) {
                            editor.go_to(number.saturating_sub(1), 0, 0);
                        }
                    },
                    Some(("sclick", place)) => {
                        if let (Some((x, y)), Some(webview)) = (place.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))), browser.active()) {
                            let point = DevicePoint::new(x - page_rect.min.x, y - page_rect.min.y);
                            webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point.into())));
                            for action in [MouseButtonAction::Down, MouseButtonAction::Up] {
                                webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, MouseButton::Primary, point.into())));
                            }
                            browser.window.request_redraw();
                        }
                    },
                    Some(("rclick", place)) => {
                        if let Some((x, y)) = place.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
                            if page_rect.contains(egui::pos2(x, y)) && *page_visible {
                                let page_y = y - page_rect.min.y;
                                let x = x - page_rect.min.x;
                                if let Some(page) = browser.active_chromium() {
                                    let scale = page.scale();
                                    page.mouse_move(x / scale, page_y / scale, 0);
                                    page.mouse_button(x / scale, page_y / scale, 2, true, 1, 0);
                                    page.mouse_button(x / scale, page_y / scale, 2, false, 1, 0);
                                } else if let Some(webview) = browser.active() {
                                    let point = DevicePoint::new(x, page_y);
                                    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point.into())));
                                    for action in [MouseButtonAction::Down, MouseButtonAction::Up] {
                                        webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, MouseButton::Secondary, point.into())));
                                    }
                                }
                            } else {
                                let ppp = egui.egui_ctx.pixels_per_point();
                                let pos = egui::pos2(x / ppp, y / ppp);
                                let input = egui.egui_winit.egui_input_mut();
                                input.events.push(egui::Event::PointerMoved(pos));
                                for pressed in [true, false] {
                                    input.events.push(egui::Event::PointerButton {
                                        pos,
                                        button: egui::PointerButton::Secondary,
                                        pressed,
                                        modifiers: egui::Modifiers::NONE,
                                    });
                                }
                            }
                            browser.window.request_redraw();
                        }
                    },
                    Some(("cmouse", spec)) => {
                        let parts: Vec<&str> = spec.split(',').collect();
                        if let (&[kind, button, x, y], Some(page)) = (&parts[..], browser.active_chromium()) {
                            if let (Ok(button), Ok(x), Ok(y)) = (button.parse::<u8>(), x.parse::<f32>(), y.parse::<f32>()) {
                                match kind {
                                    "down" => page.mouse_button(x, y, button, true, 1, 0),
                                    "up" => page.mouse_button(x, y, button, false, 1, 0),
                                    _ => page.mouse_move(x, y, 0),
                                }
                            }
                        }
                    },
                    Some(("dclick", place)) => {
                        if let (Some((x, y)), Some(page)) = (place.split_once(','), browser.active_chromium()) {
                            if let (Ok(x), Ok(y)) = (x.parse::<f32>(), y.parse::<f32>()) {
                                page.mouse_move(x, y, 0);
                                for clicks in [1, 2] {
                                    page.mouse_button(x, y, 0, true, clicks, 0);
                                    page.mouse_button(x, y, 0, false, clicks, 0);
                                }
                            }
                        }
                    },
                    Some(("click", place)) => {
                        if let (Some((x, y)), Some(page)) = (place.split_once(','), browser.active_chromium()) {
                            if let (Ok(x), Ok(y)) = (x.parse::<f32>(), y.parse::<f32>()) {
                                page.mouse_move(x, y, 0);
                                page.mouse_button(x, y, 0, true, 1, 0);
                                page.mouse_button(x, y, 0, false, 1, 0);
                            }
                        }
                    },
                    Some(("act", name)) => match name {
                        "history" => actions.push(Action::OpenInternal(browser::Internal::History)),
                        "bookmarks" => actions.push(Action::OpenInternal(browser::Internal::Bookmarks)),
                        "shortcuts" => actions.push(Action::OpenInternal(browser::Internal::Shortcuts)),
                        "clear" => state.pages.open_clear(),
                        "clearsite" => actions.push(Action::ClearSiteCookies),
                        "bookmarkall" => state.pages.bookmark_all = true,
                        "devtools" => actions.push(Action::DevTools),
                        "inspect" => actions.push(Action::InspectInChromium),
                        "print" => actions.push(Action::Print),
                        "printchromium" => actions.push(Action::PrintInChromium),
                        "save" => actions.push(Action::SavePage),
                        "newwindow" => actions.push(Action::NewWindow(false)),
                        "privatewindow" => actions.push(Action::NewWindow(true)),
                        "back" => actions.push(Action::Back),
                        "forward" => actions.push(Action::Forward),
                        "reload" => actions.push(Action::Reload),
                        "stop" => actions.push(Action::Stop),
                        "bookmark" => actions.push(Action::ToggleBookmark(browser.active_index())),
                        "downloads" => actions.push(Action::OpenDownloads),
                        "settings" => actions.push(Action::OpenSettings),
                        "reopen" => actions.push(Action::ReopenClosed),
                        "restartupdate" => actions.push(Action::RestartForUpdate),
                        "checkupdates" => actions.push(Action::CheckUpdates),
                        "exitfs" => browser.exit_page_fullscreen(),
                        _ => {},
                    },
                    Some(("location", text)) => {
                        state.location = text.to_string();
                        state.focus_location = true;
                    },
                    Some(("key", name)) => {
                        let mut modifiers = egui::Modifiers::NONE;
                        let mut last = name;
                        for part in name.split('+') {
                            match part {
                                "ctrl" => modifiers = modifiers | egui::Modifiers::COMMAND,
                                "shift" => modifiers = modifiers | egui::Modifiers::SHIFT,
                                "alt" => modifiers = modifiers | egui::Modifiers::ALT,
                                other => last = other,
                            }
                        }
                        let key = match last {
                            "down" => Some(egui::Key::ArrowDown),
                            "up" => Some(egui::Key::ArrowUp),
                            "enter" => Some(egui::Key::Enter),
                            "escape" => Some(egui::Key::Escape),
                            "delete" => Some(egui::Key::Delete),
                            other => egui::Key::from_name(&other.to_uppercase()),
                        };
                        if let Some(key) = key {
                            let input = egui.egui_winit.egui_input_mut();
                            for pressed in [true, false] {
                                input.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
                            }
                        }
                    },
                    Some((kind @ ("eguidown" | "eguimove" | "eguiup"), place)) => {
                        if let Some((x, y)) = place.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
                            let ppp = egui.egui_ctx.pixels_per_point();
                            let pos = egui::pos2(x / ppp, y / ppp);
                            let input = egui.egui_winit.egui_input_mut();
                            input.events.push(egui::Event::PointerMoved(pos));
                            if kind != "eguimove" {
                                input.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: kind == "eguidown", modifiers: egui::Modifiers::NONE });
                            }
                            browser.window.request_redraw();
                        }
                    },
                    Some(("eguiclick", place)) => {
                        if let Some((x, y)) = place.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
                            let ppp = egui.egui_ctx.pixels_per_point();
                            let pos = egui::pos2(x / ppp, y / ppp);
                            let input = egui.egui_winit.egui_input_mut();
                            input.events.push(egui::Event::PointerMoved(pos));
                            for pressed in [true, false] {
                                input.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                            }
                        }
                    },
                    Some(("cleardata", range)) => {
                        let since = match range {
                            "hour" => Some(crate::history::now().saturating_sub(3600)),
                            "today" => Some(crate::history::start_of_today()),
                            _ => None,
                        };
                        actions.push(Action::ClearData(ui::ClearRequest { since, history: true, cookies: true, cache: true, downloads: true }));
                    },
                    Some(("saveto", path)) => crate::downloads::choose_once(PathBuf::from(path)),
                    Some(("torrent", spec)) => {
                        let (source, folder) = spec.rsplit_once('|').unwrap_or((spec, ""));
                        let folder = if folder.is_empty() { crate::downloads::folder() } else { PathBuf::from(folder) };
                        crate::torrent::set_enabled(true);
                        let added = match url::Url::parse(source) {
                            Ok(link) => crate::torrent::add_url(&link, &folder),
                            Err(_) => crate::torrent::add_file(std::path::Path::new(source), &folder),
                        };
                        eprintln!("mimir: torrent added: {added:?}");
                    },
                    Some(("torrents", _)) => {
                        for status in crate::torrent::list() {
                            eprintln!("mimir: torrent {} {:?} {} of {} bytes, {} peers, {}", status.id, status.state, status.downloaded_bytes, status.total_bytes, status.peers, status.path.display());
                        }
                    },
                    Some(("import", path)) => {
                        let text = std::fs::read_to_string(path).unwrap_or_default();
                        state.notice = Some(match state.bookmarks.import_html(&text) {
                            Ok(added) => format!("imported {added}"),
                            Err(error) => error,
                        });
                    },
                    Some(("export", path)) => {
                        let _ = std::fs::write(path, state.bookmarks.export_html());
                    },
                    Some(("tab", text)) => actions.push(Action::GoNewTab(text.to_string())),
                    Some(("ctab", rest)) => {
                        if let Some((name, url)) = rest.split_once('|') {
                            if let (Some(container), Ok(url)) = (crate::containers::list().into_iter().find(|container| container.name == name), url::Url::parse(url)) {
                                actions.push(Action::OpenInContainer(url, container.id));
                            }
                        }
                    },
                    Some(("activate", index)) => {
                        if let Ok(index) = index.parse::<usize>() {
                            actions.push(Action::Activate(index));
                        }
                    },
                    _ => match step.trim_end_matches(':') {
                        "zoomin" => actions.push(Action::Zoom(1)),
                        "zoomout" => actions.push(Action::Zoom(-1)),
                        "next" => actions.push(Action::Find(1)),
                        "source" => actions.push(Action::ViewSource),
                        "shell" => actions.push(Action::NewShell),
                        "terminal" => actions.push(Action::NewConnection),
                        "files" => actions.push(Action::NewFileTransfer),
                        "desktop" => actions.push(Action::NewDesktop),
                        _ => {},
                    },
                }
            }
            browser.window.request_redraw();
        }
        let changed = !actions.is_empty();
        for action in actions {
            match action {
                Action::NewTab => {
                    if let Some(url) = crate::extensions::new_tab_override().and_then(|url| url::Url::parse(&url).ok()) {
                        state.location.clear();
                        browser.open_tab(url);
                        state.focus_location = true;
                    } else if state.settings.new_tab == NewTab::Home {
                        let home = state.settings.home_url();
                        state.location = browser::display_url(&home);
                        browser.open_tab(home);
                        state.focus_location = true;
                    } else {
                        state.location.clear();
                        browser.open_tab(browser::blank());
                        state.focus_location = true;
                    }
                },
                Action::OpenSettings => browser.open_settings(),
                Action::OpenInternal(page) => browser.open_internal(page),
                Action::NewWindow(private) => {
                    if let Err(error) = crate::instance::spawn(private) {
                        state.notice = Some(format!("Could not open a new window: {error}"));
                    }
                },
                Action::SavePage => browser.save_page(),
                Action::Print => {
                    if matches!(browser.print(), browser::Outcome::NeedsChromium) {
                        state.pages.print_offer = true;
                    }
                },
                Action::PrintInChromium => browser.print_in_chromium(),
                Action::DevTools => {
                    if matches!(browser.open_devtools(), browser::Outcome::NeedsChromium) {
                        state.pages.devtools_offer = true;
                    }
                },
                Action::InspectInChromium => browser.inspect_in_chromium(),
                Action::ClearSiteCookies => {
                    if let Some(site) = browser.clear_site_cookies() {
                        state.notice = Some(format!("Cookies and site data for {site} were cleared in Servo and Chromium."));
                    }
                },
                Action::ClearData(request) => {
                    let since = request.since;
                    let origins = if request.cookies { crate::history::origins_since(since.unwrap_or(0)) } else { Vec::new() };
                    let problems = browser.clear_browsing_data(since, request.cookies, request.cache, &origins);
                    if request.history {
                        crate::history::clear(since.unwrap_or(0));
                    }
                    if request.downloads {
                        crate::downloads::clear_since(since.unwrap_or(0));
                    }
                    if !problems.is_empty() {
                        state.notice = Some(format!("Some data could not be cleared: {}", problems.join("; ")));
                    }
                },
                Action::BookmarkAll => {
                    let tabs = browser.web_tabs();
                    match state.bookmarks.add_many(tabs) {
                        Ok(added) => state.notice = Some(format!("{added} tab{} bookmarked.", if added == 1 { " was" } else { "s were" })),
                        Err(error) => state.notice = Some(format!("Could not save bookmarks: {error}")),
                    }
                },
                Action::Zoom(step) => match browser.active_editor() {
                    Some(mut editor) => editor.zoom(step),
                    None => {
                        if !browser.zoom_tool(step) {
                            browser.zoom(step);
                        }
                    },
                },
                Action::NewTerminal => browser.open_local_terminal(),
                Action::NewConnection => browser.open_terminal(None, None),
                Action::ToolPage(page) => {
                    browser.open_terminal(None, None);
                    if let Some(mut terminal) = browser.active_terminal() {
                        terminal.open_page(page);
                    }
                },
                Action::NewShell => browser.open_local_terminal(),
                Action::NewFileTransfer => browser.open_files(None, None),
                Action::NewDesktop => browser.open_desktop(None, None),
                Action::Find(direction) => browser.find(&state.find_text, direction, state.find_case),
                Action::EndFind => browser.end_find(),
                Action::ViewSource => browser.view_source(),
                Action::GoWith(text, suffix) => {
                    let word = text.trim().trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
                    let completed = if word.is_empty() || word.contains(char::is_whitespace) || word.contains('.') || word.contains('/') {
                        browser::address_to_url(&text, &state.settings.search_template())
                    } else {
                        url::Url::parse(&format!("https://www.{word}{suffix}/")).ok()
                    };
                    if let Some(url) = completed {
                        browser.load_active(url);
                    }
                },
                Action::GoNewTab(text) => {
                    if open_special(browser, &text) {
                    } else if let Some(url) = browser::address_to_url(&text, &state.settings.search_template()) {
                        browser.open_tab(url);
                    }
                },
                Action::NewEditor => browser.open_editor(Editor::empty(browser.next_id())),
                Action::OpenFile => {
                    if let Some(path) = rfd::FileDialog::new().set_title("Open File").pick_file() {
                        if let Err(error) = browser.open_path(&path) {
                            state.notice = Some(error);
                        }
                    }
                },
                Action::CloseTab(index) => browser.close_tab(index),
                Action::Save(index) => save(browser, state, index, false),
                Action::SaveAs(index) => save(browser, state, index, true),
                Action::SaveAndClose(index) => {
                    save(browser, state, index, false);
                    if browser.editor_at(index).is_some_and(|editor| !editor.dirty) {
                        browser.close_tab(index);
                    }
                },
                Action::OpenInBrowser => {
                    let path = browser.active_editor().and_then(|editor| editor.path.clone());
                    if let Some(url) = path.and_then(|path| url::Url::from_file_path(path).ok()) {
                        browser.open_tab(url);
                    }
                },
                Action::Activate(index) => browser.activate(index),
                Action::Cycle(step) => browser.cycle(step),
                Action::Back => browser.go_back(),
                Action::Forward => browser.go_forward(),
                Action::Reload => browser.reload_active(),
                Action::Stop => browser.stop_active(),
                Action::OpenDownloads => browser.open_downloads(),
                Action::Dock(index, side) => {
                    let surface = browser.is_servo_tab(index).then(|| Rc::new(window_context.offscreen_context(browser.window.inner_size())));
                    browser.dock(index, side, surface);
                },
                Action::DockNav(side, step) => browser.dock_navigate(side, step),
                Action::MoveTab(from, to) => browser.move_tab(from, to),
                Action::TabToWindow(index) => tab_to_window(browser, state, index),
                Action::ExtensionClick(host, rect) => {
                    if browser.extension_popup().is_some_and(|(open, ..)| open == host) {
                        browser.close_extension_popup();
                        state.popup_rect = None;
                    } else {
                        let tab_key = browser.active_tab_key();
                        let tab = tab_key.as_deref().and_then(crate::extensions::tab_id);
                        let action = crate::extensions::action(&host);
                        let popup = tab
                            .and_then(|tab| action.popup.get(&tab).cloned())
                            .or(action.popup_all.clone())
                            .or_else(|| crate::extensions::find(&host).and_then(|ext| ext.action_popup()))
                            .unwrap_or_default();
                        if crate::extensions::opens_side_panel_on_click(&host) {
                            crate::extensions::open_side_panel(&host);
                        } else if popup.is_empty() {
                            crate::extensions::action_clicked(&host, tab_key.as_deref());
                        } else {
                            let url = if popup.contains("://") { popup } else { crate::extensions::ext_url(&host, &popup) };
                            let surface = Rc::new(window_context.offscreen_context(browser.window.inner_size()));
                            browser.open_extension_popup(&host, &url, surface);
                            state.popup_anchor = Some(rect);
                            state.popup_focus = true;
                        }
                    }
                },
                Action::ExtensionOptions(host) => {
                    if let Some(page) = crate::extensions::find(&host).and_then(|ext| ext.options_page()) {
                        if let Ok(url) = url::Url::parse(&crate::extensions::ext_url(&host, &page)) {
                            browser.open_tab(url);
                        }
                    }
                },
                Action::ExtensionDisable(host) => {
                    if let Err(error) = crate::extensions::set_enabled(&host, false) {
                        state.notice = Some(error);
                    }
                },
                Action::NewContainerTab(id) => {
                    let url = crate::extensions::new_tab_override().and_then(|url| url::Url::parse(&url).ok()).unwrap_or_else(browser::blank);
                    browser.open_tab_in(url, Some(id), false);
                    state.focus_location = true;
                },
                Action::OpenInContainer(url, id) => browser.open_tab_in(url, Some(id), false),
                Action::ReopenInContainer(index, id) => {
                    if let Some(url) = browser.url_at(index) {
                        let target = browser.count();
                        browser.open_tab_in(url, id, false);
                        if browser.count() > target {
                            browser.close_tab(index);
                            browser.move_tab(browser.count() - 1, index);
                        }
                    }
                },
                Action::ExtensionMenu(host, id, info) => {
                    crate::extensions::menu_clicked(&host, &id, info, browser.active_tab_key().as_deref());
                },
                Action::ExtensionRemove(host) => {
                    crate::extensionsui::ask_remove(&host);
                    if let Ok(url) = url::Url::parse("about:settings") {
                        browser.open_tab(url);
                    }
                },
                Action::StartTabDrag(index) => {
                    let mut started_drag = false;
                    #[cfg(target_os = "linux")]
                    if let Some(dragger) = dragger.as_ref() {
                        match movable_target(browser, index) {
                            Ok(target) => {
                                if dragger.start_drag(serde_json::json!({ "target": target }).to_string()) {
                                    *dragged_tab = Some(index);
                                    started_drag = true;
                                    let pos = egui.egui_ctx.input(|input| input.pointer.latest_pos()).unwrap_or_default();
                                    egui.egui_winit.egui_input_mut().events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
                                    egui.egui_winit.egui_input_mut().events.push(egui::Event::PointerGone);
                                }
                            },
                            Err(message) => state.notice = Some(message),
                        }
                    }
                    if !started_drag && browser.count() > 1 && dragged_tab.is_none() && state.notice.is_none() {
                        tab_to_window(browser, state, index);
                    }
                },
                Action::CheckUpdates => {
                    let wake = egui.egui_ctx.clone();
                    crate::update::check(true, Arc::new(move || wake.request_repaint()));
                },
                Action::Undock(side) => {
                    browser.undock(side);
                    state.dock_focus = None;
                },
                Action::MoveDock(from, to) => {
                    browser.move_dock(from, to);
                    state.dock_focus = Some(to);
                },
                Action::CloseDock(side) => {
                    if !browser.close_dock(side) {
                        state.confirm = Some(ui::Confirm::CloseTab(browser.active_index()));
                    }
                    state.dock_focus = None;
                },
                Action::SaveDock(side) => {
                    let missing = browser.dock_editor(side).is_some_and(|editor| editor.path.is_none());
                    let chosen = if missing { rfd::FileDialog::new().set_title("Save As").save_file() } else { None };
                    if let Some(mut editor) = browser.dock_editor(side) {
                        let result = match chosen {
                            Some(path) => editor.save_to(path),
                            None if missing => Ok(()),
                            None => editor.save(),
                        };
                        if let Err(error) = result {
                            state.notice = Some(format!("Could not save: {error}"));
                        }
                    }
                },
                Action::SaveAll => {
                    for index in 0..browser.count() {
                        if browser.editor_at(index).is_some_and(|editor| editor.dirty) {
                            save(browser, state, index, false);
                        }
                    }
                },
                Action::OpenPath(path) => {
                    if !browser.activate_path(&path) {
                        if let Err(error) = browser.open_path(&path) {
                            state.notice = Some(error);
                        }
                    }
                },
                Action::OpenFolder(dir) => {
                    state.settings.workspace = dir.display().to_string();
                    state.settings.folder_panel = true;
                    let _ = state.settings.save();
                    state.workspace = Some(crate::workspace::Workspace::new(dir));
                    if browser.active_editor().is_none() {
                        browser.open_editor(Editor::empty(browser.next_id()));
                    }
                },
                Action::FindAllTabs(query) => match crate::search::set_tab_results(&query, browser.editor_documents()) {
                    Ok(0) => state.notice = Some(format!("\u{201c}{}\u{201d} was not found in the open files", query.text)),
                    Ok(_) => state.results_open = true,
                    Err(error) => state.notice = Some(error),
                },
                Action::OpenHit(index) => {
                    if let Some(hit) = crate::search::hit(index) {
                        let ready = match &hit.source {
                            crate::search::Source::Tab(id, _) => browser.activate_editor(*id),
                            crate::search::Source::File(path) => {
                                browser.activate_path(path)
                                    || match browser.open_path(path) {
                                        Ok(()) => browser.active_editor().is_some(),
                                        Err(error) => {
                                            state.notice = Some(error);
                                            false
                                        },
                                    }
                            },
                        };
                        if ready {
                            if let Some(mut editor) = browser.active_editor() {
                                editor.go_to(hit.line, hit.col, hit.len);
                            }
                        }
                    }
                },
                Action::Page(command) => browser.page_command(command),
                Action::SwitchEngine(chromium) => browser.switch_engine(chromium),
                Action::SiteEngineAutomatic => browser.reset_site_engine(),
                Action::DismissEngineNotice(site) => {
                    browser.switched.borrow_mut().remove(&site);
                },
                Action::Recover => browser.recover_active(),
                Action::LocationPaste(start, end, go) => {
                    let pasted = egui.egui_winit.clipboard_text().unwrap_or_default().replace(['\r', '\n'], " ").trim().to_string();
                    if go {
                        if !pasted.is_empty() {
                            state.location = pasted.clone();
                            state.pending_go = Some(pasted);
                            browser.window.request_redraw();
                        }
                    } else {
                        let current = state.location.clone();
                        state.location = current.chars().take(start).chain(pasted.chars()).chain(current.chars().skip(end)).collect();
                        let at = start + pasted.chars().count();
                        let id = egui::Id::unique("mimir-location");
                        let mut edit = egui::text_edit::TextEditState::load(&egui.egui_ctx, id).unwrap_or_default();
                        edit.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
                        edit.store(&egui.egui_ctx, id);
                        egui.egui_ctx.memory_mut(|memory| memory.request_focus(id));
                    }
                },
                Action::Go(text) => {
                    let path = PathBuf::from(text.trim());
                    if open_special(browser, &text) {
                    } else if text.trim().starts_with("magnet:") {
                        match url::Url::parse(text.trim()) {
                            Ok(link) if crate::torrent::enabled() => crate::downloads::download(link, None),
                            Ok(_) => state.notice = Some("This is a BitTorrent link. Turn on BitTorrent in Settings > Downloads to open it.".into()),
                            Err(_) => state.notice = Some("That magnet link is not valid.".into()),
                        }
                    } else if let Some((profile, password)) = crate::remote::Profile::from_url(text.trim()) {
                        if profile.protocol.is_desktop() {
                            browser.open_desktop(Some(profile), password);
                        } else if profile.protocol.is_files() {
                            browser.open_files(Some(profile), password);
                        } else {
                            browser.open_terminal(Some(profile), password);
                        }
                    } else if path.is_absolute() && path.is_file() {
                        if let Err(error) = browser.open_path(&path) {
                            state.notice = Some(error);
                        }
                    } else if let Some(url) = browser::address_to_url(&text, &state.settings.search_template()) {
                        browser.load_active(url);
                    }
                },
                Action::PageShortcut(character) => {
                    if let Some(webview) = browser.active() {
                        for event in keys::with_control(character) {
                            webview.notify_input_event(InputEvent::Keyboard(event));
                        }
                    }
                },
                Action::FullScreen => {
                    let full = browser.window.fullscreen().is_some();
                    browser.window.set_fullscreen((!full).then_some(Fullscreen::Borderless(None)));
                },
                Action::Quit => quit = true,
                Action::MinimizeWindow => browser.window.set_minimized(true),
                Action::ToggleMaximize => browser.window.set_maximized(!browser.window.is_maximized()),
                Action::DragWindow => {
                    let _ = browser.window.drag_window();
                },
                Action::RestartForUpdate => match crate::update::restart() {
                    Ok(()) => quit = true,
                    Err(error) => state.notice = Some(error),
                },
                Action::Home => {
                    browser.load_active(state.settings.home_url());
                },
                Action::ToggleBookmark(index) => {
                    let focused = index == browser.active_index() && browser.focus_side().is_some();
                    let target = if focused { browser.page_state().url.map(|url| (browser.focused_title(), url)) } else { browser.url_at(index).map(|url| (browser.title_at(index), url)) };
                    if let Some((title, url)) = target {
                        if let Err(error) = state.bookmarks.toggle(title, url) {
                            state.notice = Some(format!("Could not save bookmarks: {error}"));
                        }
                    }
                },
                Action::OpenBookmark(url) => browser.load_active(url),
                Action::ReopenClosed => browser.reopen_closed(),
                Action::Duplicate(index) => browser.duplicate(index),
                Action::ReloadTab(index) => browser.reload_at(index),
                Action::CloseOthers(index) => {
                    let skipped = browser.close_where(|other| other == index);
                    if skipped > 0 {
                        state.notice = Some(format!("{skipped} tab{} with unsaved changes stayed open.", if skipped == 1 { "" } else { "s" }));
                    }
                },
                Action::CloseRight(index) => {
                    let skipped = browser.close_where(|other| other <= index);
                    if skipped > 0 {
                        state.notice = Some(format!("{skipped} tab{} with unsaved changes stayed open.", if skipped == 1 { "" } else { "s" }));
                    }
                },
            }
        }
        let pickers: Vec<servo::FilePicker> = {
            let mut controls = browser.controls.borrow_mut();
            let mut pickers = Vec::new();
            let mut index = 0;
            while index < controls.len() {
                if matches!(controls[index], Control::Files(_)) {
                    if let Control::Files(picker) = controls.remove(index) {
                        pickers.push(picker);
                    }
                } else {
                    index += 1;
                }
            }
            pickers
        };
        for mut picker in pickers {
            let mut dialog = rfd::FileDialog::new().set_title("Choose File");
            let extensions: Vec<String> = picker
                .filter_patterns()
                .iter()
                .map(|pattern| pattern.0.trim_start_matches('.').to_string())
                .filter(|pattern| !pattern.is_empty() && !pattern.contains('/'))
                .collect();
            if !extensions.is_empty() {
                dialog = dialog.add_filter("Accepted files", &extensions);
            }
            let chosen = if picker.select_directory() {
                dialog.pick_folder().map(|path| vec![path])
            } else if picker.allow_select_multiple() {
                dialog.pick_files()
            } else {
                dialog.pick_file().map(|path| vec![path])
            };
            match chosen {
                Some(paths) => {
                    picker.select(&paths);
                    picker.submit();
                },
                None => picker.dismiss(),
            }
        }
        let saves: Vec<(String, String)> = browser.saves.borrow_mut().drain(..).collect();
        for (text, name) in saves {
            let chosen = crate::downloads::take_chosen().or_else(|| rfd::FileDialog::new().set_title("Save Page As").set_directory(crate::downloads::folder()).set_file_name(&name).save_file());
            if let Some(path) = chosen {
                if let Err(error) = std::fs::write(&path, text) {
                    state.notice = Some(format!("Could not save the page: {error}"));
                }
            }
        }
        if changed {
            browser.window.request_redraw();
        }
        quit
    }
}

fn save(browser: &Browser, state: &mut UiState, index: usize, choose: bool) {
    let needs_path = browser.editor_at(index).is_some_and(|editor| editor.path.is_none());
    let chosen = if choose || needs_path {
        let suggested = browser
            .editor_at(index)
            .and_then(|editor| editor.path.as_ref().and_then(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Untitled.txt".into());
        match rfd::FileDialog::new().set_title("Save As").set_file_name(suggested).save_file() {
            Some(path) => Some(path),
            None => return,
        }
    } else {
        None
    };
    let result = match browser.editor_at(index) {
        Some(mut editor) => match chosen {
            Some(path) => editor.save_to(path),
            None => editor.save(),
        },
        None => return,
    };
    if let Err(error) = result {
        state.notice = Some(format!("Could not save: {error}"));
    }
}

fn is_browser_shortcut(event: &winit::event::KeyEvent, modifiers: ModifiersState) -> bool {
    use winit::keyboard::{Key, NamedKey};
    match &event.logical_key {
        Key::Named(NamedKey::F5 | NamedKey::F6 | NamedKey::F11 | NamedKey::F12) => true,
        Key::Named(NamedKey::Delete) => modifiers.control_key() && modifiers.shift_key(),
        Key::Named(NamedKey::F3 | NamedKey::F4) => modifiers.control_key() || modifiers.shift_key(),
        Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => modifiers.alt_key(),
        Key::Named(NamedKey::Tab | NamedKey::PageUp | NamedKey::PageDown) => modifiers.control_key(),
        Key::Named(NamedKey::Home) => modifiers.alt_key(),
        Key::Character(text) => {
            let text = text.to_lowercase();
            (modifiers.control_key()
                && (matches!(text.as_str(), "t" | "w" | "q" | "l" | "r" | "o" | "d" | "k" | "e" | "u" | "f" | "g" | "=" | "+" | "-" | "0" | "b" | "h" | "n" | "s" | "p" | "j")
                    || text.chars().all(|character| character.is_ascii_digit())))
                || (modifiers.alt_key() && text == "d")
        },
        _ => false,
    }
}

fn state_theme(system: &std::sync::atomic::AtomicU8, state: &mut UiState) {
    state.system_dark = match system.load(std::sync::atomic::Ordering::SeqCst) {
        theme::DARK => Some(true),
        theme::LIGHT => Some(false),
        _ => None,
    };
}

fn command_wants_completion(text: &str) -> bool {
    text.chars().count() >= 2 && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn start_path_for_restore(start: Option<&str>) -> Option<PathBuf> {
    start.map(PathBuf::from).filter(|path| path.is_file())
}

fn window_icon() -> Option<winit::window::Icon> {
    let rgba = image::load_from_memory(include_bytes!("../assets/icons/mimir-256.png")).ok()?.to_rgba8();
    let (width, height) = rgba.dimensions();
    winit::window::Icon::from_rgba(rgba.into_raw(), width, height).ok()
}

fn open_special(browser: &Browser, text: &str) -> bool {
    let text = text.trim();
    match text {
        "about:settings" | "about:preferences" | "mimir:settings" => browser.open_settings(),
        "about:downloads" | "mimir:downloads" => browser.open_downloads(),
        "about:usb" | "mimir:usb" | "about:ports" | "mimir:ports" | "about:hex" | "mimir:hex" => {
            let page = text.split(':').nth(1).unwrap_or("usb");
            browser.open_terminal(None, None);
            if let Some(mut terminal) = browser.active_terminal() {
                terminal.open_page(page);
            }
        },
        _ => match browser::Internal::from_address(text) {
            Some(page) => browser.open_internal(page),
            None => return false,
        },
    }
    true
}

fn resize_edge(window: &Window, mouse: PhysicalPosition<f64>, frameless: bool) -> Option<winit::window::ResizeDirection> {
    use winit::window::ResizeDirection as Edge;
    if !frameless || window.is_maximized() || window.fullscreen().is_some() {
        return None;
    }
    let size = window.inner_size();
    let margin = 6.0 * window.scale_factor();
    let left = mouse.x < margin;
    let right = mouse.x > size.width as f64 - margin;
    let top = mouse.y < margin;
    let bottom = mouse.y > size.height as f64 - margin;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(Edge::NorthWest),
        (_, true, true, _) => Some(Edge::NorthEast),
        (true, _, _, true) => Some(Edge::SouthWest),
        (_, true, _, true) => Some(Edge::SouthEast),
        (true, ..) => Some(Edge::West),
        (_, true, ..) => Some(Edge::East),
        (_, _, true, _) => Some(Edge::North),
        (_, _, _, true) => Some(Edge::South),
        _ => None,
    }
}

fn edge_cursor(edge: winit::window::ResizeDirection) -> winit::window::CursorIcon {
    use winit::window::{CursorIcon, ResizeDirection as Edge};
    match edge {
        Edge::NorthWest => CursorIcon::NwResize,
        Edge::NorthEast => CursorIcon::NeResize,
        Edge::SouthWest => CursorIcon::SwResize,
        Edge::SouthEast => CursorIcon::SeResize,
        Edge::West => CursorIcon::WResize,
        Edge::East => CursorIcon::EResize,
        Edge::North => CursorIcon::NResize,
        Edge::South => CursorIcon::SResize,
    }
}

fn movable_target(browser: &Browser, index: usize) -> Result<String, String> {
    let dirty = browser.editor_at(index).is_some_and(|editor| editor.dirty);
    let target = browser
        .url_at(index)
        .map(|url| url.to_string())
        .or_else(|| browser.editor_at(index).and_then(|editor| editor.path.as_ref().map(|path| path.display().to_string())));
    match target {
        Some(_) if dirty => Err("Save the file first, then move it to another window.".into()),
        Some(target) => Ok(target),
        None => Err("Terminals and file transfers stay in this window. Dock them to a side instead.".into()),
    }
}

fn tab_to_window(browser: &Browser, state: &mut UiState, index: usize) {
    match movable_target(browser, index) {
        Ok(target) => match crate::instance::spawn_with(crate::instance::private(), Some(target)) {
            Ok(()) => browser.close_tab(index),
            Err(error) => state.notice = Some(format!("Could not open a new window: {error}")),
        },
        Err(message) => state.notice = Some(message),
    }
}

fn profile_leaving() -> bool {
    #[cfg(target_os = "linux")]
    if crate::profiles::active() {
        return crate::profiles::leaving();
    }
    false
}

fn take_resume() -> bool {
    if !crate::instance::primary() || crate::instance::private() {
        return false;
    }
    let Some(marker) = crate::bookmarks::data_dir().map(|dir| dir.join("resume-session")) else {
        return false;
    };
    marker.exists() && std::fs::remove_file(&marker).is_ok()
}
