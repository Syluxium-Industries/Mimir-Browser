// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use aes_gcm_11::aead::{Aead, Payload};
use base64::Engine as _;
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockModeDecrypt, KeyIvInit};
use hmac::{KeyInit, Mac};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use sha1_11::Digest as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Firefox,
    Chromium,
}

#[derive(Clone, Debug)]
pub struct FoundProfile {
    pub browser: String,
    pub profile: String,
    pub path: PathBuf,
    pub family: Family,
    pub has_bookmarks: bool,
    pub has_passwords: bool,
}

#[derive(Clone, Debug)]
pub struct ImportedBookmark {
    pub title: String,
    pub url: url::Url,
    pub folder: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImportedLogin {
    pub url: String,
    pub username: String,
    pub password: String,
}

pub fn find_profiles() -> Vec<FoundProfile> {
    let Some(home) = home() else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (browser, root) in firefox_roots(&home) {
        for profile in firefox_profiles(browser, &root) {
            if seen.insert(canonical(&profile.path)) {
                out.push(profile);
            }
        }
    }
    for (browser, root) in chromium_roots(&home) {
        for profile in chromium_profiles(browser, &root) {
            if seen.insert(canonical(&profile.path)) {
                out.push(profile);
            }
        }
    }
    out
}

pub fn bookmarks(profile: &FoundProfile) -> Result<Vec<ImportedBookmark>, String> {
    match profile.family {
        Family::Firefox => firefox_bookmarks(profile),
        Family::Chromium => chromium_bookmarks(profile),
    }
}

pub fn logins(profile: &FoundProfile) -> Result<Vec<ImportedLogin>, String> {
    logins_with_failures(profile).map(|(logins, _)| logins)
}

pub fn logins_with_failures(profile: &FoundProfile) -> Result<(Vec<ImportedLogin>, usize), String> {
    match profile.family {
        Family::Firefox => firefox_logins(profile),
        Family::Chromium => chromium_logins(profile),
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn config_home(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn base_name(browser: &str) -> &str {
    browser.trim_end_matches(" (Flatpak)").trim_end_matches(" (Snap)")
}

fn firefox_roots(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let config = config_home(home);
    let flatpak = |id: &str, rest: &str| home.join(".var/app").join(id).join(rest);
    vec![
        ("Firefox", home.join(".mozilla/firefox")),
        ("Firefox", config.join("mozilla/firefox")),
        ("Firefox (Flatpak)", flatpak("org.mozilla.firefox", ".mozilla/firefox")),
        ("Firefox (Flatpak)", flatpak("org.mozilla.firefox", "config/mozilla/firefox")),
        ("Firefox (Snap)", home.join("snap/firefox/common/.mozilla/firefox")),
        ("LibreWolf", home.join(".librewolf")),
        ("LibreWolf (Flatpak)", flatpak("io.gitlab.librewolf-community", ".librewolf")),
        ("Waterfox", home.join(".waterfox")),
        ("Waterfox (Flatpak)", flatpak("net.waterfox.waterfox", ".waterfox")),
    ]
}

fn chromium_roots(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let config = config_home(home);
    let flatpak = |id: &str, rest: &str| home.join(".var/app").join(id).join("config").join(rest);
    vec![
        ("Google Chrome", config.join("google-chrome")),
        ("Google Chrome (Flatpak)", flatpak("com.google.Chrome", "google-chrome")),
        ("Google Chrome Beta", config.join("google-chrome-beta")),
        ("Google Chrome Dev", config.join("google-chrome-unstable")),
        ("Google Chrome Dev (Flatpak)", flatpak("com.google.ChromeDev", "google-chrome-unstable")),
        ("Chromium", config.join("chromium")),
        ("Chromium (Flatpak)", flatpak("org.chromium.Chromium", "chromium")),
        ("Chromium (Snap)", home.join("snap/chromium/common/chromium")),
        ("Ungoogled Chromium (Flatpak)", flatpak("io.github.ungoogled_software.ungoogled_chromium", "chromium")),
        ("Brave", config.join("BraveSoftware/Brave-Browser")),
        ("Brave (Flatpak)", flatpak("com.brave.Browser", "BraveSoftware/Brave-Browser")),
        ("Brave (Snap)", home.join("snap/brave/current/.config/BraveSoftware/Brave-Browser")),
        ("Opera", config.join("opera")),
        ("Opera (Flatpak)", flatpak("com.opera.Opera", "opera")),
        ("Vivaldi", config.join("vivaldi")),
        ("Vivaldi (Flatpak)", flatpak("com.vivaldi.Vivaldi", "vivaldi")),
        ("Microsoft Edge", config.join("microsoft-edge")),
        ("Microsoft Edge (Flatpak)", flatpak("com.microsoft.Edge", "microsoft-edge")),
    ]
}

fn parse_ini(text: &str) -> Vec<(String, HashMap<String, String>)> {
    let mut sections: Vec<(String, HashMap<String, String>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            sections.push((name.trim().to_string(), HashMap::new()));
        } else if let Some((key, value)) = line.split_once('=') {
            if let Some((_, values)) = sections.last_mut() {
                values.insert(key.trim().to_string(), value.trim().to_string());
            }
        }
    }
    sections
}

fn firefox_profile_from(browser: &str, name: String, path: PathBuf) -> Option<FoundProfile> {
    if !path.is_dir() {
        return None;
    }
    let has_bookmarks = path.join("places.sqlite").is_file();
    let has_passwords = path.join("key4.db").is_file()
        && (path.join("logins.json").is_file() || path.join("logins.db").is_file());
    if !has_bookmarks && !has_passwords {
        return None;
    }
    Some(FoundProfile {
        browser: browser.to_string(),
        profile: name,
        path,
        family: Family::Firefox,
        has_bookmarks,
        has_passwords,
    })
}

fn firefox_profiles(browser: &str, root: &Path) -> Vec<FoundProfile> {
    let mut out = Vec::new();
    if let Ok(text) = fs::read_to_string(root.join("profiles.ini")) {
        for (section, values) in parse_ini(&text) {
            if !section.starts_with("Profile") {
                continue;
            }
            let Some(relative) = values.get("Path") else {
                continue;
            };
            let path = if values.get("IsRelative").map(String::as_str) == Some("0") {
                PathBuf::from(relative)
            } else {
                root.join(relative)
            };
            let name = values
                .get("Name")
                .filter(|name| !name.is_empty())
                .cloned()
                .unwrap_or_else(|| relative.clone());
            out.extend(firefox_profile_from(browser, name, path));
        }
        return out;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
    dirs.sort();
    for path in dirs {
        let file_name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let name = file_name.split_once('.').map(|(_, rest)| rest.to_string()).unwrap_or(file_name);
        out.extend(firefox_profile_from(browser, name, path));
    }
    out
}

fn chromium_profiles(browser: &str, root: &Path) -> Vec<FoundProfile> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut names: HashMap<String, String> = HashMap::new();
    if let Ok(text) = fs::read_to_string(root.join("Local State")) {
        if let Ok(state) = serde_json::from_str::<Value>(&text) {
            if let Some(cache) = state.pointer("/profile/info_cache").and_then(Value::as_object) {
                for (dir, info) in cache {
                    let name = info.get("name").and_then(Value::as_str).unwrap_or("").trim();
                    names.insert(dir.clone(), name.to_string());
                }
            }
        }
    }
    let mut dirs: Vec<String> = names.keys().cloned().collect();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if (name == "Default" || name.starts_with("Profile ")) && !dirs.contains(&name) {
                dirs.push(name);
            }
        }
    }
    dirs.sort_by_key(|dir| {
        let number = dir.strip_prefix("Profile ").and_then(|rest| rest.parse::<u64>().ok());
        (dir != "Default", number.unwrap_or(u64::MAX), dir.clone())
    });
    let mut out = Vec::new();
    for dir in dirs {
        let path = root.join(&dir);
        if !path.is_dir() {
            continue;
        }
        let has_bookmarks = path.join("Bookmarks").is_file();
        let has_passwords = path.join("Login Data").is_file() || path.join("Login Data For Account").is_file();
        if !has_bookmarks && !has_passwords {
            continue;
        }
        let profile = names.get(&dir).filter(|name| !name.is_empty()).cloned().unwrap_or_else(|| dir.clone());
        out.push(FoundProfile {
            browser: browser.to_string(),
            profile,
            path,
            family: Family::Chromium,
            has_bookmarks,
            has_passwords,
        });
    }
    out
}

fn temp_dir() -> Result<tempfile::TempDir, String> {
    tempfile::Builder::new()
        .prefix("mimir-import-")
        .tempdir()
        .map_err(|_| "Mimir couldn't create a temporary folder to copy the browser's data into.".to_string())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn copy_sqlite(source: &Path, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let target = dir.join(name);
    fs::copy(source, &target).map_err(|_| "Mimir couldn't copy the browser's data. Close the browser and try again.".to_string())?;
    let wal = with_suffix(source, "-wal");
    if wal.is_file() {
        let _ = fs::copy(&wal, with_suffix(&target, "-wal"));
    }
    Ok(target)
}

fn open_copy(path: &Path) -> Result<Connection, String> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|_| "Mimir couldn't open the browser's data.".to_string())
}

