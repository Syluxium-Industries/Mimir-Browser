// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::fs::File;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static PRIVATE: AtomicBool = AtomicBool::new(false);
static SLOT: OnceLock<(usize, Option<File>)> = OnceLock::new();
static TEMP: OnceLock<PathBuf> = OnceLock::new();

pub fn init(private: bool) {
    PRIVATE.store(private, Ordering::SeqCst);
    clean_stale();
    if private {
        let dir = private_base().join(format!("mimir-private-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = TEMP.set(dir);
        let _ = SLOT.set((usize::MAX, None));
        return;
    }
    let Some(dir) = crate::bookmarks::data_dir() else {
        let _ = SLOT.set((0, None));
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    for slot in 0..64 {
        let Ok(file) = File::options().create(true).truncate(false).write(true).open(dir.join(lock_name(slot))) else {
            break;
        };
        if file.try_lock().is_ok() {
            let _ = SLOT.set((slot, Some(file)));
            return;
        }
    }
    let _ = SLOT.set((0, None));
}

fn private_base() -> PathBuf {
    #[cfg(target_os = "linux")]
    if let Some(base) = crate::profiles::private_base() {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&base);
        return base;
    }
    std::env::temp_dir()
}

fn lock_name(slot: usize) -> String {
    if slot == 0 { "instance.lock".into() } else { format!("instance-{slot}.lock") }
}

pub fn private() -> bool {
    PRIVATE.load(Ordering::SeqCst)
}

pub fn slot() -> usize {
    SLOT.get().map(|(slot, _)| *slot).unwrap_or(0)
}

pub fn primary() -> bool {
    !private() && slot() == 0
}

pub fn primary_free() -> bool {
    let Some(dir) = crate::bookmarks::data_dir() else {
        return false;
    };
    let Ok(file) = File::options().create(true).truncate(false).write(true).open(dir.join(lock_name(0))) else {
        return false;
    };
    let free = file.try_lock().is_ok();
    let _ = file.unlock();
    free
}

pub fn servo_dirs() -> Option<(PathBuf, PathBuf)> {
    if private() {
        return None;
    }
    let data = crate::bookmarks::data_dir()?;
    #[cfg(target_os = "linux")]
    let profile_cache = crate::profiles::cache_override();
    #[cfg(not(target_os = "linux"))]
    let profile_cache: Option<PathBuf> = None;
    let cache = match profile_cache {
        Some(cache) => cache,
        None => std::env::var_os("XDG_CACHE_HOME").filter(|base| !base.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?.join("mimir"),
    };
    let name = match slot() {
        0 => "servo".to_string(),
        slot => format!("servo-{slot}"),
    };
    Some((data.join(&name), cache.join(name)))
}

pub fn chromium_dir() -> Option<PathBuf> {
    if private() {
        return TEMP.get().map(|dir| dir.join("chromium"));
    }
    let data = crate::bookmarks::data_dir()?;
    Some(match slot() {
        0 => data.join("chromium"),
        slot => data.join(format!("chromium-{slot}")),
    })
}

pub fn finish() {
    if let Some(dir) = TEMP.get() {
        for _ in 0..10 {
            if std::fs::remove_dir_all(dir).is_ok() || !dir.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

fn clean_stale() {
    let Ok(entries) = std::fs::read_dir(private_base()) else {
        return;
    };
    let own = std::process::id();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_prefix("mimir-private-").and_then(|pid| pid.parse::<u32>().ok()) else {
            continue;
        };
        if pid != own && !alive(pid) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        std::path::Path::new("/proc").join(pid.to_string()).exists()
    } else {
        true
    }
}

pub fn spawn(private: bool) -> Result<(), String> {
    spawn_with(private, None)
}

pub fn spawn_with(private: bool, start: Option<String>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut command = std::process::Command::new(exe);
    command.arg(if private { "--private" } else { "--new-window" });
    if let Some(start) = start {
        command.arg(start);
    }
    for name in ["MIMIR_TEST", "MIMIR_QUIT_AFTER", "MIMIR_SNAPSHOT", "MIMIR_SNAPSHOT_AFTER"] {
        command.env_remove(name);
    }
    for name in ["MIMIR_TEST", "MIMIR_QUIT_AFTER", "MIMIR_SNAPSHOT", "MIMIR_SNAPSHOT_AFTER"] {
        if let Ok(value) = std::env::var(format!("{name}_CHILD")) {
            command.env(name, value);
        }
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn devtools_port() -> u16 {
    if private() { 7100 } else { 7000 + slot().min(99) as u16 }
}
