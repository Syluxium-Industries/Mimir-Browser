// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine;
use serde_json::{Value, json};

const MAGIC: &[u8] = b"MIMIRVAULT1";
const UNLOCK_SECONDS: u64 = 300;

#[derive(Clone)]
pub struct Login {
    pub id: u64,
    pub url: String,
    pub username: String,
    pub password: String,
    pub note: String,
    pub updated: u64,
}

#[derive(Clone)]
pub struct Summary {
    pub id: u64,
    pub url: String,
    pub username: String,
    pub note: String,
}

struct Vault {
    key: Option<[u8; 32]>,
    logins: Vec<Login>,
    next: u64,
}

static VAULT: Mutex<Option<Vault>> = Mutex::new(None);
static UNLOCKED_UNTIL: AtomicU64 = AtomicU64::new(0);
static ASKING: AtomicBool = AtomicBool::new(false);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

fn vault_path() -> Option<PathBuf> {
    crate::bookmarks::data_dir().map(|dir| dir.join("passwords.vault"))
}

fn key_name() -> Option<String> {
    let dir = crate::bookmarks::data_dir()?;
    Some(format!("password-vault-key {}", dir.display()))
}

fn load_key(create: bool) -> Result<[u8; 32], String> {
    #[cfg(target_os = "linux")]
    if crate::profiles::active() {
        return crate::profiles::vault_key().ok_or_else(|| "The profile's key for saved passwords is missing.".to_string());
    }
    let name = key_name().ok_or("No folder for Mimir's data was found.")?;
    if std::env::var_os("MIMIR_TEST").is_some() && std::env::var_os("MIMIR_NO_KEYRING").is_some() {
        let path = crate::bookmarks::data_dir().ok_or("No folder for Mimir's data was found.")?.join("passwords.testkey");
        if let Ok(bytes) = std::fs::read(&path) {
            return bytes.try_into().map_err(|_| "The test key is damaged.".to_string());
        }
        let bytes: [u8; 32] = Aes256Gcm::generate_key(OsRng).into();
        std::fs::write(&path, bytes).map_err(|error| error.to_string())?;
        return Ok(bytes);
    }
    if let Some(text) = crate::secrets::load(&name) {
        let bytes = base64::engine::general_purpose::STANDARD.decode(text.trim()).map_err(|_| "The password vault's key in the system keyring is damaged.".to_string())?;
        return bytes.try_into().map_err(|_| "The password vault's key in the system keyring is damaged.".to_string());
    }
    if !create {
        return Err("The password vault's key is missing from the system keyring, so the saved passwords can't be opened.".into());
    }
    let key = Aes256Gcm::generate_key(OsRng);
    let bytes: [u8; 32] = key.into();
    crate::secrets::save(&name, &base64::engine::general_purpose::STANDARD.encode(bytes))?;
    Ok(bytes)
}