fn push_bookmark(title: &str, address: &str, folder: Vec<String>, out: &mut Vec<ImportedBookmark>) {
    let Ok(url) = url::Url::parse(address.trim()) else {
        return;
    };
    if matches!(url.scheme(), "place" | "javascript") {
        return;
    }
    let title = title.trim();
    let title = if title.is_empty() { url.as_str().to_string() } else { title.to_string() };
    out.push(ImportedBookmark { title, url, folder });
}

fn chromium_bookmarks(profile: &FoundProfile) -> Result<Vec<ImportedBookmark>, String> {
    let text = fs::read_to_string(profile.path.join("Bookmarks"))
        .map_err(|_| format!("{} has no bookmarks in this profile.", profile.browser))?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|_| format!("Mimir couldn't read the bookmarks file of {}.", profile.browser))?;
    let roots = json
        .get("roots")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("Mimir couldn't read the bookmarks file of {}.", profile.browser))?;
    let order = ["bookmark_bar", "other", "synced"];
    let mut keys: Vec<&String> = roots.keys().collect();
    keys.sort_by_key(|key| order.iter().position(|known| known == key).unwrap_or(order.len()));
    let mut out = Vec::new();
    for key in keys {
        let node = &roots[key];
        if !node.is_object() {
            continue;
        }
        let name = node.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let label = if !name.is_empty() {
            name.to_string()
        } else {
            match key.as_str() {
                "bookmark_bar" => "Bookmarks bar".to_string(),
                "other" => "Other bookmarks".to_string(),
                "synced" => "Mobile bookmarks".to_string(),
                other => other.to_string(),
            }
        };
        let mut folder = vec![label];
        walk_chromium(node, &mut folder, &mut out, 0);
    }
    Ok(out)
}

