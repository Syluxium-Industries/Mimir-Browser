// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::time::Duration;

pub const UNKNOWN: u8 = 0;
pub const DARK: u8 = 1;
pub const LIGHT: u8 = 2;

static ACCENT: AtomicU32 = AtomicU32::new(0);

pub fn accent() -> Option<(u8, u8, u8)> {
    let value = ACCENT.load(Ordering::Relaxed);
    (value >> 24 == 1).then(|| ((value >> 16) as u8, (value >> 8) as u8, value as u8))
}

fn pack(red: u8, green: u8, blue: u8) -> u32 {
    (1 << 24) | ((red as u32) << 16) | ((green as u32) << 8) | blue as u32
}

#[cfg(target_os = "linux")]
fn read_portal_accent(connection: &zbus::blocking::Connection) -> Option<u32> {
    let reply = ["ReadOne", "Read"].iter().find_map(|method| {
        connection
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Settings"),
                *method,
                &("org.freedesktop.appearance", "accent-color"),
            )
            .ok()
    })?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    let mut value: zbus::zvariant::Value = value.into();
    for _ in 0..3 {
        match value {
            zbus::zvariant::Value::Value(inner) => value = *inner,
            zbus::zvariant::Value::Structure(structure) => {
                let parts: Vec<f64> = structure.fields().iter().filter_map(|field| match field {
                    zbus::zvariant::Value::F64(number) => Some(*number),
                    _ => None,
                }).collect();
                if parts.len() != 3 || parts.iter().any(|part| !(0.0..=1.0).contains(part)) {
                    return None;
                }
                let byte = |part: f64| (part * 255.0).round() as u8;
                return Some(pack(byte(parts[0]), byte(parts[1]), byte(parts[2])));
            },
            _ => return None,
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_kde_accent() -> Option<u32> {
    let home = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config")))?;
    let text = std::fs::read_to_string(home.join("kdeglobals")).ok()?;
    let mut section = "";
    let mut selection = None;
    let mut accent = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let parse = |value: &str| {
            let parts: Vec<u8> = value.split(',').filter_map(|part| part.trim().parse().ok()).collect();
            (parts.len() >= 3).then(|| pack(parts[0], parts[1], parts[2]))
        };
        if section == "[General]" {
            if let Some(value) = line.strip_prefix("AccentColor=") {
                accent = parse(value);
            }
        }
        if section == "[Colors:Selection]" {
            if let Some(value) = line.strip_prefix("BackgroundNormal=") {
                selection = parse(value);
            }
        }
    }
    accent.or(selection)
}

#[cfg(target_os = "linux")]
fn read_portal(connection: &zbus::blocking::Connection) -> Option<u8> {
    let call = |method: &str| {
        connection
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Settings"),
                method,
                &("org.freedesktop.appearance", "color-scheme"),
            )
            .ok()
    };
    let unwrap = |value: zbus::zvariant::OwnedValue| -> Option<u32> {
        let mut value: zbus::zvariant::Value = value.into();
        for _ in 0..3 {
            match value {
                zbus::zvariant::Value::U32(number) => return Some(number),
                zbus::zvariant::Value::Value(inner) => value = *inner,
                _ => return None,
            }
        }
        None
    };
    let reply = call("ReadOne").or_else(|| call("Read"))?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    match unwrap(value)? {
        1 => Some(DARK),
        2 => Some(LIGHT),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn read_kde() -> Option<u8> {
    let home = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config")))?;
    let text = std::fs::read_to_string(home.join("kdeglobals")).ok()?;
    let scheme = text.lines().find_map(|line| line.trim().strip_prefix("ColorScheme="))?.to_lowercase();
    Some(if scheme.contains("dark") { DARK } else { LIGHT })
}

pub fn watch(on_change: Arc<dyn Fn() + Send + Sync>) -> Arc<AtomicU8> {
    let state = Arc::new(AtomicU8::new(UNKNOWN));
    #[cfg(target_os = "linux")]
    {
        let shared = state.clone();
        let _ = std::thread::Builder::new().name("mimir-theme".into()).spawn(move || {
            let connection = zbus::blocking::Connection::session().ok();
            loop {
                let detected = connection.as_ref().and_then(read_portal).or_else(read_kde).unwrap_or(UNKNOWN);
                let accent = connection.as_ref().and_then(read_portal_accent).or_else(read_kde_accent).unwrap_or(0);
                let accent_changed = ACCENT.swap(accent, Ordering::Relaxed) != accent;
                if shared.swap(detected, Ordering::SeqCst) != detected || accent_changed {
                    on_change();
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = on_change;
    }
    state
}
