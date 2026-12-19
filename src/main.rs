// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

mod app;
mod bookmarks;
mod browser;
mod chromium;
mod codeview;
mod downloads;
mod editor;
mod files;
mod highlight;
mod keys;
mod languages;
mod remote;
mod remotefs;
mod search;
mod settings;
mod ssh;
mod telnet;
mod terminal;
mod termio;
mod termview;
mod theme;
mod ui;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(code) = chromium::run_subprocess() {
        std::process::exit(code);
    }
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "could not set up the TLS provider")?;
    let start = std::env::args().nth(1);
    let event_loop = winit::event_loop::EventLoop::with_user_event().build()?;
    let mut app = app::App::new(&event_loop, start);
    event_loop.run_app(&mut app)?;
    Ok(())
}