fn walk_chromium(node: &Value, folder: &mut Vec<String>, out: &mut Vec<ImportedBookmark>, depth: usize) {
    if depth > 64 {
        return;
    }
    let Some(children) = node.get("children").and_then(Value::as_array) else {
        return;
    };
    for child in children {
        let name = child.get("name").and_then(Value::as_str).unwrap_or("");
        match child.get("type").and_then(Value::as_str) {
            Some("url") => {
                let address = child.get("url").and_then(Value::as_str).unwrap_or("");
                push_bookmark(name, address, folder.clone(), out);
            }
            Some("folder") => {
                folder.push(name.trim().to_string());
                walk_chromium(child, folder, out, depth + 1);
                folder.pop();
            }
            _ => {}
        }
    }
}

fn firefox_root_label(guid: &str) -> Option<&'static str> {
    match guid {
        "menu________" => Some("Bookmarks Menu"),
        "toolbar_____" => Some("Bookmarks Toolbar"),
        "unfiled_____" => Some("Other Bookmarks"),
        "mobile______" => Some("Mobile Bookmarks"),
        _ => None,
    }
}

fn firefox_bookmarks(profile: &FoundProfile) -> Result<Vec<ImportedBookmark>, String> {
    let places = profile.path.join("places.sqlite");
    if !places.is_file() {
        return Err(format!("{} has no bookmarks in this profile.", profile.browser));
    }
    let dir = temp_dir()?;
    let copy = copy_sqlite(&places, dir.path(), "places.sqlite")?;
    let unreadable = || format!("Mimir couldn't read the bookmarks of {}.", profile.browser);
    let conn = open_copy(&copy)?;
    let mut folders: HashMap<i64, (i64, String, String)> = HashMap::new();
    let mut marks: Vec<(i64, String, String)> = Vec::new();
    {
        let mut statement = conn
            .prepare(
                "SELECT b.id, b.type, b.parent, IFNULL(b.title, ''), IFNULL(b.guid, ''), p.url, IFNULL(p.title, '') \
                 FROM moz_bookmarks b LEFT JOIN moz_places p ON b.fk = p.id ORDER BY b.parent, b.position",
            )
            .map_err(|_| unreadable())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })
            .map_err(|_| unreadable())?;
        for row in rows {
            let (id, kind, parent, title, guid, address, page_title) = row.map_err(|_| unreadable())?;
            match (kind, address) {
                (2, _) => {
                    folders.insert(id, (parent, title, guid));
                }
                (1, Some(address)) => {
                    let title = if title.trim().is_empty() { page_title } else { title };
                    marks.push((parent, title, address));
                }
                _ => {}
            }
        }
    }
    drop(conn);
    let mut out = Vec::new();
    for (parent, title, address) in marks {
        let mut names = Vec::new();
        let mut current = parent;
        let mut tagged = false;
        for _ in 0..64 {
            let Some((up, folder_title, guid)) = folders.get(&current) else {
                break;
            };
            if guid == "tags________" {
                tagged = true;
                break;
            }
            if guid == "root________" || *up == 0 {
                break;
            }
            names.push(firefox_root_label(guid).map(str::to_string).unwrap_or_else(|| folder_title.clone()));
            current = *up;
        }
        if tagged {
            continue;
        }
        names.reverse();
        push_bookmark(&title, &address, names, &mut out);
    }
    Ok(out)
}

struct Der<'a> {
    data: &'a [u8],
}

impl<'a> Der<'a> {
    fn new(data: &'a [u8]) -> Self {
        Der { data }
    }

    fn next(&mut self) -> Option<(u8, &'a [u8])> {
        let data = self.data;
        if data.len() < 2 {
            return None;
        }
        let tag = data[0];
        let mut length = data[1] as usize;
        let mut start = 2;
        if length & 0x80 != 0 {
            let count = length & 0x7f;
            if count == 0 || count > 4 || data.len() < 2 + count {
                return None;
            }
            length = data[2..2 + count].iter().fold(0usize, |total, byte| (total << 8) | *byte as usize);
            start = 2 + count;
        }
        let end = start.checked_add(length)?;
        if data.len() < end {
            return None;
        }
        self.data = &data[end..];
        Some((tag, &data[start..end]))
    }

    fn expect(&mut self, tag: u8) -> Option<&'a [u8]> {
        let (found, content) = self.next()?;
        (found == tag).then_some(content)
    }
}

fn der_int(content: &[u8]) -> Option<u32> {
    let trimmed: &[u8] = match content {
        [0, rest @ ..] if !rest.is_empty() => rest,
        other => other,
    };
    if trimmed.is_empty() || trimmed.len() > 4 {
        return None;
    }
    Some(trimmed.iter().fold(0u32, |total, byte| (total << 8) | *byte as u32))
}

