// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use sha2::Digest;

pub const DEFAULT_URL: &str = "https://mimir.syluxium.com/update/latest.json";

const PUBLIC_KEY: &str = "JAXl0r7/aSGlETmCV2H15E3VOWH8hzxHbUzxlEEh/IA=";

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
    pub signature: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub notes: Vec<String>,
    pub page: String,
    pub asset: Option<Asset>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Install {
    AppImage(PathBuf),
    Package(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    Idle,
    Downloading { done: u64, total: u64 },
    Installing,
    Ready(String),
    Failed(String),
}

static PROGRESS: Mutex<Progress> = Mutex::new(Progress::Idle);

static INSTALL: std::sync::OnceLock<Option<Install>> = std::sync::OnceLock::new();

pub fn system_managed() -> Option<String> {
    static MANAGED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MANAGED
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            let text = std::fs::read_to_string(exe.parent()?.join("system-package")).ok()?;
            let name = text.lines().next().unwrap_or_default().trim().chars().take(80).collect::<String>();
            Some(if name.is_empty() { "your system's software updates".to_string() } else { name })
        })
        .clone()
}

pub fn install_kind() -> Option<Install> {
    INSTALL.get_or_init(find_install).clone()
}

fn find_install() -> Option<Install> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    if let Some(path) = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|path| path.is_file()) {
        return Some(Install::AppImage(path));
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    (dir.join("VERSION").is_file() && dir.join("install.sh").is_file()).then(|| Install::Package(dir.to_path_buf()))
}

pub fn progress() -> Progress {
    PROGRESS.lock().map(|progress| progress.clone()).unwrap_or(Progress::Idle)
}

fn set_progress(progress: Progress) {
    if let Ok(mut slot) = PROGRESS.lock() {
        *slot = progress;
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn verify(digest: &[u8], asset: &Asset) -> Result<(), String> {
    if !hex(digest).eq_ignore_ascii_case(asset.sha256.trim()) {
        return Err("The downloaded file is damaged (its checksum does not match).".into());
    }
    let engine = base64::engine::general_purpose::STANDARD;
    let key: [u8; 32] = engine.decode(PUBLIC_KEY).ok().and_then(|bytes| bytes.try_into().ok()).ok_or("The update key is invalid.")?;
    let key = ed25519_dalek::VerifyingKey::from_bytes(&key).map_err(|_| "The update key is invalid.".to_string())?;
    let signature: [u8; 64] = engine.decode(asset.signature.trim()).ok().and_then(|bytes| bytes.try_into().ok()).ok_or("The update has no valid signature.")?;
    let signature = ed25519_dalek::Signature::from_bytes(&signature);
    key.verify_strict(digest, &signature).map_err(|_| "The update's signature is not from Syluxium Industries, so it was not installed.".to_string())
}

fn download(asset: &Asset, target: &Path) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .user_agent(format!("Mimir/{} ({})", env!("CARGO_PKG_VERSION"), platform()))
        .build()
        .into();
    let mut response = agent.get(&asset.url).call().map_err(|error| format!("Could not download the update: {error}"))?;
    let total = response.body().content_length().unwrap_or(asset.size);
    let mut reader = response.body_mut().with_config().limit(4 * 1024 * 1024 * 1024).reader();
    let mut file = std::fs::File::create(target).map_err(|error| format!("Could not save the update: {error}"))?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let read = reader.read(&mut buffer).map_err(|error| format!("The download stopped: {error}"))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read]).map_err(|error| format!("Could not save the update: {error}"))?;
        hasher.update(&buffer[..read]);
        done += read as u64;
        set_progress(Progress::Downloading { done, total });
    }
    file.sync_all().map_err(|error| format!("Could not save the update: {error}"))?;
    Ok(hasher.finalize().to_vec())
}

fn apply(kind: &Install, asset: &Asset) -> Result<(), String> {
    let place = match kind {
        Install::AppImage(path) => path.parent(),
        Install::Package(dir) => dir.parent(),
    }
    .ok_or("Mimir's folder was not found.")?
    .to_path_buf();
    let part = place.join(format!(".mimir-update-{}.part", std::process::id()));
    let result = download(asset, &part).and_then(|digest| {
        set_progress(Progress::Installing);
        verify(&digest, asset)?;
        match kind {
            Install::AppImage(path) => replace_appimage(&part, path),
            Install::Package(dir) => replace_package(&part, dir),
        }
    });
    let _ = std::fs::remove_file(&part);
    result
}

fn replace_appimage(part: &Path, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).map(|meta| meta.permissions().mode()).unwrap_or(0o755) | 0o111;
    std::fs::set_permissions(part, std::fs::Permissions::from_mode(mode)).map_err(|error| error.to_string())?;
    std::fs::rename(part, path).map_err(|error| format!("Could not replace Mimir: {error}"))
}