fn encrypt(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let sealed = cipher.encrypt(&nonce, plain).map_err(|_| "The passwords could not be encrypted.".to_string())?;
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

fn decrypt(key: &[u8; 32], data: &[u8]) -> Result<Vec<u8>, String> {
    let body = data.strip_prefix(MAGIC).ok_or("The password vault file is not one Mimir can read.")?;
    if body.len() < 12 {
        return Err("The password vault file is damaged.".into());
    }
    let (nonce, sealed) = body.split_at(12);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    cipher.decrypt(Nonce::from_slice(nonce), sealed).map_err(|_| "The password vault could not be decrypted with the key in the system keyring.".to_string())
}

#[cfg(target_os = "linux")]
pub fn legacy_key(dir: &std::path::Path) -> Option<[u8; 32]> {
    if std::env::var_os("MIMIR_TEST").is_some() && std::env::var_os("MIMIR_NO_KEYRING").is_some() {
        if let Ok(bytes) = std::fs::read(dir.join("passwords.testkey")) {
            return bytes.try_into().ok();
        }
    }
    let text = crate::secrets::load(&format!("password-vault-key {}", dir.display()))?;
    base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()?.try_into().ok()
}

#[cfg(target_os = "linux")]
pub fn rekey(data: &[u8], old: &[u8; 32], new: &[u8; 32]) -> Result<Vec<u8>, String> {
    let plain = zeroize::Zeroizing::new(decrypt(old, data)?);
    encrypt(new, &plain)
}

fn to_json(logins: &[Login]) -> Vec<u8> {
    let list: Vec<Value> = logins
        .iter()
        .map(|login| json!({ "id": login.id, "url": login.url, "username": login.username, "password": login.password, "note": login.note, "updated": login.updated }))
        .collect();
    json!({ "logins": list }).to_string().into_bytes()
}

fn from_json(bytes: &[u8]) -> Vec<Login> {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    value
        .get("logins")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|item| {
                    let text = |name: &str| item.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
                    Login {
                        id: item.get("id").and_then(Value::as_u64).unwrap_or(0),
                        url: text("url"),
                        username: text("username"),
                        password: text("password"),
                        note: text("note"),
                        updated: item.get("updated").and_then(Value::as_u64).unwrap_or(0),
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn with_vault<T>(work: impl FnOnce(&mut Vault) -> Result<T, String>) -> Result<T, String> {
    let mut slot = VAULT.lock().unwrap();
    if slot.is_none() {
        let path = vault_path().ok_or("No folder for Mimir's data was found.")?;
        let vault = match std::fs::read(&path) {
            Ok(data) => {
                let key = load_key(false)?;
                let logins = from_json(&decrypt(&key, &data)?);
                let next = logins.iter().map(|login| login.id).max().unwrap_or(0) + 1;
                Vault { key: Some(key), logins, next }
            },
            Err(_) => Vault { key: None, logins: Vec::new(), next: 1 },
        };
        *slot = Some(vault);
    }
    work(slot.as_mut().expect("vault was just opened"))
}

fn save(vault: &mut Vault) -> Result<(), String> {
    if vault.key.is_none() {
        vault.key = Some(load_key(true)?);
    }
    let key = vault.key.expect("key was just set");
    let path = vault_path().ok_or("No folder for Mimir's data was found.")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let data = encrypt(&key, &to_json(&vault.logins))?;
    let temp = path.with_extension("vault.tmp");
    std::fs::write(&temp, data).map_err(|error| format!("The passwords could not be saved: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temp, &path).map_err(|error| format!("The passwords could not be saved: {error}"))
}

pub fn list() -> Result<Vec<Summary>, String> {
    with_vault(|vault| {
        let mut list: Vec<Summary> = vault
            .logins
            .iter()
            .map(|login| Summary { id: login.id, url: login.url.clone(), username: login.username.clone(), note: login.note.clone() })
            .collect();
        list.sort_by(|a, b| display_site(&a.url).cmp(&display_site(&b.url)).then(a.username.cmp(&b.username)));
        Ok(list)
    })
}

pub fn display_site(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|url| url.host_str().map(|host| host.trim_start_matches("www.").to_string())).unwrap_or_else(|| url.to_string())
}

fn normalize(url: &str) -> String {
    let trimmed = url.trim();
    let with_scheme = if trimmed.contains("://") { trimmed.to_string() } else { format!("https://{trimmed}") };
    match url::Url::parse(&with_scheme) {
        Ok(url) => url.origin().ascii_serialization(),
        Err(_) => trimmed.to_string(),
    }
}

pub fn add(url: &str, username: &str, password: &str, note: &str) -> Result<u64, String> {
    with_vault(|vault| {
        let id = vault.next;
        vault.next += 1;
        vault.logins.push(Login { id, url: normalize(url), username: username.trim().to_string(), password: password.to_string(), note: note.to_string(), updated: now() });
        save(vault)?;
        Ok(id)
    })
}

pub fn update(id: u64, url: &str, username: &str, password: Option<&str>, note: &str) -> Result<(), String> {
    with_vault(|vault| {
        let login = vault.logins.iter_mut().find(|login| login.id == id).ok_or("That password is no longer saved.")?;
        login.url = normalize(url);
        login.username = username.trim().to_string();
        if let Some(password) = password {
            login.password = password.to_string();
        }
        login.note = note.to_string();
        login.updated = now();
        save(vault)
    })
}

pub fn remove(id: u64) -> Result<(), String> {
    with_vault(|vault| {
        vault.logins.retain(|login| login.id != id);
        save(vault)
    })
}

pub struct ImportResult {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
}

pub fn import(items: Vec<(String, String, String)>) -> Result<ImportResult, String> {
    with_vault(|vault| {
        let mut result = ImportResult { added: 0, updated: 0, unchanged: 0 };
        for (url, username, password) in items {
            if password.is_empty() {
                continue;
            }
            let origin = normalize(&url);
            match vault.logins.iter_mut().find(|login| login.url == origin && login.username == username) {
                Some(login) if login.password == password => result.unchanged += 1,
                Some(login) => {
                    login.password = password;
                    login.updated = now();
                    result.updated += 1;
                },
                None => {
                    let id = vault.next;
                    vault.next += 1;
                    vault.logins.push(Login { id, url: origin, username, password, note: String::new(), updated: now() });
                    result.added += 1;
                },
            }
        }
        if result.added + result.updated > 0 {
            save(vault)?;
        }
        Ok(result)
    })
}

static FILL_SESSION: AtomicBool = AtomicBool::new(false);

fn same_site(saved: &str, origin: &str) -> bool {
    if saved == origin {
        return true;
    }
    let strip = |text: &str| text.replacen("://www.", "://", 1);
    strip(saved) == strip(origin)
}

pub fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    Some(parsed.origin().ascii_serialization())
}

pub fn logins_for(origin: &str) -> Vec<(u64, String)> {
    if !vault_exists() {
        return Vec::new();
    }
    with_vault(|vault| Ok(vault.logins.iter().filter(|login| same_site(&login.url, origin)).map(|login| (login.id, login.username.clone())).collect())).unwrap_or_default()
}

fn vault_exists() -> bool {
    VAULT.lock().unwrap().is_some() || vault_path().is_some_and(|path| path.exists())
}

pub fn secret_for(id: u64, origin: &str) -> Option<(String, String)> {
    with_vault(|vault| Ok(vault.logins.iter().find(|login| login.id == id && same_site(&login.url, origin)).map(|login| (login.username.clone(), login.password.clone())))).ok().flatten()
}

pub enum Known {
    Same,
    Changed(u64),
    New,
}

pub fn compare(origin: &str, username: &str, password: &str) -> Known {
    if !vault_exists() {
        return Known::New;
    }
    with_vault(|vault| {
        let matches: Vec<&Login> = vault.logins.iter().filter(|login| same_site(&login.url, origin)).collect();
        if matches.iter().any(|login| login.password == password && (login.username == username || username.is_empty())) {
            return Ok(Known::Same);
        }
        if let Some(login) = matches.iter().find(|login| login.username == username && !username.is_empty()) {
            return Ok(Known::Changed(login.id));
        }
        if username.is_empty() && matches.len() == 1 {
            return Ok(Known::Changed(matches[0].id));
        }
        Ok(Known::New)
    })
    .unwrap_or(Known::New)
}

static CHANGES: AtomicU64 = AtomicU64::new(0);

pub fn changes() -> u64 {
    CHANGES.load(Ordering::SeqCst)
}

pub fn test_unlock_fill() {
    FILL_SESSION.store(true, Ordering::SeqCst);
}

pub fn store_from_page(origin: &str, username: &str, password: &str, existing: Option<u64>) -> Result<(), String> {
    match existing {
        Some(id) => with_vault(|vault| {
            let login = vault.logins.iter_mut().find(|login| login.id == id).ok_or("That password is no longer saved.")?;
            login.password = password.to_string();
            login.updated = now();
            save(vault)
        }),
        None => add(origin, username, password, "").map(|_| ()),
    }
    .inspect(|_| {
        CHANGES.fetch_add(1, Ordering::SeqCst);
    })
}

fn never_path() -> Option<PathBuf> {
    crate::bookmarks::data_dir().map(|dir| dir.join("never-save-passwords.txt"))
}

pub fn never_save(origin: &str) -> bool {
    never_path().and_then(|path| std::fs::read_to_string(path).ok()).is_some_and(|text| text.lines().any(|line| same_site(line.trim(), origin)))
}

pub fn add_never(origin: &str) {
    if let Some(path) = never_path() {
        let mut text = std::fs::read_to_string(&path).unwrap_or_default();
        text.push_str(origin);
        text.push('\n');
        let _ = std::fs::write(path, text);
    }
}

pub fn never_list() -> Vec<String> {
    never_path().and_then(|path| std::fs::read_to_string(path).ok()).map(|text| text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

pub fn remove_never(origin: &str) {
    if let Some(path) = never_path() {
        let text: String = never_list().into_iter().filter(|line| line != origin).map(|line| format!("{line}\n")).collect();
        let _ = std::fs::write(path, text);
    }
}

pub fn fill_ready() -> bool {
    FILL_SESSION.load(Ordering::SeqCst) || unlocked()
}

pub fn unlock_for_filling(done: impl FnOnce(bool) + Send + 'static) {
    if fill_ready() {
        done(true);
        return;
    }
    ask_system_password(move |result| {
        if result.is_ok() {
            FILL_SESSION.store(true, Ordering::SeqCst);
        }
        done(result.is_ok());
    });
}

pub fn unlocked() -> bool {
    now() < UNLOCKED_UNTIL.load(Ordering::SeqCst)
}

pub fn lock() {
    UNLOCKED_UNTIL.store(0, Ordering::SeqCst);
}

pub fn asking() -> bool {
    ASKING.load(Ordering::SeqCst)
}

pub fn password(id: u64) -> Option<String> {
    if !unlocked() {
        return None;
    }
    with_vault(|vault| Ok(vault.logins.iter().find(|login| login.id == id).map(|login| login.password.clone()))).ok().flatten()
}

pub fn ask_system_password(done: impl FnOnce(Result<(), String>) + Send + 'static) {
    if unlocked() {
        done(Ok(()));
        return;
    }
    if ASKING.swap(true, Ordering::SeqCst) {
        std::thread::spawn(move || {
            while ASKING.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
            }
            done(if unlocked() { Ok(()) } else { Err("Your system password was not confirmed.".into()) });
        });
        return;
    }
    std::thread::spawn(move || {
        let result = system_check();
        if result.is_ok() {
            UNLOCKED_UNTIL.store(now() + UNLOCK_SECONDS, Ordering::SeqCst);
        }
        ASKING.store(false, Ordering::SeqCst);
        done(result);
    });
}

#[cfg(target_os = "linux")]
fn system_check() -> Result<(), String> {
    let program = ["/usr/bin/true", "/bin/true"].into_iter().find(|path| std::path::Path::new(path).exists()).unwrap_or("true");
    let status = std::process::Command::new("pkexec")
        .arg(program)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|_| "Mimir could not ask for your system password: pkexec (polkit) is not installed.".to_string())?;
    match status.code() {
        Some(0) => Ok(()),
        Some(126) => Err("The password was not entered, so the saved password stays hidden.".into()),
        Some(127) => Err("Your system password was not accepted, so the saved password stays hidden.".into()),
        _ => Err("Your system password was not confirmed, so the saved password stays hidden.".into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn system_check() -> Result<(), String> {
    Err("Asking for the system password is not available on this system yet.".into())
}

pub fn unlock_left() -> Duration {
    Duration::from_secs(UNLOCKED_UNTIL.load(Ordering::SeqCst).saturating_sub(now()))
}