const OID_PBE_SHA1_3DES: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x05, 0x01, 0x03];
const OID_PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
const OID_PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c];
const OID_HMAC_SHA1: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x07];
const OID_HMAC_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x09];
const OID_AES256_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2a];
const OID_DES_EDE3_CBC: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07];

fn unpad(mut data: Vec<u8>, block: usize) -> Option<Vec<u8>> {
    let count = *data.last()? as usize;
    if count == 0 || count > block || count > data.len() {
        return None;
    }
    if !data[data.len() - count..].iter().all(|byte| *byte as usize == count) {
        return None;
    }
    data.truncate(data.len() - count);
    Some(data)
}

fn aes128_cbc(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    let mut buffer = data.to_vec();
    cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv).ok()?.decrypt_padded::<NoPadding>(&mut buffer).ok()?;
    unpad(buffer, 16)
}

fn aes256_cbc(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    let mut buffer = data.to_vec();
    cbc::Decryptor::<aes::Aes256>::new_from_slices(key, iv).ok()?.decrypt_padded::<NoPadding>(&mut buffer).ok()?;
    unpad(buffer, 16)
}

fn tdes_cbc(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() % 8 != 0 {
        return None;
    }
    let mut buffer = data.to_vec();
    cbc::Decryptor::<des::TdesEde3>::new_from_slices(key, iv).ok()?.decrypt_padded::<NoPadding>(&mut buffer).ok()?;
    unpad(buffer, 8)
}

fn sha1(parts: &[&[u8]]) -> Vec<u8> {
    let mut hasher = sha1_11::Sha1::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().to_vec()
}

fn hmac_sha1(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = <hmac::Hmac<sha1_11::Sha1> as KeyInit>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn nss_3des(global_salt: &[u8], password: &[u8], entry_salt: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let hashed = sha1(&[global_salt, password]);
    let mut padded = entry_salt.to_vec();
    if padded.len() < 20 {
        padded.resize(20, 0);
    }
    let combined = sha1(&[&hashed, entry_salt]);
    let first = hmac_sha1(&combined, &[padded.as_slice(), entry_salt].concat());
    let middle = hmac_sha1(&combined, &padded);
    let second = hmac_sha1(&combined, &[middle.as_slice(), entry_salt].concat());
    let key: Vec<u8> = [first, second].concat();
    tdes_cbc(&key[..24], &key[32..40], data)
}

fn pbe_decrypt(data: &[u8], global_salt: &[u8], password: &[u8]) -> Option<Vec<u8>> {
    let mut top = Der::new(data);
    let mut sequence = Der::new(top.expect(0x30)?);
    let mut algorithm = Der::new(sequence.expect(0x30)?);
    let ciphertext = sequence.expect(0x04)?;
    let oid = algorithm.expect(0x06)?;
    if oid == OID_PBE_SHA1_3DES {
        let mut params = Der::new(algorithm.expect(0x30)?);
        let entry_salt = params.expect(0x04)?;
        return nss_3des(global_salt, password, entry_salt, ciphertext);
    }
    if oid != OID_PBES2 {
        return None;
    }
    let mut params = Der::new(algorithm.expect(0x30)?);
    let mut kdf = Der::new(params.expect(0x30)?);
    let mut cipher = Der::new(params.expect(0x30)?);
    if kdf.expect(0x06)? != OID_PBKDF2 {
        return None;
    }
    let mut kdf_params = Der::new(kdf.expect(0x30)?);
    let salt = kdf_params.expect(0x04)?;
    let iterations = der_int(kdf_params.expect(0x02)?)?;
    let mut key_length = 32usize;
    let mut use_sha256 = false;
    while let Some((tag, content)) = kdf_params.next() {
        match tag {
            0x02 => key_length = der_int(content)? as usize,
            0x30 => {
                let prf = Der::new(content).expect(0x06)?;
                if prf == OID_HMAC_SHA256 {
                    use_sha256 = true;
                } else if prf != OID_HMAC_SHA1 {
                    return None;
                }
            }
            _ => {}
        }
    }
    if cipher.expect(0x06)? != OID_AES256_CBC || key_length != 32 {
        return None;
    }
    let iv = cipher.expect(0x04)?;
    let full_iv: Vec<u8> = if iv.len() == 14 { [&[0x04, 0x0e][..], iv].concat() } else { iv.to_vec() };
    if full_iv.len() != 16 {
        return None;
    }
    let hashed = sha1(&[global_salt, password]);
    let mut key = vec![0u8; key_length];
    if use_sha256 {
        pbkdf2::pbkdf2_hmac::<sha2_11::Sha256>(&hashed, salt, iterations, &mut key);
    } else {
        pbkdf2::pbkdf2_hmac::<sha1_11::Sha1>(&hashed, salt, iterations, &mut key);
    }
    aes256_cbc(&key, &full_iv, ciphertext)
}

fn nss_field(data: &[u8], keys: &HashMap<Vec<u8>, Vec<u8>>) -> Option<Vec<u8>> {
    let mut top = Der::new(data);
    let mut sequence = Der::new(top.expect(0x30)?);
    let key_id = sequence.expect(0x04)?;
    let mut algorithm = Der::new(sequence.expect(0x30)?);
    let ciphertext = sequence.expect(0x04)?;
    let oid = algorithm.expect(0x06)?;
    let iv = algorithm.expect(0x04)?;
    let key = keys.get(key_id)?;
    if oid == OID_DES_EDE3_CBC && key.len() >= 24 {
        tdes_cbc(&key[..24], iv, ciphertext)
    } else if oid == OID_AES256_CBC && key.len() >= 32 {
        aes256_cbc(&key[..32], iv, ciphertext)
    } else {
        None
    }
}

fn base64_url(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()
}

fn decrypt_jwe(text: &str, key: &[u8]) -> Option<Vec<u8>> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 5 || key.len() < 32 {
        return None;
    }
    let header: Value = serde_json::from_slice(&base64_url(parts[0])?).ok()?;
    if header.get("alg").and_then(Value::as_str) != Some("dir") || header.get("enc").and_then(Value::as_str) != Some("A256GCM") {
        return None;
    }
    let iv = base64_url(parts[2])?;
    let mut message = base64_url(parts[3])?;
    message.extend(base64_url(parts[4])?);
    let cipher = <aes_gcm_11::Aes256Gcm as KeyInit>::new_from_slice(&key[..32]).ok()?;
    let nonce = aes_gcm_11::aead::Nonce::<aes_gcm_11::Aes256Gcm>::try_from(iv.as_slice()).ok()?;
    cipher.decrypt(&nonce, Payload { msg: &message, aad: parts[0].as_bytes() }).ok()
}

