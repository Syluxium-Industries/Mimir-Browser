// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

mod app;
mod autofill;
mod blockerui;
mod bookmarks;
mod bridge;
mod browser;
mod browserimport;
mod chromium;
mod checksum;
mod codeview;
mod codepage;
mod comm;
mod commlink;
mod containers;
mod containersui;
mod devtools;
mod downloads;
mod editor;
mod editor_session;
mod extensions;
mod extensionsui;
mod engine;
mod files;
mod hexedit;
mod highlight;
mod history;
mod instance;
mod keys;
mod languages;
mod modbus;
mod netproxy;
mod pages;
mod passwords;
mod passwordsui;
mod permissions;
mod payload;
mod remote;
mod remotefs;
mod rules;
mod scope;
mod script;
mod search;
mod secrets;
mod settings;
mod settingsui;
mod sitecfg;
mod sitetheme;
mod ssh;
mod sshkeys;
mod sshpanel;
mod telnet;
mod terminal;
mod termio;
mod termview;
mod texttools;
mod theme;
mod torrent;
mod traffic;
mod transferq;
mod ubo;
mod tunnels;
mod ui;
mod update;
#[cfg(target_os = "linux")]
mod waylanddrop;
mod usbmap;
mod vport;
mod workspace;
mod x11;
mod zoom;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(code) = chromium::run_subprocess() {
        std::process::exit(code);
    }
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "could not set up the TLS provider")?;
    update::wait_for_previous();
    let _ = update::install_kind();
    update::integrate_appimage();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let private = args.iter().any(|arg| arg == "--private");
    let new_window = args.iter().any(|arg| arg == "--new-window");
    let start = args.into_iter().find(|arg| !arg.starts_with("--"));
    instance::init(private);
    let event_loop = winit::event_loop::EventLoop::with_user_event().build()?;
    let mut app = app::App::new(&event_loop, start, new_window || private);
    let result = event_loop.run_app(&mut app);
    drop(app);
    instance::finish();
    result?;
    Ok(())
}
