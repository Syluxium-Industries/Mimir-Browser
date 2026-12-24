// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};
use egui_glow::EguiGlow;
use servo::{RenderingContext, WindowRenderingContext};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};
use zeroize::Zeroizing;

use crate::profiles::{self, Found, LockMode, OpenError, Opened, Problem, Profile};
use crate::profilesui;
use crate::settingsui::{self as kit, Pal, bold, bold_font};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

static NEW_EXE: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

fn exe() -> std::path::PathBuf {
    if let Some(path) = NEW_EXE.lock().ok().and_then(|slot| slot.clone()) {
        return path;
    }
    std::env::current_exe().unwrap_or_else(|_| "mimir".into())
}

fn browser_command(dir: &Path, id: &str, args: &[String]) -> Command {
    let mut command = Command::new(exe());
    command.args(args).env("MIMIR_PROFILE_ROOT", dir).env("MIMIR_PROFILE_ID", id);
    for name in ["MIMIR_GATE_TEST", "MIMIR_GATE_TEST_NEXT", "MIMIR_GATE_TEST_NEXT2", "MIMIR_PROFILE_RESUME", "MIMIR_PROFILE_NOTICE"] {
        command.env_remove(name);
    }
    command
}

fn exec_browser(dir: &Path, id: &str, args: &[String]) -> ! {
    let error = browser_command(dir, id, args).exec();
    eprintln!("mimir: could not open the browser: {error}");
    std::process::exit(1)
}