fn json_text(value: &Value, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| value.get(*name).and_then(Value::as_str).map(str::to_string))
}

fn firefox_logins(profile: &FoundProfile) -> Result<(Vec<ImportedLogin>, usize), String> {
    let name = base_name(&profile.browser).to_string();
    let key_db = profile.path.join("key4.db");
    if !key_db.is_file() {
        if profile.path.join("key3.db").is_file() {
            return Err(format!("This {name} profile is too old for Mimir to read its passwords."));
        }
        return Err(format!("{} has no saved passwords in this profile.", profile.browser));
    }
    let unreadable = || format!("Mimir couldn't read the key database of {name}.");
    let dir = temp_dir()?;
    let copy = copy_sqlite(&key_db, dir.path(), "key4.db")?;
    let conn = open_copy(&copy)?;
    let (global_salt, check): (Vec<u8>, Vec<u8>) = conn
        .query_row("SELECT item1, item2 FROM metaData WHERE id = 'password'", [], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| unreadable())?;
    match pbe_decrypt(&check, &global_salt, b"") {
        Some(plain) if plain.starts_with(b"password-check") => {}
        _ => {
            return Err(format!(
                "{name} has a Primary Password set; Mimir can't read its passwords. Remove the Primary Password in {name}'s settings, import, then set it again."
            ));
        }
    }
    let mut keys: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    let mut logins_key: Option<Vec<u8>> = None;
    {
        let labeled = conn.prepare("SELECT a11, a102, a3 FROM nssPrivate");
        let (mut statement, has_label) = match labeled {
            Ok(statement) => (statement, true),
            Err(_) => (conn.prepare("SELECT a11, a102 FROM nssPrivate").map_err(|_| unreadable())?, false),
        };
        let rows = statement
            .query_map([], |row| {
                let label: Option<Vec<u8>> = if has_label { row.get(2)? } else { None };
                Ok((row.get::<_, Option<Vec<u8>>>(0)?, row.get::<_, Option<Vec<u8>>>(1)?, label))
            })
            .map_err(|_| unreadable())?;
        for row in rows.flatten() {
            let (Some(value), id, label) = row else {
                continue;
            };
            let Some(key) = pbe_decrypt(&value, &global_salt, b"") else {
                continue;
            };
            if label.as_deref() == Some(b"as-logins-key".as_slice()) {
                logins_key = Some(key.clone());
            }
            if let Some(id) = id {
                keys.insert(id, key);
            }
        }
    }
    drop(conn);
    let json_path = profile.path.join("logins.json");
    let db_path = profile.path.join("logins.db");
    if db_path.is_file() {
        if let Some(key) = &logins_key {
            match firefox_logins_db(&db_path, dir.path(), key, &name) {
                Ok(result) => return Ok(result),
                Err(error) if !json_path.is_file() => return Err(error),
                Err(_) => {}
            }
        }
    }
    if json_path.is_file() {
        return firefox_logins_json(&json_path, &keys, &name);
    }
    if db_path.is_file() {
        return Err(format!("Mimir couldn't find the key that {name} uses for its saved passwords."));
    }
    Err(format!("{} has no saved passwords in this profile.", profile.browser))
}

