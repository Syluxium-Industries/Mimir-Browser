// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

pub const UNKNOWN: u8 = 0;
pub const DARK: u8 = 1;
pub const LIGHT: u8 = 2;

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
                if shared.swap(detected, Ordering::SeqCst) != detected {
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