fn exec_gate(args: &[String], force: bool, resume: Option<&str>, notice: Option<&str>) -> ! {
    let mut command = Command::new(exe());
    command.args(args.iter().filter(|arg| arg.starts_with("--") && *arg != "--profiles"));
    if force {
        command.arg("--profiles");
    }
    command.env_remove("MIMIR_PROFILE_ROOT").env_remove("MIMIR_PROFILE_ID");
    match resume {
        Some(id) => command.env("MIMIR_PROFILE_RESUME", id),
        None => command.env_remove("MIMIR_PROFILE_RESUME"),
    };
    match notice {
        Some(text) => command.env("MIMIR_PROFILE_NOTICE", text),
        None => command.env_remove("MIMIR_PROFILE_NOTICE"),
    };
    for name in ["MIMIR_GATE_TEST", "MIMIR_TEST", "MIMIR_QUIT_AFTER"] {
        match env(&format!("{name}_NEXT")) {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
        match env(&format!("{name}_NEXT2")) {
            Some(value) => command.env(format!("{name}_NEXT"), value),
            None => command.env_remove(format!("{name}_NEXT")),
        };
        command.env_remove(format!("{name}_NEXT2"));
    }
    let error = command.exec();
    eprintln!("mimir: could not show the profiles: {error}");
    std::process::exit(1)
}

pub fn open_setup() -> ! {
    let error = Command::new(exe()).arg("--profiles").env("MIMIR_RESTORE", "1").env_remove("MIMIR_PROFILE_ROOT").env_remove("MIMIR_PROFILE_ID").exec();
    eprintln!("mimir: could not open the profile set-up: {error}");
    std::process::exit(1)
}

pub fn restart(args: &[String]) -> ! {
    let mut command = Command::new(exe());
    command.args(args).env_remove("MIMIR_PROFILE_ROOT").env_remove("MIMIR_PROFILE_ID");
    let error = command.exec();
    eprintln!("mimir: could not restart: {error}");
    std::process::exit(1)
}

pub fn run(args: Vec<String>) -> ! {
    let force = args.iter().any(|arg| arg == "--profiles");
    let args: Vec<String> = args.into_iter().filter(|arg| arg != "--profiles").collect();
    let resume = env("MIMIR_PROFILE_RESUME");
    let notice = env("MIMIR_PROFILE_NOTICE");
    if let Err(error) = profiles::runtime_base() {
        show(Start::Fatal(error), None, None);
        std::process::exit(1);
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut leftovers = Vec::new();
    loop {
        let found = profiles::scan();
        if found.iter().any(|item| matches!(item, Found::Finishing)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        for item in &found {
            if let Found::Live(id, dir) = item {
                exec_browser(dir, id, &args);
            }
        }
        for item in found {
            if let Found::Leftover(id, dir) = item {
                match profiles::load(&id) {
                    Ok(profile) => {
                        if let Some(key) = profiles::signed_in(&profile) {
                            if let Ok(opened) = profiles::open(&profile, key, false) {
                                supervise(opened, &args, None);
                            }
                        }
                        leftovers.push(id);
                    },
                    Err(_) if profiles::root().is_some_and(|root| !root.join(&id).exists()) => {
                        profiles::wipe(&dir);
                    },
                    Err(_) => leftovers.push(id),
                }
            }
        }
        break;
    }
    if !force && resume.is_none() && leftovers.is_empty() {
        if let Some(profile) = profiles::state_value("last").and_then(|id| profiles::load(&id).ok()) {
            if let Some(key) = profiles::signed_in(&profile) {
                if let Ok(opened) = profiles::open(&profile, key, false) {
                    supervise(opened, &args, None);
                }
            }
        }
    }
    match show(Start::Normal(leftovers), resume.clone(), notice) {
        Some(opened) => supervise(opened, &args, resume.as_deref()),
        None => std::process::exit(0),
    }
}

fn sync_keystore(profile: &Profile, key: &[u8; 32]) {
    if profile.lock == LockMode::Stay {
        if let Err(error) = profiles::keystore_save(&profile.id, key) {
            eprintln!("mimir: {error}");
        }
    } else {
        profiles::keystore_forget(&profile.id);
    }
}

fn mtime(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok().and_then(|meta| meta.modified().ok())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

fn supervise(opened: Opened, args: &[String], resume: Option<&str>) -> ! {
    let Opened { mut profile, key, dir, adopted } = opened;
    let session = dir.join(".session");
    let Some(guard) = profiles::take_lock(&session.join("supervisor.lock")) else {
        exec_browser(&dir, &profile.id, args);
    };
    for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        unsafe {
            libc::signal(signal, on_signal as *const () as libc::sighandler_t);
        }
    }
    let Some(store) = profile.dir() else {
        eprintln!("mimir: no folder for profiles was found");
        std::process::exit(1);
    };
    let roots = profiles::roots_of(&dir);
    let empty = HashMap::new();
    sync_keystore(&profile, &key);
    let mut last_fp = profiles::fingerprint(&roots);
    let mut last_save = Instant::now();
    if adopted {
        match profiles::save(&store, &key, &roots, &empty, false) {
            Ok(()) => last_fp = profiles::fingerprint(&roots),
            Err(error) => eprintln!("mimir: could not save the recovered profile: {error}"),
        }
    }
    let restore = resume.is_some_and(|id| id == profile.id);
    let mut command = browser_command(&dir, &profile.id, args);
    if restore {
        command.env("MIMIR_RESTORE", "1");
    }
    let mut child = match command.spawn() {
        Ok(child) => Some(child),
        Err(error) => {
            eprintln!("mimir: could not start the browser: {error}");
            None
        },
    };
    let opened_at = unix_now();
    let mut reason: Option<String> = None;
    let mut requested_at: Option<Instant> = None;
    let mut signalled = false;
    let mut restart_to: Option<std::path::PathBuf> = None;
    let profile_file = store.join("profile.json");
    let mut profile_stamp = mtime(&profile_file);
    let mut last_profile_check = Instant::now();
    let mut last_fp_check = Instant::now();
    let users = loop {
        std::thread::sleep(Duration::from_millis(250));
        let child_done = match child.as_mut() {
            Some(running) => !matches!(running.try_wait(), Ok(None)),
            None => true,
        };
        if child_done {
            child = None;
        }
        if STOP.load(Ordering::SeqCst) && reason.is_none() {
            profiles::write_request(&dir, "close");
        }
        if reason.is_none() {
            if let Some(kind) = profiles::read_request(&dir) {
                match kind.strip_prefix("restart\t") {
                    Some(path) => {
                        if restart_to.is_none() {
                            restart_to = Some(std::path::PathBuf::from(path));
                            requested_at = Some(Instant::now());
                        }
                    },
                    None => {
                        reason = Some(kind);
                        requested_at = Some(Instant::now());
                    },
                }
            }
        }
        if child_done {
            if let Some(lock) = profiles::take_lock(&session.join("users.lock")) {
                if let (None, Some(path)) = (reason.as_ref(), restart_to.take()) {
                    profiles::clear_request(&dir);
                    drop(lock);
                    if let Ok(mut slot) = NEW_EXE.lock() {
                        *slot = Some(path);
                    }
                    let mut command = browser_command(&dir, &profile.id, args);
                    command.env("MIMIR_RESTORE", "1").env_remove("MIMIR_AFTER_PID");
                    child = match command.spawn() {
                        Ok(child) => Some(child),
                        Err(error) => {
                            eprintln!("mimir: could not start the new version: {error}");
                            None
                        },
                    };
                    requested_at = None;
                    signalled = false;
                    continue;
                }
                break Some(lock);
            }
        }
        if let Some(at) = requested_at {
            if at.elapsed() > Duration::from_secs(25) && !signalled {
                signalled = true;
                for (pid, _) in profiles::activity(&dir) {
                    if pid != std::process::id() {
                        unsafe {
                            libc::kill(pid as libc::pid_t, libc::SIGTERM);
                        }
                    }
                }
            }
            if at.elapsed() > Duration::from_secs(40) {
                break None;
            }
        }
        if last_profile_check.elapsed() >= Duration::from_secs(2) {
            last_profile_check = Instant::now();
            let stamp = mtime(&profile_file);
            if stamp != profile_stamp {
                profile_stamp = stamp;
                if let Ok(fresh) = profiles::load(&profile.id) {
                    if fresh.lock != profile.lock {
                        sync_keystore(&fresh, &key);
                    }
                    profile = fresh;
                }
            }
        }
        if profile.lock == LockMode::Idle && reason.is_none() {
            let newest = profiles::activity(&dir).into_iter().map(|(_, stamp)| stamp).max().unwrap_or(opened_at).max(opened_at);
            if unix_now().saturating_sub(newest) >= profile.idle_minutes as u64 * 60 {
                profiles::write_request(&dir, "idle");
            }
        }
        if last_fp_check.elapsed() >= Duration::from_secs(20) && last_save.elapsed() >= Duration::from_secs(60) {
            last_fp_check = Instant::now();
            let fp = profiles::fingerprint(&roots);
            if fp != last_fp {
                match profiles::save(&store, &key, &roots, &empty, false) {
                    Ok(()) => {
                        last_fp = fp;
                        last_save = Instant::now();
                    },
                    Err(error) => {
                        eprintln!("mimir: could not save the profile: {error}");
                        last_save = Instant::now();
                    },
                }
            }
        }
    };
    let reason = reason.unwrap_or_else(|| "close".into());
    let theme = profiles::theme_of(&dir);
    let name = profile.name.clone();
    if reason != "delete" {
        if let Err(error) = profiles::save(&store, &key, &roots, &empty, false) {
            eprintln!("mimir: could not save the profile: {error}");
            drop(users);
            drop(guard);
            let error = if error.ends_with('.') { error } else { format!("{error}.") };
            let text = format!("Mimir could not save {name}: {error} The latest changes are still kept in memory, and are saved the next time this profile is opened, unless the computer is restarted first.");
            exec_gate(args, false, Some(&profile.id), Some(&format!("!{text}")));
        }
    }
    let wiped = profiles::wipe(&dir);
    if let Some(theme) = theme {
        profiles::set_state("theme", &theme);
    }
    match reason.as_str() {
        "signout" => profiles::keystore_forget(&profile.id),
        "delete" => {
            if let Err(error) = profiles::remove_profile(&profile.id) {
                eprintln!("mimir: {error}");
            }
        },
        _ if profile.lock != LockMode::Stay => profiles::keystore_forget(&profile.id),
        _ => {},
    }
    if !wiped {
        eprintln!("mimir: the unlocked copy at {} could not be removed", dir.display());
    }
    drop(users);
    drop(guard);
    match reason.as_str() {
        "lock" => exec_gate(args, false, Some(&profile.id), Some(&format!("{name} is locked."))),
        "idle" => exec_gate(args, false, Some(&profile.id), Some(&format!("{name} was locked after {} without use.", minutes(profile.idle_minutes)))),
        "switch" => exec_gate(args, true, None, None),
        "signout" => exec_gate(args, true, None, Some(&format!("Signed out of {name}."))),
        "delete" => exec_gate(args, true, None, Some(&format!("{name} was deleted."))),
        _ => std::process::exit(0),
    }
}

pub fn minutes(count: u32) -> String {
    if count == 1 { "1 minute".into() } else { format!("{count} minutes") }
}

enum Start {
    Normal(Vec<String>),
    Fatal(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Pick,
    Create,
    Recovery,
    Forgot,
    Fatal,
}

enum Done {
    Opened(Opened),
    Created(Opened, String, Vec<String>),
    Wrong,
    Damaged(bool),
    Failed(String),
}

type Slot = Arc<Mutex<Option<Done>>>;

fn spawn(work: impl FnOnce() -> Done + Send + 'static) -> Slot {
    let slot: Slot = Arc::default();
    let out = slot.clone();
    std::thread::spawn(move || {
        let done = work();
        if let Ok(mut place) = out.lock() {
            *place = Some(done);
        }
    });
    slot
}

fn wrong_after(started: Instant) -> Done {
    let wait = Duration::from_millis(1200).saturating_sub(started.elapsed());
    std::thread::sleep(wait);
    Done::Wrong
}

struct View {
    window: Rc<Window>,
    context: Rc<WindowRenderingContext>,
    egui: EguiGlow,
}

struct Gate {
    view: Option<View>,
    screen: Screen,
    profiles: Vec<Profile>,
    selected: Option<usize>,
    leftovers: Vec<String>,
    migrate: bool,
    name: String,
    color: usize,
    password: Zeroizing<String>,
    confirm: Zeroizing<String>,
    code: Zeroizing<String>,
    message: Option<(String, bool)>,
    fatal: String,
    busy: Option<(String, Slot)>,
    damaged: Option<bool>,
    recovery: Option<(String, Opened, Vec<String>)>,
    saved: bool,
    result: Option<Opened>,
    focus: bool,
    steps: Vec<String>,
    step_at: Instant,
    shot: Option<String>,
    buttons: HashMap<String, Rect>,
    started: Instant,
    system: Arc<AtomicU8>,
    theme: String,
    applied: Option<bool>,
    skip_confirm: bool,
    skip_scroll: bool,
    card_h: f32,
}

fn show(start: Start, resume: Option<String>, notice: Option<String>) -> Option<Opened> {
    let Ok(event_loop) = EventLoop::new() else {
        eprintln!("mimir: could not open a window for the profiles");
        return None;
    };
    let profiles_list = profiles::list();
    let (screen, fatal, leftovers) = match start {
        Start::Fatal(text) => (Screen::Fatal, text, Vec::new()),
        Start::Normal(leftovers) => (if profiles_list.is_empty() { Screen::Create } else { Screen::Pick }, String::new(), leftovers),
    };
    let wanted = resume.clone().or_else(|| leftovers.first().cloned()).or_else(|| profiles::state_value("last"));
    let selected = wanted.and_then(|id| profiles_list.iter().position(|profile| profile.id == id)).or(if profiles_list.len() == 1 { Some(0) } else { None });
    let migrate = profiles_list.is_empty() && profiles::legacy_present();
    let mut gate = Gate {
        view: None,
        screen,
        profiles: profiles_list,
        selected,
        leftovers,
        migrate,
        name: String::new(),
        color: 0,
        password: Zeroizing::new(String::new()),
        confirm: Zeroizing::new(String::new()),
        code: Zeroizing::new(String::new()),
        message: notice.map(|text| match text.strip_prefix('!') {
            Some(rest) => (rest.to_string(), true),
            None => (text, false),
        }),
        fatal,
        busy: None,
        damaged: None,
        recovery: None,
        saved: false,
        result: None,
        focus: true,
        steps: env("MIMIR_GATE_TEST").map(|steps| steps.split(';').filter(|step| !step.is_empty()).map(str::to_string).collect()).unwrap_or_default(),
        step_at: Instant::now() + Duration::from_millis(1500),
        shot: None,
        buttons: HashMap::new(),
        started: Instant::now(),
        system: crate::theme::watch(Arc::new(|| {})),
        theme: profiles::state_value("theme").unwrap_or_else(|| "system".into()),
        applied: None,
        skip_confirm: false,
        skip_scroll: false,
        card_h: 0.0,
    };
    if gate.screen == Screen::Pick && gate.selected.is_some_and(|index| gate.leftovers.contains(&gate.profiles[index].id)) && gate.message.is_none() {
        gate.message = Some(("Mimir closed before it could lock this profile. Unlock it to keep the changes made since then.".into(), false));
    }
    let _ = event_loop.run_app(&mut gate);
    gate.result.take()
}

impl ApplicationHandler for Gate {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        let mut attributes = Window::default_attributes().with_title("Mimir").with_inner_size(LogicalSize::new(1000.0, 760.0)).with_min_inner_size(LogicalSize::new(560.0, 640.0));
        {
            use winit::platform::wayland::WindowAttributesExtWayland;
            attributes = attributes.with_name("mimir", "mimir");
        }
        if let Ok(image) = image::load_from_memory(include_bytes!("../assets/icons/mimir-64.png")) {
            let image = image.to_rgba8();
            let (width, height) = image.dimensions();
            attributes = attributes.with_window_icon(winit::window::Icon::from_rgba(image.into_raw(), width, height).ok());
        }
        let Ok(window) = event_loop.create_window(attributes) else {
            event_loop.exit();
            return;
        };
        let window = Rc::new(window);
        let (Ok(display), Ok(handle)) = (event_loop.display_handle(), window.window_handle()) else {
            event_loop.exit();
            return;
        };
        let Ok(context) = WindowRenderingContext::new(display, handle, window.inner_size()) else {
            event_loop.exit();
            return;
        };
        let context = Rc::new(context);
        let _ = context.make_current();
        let egui = EguiGlow::new(event_loop, context.glow_gl_api(), None, None, false);
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("mimir-bold".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/Inter-SemiBold.ttf"))));
        let mut family = vec!["mimir-bold".to_string()];
        family.extend(fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default());
        fonts.families.insert(egui::FontFamily::Name("bold".into()), family);
        egui.egui_ctx.set_fonts(fonts);
        egui.egui_ctx.options_mut(|options| {
            options.zoom_with_keyboard = false;
            options.fallback_theme = egui::Theme::Light;
        });
        window.request_redraw();
        self.view = Some(View { window, context, egui });
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(view) = self.view.as_mut() else {
            return;
        };
        let response = view.egui.on_window_event(&view.window, &event);
        if response.repaint {
            view.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => {
                if self.busy.is_none() {
                    event_loop.exit();
                }
            },
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    view.context.resize(size);
                }
                view.window.request_redraw();
            },
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {},
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let mut redraw = false;
        if let Some((_, slot)) = self.busy.as_ref() {
            let done = slot.lock().ok().and_then(|mut place| place.take());
            if let Some(done) = done {
                self.busy = None;
                self.finish(done);
                redraw = true;
            }
        }
        if !self.steps.is_empty() && now >= self.step_at && self.busy.is_none() {
            let step = self.steps.remove(0);
            self.step_at = now + Duration::from_millis(350);
            self.run_step(&step);
            redraw = true;
        }
        if self.result.is_some() {
            event_loop.exit();
            return;
        }
        if let Some(view) = self.view.as_ref() {
            if redraw || self.busy.is_some() {
                view.window.request_redraw();
            }
        }
        let next = if self.busy.is_some() || !self.steps.is_empty() { now + Duration::from_millis(60) } else { now + Duration::from_millis(1000) };
        event_loop.set_control_flow(ControlFlow::WaitUntil(next));
        if self.busy.is_none() && self.steps.is_empty() {
            if let Some(view) = self.view.as_ref() {
                if self.started.elapsed() < Duration::from_secs(3) || self.theme == "system" {
                    view.window.request_redraw();
                }
            }
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(mut view) = self.view.take() {
            let _ = view.context.make_current();
            view.egui.destroy();
        }
    }
}

impl Gate {
    fn run_step(&mut self, step: &str) {
        let Some((name, arg)) = step.split_once(':') else {
            return;
        };
        let Some(view) = self.view.as_mut() else {
            return;
        };
        let ppp = view.egui.egui_ctx.pixels_per_point();
        let click = |view: &mut View, pos: egui::Pos2| {
            let input = view.egui.egui_winit.egui_input_mut();
            input.events.push(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                input.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            }
        };
        match name {
            "wait" => self.step_at = Instant::now() + Duration::from_millis(arg.parse().unwrap_or(500)),
            "shot" => self.shot = Some(arg.to_string()),
            "kbd" => {
                let text = arg.replace("\\n", "\n");
                let input = view.egui.egui_winit.egui_input_mut();
                for (index, part) in text.split('\n').enumerate() {
                    if index > 0 {
                        for pressed in [true, false] {
                            input.events.push(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
                        }
                    }
                    if !part.is_empty() {
                        input.events.push(egui::Event::Text(part.to_string()));
                    }
                }
            },
            "key" => {
                let key = match arg {
                    "enter" => Some(egui::Key::Enter),
                    "tab" => Some(egui::Key::Tab),
                    "escape" => Some(egui::Key::Escape),
                    "backspace" => Some(egui::Key::Backspace),
                    "end" => Some(egui::Key::End),
                    "home" => Some(egui::Key::Home),
                    _ => None,
                };
                if let Some(key) = key {
                    let input = view.egui.egui_winit.egui_input_mut();
                    for pressed in [true, false] {
                        input.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
                    }
                }
            },
            "click" => {
                if let Some((x, y)) = arg.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
                    click(view, pos2(x / ppp, y / ppp));
                }
            },
            "button" => {
                if let Some(rect) = self.buttons.get(arg).copied() {
                    click(view, rect.center());
                } else {
                    eprintln!("mimir gate test: no button named {arg}");
                }
            },
            "quit" => std::process::exit(0),
            "code" => {
                if let Some((code, _, _)) = self.recovery.as_ref() {
                    eprintln!("mimir gate test: recovery code {code}");
                }
            },
            "dump" => {
                let mut names: Vec<&String> = self.buttons.keys().collect();
                names.sort();
                eprintln!("mimir gate test: screen {:?} buttons {names:?} message {:?}", self.screen as u8, self.message);
            },
            _ => {},
        }
        view.window.request_redraw();
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let Some(mut view) = self.view.take() else {
            return;
        };
        let _ = view.context.make_current();
        let window = view.window.clone();
        view.egui.run(&window, |root| self.draw(root));
        view.context.prepare_for_rendering();
        view.egui.paint(&window);
        if let Some(path) = self.shot.take() {
            let size = view.context.size();
            let rect = servo::DeviceIntRect::from_size(servo::DeviceIntSize::new(size.width as i32, size.height as i32));
            match view.context.read_to_image(rect) {
                Some(image) => {
                    if let Err(error) = image.save(&path) {
                        eprintln!("mimir gate test: could not save {path}: {error}");
                    }
                },
                None => eprintln!("mimir gate test: could not read the window"),
            }
        }
        view.context.present();
        self.view = Some(view);
        if self.result.is_some() {
            event_loop.exit();
        }
    }

    fn finish(&mut self, done: Done) {
        match done {
            Done::Opened(opened) => {
                self.password.clear();
                self.result = Some(opened);
            },
            Done::Created(opened, code, notes) => {
                self.password.clear();
                self.confirm.clear();
                self.message = notes.first().map(|note| (note.clone(), true));
                self.recovery = Some((code, opened, notes));
                self.saved = false;
                self.screen = Screen::Recovery;
            },
            Done::Wrong => {
                self.password.clear();
                self.confirm.clear();
                self.message = Some((if self.screen == Screen::Forgot { "That recovery code is not right.".into() } else { "That password is not right.".into() }, true));
                self.focus = true;
            },
            Done::Damaged(backup) => {
                self.damaged = Some(backup);
                self.message = Some((
                    if backup { "This profile's saved data is damaged. Mimir kept the previous copy, which may be a few minutes older.".into() } else { "This profile's saved data is damaged and there is no earlier copy to open.".into() },
                    true,
                ));
            },
            Done::Failed(text) => {
                self.message = Some((text, true));
                self.focus = true;
            },
        }
    }

    fn go(&mut self, screen: Screen) {
        self.screen = screen;
        self.message = None;
        self.damaged = None;
        self.password.clear();
        self.confirm.clear();
        self.code.clear();
        self.focus = true;
    }

    fn unlock(&mut self, use_backup: bool) {
        let Some(profile) = self.selected.and_then(|index| self.profiles.get(index)).cloned() else {
            return;
        };
        let signed = profiles::signed_in(&profile);
        if signed.is_none() && self.password.is_empty() {
            self.message = Some(("Type the profile's password.".into(), true));
            self.focus = true;
            return;
        }
        let password = self.password.clone();
        self.message = None;
        self.busy = Some((
            "Unlocking".into(),
            spawn(move || {
                let started = Instant::now();
                let key = match signed {
                    Some(key) => key,
                    None => match profile.open_with_password(&password) {
                        Ok(key) => key,
                        Err(Problem::Wrong) => return wrong_after(started),
                        Err(Problem::Other(text)) => return Done::Failed(text),
                    },
                };
                match profiles::open(&profile, key, use_backup) {
                    Ok(opened) => Done::Opened(opened),
                    Err(OpenError::Damaged(backup)) => Done::Damaged(backup),
                    Err(OpenError::Other(text)) => Done::Failed(text),
                }
            }),
        ));
    }

    fn create(&mut self) {
        let name = self.name.trim().to_string();
        if name.is_empty() {
            self.message = Some(("Give the profile a name.".into(), true));
            return;
        }
        if name.chars().count() > 40 {
            self.message = Some(("Use a name of 40 characters or fewer.".into(), true));
            return;
        }
        if self.profiles.iter().any(|profile| profile.name.to_lowercase() == name.to_lowercase()) {
            self.message = Some(("There is already a profile with that name.".into(), true));
            return;
        }
        if self.password.chars().count() < profiles::MIN_PASSWORD {
            self.message = Some((format!("Use a password of at least {} characters.", profiles::MIN_PASSWORD), true));
            return;
        }
        if *self.password != *self.confirm {
            self.message = Some(("The two passwords are not the same.".into(), true));
            return;
        }
        let password = self.password.clone();
        let color = self.color;
        let migrate = self.migrate;
        self.message = None;
        self.busy = Some((
            if migrate { "Moving your data into the profile" } else { "Creating the profile" }.into(),
            spawn(move || {
                if migrate && profiles::legacy_in_use() {
                    return Done::Failed("Another Mimir window is still open. Close every Mimir window, then try again.".into());
                }
                let (profile, key, code) = match profiles::create(&name, &password, color) {
                    Ok(made) => made,
                    Err(text) => return Done::Failed(text),
                };
                let notes = if migrate {
                    match profiles::migrate(&profile, &key) {
                        Ok(notes) => notes,
                        Err(text) => {
                            let _ = profiles::remove_profile(&profile.id);
                            return Done::Failed(text);
                        },
                    }
                } else {
                    if let Err(text) = profiles::save_empty(&profile, &key) {
                        let _ = profiles::remove_profile(&profile.id);
                        return Done::Failed(text);
                    }
                    Vec::new()
                };
                match profiles::open(&profile, key, false) {
                    Ok(opened) => Done::Created(opened, code, notes),
                    Err(OpenError::Damaged(_)) => Done::Failed("The new profile could not be opened.".into()),
                    Err(OpenError::Other(text)) => Done::Failed(text),
                }
            }),
        ));
    }

    fn reset(&mut self) {
        let Some(profile) = self.selected.and_then(|index| self.profiles.get(index)).cloned() else {
            return;
        };
        if self.password.chars().count() < profiles::MIN_PASSWORD {
            self.message = Some((format!("Use a password of at least {} characters.", profiles::MIN_PASSWORD), true));
            return;
        }
        if *self.password != *self.confirm {
            self.message = Some(("The two passwords are not the same.".into(), true));
            return;
        }
        let code = self.code.clone();
        let password = self.password.clone();
        self.message = None;
        self.busy = Some((
            "Checking the recovery code".into(),
            spawn(move || {
                let started = Instant::now();
                let key = match profile.open_with_code(&code) {
                    Ok(key) => key,
                    Err(Problem::Wrong) => return wrong_after(started),
                    Err(Problem::Other(text)) => return Done::Failed(text),
                };
                let mut changed = profile.clone();
                if let Err(text) = changed.set_password(&key, &password).and_then(|_| changed.store()) {
                    return Done::Failed(text);
                }
                match profiles::open(&changed, key, false) {
                    Ok(opened) => Done::Opened(opened),
                    Err(OpenError::Damaged(backup)) => Done::Damaged(backup),
                    Err(OpenError::Other(text)) => Done::Failed(text),
                }
            }),
        ));
    }

    fn draw(&mut self, root: &mut egui::Ui) {
        let ctx = root.ctx().clone();
        let dark = match self.theme.as_str() {
            "light" => false,
            "dark" => true,
            _ => match self.system.load(Ordering::SeqCst) {
                crate::theme::DARK => true,
                crate::theme::LIGHT => false,
                _ => ctx.system_theme() == Some(egui::Theme::Dark),
            },
        };
        if self.applied != Some(dark) {
            ctx.set_theme(if dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
            crate::ui::look::install(&ctx);
            self.applied = Some(dark);
        }
        let pal = kit::pal_ctx(&ctx);
        root.painter().rect_filled(ctx.content_rect(), 0.0, pal.page);
        self.buttons.clear();
        let screen_rect = ctx.content_rect();
        let width = (screen_rect.width() - 48.0).clamp(300.0, 470.0);
        let card_h = self.card_h;
        let mut measured = card_h;
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
            kit::style_page(ui, &pal);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let room = ui.available_height();
            ui.add_space(((room - card_h) / 2.0).max(16.0));
            ui.vertical_centered(|ui| {
            measured = egui::Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.0, pal.stroke))
                .corner_radius(CornerRadius::same(22))
                .inner_margin(Margin::symmetric(34, 30))
                .shadow(egui::Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(if pal.dark { 110 } else { 30 }) })
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 10.0;
                        match self.screen {
                            Screen::Pick => self.pick(ui, &pal),
                            Screen::Create => self.create_screen(ui, &pal),
                            Screen::Recovery => self.recovery_screen(ui, &pal),
                            Screen::Forgot => self.forgot(ui, &pal),
                            Screen::Fatal => self.fatal_screen(ui, &pal),
                        }
                    });
                }).response.rect.height();
            });
            ui.add_space(16.0);
            });
        });
        if (measured - card_h).abs() > 0.5 {
            self.card_h = measured;
            ctx.request_repaint();
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, pal: &Pal, eyebrow: &str, title: &str, subtitle: &str) {
        ui.vertical_centered(|ui| {
            kit::logo(ui, 56.0);
            ui.add_space(4.0);
            if !eyebrow.is_empty() {
                ui.label(bold(eyebrow.to_uppercase(), 11.5).color(pal.accent_ink));
            }
            ui.label(bold(title, 24.0).color(pal.text));
            if !subtitle.is_empty() {
                ui.add(egui::Label::new(RichText::new(subtitle).size(14.0).color(pal.muted)).wrap().halign(egui::Align::Center));
            }
        });
        ui.add_space(6.0);
    }

    fn button(&mut self, ui: &mut egui::Ui, pal: &Pal, text: &str, primary: bool, enabled: bool, full: bool) -> bool {
        let response = if full {
            let width = ui.available_width();
            let (rect, response) = ui.allocate_exact_size(vec2(width, 42.0), if enabled { Sense::click() } else { Sense::hover() });
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
            let hovered = enabled && (response.hovered() || response.has_focus());
            let alpha = if enabled { 1.0 } else { 0.45 };
            let (fill, ink) = if primary {
                (if hovered { kit::shade(pal.accent, pal.text, 0.12) } else { pal.accent }, pal.on_accent)
            } else {
                (if hovered { kit::shade(pal.tile, pal.chosen, 0.6) } else { pal.tile }, pal.text)
            };
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(12), fill.gamma_multiply(alpha));
            if !primary {
                painter.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, pal.tile_stroke), StrokeKind::Inside);
            }
            painter.text(rect.center(), Align2::CENTER_CENTER, text, if primary { bold_font(15.0) } else { FontId::proportional(15.0) }, ink.gamma_multiply(alpha));
            if hovered {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            response
        } else {
            kit::tool_button(ui, pal, None, text, primary, enabled)
        };
        self.buttons.insert(text.to_string(), response.rect);
        enabled && response.clicked()
    }

    fn link(&mut self, ui: &mut egui::Ui, pal: &Pal, text: &str) -> bool {
        let response = ui.add(egui::Label::new(RichText::new(text).size(13.5).color(pal.accent_ink)).sense(Sense::click()));
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        self.buttons.insert(text.to_string(), response.rect);
        response.clicked()
    }

    fn field(&mut self, ui: &mut egui::Ui, pal: &Pal, which: u8, hint: &str, secret: bool, focus: bool) -> egui::Response {
        let id = egui::Id::unique(("mimir-profile-field", which, self.screen as u8));
        let width = ui.available_width();
        let inner = egui::Frame::new().fill(pal.field).stroke(Stroke::new(1.0, pal.tile_stroke)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(14, 11)).show(ui, |ui| {
            ui.set_width(width - 30.0);
            let text: &mut String = match which {
                0 => &mut self.name,
                1 => &mut self.password,
                2 => &mut self.confirm,
                _ => &mut self.code,
            };
            ui.add(egui::TextEdit::singleline(text).id(id).frame(egui::Frame::NONE).password(secret).desired_width(f32::INFINITY).hint_text(RichText::new(hint).color(pal.muted)).text_color(pal.text).font(FontId::proportional(15.0)))
        });
        let response = inner.inner;
        if response.has_focus() {
            ui.painter().rect_stroke(inner.response.rect, CornerRadius::same(12), Stroke::new(1.5, pal.accent), StrokeKind::Inside);
        }
        if focus {
            response.request_focus();
        }
        self.buttons.insert(format!("field-{which}"), inner.response.rect);
        response
    }

    fn message_line(&self, ui: &mut egui::Ui, pal: &Pal) {
        if let Some((text, error)) = self.message.as_ref() {
            let color = if *error { pal.danger } else { pal.chosen_text };
            let fill = if *error { kit::shade(pal.card, pal.danger, 0.1) } else { pal.badge };
            egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(text).size(13.5).color(color)).wrap());
            });
        }
    }

    fn busy_line(&self, ui: &mut egui::Ui, pal: &Pal) -> bool {
        let Some((label, _)) = self.busy.as_ref() else {
            return false;
        };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
        let time = ui.input(|input| input.time);
        let center = pos2(rect.center().x - ui.painter().layout_no_wrap(label.clone(), FontId::proportional(14.5), pal.text).size().x / 2.0 - 14.0, rect.center().y);
        crate::ui::look::spinner(ui.painter(), center, 8.0, pal.accent, time, pal.off_track);
        ui.painter().text(pos2(center.x + 18.0, rect.center().y), Align2::LEFT_CENTER, format!("{label}..."), FontId::proportional(14.5), pal.text);
        ui.ctx().request_repaint_after(Duration::from_millis(16));
        true
    }

    fn tiles(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let tile = vec2(104.0, 116.0);
        let gap = 10.0;
        let count = self.profiles.len() + 1;
        let per_row = (((ui.available_width() + gap) / (tile.x + gap)).floor() as usize).max(1);
        let mut clicked = None;
        let mut new_profile = false;
        for row in (0..count).collect::<Vec<_>>().chunks(per_row) {
            let total = row.len() as f32 * tile.x + (row.len() as f32 - 1.0) * gap;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                for &index in row {
                    let (rect, response) = ui.allocate_exact_size(tile, Sense::click());
                    let chosen = self.selected == Some(index) && index < self.profiles.len();
                    let painter = ui.painter();
                    let fill = if chosen { pal.chosen } else if response.hovered() { kit::shade(pal.tile, pal.chosen, 0.5) } else { pal.tile };
                    painter.rect_filled(rect, CornerRadius::same(16), fill);
                    painter.rect_stroke(rect, CornerRadius::same(16), if chosen { Stroke::new(2.0, pal.accent) } else { Stroke::new(1.0, pal.tile_stroke) }, StrokeKind::Inside);
                    let center = pos2(rect.center().x, rect.min.y + 44.0);
                    if let Some(profile) = self.profiles.get(index) {
                        profilesui::paint_avatar(painter, center, 26.0, &profile.initial(), profile.rgb());
                        let name = crate::ui::truncate_text(&profile.name, 12);
                        painter.text(pos2(rect.center().x, rect.max.y - 24.0), Align2::CENTER_CENTER, name, if chosen { bold_font(13.5) } else { FontId::proportional(13.5) }, pal.text);
                        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, &profile.name));
                        if response.clicked() {
                            clicked = Some(index);
                        }
                        self.buttons.insert(format!("tile-{index}"), rect);
                    } else {
                        painter.circle_filled(center, 26.0, pal.off_track);
                        kit::paint_icon(painter, Rect::from_center_size(center, Vec2::splat(22.0)), kit::Icon::Plus, pal.text, 2.0);
                        painter.text(pos2(rect.center().x, rect.max.y - 24.0), Align2::CENTER_CENTER, "New profile", FontId::proportional(13.5), pal.muted);
                        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "New profile"));
                        if response.clicked() {
                            new_profile = true;
                        }
                        self.buttons.insert("New profile".into(), rect);
                    }
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
            });
        }
        if let Some(index) = clicked {
            if self.selected != Some(index) {
                self.selected = Some(index);
                let leftover = self.leftovers.contains(&self.profiles[index].id);
                self.go(Screen::Pick);
                if leftover {
                    self.message = Some(("Mimir closed before it could lock this profile. Unlock it to keep the changes made since then.".into(), false));
                }
            }
        }
        if new_profile && self.busy.is_none() {
            self.migrate = false;
            self.name.clear();
            self.color = self.profiles.len() % profiles::COLORS.len();
            self.go(Screen::Create);
        }
    }

    fn pick(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.header(ui, pal, "", "Who's browsing?", "Choose your profile and type its password.");
        self.tiles(ui, pal);
        if self.screen != Screen::Pick {
            return;
        }
        ui.add_space(6.0);
        let Some(profile) = self.selected.and_then(|index| self.profiles.get(index)).cloned() else {
            self.message_line(ui, pal);
            self.footer(ui, pal);
            return;
        };
        let signed = profile.lock == LockMode::Stay && profiles::signed_in(&profile).is_some();
        if signed {
            ui.add(egui::Label::new(kit::small(pal, format!("{} is signed in on this account, so it opens without a password.", profile.name))).wrap());
        } else {
            let focus = std::mem::take(&mut self.focus) && self.busy.is_none();
            let response = self.field(ui, pal, 1, &format!("Password for {}", profile.name), true, focus);
            if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) && self.busy.is_none() {
                self.unlock(false);
            }
        }
        self.message_line(ui, pal);
        if !self.busy_line(ui, pal) {
            if self.damaged == Some(true) {
                if self.button(ui, pal, "Open the Previous Copy", true, true, true) {
                    self.damaged = None;
                    self.unlock(true);
                }
            } else if self.button(ui, pal, if signed { "Open" } else { "Unlock" }, true, true, true) {
                self.unlock(false);
            }
            if !signed {
                ui.vertical_centered(|ui| {
                    if self.link(ui, pal, "Forgot password?") {
                        self.go(Screen::Forgot);
                    }
                });
            }
        }
        self.footer(ui, pal);
    }

    fn footer(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        ui.add_space(8.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, pal.stroke);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            kit::icon(ui, kit::Icon::Lock, 15.0, pal.muted);
            ui.add(egui::Label::new(kit::small(pal, "Each profile is encrypted on this computer. Other user accounts can't read it.")).wrap());
        });
    }

    fn create_screen(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        if self.migrate {
            self.header(
                ui,
                pal,
                "One-time set-up",
                "Protect your Mimir data",
                "Mimir now keeps your bookmarks, history, saved passwords, cookies, settings and extensions in an encrypted profile that opens only with your password.",
            );
            egui::Frame::new().fill(pal.hero).stroke(Stroke::new(1.0, pal.hero_stroke)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(14, 11)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new("Create your profile and Mimir moves everything you have now into it, encrypts it, checks the encrypted copy, and then deletes the unencrypted files.").size(13.5).color(pal.text)).wrap());
            });
        } else if self.profiles.is_empty() {
            self.header(ui, pal, "Welcome to Mimir", "Create your profile", "Your profile keeps your bookmarks, history, passwords and settings encrypted on this computer, so other accounts on it can't read them.");
        } else {
            self.header(ui, pal, "", "New profile", "Each profile has its own bookmarks, history, passwords and settings, encrypted with its own password.");
        }
        let focus = std::mem::take(&mut self.focus) && self.busy.is_none();
        self.field(ui, pal, 0, "Profile name", false, focus);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (label, _) = ui.allocate_exact_size(vec2(54.0, 26.0), Sense::hover());
            ui.painter().text(pos2(label.min.x, label.center().y), Align2::LEFT_CENTER, "Colour", FontId::proportional(13.0), pal.muted);
            for (index, &(r, g, b)) in profiles::COLORS.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                let color = Color32::from_rgb(r, g, b);
                ui.painter().circle_filled(rect.center(), 11.0, color);
                if self.color == index {
                    ui.painter().circle_stroke(rect.center(), 13.0, Stroke::new(2.0, pal.text));
                }
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, self.color == index, format!("Colour {}", index + 1)));
                if response.clicked() {
                    self.color = index;
                }
                self.buttons.insert(format!("color-{index}"), rect);
            }
        });
        self.field(ui, pal, 1, "Password (at least 8 characters)", true, false);
        let response = self.field(ui, pal, 2, "Type the password again", true, false);
        if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) && self.busy.is_none() {
            self.create();
        }
        self.message_line(ui, pal);
        if !self.busy_line(ui, pal) {
            if self.button(ui, pal, if self.migrate { "Create Profile and Move My Data" } else { "Create Profile" }, true, true, true) {
                self.create();
            }
            if !self.profiles.is_empty() && self.button(ui, pal, "Cancel", false, true, true) {
                self.go(Screen::Pick);
            }
            if self.profiles.is_empty() {
                self.skip_offer(ui, pal);
            }
        }
    }

    fn skip_offer(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        if !self.skip_confirm {
            ui.add_space(2.0);
            ui.vertical_centered(|ui| {
                if self.link(ui, pal, "Continue without a profile") {
                    self.skip_confirm = true;
                    self.skip_scroll = true;
                }
            });
            return;
        }
        let warning = egui::Frame::new().fill(kit::shade(pal.card, pal.danger, 0.1)).stroke(Stroke::new(1.0, kit::shade(pal.card, pal.danger, 0.35))).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                kit::icon(ui, kit::Icon::Lock, 15.0, pal.danger);
                ui.label(RichText::new("Your data will not be encrypted").size(14.5).strong().color(pal.danger));
            });
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Without a profile, Mimir keeps your bookmarks, history, cookies, sign-ins, extensions and settings as ordinary files in your home folder. Anyone who can open your files, such as an administrator of this computer or someone with your drive, can read them.").size(13.0).color(pal.text)).wrap());
            ui.add_space(2.0);
            ui.add(egui::Label::new(kit::small(pal, "You can protect your data later from Settings, Profile.")).wrap());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if self.button(ui, pal, "Continue Without Encryption", false, true, false) {
                    profiles::set_state("skip", "1");
                    let args: Vec<String> = std::env::args().skip(1).filter(|arg| arg != "--profiles").collect();
                    let error = Command::new(exe()).args(&args).env_remove("MIMIR_PROFILE_ROOT").env_remove("MIMIR_PROFILE_ID").exec();
                    eprintln!("mimir: could not open the browser: {error}");
                    std::process::exit(1);
                }
                if self.button(ui, pal, "Back", false, true, false) {
                    self.skip_confirm = false;
                }
            });
        });
        if std::mem::take(&mut self.skip_scroll) {
            warning.response.scroll_to_me(Some(egui::Align::Max));
        }
    }

    fn recovery_screen(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let Some(code) = self.recovery.as_ref().map(|(code, _, _)| code.clone()) else {
            return;
        };
        self.header(ui, pal, "Shown only once", "Save your recovery code", "If you forget your password, this code unlocks the profile and lets you set a new password. Write it down or keep it somewhere safe.");
        egui::Frame::new().fill(pal.stat).stroke(Stroke::new(1.0, pal.hero_stroke)).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(16, 16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let groups: Vec<&str> = code.split('-').collect();
            ui.vertical_centered(|ui| {
                for line in groups.chunks(3) {
                    ui.label(RichText::new(line.join("  ")).font(FontId::monospace(25.0)).color(pal.text));
                }
            });
        });
        ui.vertical_centered(|ui| {
            if self.button(ui, pal, "Copy Code", false, true, false) {
                ui.ctx().copy_text(code.clone());
                self.message = Some(("The recovery code was copied. Paste it somewhere safe, then clear your clipboard.".into(), false));
            }
        });
        egui::Frame::new().fill(kit::shade(pal.card, pal.danger, 0.1)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new("If you lose both your password and this code, nobody can open this profile again, including you. Its data is gone for good.").size(13.5).color(pal.danger)).wrap());
        });
        self.message_line(ui, pal);
        let before = self.saved;
        let response_rect = ui.available_rect_before_wrap();
        kit::check_row(ui, pal, &mut self.saved, "I have saved my recovery code", None);
        self.buttons.insert("saved".into(), Rect::from_min_size(response_rect.min, vec2(response_rect.width(), 40.0)));
        if before != self.saved {
            self.message = None;
        }
        if self.button(ui, pal, "Continue", true, self.saved, true) {
            if let Some((_, opened, _)) = self.recovery.take() {
                self.result = Some(opened);
            }
        }
    }

    fn forgot(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let name = self.selected.and_then(|index| self.profiles.get(index)).map(|profile| profile.name.clone()).unwrap_or_default();
        self.header(ui, pal, &name, "Reset your password", "Type the recovery code you saved when you made this profile, then choose a new password.");
        let focus = std::mem::take(&mut self.focus) && self.busy.is_none();
        self.field(ui, pal, 3, "Recovery code, for example ABCD-EFGH-...", false, focus);
        self.field(ui, pal, 1, "New password (at least 8 characters)", true, false);
        let response = self.field(ui, pal, 2, "Type the new password again", true, false);
        if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) && self.busy.is_none() {
            self.reset();
        }
        ui.add(egui::Label::new(kit::small(pal, "Without the password or the recovery code, nobody can open the profile, and its data can't be recovered.")).wrap());
        self.message_line(ui, pal);
        if !self.busy_line(ui, pal) {
            if self.button(ui, pal, "Reset Password and Unlock", true, true, true) {
                self.reset();
            }
            if self.button(ui, pal, "Back", false, true, true) {
                self.go(Screen::Pick);
            }
        }
    }

    fn fatal_screen(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.header(ui, pal, "", "Mimir can't open profiles here", "");
        egui::Frame::new().fill(kit::shade(pal.card, pal.danger, 0.1)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(self.fatal.clone()).size(13.5).color(pal.danger)).wrap());
        });
        if self.button(ui, pal, "Close", true, true, true) {
            std::process::exit(1);
        }
        if profiles::list().is_empty() {
            self.skip_offer(ui, pal);
        }
    }
}