fn firefox_logins_db(path: &Path, dir: &Path, key: &[u8], name: &str) -> Result<(Vec<ImportedLogin>, usize), String> {
    let unreadable = || format!("Mimir couldn't read the saved passwords of {name}.");
    let copy = copy_sqlite(path, dir, "logins.db")?;
    let conn = open_copy(&copy)?;
    let read = |sql: &str| -> Result<Vec<(String, String, String, i64)>, String> {
        let mut statement = conn.prepare(sql).map_err(|_| unreadable())?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
            .map_err(|_| unreadable())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|_| unreadable())
    };
    let local = read("SELECT guid, origin, IFNULL(secFields, ''), is_deleted FROM loginsL")?;
    let mirror = read("SELECT guid, origin, IFNULL(secFields, ''), is_overridden FROM loginsM")?;
    drop(conn);
    let local_guids: HashSet<String> = local.iter().map(|row| row.0.clone()).collect();
    let records = local
        .into_iter()
        .filter(|row| row.3 == 0)
        .chain(mirror.into_iter().filter(|row| row.3 == 0 && !local_guids.contains(&row.0)));
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut failed = 0;
    for (_, origin, fields, _) in records {
        let decoded = decrypt_jwe(&fields, key).and_then(|plain| serde_json::from_slice::<Value>(&plain).ok());
        let Some(value) = decoded else {
            failed += 1;
            continue;
        };
        let password = json_text(&value, &["pw", "p", "password"]);
        let username = json_text(&value, &["un", "u", "username"]).unwrap_or_default();
        let Some(password) = password else {
            failed += 1;
            continue;
        };
        let login = ImportedLogin { url: origin, username, password };
        if seen.insert(login.clone()) {
            out.push(login);
        }
    }
    if out.is_empty() && failed > 0 {
        return Err(unreadable());
    }
    Ok((out, failed))
}

fn firefox_logins_json(path: &Path, keys: &HashMap<Vec<u8>, Vec<u8>>, name: &str) -> Result<(Vec<ImportedLogin>, usize), String> {
    let unreadable = || format!("Mimir couldn't read the saved passwords of {name}.");
    let text = fs::read_to_string(path).map_err(|_| unreadable())?;
    let json: Value = serde_json::from_str(&text).map_err(|_| unreadable())?;
    let entries = json.get("logins").and_then(Value::as_array).cloned().unwrap_or_default();
    let field = |entry: &Value, key: &str| -> Option<String> {
        let encoded = entry.get(key).and_then(Value::as_str)?;
        let data = base64::engine::general_purpose::STANDARD.decode(encoded.trim()).ok()?;
        String::from_utf8(nss_field(&data, keys)?).ok()
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut failed = 0;
    for entry in &entries {
        let url = entry.get("hostname").and_then(Value::as_str).unwrap_or("").to_string();
        match (field(entry, "encryptedUsername"), field(entry, "encryptedPassword")) {
            (Some(username), Some(password)) => {
                let login = ImportedLogin { url, username, password };
                if seen.insert(login.clone()) {
                    out.push(login);
                }
            }
            _ => failed += 1,
        }
    }
    if out.is_empty() && failed > 0 {
        return Err(unreadable());
    }
    Ok((out, failed))
}

struct ChromiumRow {
    origin: String,
    realm: String,
    username: String,
    blob: Vec<u8>,
}

fn chromium_key(secret: &[u8]) -> [u8; 16] {
    let mut key = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha1_11::Sha1>(secret, b"saltysalt", 1, &mut key);
    key
}

fn host_of(text: &str) -> Option<String> {
    url::Url::parse(text).ok().and_then(|url| url.host_str().map(str::to_string))
}

fn strip_host_prefix(plain: Vec<u8>, origin: &str, realm: &str) -> Vec<u8> {
    if plain.len() < 32 {
        return plain;
    }
    let candidates: Vec<String> = [host_of(origin), host_of(realm), Some(realm.to_string()), Some(origin.to_string())]
        .into_iter()
        .flatten()
        .filter(|text| !text.is_empty())
        .collect();
    let prefix = &plain[..32];
    let matches = candidates
        .iter()
        .any(|candidate| sha2_11::Sha256::digest(candidate.as_bytes()).as_slice() == prefix);
    if matches || (std::str::from_utf8(&plain).is_err() && std::str::from_utf8(&plain[32..]).is_ok()) {
        return plain[32..].to_vec();
    }
    plain
}

fn chromium_plain(blob: &[u8], key: &[u8; 16], origin: &str, realm: &str) -> Option<String> {
    let plain = aes128_cbc(key, &[b' '; 16], blob.get(3..)?)?;
    String::from_utf8(strip_host_prefix(plain, origin, realm)).ok()
}

fn keyring_apps(base: &str) -> &'static [&'static str] {
    match base {
        "Google Chrome" | "Google Chrome Beta" | "Google Chrome Dev" => &["chrome"],
        "Chromium" | "Ungoogled Chromium" => &["chromium"],
        "Brave" => &["brave"],
        "Opera" => &["opera", "chromium"],
        "Vivaldi" => &["vivaldi", "chrome"],
        "Microsoft Edge" => &["microsoft-edge", "edge"],
        _ => &[],
    }
}

const KWALLET_ENTRIES: &[(&str, &str, &str)] = &[
    ("chrome", "Chrome Keys", "Chrome Safe Storage"),
    ("chromium", "Chromium Keys", "Chromium Safe Storage"),
    ("brave", "Brave Keys", "Brave Safe Storage"),
    ("opera", "Opera Keys", "Opera Safe Storage"),
    ("vivaldi", "Vivaldi Keys", "Vivaldi Safe Storage"),
    ("microsoft-edge", "Microsoft Edge Keys", "Microsoft Edge Safe Storage"),
];

fn flatpak_id(path: &Path) -> Option<String> {
    let mut parts = path.components().map(|part| part.as_os_str().to_string_lossy().into_owned());
    while let Some(part) = parts.next() {
        if part == ".var" && parts.next().as_deref() == Some("app") {
            return parts.next();
        }
    }
    None
}

fn key_fits(key: &[u8; 16], samples: &[&ChromiumRow]) -> bool {
    samples.iter().all(|row| chromium_plain(&row.blob, key, &row.origin, &row.realm).is_some())
}