fn replace_package(part: &Path, dir: &Path) -> Result<(), String> {
    let place = dir.parent().ok_or("Mimir's folder was not found.")?;
    let unpack = place.join(format!(".mimir-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&unpack);
    std::fs::create_dir_all(&unpack).map_err(|error| error.to_string())?;
    let status = std::process::Command::new("tar").arg("-xJf").arg(part).arg("-C").arg(&unpack).status().map_err(|error| format!("Could not unpack the update: {error}"))?;
    let unpacked = std::fs::read_dir(&unpack)
        .ok()
        .and_then(|entries| entries.flatten().map(|entry| entry.path()).find(|path| path.join("mimir").is_file() && path.join("VERSION").is_file()));
    let Some(unpacked) = unpacked.filter(|_| status.success()) else {
        let _ = std::fs::remove_dir_all(&unpack);
        return Err("The update could not be unpacked.".into());
    };
    let old = dir.with_extension("old");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(dir, &old).map_err(|error| format!("Could not replace Mimir: {error}"))?;
    if let Err(error) = std::fs::rename(&unpacked, dir) {
        let _ = std::fs::rename(&old, dir);
        let _ = std::fs::remove_dir_all(&unpack);
        return Err(format!("Could not replace Mimir: {error}"));
    }
    let _ = std::fs::remove_dir_all(&unpack);
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

pub fn install(release: Release, wake: Arc<dyn Fn() + Send + Sync>) {
    let (Some(kind), Some(asset)) = (install_kind(), release.asset.clone()) else {
        set_progress(Progress::Failed("This copy of Mimir cannot update itself. Use the download page instead.".into()));
        wake();
        return;
    };
    if matches!(progress(), Progress::Downloading { .. } | Progress::Installing) {
        return;
    }
    set_progress(Progress::Downloading { done: 0, total: asset.size });
    let _ = std::thread::Builder::new().name("mimir-update-install".into()).spawn(move || {
        let ticker_wake = wake.clone();
        let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let ticking = running.clone();
        let _ = std::thread::Builder::new().name("mimir-update-tick".into()).spawn(move || {
            while ticking.load(std::sync::atomic::Ordering::SeqCst) {
                ticker_wake();
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        let outcome = apply(&kind, &asset);
        running.store(false, std::sync::atomic::Ordering::SeqCst);
        set_progress(match outcome {
            Ok(()) => Progress::Ready(release.version.clone()),
            Err(error) => Progress::Failed(error),
        });
        wake();
    });
}

pub fn restart() -> Result<(), String> {
    let exe = match install_kind() {
        Some(Install::AppImage(path)) => path,
        Some(Install::Package(dir)) => dir.join("mimir"),
        None => std::env::current_exe().map_err(|error| error.to_string())?,
    };
    #[cfg(target_os = "linux")]
    if crate::profiles::active() {
        return crate::profiles::request_restart(&exe);
    }
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new(exe);
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            for fd in 3..4096 {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
                    libc::close(fd);
                }
            }
            Ok(())
        });
    }
    command
        .env("MIMIR_AFTER_PID", std::process::id().to_string())
        .env("MIMIR_RESTORE", "1")
        .env_remove("APPDIR")
        .env_remove("APPIMAGE")
        .env_remove("ARGV0")
        .env_remove("OWD")
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start the new version: {error}"))
}

pub fn integrate_appimage() {
    let Some(Install::AppImage(path)) = install_kind() else {
        return;
    };
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let Some(data) = data else {
        return;
    };
    let desktop = data.join("applications").join("mimir.desktop");
    let exec = format!("Exec=\"{}\" %U", path.display());
    if let Ok(existing) = std::fs::read_to_string(&desktop) {
        if existing.contains(&exec) || !existing.contains(".AppImage") {
            return;
        }
    }
    let icons: [(u32, &[u8]); 5] = [
        (256, include_bytes!("../assets/icons/mimir-256.png")),
        (128, include_bytes!("../assets/icons/mimir-128.png")),
        (64, include_bytes!("../assets/icons/mimir-64.png")),
        (48, include_bytes!("../assets/icons/mimir-48.png")),
        (32, include_bytes!("../assets/icons/mimir-32.png")),
    ];
    for (size, bytes) in icons {
        let dir = data.join(format!("icons/hicolor/{size}x{size}/apps"));
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(dir.join("mimir.png"), bytes);
        }
    }
    let entry = include_str!("../assets/linux/mimir.desktop").replace("Exec=mimir %U", &exec);
    if std::fs::create_dir_all(desktop.parent().unwrap_or(&data)).is_ok() {
        let _ = std::fs::write(&desktop, entry);
    }
    let _ = std::fs::File::open(data.join("icons/hicolor")).and_then(|dir| dir.set_modified(std::time::SystemTime::now()));
    for tool in ["kbuildsycoca6", "kbuildsycoca5"] {
        let spawned = std::process::Command::new(tool).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        if let Ok(mut child) = spawned {
            std::thread::spawn(move || child.wait());
            break;
        }
    }
}

pub fn wait_for_previous() {
    let Some(pid) = std::env::var("MIMIR_AFTER_PID").ok().and_then(|pid| pid.parse::<u32>().ok()) else {
        return;
    };
    let started = Instant::now();
    while Path::new(&format!("/proc/{pid}")).exists() && started.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Available(Release),
    Current,
    Failed(String),
}

struct Shared {
    outcome: Option<(Outcome, bool)>,
    checking: bool,
    last: Option<Instant>,
}

static STATE: Mutex<Shared> = Mutex::new(Shared { outcome: None, checking: false, last: None });

fn url() -> String {
    std::env::var("MIMIR_UPDATE_URL").ok().filter(|url| !url.trim().is_empty()).unwrap_or_else(|| DEFAULT_URL.to_string())
}

fn parse_version(text: &str) -> Vec<u64> {
    text.trim().trim_start_matches('v').split(['.', '-', '+']).map_while(|part| part.parse::<u64>().ok()).collect()
}

pub fn newer(candidate: &str, current: &str) -> bool {
    let a = parse_version(candidate);
    let b = parse_version(current);
    for index in 0..a.len().max(b.len()) {
        let x = a.get(index).copied().unwrap_or(0);
        let y = b.get(index).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn fetch() -> Result<Outcome, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(format!("Mimir/{} ({})", env!("CARGO_PKG_VERSION"), platform()))
        .build()
        .into();
    let mut response = agent.get(&url()).call().map_err(|error| format!("Could not reach the update server: {error}"))?;
    let text = response.body_mut().with_config().limit(256 * 1024).read_to_string().map_err(|error| error.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| format!("The update information could not be read: {error}"))?;
    let version = value.get("version").and_then(|version| version.as_str()).ok_or("The update information has no version")?.to_string();
    if !newer(&version, env!("CARGO_PKG_VERSION")) {
        return Ok(Outcome::Current);
    }
    let notes = match value.get("notes") {
        Some(serde_json::Value::Array(items)) => items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect(),
        Some(serde_json::Value::String(text)) => text.lines().map(str::to_string).filter(|line| !line.trim().is_empty()).collect(),
        _ => Vec::new(),
    };
    let page = value
        .get("downloads")
        .and_then(|downloads| downloads.get(platform()))
        .and_then(|entry| entry.get("page").or_else(|| entry.get("url")))
        .or_else(|| value.get("page"))
        .and_then(|page| page.as_str())
        .unwrap_or("https://mimir.syluxium.com/download/")
        .to_string();
    let date = value.get("date").and_then(|date| date.as_str()).unwrap_or("").to_string();
    let format = match install_kind() {
        Some(Install::AppImage(_)) => Some("appimage"),
        Some(Install::Package(_)) => Some("package"),
        None => None,
    };
    let asset = format.and_then(|format| value.get("downloads")?.get(platform())?.get(format)).and_then(|entry| {
        Some(Asset {
            url: entry.get("url")?.as_str()?.to_string(),
            sha256: entry.get("sha256")?.as_str()?.to_string(),
            signature: entry.get("signature")?.as_str()?.to_string(),
            size: entry.get("size").and_then(|size| size.as_u64()).unwrap_or(0),
        })
    });
    Ok(Outcome::Available(Release { version, date, notes, page, asset }))
}

pub fn check(manual: bool, wake: Arc<dyn Fn() + Send + Sync>) {
    {
        let mut state = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.checking {
            return;
        }
        state.checking = true;
        state.last = Some(Instant::now());
    }
    let _ = std::thread::Builder::new().name("mimir-update".into()).spawn(move || {
        let outcome = fetch().unwrap_or_else(Outcome::Failed);
        let mut state = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.checking = false;
        state.outcome = Some((outcome, manual));
        drop(state);
        wake();
    });
}

pub fn due(every: Duration, first_delay: Duration, started: Instant) -> bool {
    let state = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.checking {
        return false;
    }
    match state.last {
        Some(last) => last.elapsed() >= every,
        None => started.elapsed() >= first_delay,
    }
}

pub fn take() -> Option<(Outcome, bool)> {
    STATE.lock().ok().and_then(|mut state| state.outcome.take())
}
