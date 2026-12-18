// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::rc::Rc;
use std::sync::Arc;

use egui_glow::{CallbackFn, EguiGlow};
use euclid::{Point2D, Rect, Size2D};
use servo::{
    DevicePoint, EventLoopWaker, InputEvent, MouseButton, MouseButtonAction, MouseButtonEvent,
    MouseMoveEvent, RenderingContext, ServoBuilder, WheelDelta, WheelEvent, WheelMode, WindowRenderingContext,
};
use tracing::warn;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Fullscreen, Window, WindowId};

use crate::browser::{self, Browser};
use crate::keys;
use crate::ui::{self, Action, UiState};

pub struct Wake;

#[derive(Clone)]
pub struct Waker(EventLoopProxy<Wake>);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        if self.0.send_event(Wake).is_err() {
            warn!("could not wake the event loop");
        }
    }
}

pub struct Running {
    browser: Rc<Browser>,
    window_context: Rc<WindowRenderingContext>,
    egui: EguiGlow,
    ui: UiState,
    top_px: f32,
    mouse: PhysicalPosition<f64>,
    modifiers: ModifiersState,
    title: String,
    started: std::time::Instant,
    snapshot: Option<String>,
}

pub enum App {
    Starting(Waker, Option<String>),
    Running(Box<Running>),
    Done,
}

impl App {
    pub fn new(event_loop: &EventLoop<Wake>, start: Option<String>) -> Self {
        App::Starting(Waker(event_loop.create_proxy()), start)
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let App::Starting(waker, start) = std::mem::replace(self, App::Done) else {
            return;
        };
        let mut attributes = Window::default_attributes()
            .with_title("Mimir")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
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

        let servo = ServoBuilder::default().event_loop_waker(Box::new(waker)).build();
        servo.setup_logging();

        let egui = EguiGlow::new(event_loop, offscreen.glow_gl_api(), None, None, false);
        egui.egui_ctx.options_mut(|options| {
            options.zoom_with_keyboard = false;
            options.fallback_theme = egui::Theme::Light;
        });

        let browser = Browser::new(window, servo, offscreen);
        let first = start
            .as_deref()
            .and_then(browser::address_to_url)
            .unwrap_or_else(browser::blank);
        let blank_start = first.as_str() == "about:blank";
        browser.open_tab(first);

        let mut ui = UiState::default();
        ui.focus_location = blank_start;
        *self = App::Running(Box::new(Running {
            browser,
            window_context,
            egui,
            ui,
            top_px: 0.0,
            mouse: PhysicalPosition::new(0.0, 0.0),
            modifiers: ModifiersState::empty(),
            title: String::new(),
            started: std::time::Instant::now(),
            snapshot: std::env::var("MIMIR_SNAPSHOT").ok(),
        }));
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: Wake) {
        if let App::Running(running) = self {
            running.browser.servo.spin_event_loop();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let App::Running(running) = self else {
            return;
        };
        running.browser.servo.spin_event_loop();
        let response = running.egui.on_window_event(&running.browser.window, &event);
        if response.repaint {
            running.browser.window.request_redraw();
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                if running.redraw() {
                    event_loop.exit();
                }
            },
            WindowEvent::Resized(size) => {
                running.window_context.resize(size);
                running.browser.window.request_redraw();
            },
            WindowEvent::ModifiersChanged(modifiers) => running.modifiers = modifiers.state(),
            WindowEvent::CursorMoved { position, .. } => {
                running.mouse = position;
                if let Some(point) = running.page_point() {
                    if let Some(webview) = running.browser.active() {
                        webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point.into())));
                    }
                }
            },
            WindowEvent::MouseInput { state, button, .. } => {
                if response.consumed {
                    return;
                }
                let Some(point) = running.page_point() else {
                    return;
                };
                let Some(webview) = running.browser.active() else {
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
                if state == ElementState::Pressed {
                    running.egui.egui_ctx.memory_mut(|memory| {
                        if let Some(id) = memory.focused() {
                            memory.surrender_focus(id);
                        }
                    });
                    webview.set_focused(true);
                }
                webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
                    action,
                    button,
                    point.into(),
                )));
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let Some(point) = running.page_point() else {
                    return;
                };
                let Some(webview) = running.browser.active() else {
                    return;
                };
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(dx, dy) => ((dx * 76.0) as f64, (dy * 76.0) as f64),
                    MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
                };
                webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                    WheelDelta { x, y, z: 0.0, mode: WheelMode::DeltaPixel },
                    point.into(),
                    keys::modifiers(running.modifiers),
                )));
            },
            WindowEvent::KeyboardInput { event, .. } => {
                if running.egui.egui_ctx.egui_wants_keyboard_input() || is_browser_shortcut(&event, running.modifiers) {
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
    fn page_point(&self) -> Option<DevicePoint> {
        let y = self.mouse.y as f32 - self.top_px;
        (y >= 0.0).then(|| DevicePoint::new(self.mouse.x as f32, y))
    }

    fn redraw(&mut self) -> bool {
        let Running { browser, window_context, egui, ui: state, top_px, title, started, snapshot, .. } = self;
        let _ = browser.offscreen.make_current();
        let mut frame = None;
        egui.run(&browser.window, |root| {
            let drawn = ui::draw(root, browser, state);
            let ctx = root.ctx().clone();
            let pixels_per_point = ctx.pixels_per_point();
            *top_px = drawn.top * pixels_per_point;
            let page = root.available_rect_before_wrap();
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
            frame = Some(drawn.actions);
        });
        let _ = browser.offscreen.make_current();
        window_context.prepare_for_rendering();
        egui.paint(&browser.window);
        if started.elapsed().as_secs() >= std::env::var("MIMIR_SNAPSHOT_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(8) {
            if let Some(path) = snapshot.take() {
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

        let wanted_title = match browser.active() {
            Some(webview) => format!("{} - Mimir", Browser::tab_label(&webview)),
            None => "Mimir".into(),
        };
        if *title != wanted_title {
            browser.window.set_title(&wanted_title);
            *title = wanted_title;
        }

        let mut quit = false;
        let actions = frame.unwrap_or_default();
        let changed = !actions.is_empty();
        for action in actions {
            match action {
                Action::NewTab => {
                    browser.open_tab(browser::blank());
                    state.focus_location = true;
                },
                Action::CloseTab(index) => browser.close_tab(index),
                Action::Activate(index) => browser.activate(index),
                Action::Back => {
                    if let Some(webview) = browser.active() {
                        webview.go_back(1);
                    }
                },
                Action::Forward => {
                    if let Some(webview) = browser.active() {
                        webview.go_forward(1);
                    }
                },
                Action::Reload => {
                    if let Some(webview) = browser.active() {
                        webview.reload();
                    }
                },
                Action::Go(text) => {
                    if let (Some(webview), Some(url)) = (browser.active(), browser::address_to_url(&text)) {
                        webview.load(url);
                        webview.set_focused(true);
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
            }
        }
        if changed {
            browser.window.request_redraw();
        }
        quit
    }
}

fn is_browser_shortcut(event: &winit::event::KeyEvent, modifiers: ModifiersState) -> bool {
    use winit::keyboard::{Key, NamedKey};
    match &event.logical_key {
        Key::Named(NamedKey::F5 | NamedKey::F11) => true,
        Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => modifiers.alt_key(),
        Key::Character(text) => {
            let text = text.to_lowercase();
            (modifiers.control_key() && matches!(text.as_str(), "t" | "w" | "q" | "l" | "r"))
                || (modifiers.alt_key() && text == "d")
        },
        _ => false,
    }
}