fn find_v11_key(profile: &FoundProfile, samples: &[&ChromiumRow]) -> Result<[u8; 16], String> {
    let base = base_name(&profile.browser);
    let apps = keyring_apps(base);
    let mut locked = false;
    let mut service_error = false;
    match secret_service_secrets(apps) {
        Ok((secrets, was_locked)) => {
            locked = was_locked;
            for secret in secrets {
                let key = chromium_key(&secret);
                if key_fits(&key, samples) {
                    return Ok(key);
                }
            }
        }
        Err(_) => service_error = true,
    }
    let mut entries: Vec<(&str, &str)> = KWALLET_ENTRIES
        .iter()
        .filter(|entry| apps.contains(&entry.0))
        .map(|entry| (entry.1, entry.2))
        .collect();
    entries.extend(KWALLET_ENTRIES.iter().filter(|entry| !apps.contains(&entry.0)).map(|entry| (entry.1, entry.2)));
    for secret in kwallet_secrets(&entries) {
        let key = chromium_key(&secret);
        if key_fits(&key, samples) {
            return Ok(key);
        }
    }
    for secret in [&b""[..], &b"peanuts"[..]] {
        let key = chromium_key(secret);
        if key_fits(&key, samples) {
            return Ok(key);
        }
    }
    let browser = &profile.browser;
    if let (Some(id), Some(home)) = (flatpak_id(&profile.path), home()) {
        if home.join(".var/app").join(&id).join("data/keyrings").is_dir() {
            return Err(format!(
                "{browser} keeps its password key in its own sandboxed keyring, which Mimir can't open, so its passwords can't be read."
            ));
        }
    }
    if locked {
        return Err(format!("The system keyring is locked. Unlock it and try again to import the passwords of {browser}."));
    }
    if service_error {
        return Err(format!(
            "Mimir couldn't reach the system keyring, which holds the key to the passwords of {browser}."
        ));
    }
    Err(format!(
        "Mimir couldn't find the key to the passwords of {browser} in the system keyring, so they can't be read."
    ))
}

#[cfg(target_os = "linux")]
fn secret_service_secrets(apps: &[&str]) -> Result<(Vec<Vec<u8>>, bool), String> {
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value as DbusValue};
    const SERVICE: &str = "org.freedesktop.secrets";
    const PATH: &str = "/org/freedesktop/secrets";
    const INTERFACE: &str = "org.freedesktop.Secret.Service";
    let failed = |_| "The system keyring is not available.".to_string();
    let connection = zbus::blocking::Connection::session().map_err(failed)?;
    let mut queries: Vec<HashMap<&str, &str>> = apps.iter().map(|app| HashMap::from([("application", *app)])).collect();
    queries.push(HashMap::from([("xdg:schema", "chrome_libsecret_os_crypt_password_v2")]));
    queries.push(HashMap::from([("xdg:schema", "chrome_libsecret_os_crypt_password_v1")]));
    let mut unlocked: Vec<OwnedObjectPath> = Vec::new();
    let mut locked: Vec<OwnedObjectPath> = Vec::new();
    for query in &queries {
        let reply = connection
            .call_method(Some(SERVICE), PATH, Some(INTERFACE), "SearchItems", &(query,))
            .map_err(failed)?;
        let (open, closed): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = reply.body().deserialize().map_err(failed)?;
        for item in open {
            if !unlocked.contains(&item) {
                unlocked.push(item);
            }
        }
        for item in closed {
            if !locked.contains(&item) {
                locked.push(item);
            }
        }
    }
    if !locked.is_empty() {
        if let Ok(reply) = connection.call_method(Some(SERVICE), PATH, Some(INTERFACE), "Unlock", &(&locked,)) {
            if let Ok((opened, _prompt)) = reply.body().deserialize::<(Vec<OwnedObjectPath>, OwnedObjectPath)>() {
                locked.retain(|item| !opened.contains(item));
                for item in opened {
                    if !unlocked.contains(&item) {
                        unlocked.push(item);
                    }
                }
            }
        }
    }
    let still_locked = !locked.is_empty();
    if unlocked.is_empty() {
        return Ok((Vec::new(), still_locked));
    }
    let reply = connection
        .call_method(Some(SERVICE), PATH, Some(INTERFACE), "OpenSession", &("plain", DbusValue::from("")))
        .map_err(failed)?;
    let (_, session): (OwnedValue, OwnedObjectPath) = reply.body().deserialize().map_err(failed)?;
    let result = connection
        .call_method(Some(SERVICE), PATH, Some(INTERFACE), "GetSecrets", &(&unlocked, &session))
        .map_err(failed)
        .and_then(|reply| {
            reply
                .body()
                .deserialize::<HashMap<OwnedObjectPath, (OwnedObjectPath, Vec<u8>, Vec<u8>, String)>>()
                .map_err(failed)
        });
    let _ = connection.call_method(Some(SERVICE), session.as_str(), Some("org.freedesktop.Secret.Session"), "Close", &());
    let mut secrets = result?;
    let mut out: Vec<Vec<u8>> = Vec::new();
    for item in &unlocked {
        if let Some((_, _, value, _)) = secrets.remove(item) {
            if !out.contains(&value) {
                out.push(value);
            }
        }
    }
    Ok((out, still_locked))
}

#[cfg(not(target_os = "linux"))]
fn secret_service_secrets(_apps: &[&str]) -> Result<(Vec<Vec<u8>>, bool), String> {
    Err("The system keyring is not available.".to_string())
}

#[cfg(target_os = "linux")]
fn kwallet_secrets(entries: &[(&str, &str)]) -> Vec<Vec<u8>> {
    const APP: &str = "Mimir";
    let mut out: Vec<Vec<u8>> = Vec::new();
    let Ok(connection) = zbus::blocking::Connection::session() else {
        return out;
    };
    for (service, path) in [("org.kde.kwalletd6", "/modules/kwalletd6"), ("org.kde.kwalletd5", "/modules/kwalletd5")] {
        let enabled = connection
            .call_method(Some(service), path, Some("org.kde.KWallet"), "isEnabled", &())
            .ok()
            .and_then(|reply| reply.body().deserialize::<bool>().ok())
            .unwrap_or(false);
        if !enabled {
            continue;
        }
        let Some(wallet) = connection
            .call_method(Some(service), path, Some("org.kde.KWallet"), "networkWallet", &())
            .ok()
            .and_then(|reply| reply.body().deserialize::<String>().ok())
        else {
            continue;
        };
        let wallets = connection
            .call_method(Some(service), path, Some("org.kde.KWallet"), "wallets", &())
            .ok()
            .and_then(|reply| reply.body().deserialize::<Vec<String>>().ok())
            .unwrap_or_default();
        if !wallets.contains(&wallet) {
            continue;
        }
        let Some(handle) = connection
            .call_method(Some(service), path, Some("org.kde.KWallet"), "open", &(wallet.as_str(), 0i64, APP))
            .ok()
            .and_then(|reply| reply.body().deserialize::<i32>().ok())
        else {
            continue;
        };
        if handle < 0 {
            continue;
        }
        for (folder, key) in entries {
            let secret = connection
                .call_method(Some(service), path, Some("org.kde.KWallet"), "readPassword", &(handle, *folder, *key, APP))
                .ok()
                .and_then(|reply| reply.body().deserialize::<String>().ok())
                .unwrap_or_default();
            if !secret.is_empty() && !out.contains(&secret.as_bytes().to_vec()) {
                out.push(secret.into_bytes());
            }
        }
        let _ = connection.call_method(Some(service), path, Some("org.kde.KWallet"), "close", &(handle, false, APP));
        break;
    }
    out
}

#[cfg(not(target_os = "linux"))]
fn kwallet_secrets(_entries: &[(&str, &str)]) -> Vec<Vec<u8>> {
    Vec::new()
}

fn chromium_logins(profile: &FoundProfile) -> Result<(Vec<ImportedLogin>, usize), String> {
    let browser = &profile.browser;
    let files: Vec<PathBuf> = ["Login Data", "Login Data For Account"]
        .iter()
        .map(|name| profile.path.join(name))
        .filter(|path| path.is_file())
        .collect();
    if files.is_empty() {
        return Err(format!("{browser} has no saved passwords in this profile."));
    }
    let unreadable = || format!("Mimir couldn't read the saved passwords of {browser}.");
    let dir = temp_dir()?;
    let mut rows: Vec<ChromiumRow> = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let copy = copy_sqlite(file, dir.path(), &format!("logins{index}.db"))?;
        let conn = open_copy(&copy)?;
        let mut statement = conn
            .prepare(
                "SELECT IFNULL(origin_url, ''), IFNULL(signon_realm, ''), IFNULL(username_value, ''), password_value, \
                 IFNULL(blacklisted_by_user, 0) FROM logins",
            )
            .map_err(|_| unreadable())?;
        let found = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<Vec<u8>>>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(|_| unreadable())?;
        for row in found {
            let (origin, realm, username, blob, blocked) = row.map_err(|_| unreadable())?;
            let blob = blob.unwrap_or_default();
            if blocked != 0 || blob.is_empty() {
                continue;
            }
            rows.push(ChromiumRow { origin, realm, username, blob });
        }
    }
    let samples: Vec<&ChromiumRow> = rows.iter().filter(|row| row.blob.starts_with(b"v11")).take(8).collect();
    let mut v11_error = None;
    let v11_key = if samples.is_empty() {
        None
    } else {
        match find_v11_key(profile, &samples) {
            Ok(key) => Some(key),
            Err(error) => {
                v11_error = Some(error);
                None
            }
        }
    };
    let v10_key = chromium_key(b"peanuts");
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut failed = 0;
    for row in &rows {
        let key = if row.blob.starts_with(b"v10") {
            Some(&v10_key)
        } else if row.blob.starts_with(b"v11") {
            v11_key.as_ref()
        } else {
            None
        };
        let Some(password) = key.and_then(|key| chromium_plain(&row.blob, key, &row.origin, &row.realm)) else {
            failed += 1;
            continue;
        };
        let url = if row.origin.is_empty() { row.realm.clone() } else { row.origin.clone() };
        let login = ImportedLogin { url, username: row.username.clone(), password };
        if seen.insert(login.clone()) {
            out.push(login);
        }
    }
    if out.is_empty() && failed > 0 {
        return Err(v11_error.unwrap_or_else(unreadable));
    }
    Ok((out, failed))
}
