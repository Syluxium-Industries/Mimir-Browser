// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::rand_core::RngCore;
use aes_gcm::aead::{Aead, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine;
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

pub const ARGON_MEMORY_KIB: u32 = 64 * 1024;
pub const ARGON_PASSES: u32 = 3;
pub const ARGON_LANES: u32 = 1;
pub const MIN_PASSWORD: usize = 8;
const CHUNK: usize = 1 << 20;
const MAGIC: &[u8; 8] = b"MIMIRPF1";
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const SKIP_DIRS: [&str; 12] = ["Cache", "Code Cache", "GPUCache", "GrShaderCache", "ShaderCache", "GraphiteDawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "ScriptCache", "Crashpad", "component_crx_cache", "Safe Browsing"];

pub const COLORS: [(u8, u8, u8); 8] = [
    (0x3B, 0x82, 0xF6),
    (0x10, 0xB9, 0x81),
    (0xF5, 0x9E, 0x0B),
    (0xEF, 0x44, 0x44),
    (0x8B, 0x5C, 0xF6),
    (0xEC, 0x48, 0x99),
    (0x14, 0xB8, 0xA6),
    (0x64, 0x74, 0x8B),
];

pub type DataKey = Zeroizing<[u8; 32]>;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_secs()).unwrap_or(0)
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn unb64(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    OsRng.fill_bytes(&mut out);
    out
}

fn hkdf(key: &[u8], salt: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    let _ = hkdf::Hkdf::<sha2_11::Sha256>::new(Some(salt), key).expand(info, &mut *out);
    out
}

fn private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

fn private_file(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = path.with_extension(format!("tmp{}", std::process::id()));
    let result = (|| {
        let mut file = private_file(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, path)?;
        if let Some(parent) = path.parent() {
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn valid_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub fn root() -> Option<PathBuf> {
    if let Some(base) = std::env::var_os("XDG_DATA_HOME").filter(|base| !base.is_empty()) {
        return Some(PathBuf::from(base).join("mimir-profiles"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share/mimir-profiles"))
}

static UNLOCKED: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn unlocked_root() -> Option<&'static PathBuf> {
    UNLOCKED
        .get_or_init(|| std::env::var_os("MIMIR_PROFILE_ROOT").filter(|value| !value.is_empty()).map(PathBuf::from))
        .as_ref()
}

pub fn active() -> bool {
    unlocked_root().is_some()
}

pub fn current_id() -> Option<String> {
    std::env::var("MIMIR_PROFILE_ID").ok().filter(|id| valid_id(id))
}

pub fn current() -> Option<Profile> {
    load(&current_id()?).ok()
}

pub fn data_override() -> Option<PathBuf> {
    unlocked_root().map(|root| root.join("data"))
}

pub fn config_override() -> Option<PathBuf> {
    unlocked_root().map(|root| root.join("config"))
}

pub fn cache_override() -> Option<PathBuf> {
    unlocked_root().map(|root| root.join("cache"))
}

pub fn private_base() -> Option<PathBuf> {
    unlocked_root().map(|root| root.join(".private"))
}

pub fn legacy_allowed() -> bool {
    std::env::var_os("MIMIR_NO_PROFILES").is_some_and(|value| !value.is_empty())
        && ["MIMIR_TEST", "MIMIR_SNAPSHOT", "MIMIR_QUIT_AFTER"].iter().any(|name| std::env::var_os(name).is_some())
}

static SETUP: AtomicBool = AtomicBool::new(false);

pub fn request_setup() {
    SETUP.store(true, Ordering::SeqCst);
}

pub fn setup_requested() -> bool {
    SETUP.load(Ordering::SeqCst)
}

pub fn without_profile() -> bool {
    !active() && state_value("skip").as_deref() == Some("1") && list().is_empty()
}

pub fn browser_mode() -> bool {
    active() || legacy_allowed() || without_profile()
}

pub fn vault_key() -> Option<[u8; 32]> {
    let bytes = Zeroizing::new(fs::read(unlocked_root()?.join(".keys").join("vault")).ok()?);
    bytes.as_slice().try_into().ok()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LockMode {
    Close,
    Idle,
    Stay,
}

impl LockMode {
    fn key(self) -> &'static str {
        match self {
            LockMode::Close => "close",
            LockMode::Idle => "idle",
            LockMode::Stay => "stay",
        }
    }

    fn parse(text: &str) -> LockMode {
        match text {
            "idle" => LockMode::Idle,
            "stay" => LockMode::Stay,
            _ => LockMode::Close,
        }
    }
}

#[derive(Clone)]
struct Kdf {
    memory: u32,
    passes: u32,
    lanes: u32,
    salt: Vec<u8>,
}

impl Kdf {
    fn fresh() -> Kdf {
        Kdf { memory: ARGON_MEMORY_KIB, passes: ARGON_PASSES, lanes: ARGON_LANES, salt: random::<16>().to_vec() }
    }

    fn derive(&self, secret: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
        let params = argon2::Params::new(self.memory, self.passes, self.lanes, Some(32)).map_err(|error| error.to_string())?;
        let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut out = Zeroizing::new([0u8; 32]);
        argon.hash_password_into(secret, &self.salt, &mut *out).map_err(|error| error.to_string())?;
        Ok(out)
    }
}

#[derive(Clone)]
struct Wrapped {
    kdf: Kdf,
    nonce: Vec<u8>,
    sealed: Vec<u8>,
}

fn key_aad(id: &str, purpose: &str) -> Vec<u8> {
    format!("mimir-profile-key:1:{id}:{purpose}").into_bytes()
}

impl Wrapped {
    fn seal(secret: &[u8], key: &[u8; 32], id: &str, purpose: &str) -> Result<Wrapped, String> {
        let kdf = Kdf::fresh();
        let kek = kdf.derive(secret)?;
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&*kek));
        let nonce = random::<12>();
        let sealed = cipher.encrypt(Nonce::from_slice(&nonce), Payload { msg: key, aad: &key_aad(id, purpose) }).map_err(|_| "The profile key could not be protected.".to_string())?;
        Ok(Wrapped { kdf, nonce: nonce.to_vec(), sealed })
    }

    fn open(&self, secret: &[u8], id: &str, purpose: &str) -> Result<Option<DataKey>, String> {
        let kek = self.kdf.derive(secret)?;
        if self.nonce.len() != 12 {
            return Err("The profile file is damaged.".into());
        }
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&*kek));
        let Ok(plain) = cipher.decrypt(Nonce::from_slice(&self.nonce), Payload { msg: &self.sealed, aad: &key_aad(id, purpose) }) else {
            return Ok(None);
        };
        let plain = Zeroizing::new(plain);
        let mut key = Zeroizing::new([0u8; 32]);
        if plain.len() != 32 {
            return Err("The profile file is damaged.".into());
        }
        key.copy_from_slice(&plain);
        Ok(Some(key))
    }

    fn to_json(&self) -> Value {
        json!({ "kdf": "argon2id", "memory_kib": self.kdf.memory, "passes": self.kdf.passes, "lanes": self.kdf.lanes, "salt": b64(&self.kdf.salt), "nonce": b64(&self.nonce), "key": b64(&self.sealed) })
    }

    fn from_json(value: &Value) -> Option<Wrapped> {
        if value.get("kdf")?.as_str()? != "argon2id" {
            return None;
        }
        let number = |name: &str| value.get(name).and_then(Value::as_u64).and_then(|number| u32::try_from(number).ok());
        Some(Wrapped {
            kdf: Kdf { memory: number("memory_kib")?, passes: number("passes")?, lanes: number("lanes")?, salt: unb64(value.get("salt")?.as_str()?)? },
            nonce: unb64(value.get("nonce")?.as_str()?)?,
            sealed: unb64(value.get("key")?.as_str()?)?,
        })
    }
}

pub enum Problem {
    Wrong,
    Other(String),
}

#[derive(Clone)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub color: usize,
    pub lock: LockMode,
    pub idle_minutes: u32,
    pub created: u64,
    password: Wrapped,
    recovery: Wrapped,
    check: String,
}

fn check_of(key: &[u8; 32], id: &str) -> String {
    b64(&hkdf(key, id.as_bytes(), b"mimir profile check 1")[..16])
}

pub fn vault_key_of(key: &[u8; 32], id: &str) -> Zeroizing<[u8; 32]> {
    hkdf(key, id.as_bytes(), b"mimir password vault 1")
}

pub fn new_code() -> String {
    let bytes = Zeroizing::new(random::<24>());
    let chars: Vec<char> = bytes.iter().map(|byte| CODE_ALPHABET[(byte & 31) as usize] as char).collect();
    chars.chunks(4).map(|group| group.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

fn normalize_code(input: &str) -> Option<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::new());
    for ch in input.chars() {
        let ch = match ch.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            ' ' | '-' | '\t' => continue,
            other => other,
        };
        if !CODE_ALPHABET.contains(&(ch as u8)) || !ch.is_ascii() {
            return None;
        }
        out.push(ch);
    }
    (out.len() == 24).then_some(out)
}

impl Profile {
    pub fn dir(&self) -> Option<PathBuf> {
        root().map(|root| root.join(&self.id))
    }

    pub fn initial(&self) -> String {
        self.name.chars().find(|ch| ch.is_alphanumeric()).map(|ch| ch.to_uppercase().to_string()).unwrap_or_else(|| "•".into())
    }

    pub fn rgb(&self) -> (u8, u8, u8) {
        COLORS[self.color % COLORS.len()]
    }

    fn to_json(&self) -> Value {
        json!({
            "version": 1,
            "id": self.id,
            "name": self.name,
            "color": self.color,
            "lock": self.lock.key(),
            "idle_minutes": self.idle_minutes,
            "created": self.created,
            "check": self.check,
            "password": self.password.to_json(),
            "recovery": self.recovery.to_json(),
        })
    }

    fn from_json(value: &Value) -> Option<Profile> {
        if value.get("version")?.as_u64()? != 1 {
            return None;
        }
        let id = value.get("id")?.as_str()?.to_string();
        if !valid_id(&id) {
            return None;
        }
        Some(Profile {
            id,
            name: value.get("name")?.as_str()?.to_string(),
            color: value.get("color").and_then(Value::as_u64).unwrap_or(0) as usize % COLORS.len(),
            lock: LockMode::parse(value.get("lock").and_then(Value::as_str).unwrap_or("close")),
            idle_minutes: value.get("idle_minutes").and_then(Value::as_u64).unwrap_or(15).clamp(1, 1440) as u32,
            created: value.get("created").and_then(Value::as_u64).unwrap_or(0),
            check: value.get("check")?.as_str()?.to_string(),
            password: Wrapped::from_json(value.get("password")?)?,
            recovery: Wrapped::from_json(value.get("recovery")?)?,
        })
    }

    pub fn store(&self) -> Result<(), String> {
        let dir = self.dir().ok_or("No folder for profiles was found.")?;
        private_dir(&dir).map_err(|error| format!("Could not create the profile folder: {error}"))?;
        let text = serde_json::to_string_pretty(&self.to_json()).map_err(|error| error.to_string())?;
        write_private(&dir.join("profile.json"), text.as_bytes()).map_err(|error| describe(&error))
    }

    pub fn key_matches(&self, key: &[u8; 32]) -> bool {
        check_of(key, &self.id) == self.check
    }

    pub fn open_with_password(&self, password: &str) -> Result<DataKey, Problem> {
        match self.password.open(password.as_bytes(), &self.id, "password") {
            Ok(Some(key)) if self.key_matches(&key) => Ok(key),
            Ok(_) => Err(Problem::Wrong),
            Err(error) => Err(Problem::Other(error)),
        }
    }

    pub fn open_with_code(&self, code: &str) -> Result<DataKey, Problem> {
        let Some(code) = normalize_code(code) else {
            return Err(Problem::Wrong);
        };
        match self.recovery.open(code.as_bytes(), &self.id, "recovery") {
            Ok(Some(key)) if self.key_matches(&key) => Ok(key),
            Ok(_) => Err(Problem::Wrong),
            Err(error) => Err(Problem::Other(error)),
        }
    }

    pub fn set_password(&mut self, key: &[u8; 32], password: &str) -> Result<(), String> {
        self.password = Wrapped::seal(password.as_bytes(), key, &self.id, "password")?;
        Ok(())
    }

    pub fn new_recovery(&mut self, key: &[u8; 32]) -> Result<String, String> {
        let code = new_code();
        let normal = normalize_code(&code).ok_or("The recovery code could not be made.")?;
        self.recovery = Wrapped::seal(normal.as_bytes(), key, &self.id, "recovery")?;
        Ok(code)
    }
}

pub fn load(id: &str) -> Result<Profile, String> {
    if !valid_id(id) {
        return Err("That is not a profile.".into());
    }
    let path = root().ok_or("No folder for profiles was found.")?.join(id).join("profile.json");
    let text = fs::read_to_string(&path).map_err(|error| format!("Could not read the profile: {error}"))?;
    let value: Value = serde_json::from_str(&text).map_err(|_| "The profile file is damaged.".to_string())?;
    Profile::from_json(&value).filter(|profile| profile.id == id).ok_or_else(|| "The profile file is damaged.".to_string())
}

pub fn list() -> Vec<Profile> {
    let Some(root) = root() else {
        return Vec::new();
    };
    let mut out: Vec<Profile> = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            valid_id(&name).then(|| load(&name).ok()).flatten()
        })
        .collect();
    out.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

pub fn create(name: &str, password: &str, color: usize) -> Result<(Profile, DataKey, String), String> {
    let root = root().ok_or("No folder for profiles was found.")?;
    private_dir(&root).map_err(|error| format!("Could not create the profiles folder: {error}"))?;
    let id = loop {
        let bytes = random::<8>();
        let id: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        if !root.join(&id).exists() {
            break id;
        }
    };
    let key: DataKey = Zeroizing::new(random::<32>());
    let code = new_code();
    let normal = normalize_code(&code).ok_or("The recovery code could not be made.")?;
    let profile = Profile {
        id: id.clone(),
        name: name.trim().to_string(),
        color: color % COLORS.len(),
        lock: LockMode::Close,
        idle_minutes: 15,
        created: now(),
        check: check_of(&key, &id),
        password: Wrapped::seal(password.as_bytes(), &key, &id, "password")?,
        recovery: Wrapped::seal(normal.as_bytes(), &key, &id, "recovery")?,
    };
    profile.store()?;
    set_state("skip", "0");
    Ok((profile, key, code))
}

pub fn remove_profile(id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("That is not a profile.".into());
    }
    let dir = root().ok_or("No folder for profiles was found.")?.join(id);
    keystore_forget(id);
    fs::remove_dir_all(&dir).map_err(|error| format!("Could not delete the profile: {error}"))?;
    if state_value("last").as_deref() == Some(id) {
        set_state("last", "");
    }
    Ok(())
}

pub fn state_value(name: &str) -> Option<String> {
    let text = fs::read_to_string(root()?.join("state.conf")).ok()?;
    text.lines().find_map(|line| line.split_once('=').filter(|(key, _)| key.trim() == name).map(|(_, value)| value.trim().to_string())).filter(|value| !value.is_empty())
}

pub fn set_state(name: &str, value: &str) {
    let Some(root) = root() else {
        return;
    };
    if private_dir(&root).is_err() {
        return;
    }
    let path = root.join("state.conf");
    let mut lines: Vec<String> = fs::read_to_string(&path).unwrap_or_default().lines().filter(|line| line.split_once('=').is_none_or(|(key, _)| key.trim() != name)).map(str::to_string).collect();
    lines.push(format!("{name} = {value}"));
    let _ = write_private(&path, (lines.join("\n") + "\n").as_bytes());
}

pub fn describe(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(code) if code == libc::ENOSPC || code == libc::EDQUOT => "There is not enough free disk space to save the profile. The previous saved copy was kept.".into(),
        _ if error.kind() == io::ErrorKind::InvalidData => "The profile's data is damaged or was changed outside Mimir.".into(),
        _ => error.to_string(),
    }
}

fn nonce_of(counter: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(&counter.to_be_bytes());
    nonce
}

fn file_cipher(key: &[u8; 32], salt: &[u8]) -> Aes256Gcm {
    let derived = hkdf(key, salt, b"mimir profile data 1");
    Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&*derived))
}

struct Sealer<W: Write> {
    out: W,
    cipher: Aes256Gcm,
    buf: Vec<u8>,
    counter: u64,
}

impl<W: Write> Sealer<W> {
    fn new(mut out: W, key: &[u8; 32]) -> io::Result<Self> {
        let salt = random::<32>();
        out.write_all(MAGIC)?;
        out.write_all(&salt)?;
        Ok(Sealer { out, cipher: file_cipher(key, &salt), buf: Vec::with_capacity(CHUNK), counter: 0 })
    }

    fn emit(&mut self, last: bool) -> io::Result<()> {
        let flag = [last as u8];
        let sealed = self.cipher.encrypt(Nonce::from_slice(&nonce_of(self.counter)), Payload { msg: &self.buf, aad: &flag }).map_err(|_| io::Error::other("encryption failed"))?;
        self.out.write_all(&flag)?;
        self.out.write_all(&(sealed.len() as u32).to_be_bytes())?;
        self.out.write_all(&sealed)?;
        self.buf.zeroize();
        self.counter += 1;
        Ok(())
    }

    fn finish(mut self) -> io::Result<W> {
        self.emit(true)?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let room = CHUNK - self.buf.len();
        let take = room.min(data.len());
        self.buf.extend_from_slice(&data[..take]);
        if self.buf.len() == CHUNK {
            self.emit(false)?;
        }
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Opener<R: Read> {
    inp: R,
    cipher: Aes256Gcm,
    buf: Zeroizing<Vec<u8>>,
    pos: usize,
    counter: u64,
    finished: bool,
}

fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "damaged")
}

impl<R: Read> Opener<R> {
    fn new(mut inp: R, key: &[u8; 32]) -> io::Result<Self> {
        let mut magic = [0u8; 8];
        inp.read_exact(&mut magic).map_err(|_| damaged())?;
        if &magic != MAGIC {
            return Err(damaged());
        }
        let mut salt = [0u8; 32];
        inp.read_exact(&mut salt).map_err(|_| damaged())?;
        Ok(Opener { inp, cipher: file_cipher(key, &salt), buf: Zeroizing::new(Vec::new()), pos: 0, counter: 0, finished: false })
    }

    fn next(&mut self) -> io::Result<bool> {
        if self.finished {
            return Ok(false);
        }
        let mut head = [0u8; 5];
        self.inp.read_exact(&mut head).map_err(|_| damaged())?;
        let last = match head[0] {
            0 => false,
            1 => true,
            _ => return Err(damaged()),
        };
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if len < 16 || len > CHUNK + 16 {
            return Err(damaged());
        }
        let mut sealed = vec![0u8; len];
        self.inp.read_exact(&mut sealed).map_err(|_| damaged())?;
        let plain = self.cipher.decrypt(Nonce::from_slice(&nonce_of(self.counter)), Payload { msg: &sealed, aad: &[last as u8] }).map_err(|_| damaged())?;
        self.buf = Zeroizing::new(plain);
        self.pos = 0;
        self.counter += 1;
        if last {
            self.finished = true;
            let mut extra = [0u8; 1];
            if self.inp.read(&mut extra)? != 0 {
                return Err(damaged());
            }
        }
        Ok(true)
    }

    fn drain(&mut self) -> io::Result<()> {
        let mut sink = [0u8; 8192];
        while self.read(&mut sink)? > 0 {}
        if self.finished { Ok(()) } else { Err(damaged()) }
    }
}

impl<R: Read> Read for Opener<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.pos < self.buf.len() {
                let take = (self.buf.len() - self.pos).min(out.len());
                out[..take].copy_from_slice(&self.buf[self.pos..self.pos + take]);
                self.pos += take;
                return Ok(take);
            }
            if !self.next()? {
                return Ok(0);
            }
        }
    }
}

struct Exact {
    file: File,
    left: u64,
    short: bool,
}

impl Read for Exact {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Ok(0);
        }
        let want = (out.len() as u64).min(self.left) as usize;
        let got = if self.short { 0 } else { self.file.read(&mut out[..want])? };
        let got = if got == 0 {
            self.short = true;
            out[..want].fill(0);
            want
        } else {
            got
        };
        self.left -= got as u64;
        Ok(got)
    }
}

pub struct Root {
    pub dir: PathBuf,
    pub prefix: &'static str,
}

pub fn roots_of(unlocked: &Path) -> Vec<Root> {
    vec![Root { dir: unlocked.join("data"), prefix: "data" }, Root { dir: unlocked.join("config"), prefix: "config" }]
}

fn skipped(name: &str, dir: bool) -> bool {
    if dir {
        return SKIP_DIRS.contains(&name);
    }
    name.starts_with("Singleton") || name == "instance.lock" || (name.starts_with("instance-") && name.ends_with(".lock")) || name == "passwords.testkey" || name.ends_with(".vault.tmp")
}

fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf, bool)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        if meta.is_dir() {
            if skipped(&name, true) {
                continue;
            }
            out.push((path.clone(), entry.path(), true));
            walk(&entry.path(), &path, out);
        } else if meta.is_file() && !skipped(&name, false) {
            out.push((path, entry.path(), false));
        }
    }
}

fn items_of(roots: &[Root]) -> Vec<(String, PathBuf, bool)> {
    let mut out = Vec::new();
    for root in roots {
        if root.dir.is_dir() {
            out.push((root.prefix.to_string(), root.dir.clone(), true));
            let mut inner = Vec::new();
            walk(&root.dir, "", &mut inner);
            out.extend(inner.into_iter().map(|(rel, path, dir)| (format!("{}/{rel}", root.prefix), path, dir)));
        }
    }
    out
}

pub fn fingerprint(roots: &[Root]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash = (hash ^ *byte as u64).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for (rel, path, dir) in items_of(roots) {
        feed(rel.as_bytes());
        if !dir {
            if let Ok(meta) = fs::metadata(&path) {
                feed(&meta.len().to_le_bytes());
                feed(&meta.mtime().to_le_bytes());
                feed(&meta.mtime_nsec().to_le_bytes());
            }
        }
    }
    hash
}

fn mtime_of(path: &Path) -> u64 {
    fs::metadata(path).ok().and_then(|meta| meta.modified().ok()).and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map(|time| time.as_secs()).unwrap_or(0)
}

fn write_archive(path: &Path, key: &[u8; 32], roots: &[Root], overrides: &HashMap<String, Vec<u8>>) -> io::Result<()> {
    let _ = fs::remove_file(path);
    let file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    let sealer = Sealer::new(BufWriter::with_capacity(1 << 16, file), key)?;
    let mut builder = tar::Builder::new(sealer);
    for (name, source, dir) in items_of(roots) {
        let mut header = tar::Header::new_gnu();
        header.set_mtime(mtime_of(&source));
        if dir {
            header.set_entry_type(tar::EntryType::Directory);
            header.set_mode(0o700);
            header.set_size(0);
            builder.append_data(&mut header, format!("{name}/"), io::empty())?;
            continue;
        }
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o600);
        if let Some(bytes) = overrides.get(&name) {
            header.set_size(bytes.len() as u64);
            builder.append_data(&mut header, &name, bytes.as_slice())?;
            continue;
        }
        let file = match File::open(&source) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let len = file.metadata()?.len();
        header.set_size(len);
        builder.append_data(&mut header, &name, Exact { file, left: len, short: false })?;
    }
    let sealer = builder.into_inner()?;
    let mut out = sealer.finish()?;
    out.flush()?;
    let file = out.into_inner().map_err(|error| error.into_error())?;
    file.sync_all()
}

fn sha_of(reader: &mut impl Read) -> io::Result<[u8; 32]> {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    buf.zeroize();
    Ok(hasher.finalize().into())
}

fn safe_relative(path: &Path) -> bool {
    let mut parts = path.components();
    matches!(parts.next(), Some(Component::Normal(first)) if first == "data" || first == "config") && parts.all(|part| matches!(part, Component::Normal(_)))
}

pub fn verify(path: &Path, key: &[u8; 32], compare: Option<(&[Root], &HashMap<String, Vec<u8>>)>) -> io::Result<usize> {
    let opener = Opener::new(BufReader::with_capacity(1 << 16, File::open(path)?), key)?;
    let mut archive = tar::Archive::new(opener);
    let mut count = 0;
    let sources: HashMap<String, (PathBuf, bool)> = compare.map(|(roots, _)| items_of(roots).into_iter().map(|(name, path, dir)| (name, (path, dir))).collect()).unwrap_or_default();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().trim_end_matches('/').to_string();
        if !safe_relative(Path::new(&name)) {
            return Err(damaged());
        }
        let is_dir = entry.header().entry_type().is_dir();
        let digest = if is_dir { None } else { Some(sha_of(&mut entry)?) };
        if let Some((_, overrides)) = compare {
            let Some((source, dir)) = sources.get(&name) else {
                return Err(io::Error::other(format!("{name} is in the encrypted copy but not in the original")));
            };
            if *dir != is_dir {
                return Err(io::Error::other(format!("{name} differs from the original")));
            }
            if let Some(digest) = digest {
                let expected = match overrides.get(&name) {
                    Some(bytes) => sha_of(&mut bytes.as_slice())?,
                    None => sha_of(&mut File::open(source)?)?,
                };
                if expected != digest {
                    return Err(io::Error::other(format!("{name} differs from the original")));
                }
            }
        }
        count += 1;
    }
    archive.into_inner().drain()?;
    if compare.is_some() && count != sources.len() {
        return Err(io::Error::other(format!("the encrypted copy holds {count} items but the original has {}", sources.len())));
    }
    Ok(count)
}

pub fn unpack(path: &Path, key: &[u8; 32], dest: &Path) -> io::Result<()> {
    let opener = Opener::new(BufReader::with_capacity(1 << 16, File::open(path)?), key)?;
    let mut archive = tar::Archive::new(opener);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.into_owned();
        if !safe_relative(&name) {
            return Err(damaged());
        }
        let target = dest.join(&name);
        let mtime = entry.header().mtime().unwrap_or(0);
        match entry.header().entry_type() {
            tar::EntryType::Directory => private_dir(&target)?,
            tar::EntryType::Regular => {
                if let Some(parent) = target.parent() {
                    private_dir(parent)?;
                }
                let mut file = private_file(&target)?;
                io::copy(&mut entry, &mut file)?;
                let _ = file.set_modified(UNIX_EPOCH + Duration::from_secs(mtime));
            },
            _ => {},
        }
    }
    archive.into_inner().drain()
}

static KEEP_BACKUP: AtomicBool = AtomicBool::new(false);

pub fn save(profile_dir: &Path, key: &[u8; 32], roots: &[Root], overrides: &HashMap<String, Vec<u8>>, compare: bool) -> Result<(), String> {
    let temp = profile_dir.join("data.enc.tmp");
    let result = write_archive(&temp, key, roots, overrides).and_then(|_| verify(&temp, key, compare.then_some((roots, overrides))).map(|_| ()));
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(describe(&error));
    }
    let current = profile_dir.join("data.enc");
    if current.exists() && !KEEP_BACKUP.swap(false, Ordering::SeqCst) {
        let staged = profile_dir.join("data.enc.bak.tmp");
        let _ = fs::remove_file(&staged);
        if fs::hard_link(&current, &staged).or_else(|_| fs::copy(&current, &staged).map(|_| ())).is_ok() {
            let _ = fs::rename(&staged, profile_dir.join("data.enc.bak"));
        }
    }
    let result = fs::rename(&temp, &current);
    if let Ok(dir) = File::open(profile_dir) {
        let _ = dir.sync_all();
    }
    result.map_err(|error| {
        let _ = fs::remove_file(&temp);
        describe(&error)
    })
}

pub fn save_empty(profile: &Profile, key: &[u8; 32]) -> Result<(), String> {
    let dir = profile.dir().ok_or("No folder for profiles was found.")?;
    save(&dir, key, &[], &HashMap::new(), false)
}

pub fn runtime_base() -> Result<PathBuf, String> {
    let missing = "Mimir opens profiles only in a private in-memory folder (XDG_RUNTIME_DIR), and this session doesn't have a usable one. The profile stays locked so nothing is written to the disk unencrypted.";
    let base = std::env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty()).map(PathBuf::from).ok_or(missing)?;
    let meta = fs::metadata(&base).map_err(|_| missing)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::getuid() } || meta.mode() & 0o077 != 0 {
        return Err(missing.into());
    }
    let path = std::ffi::CString::new(base.as_os_str().as_encoded_bytes()).map_err(|_| missing)?;
    let mut info: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(path.as_ptr(), &mut info) } != 0 {
        return Err(missing.into());
    }
    let kind = info.f_type as i64;
    if kind != 0x0102_1994 && kind != 0x8584_58f6 {
        return Err(missing.into());
    }
    Ok(base)
}

pub fn unlocked_dir(id: &str) -> Result<PathBuf, String> {
    Ok(runtime_base()?.join(format!("mimir-profile-{id}")))
}

pub fn prepare(dir: &Path) -> io::Result<()> {
    for sub in ["", "data", "config", "cache", ".session", ".keys"] {
        private_dir(&dir.join(sub))?;
    }
    for name in ["users.lock", "supervisor.lock"] {
        fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(dir.join(".session").join(name))?;
    }
    Ok(())
}

pub fn write_vault_key(dir: &Path, key: &[u8; 32], id: &str) -> io::Result<()> {
    let vault = vault_key_of(key, id);
    write_private(&dir.join(".keys").join("vault"), &*vault)
}

pub fn wipe(dir: &Path) -> bool {
    for _ in 0..20 {
        if fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    !dir.exists()
}

pub enum Found {
    Live(String, PathBuf),
    Finishing,
    Leftover(String, PathBuf),
}

fn lock_held(path: &Path, exclusive: bool) -> bool {
    let Ok(file) = fs::OpenOptions::new().write(true).open(path) else {
        return false;
    };
    let free = if exclusive { file.try_lock().is_ok() } else { file.try_lock_shared().is_ok() };
    let _ = file.unlock();
    !free
}

pub fn supervisor_alive(dir: &Path) -> bool {
    lock_held(&dir.join(".session").join("supervisor.lock"), true)
}

pub fn scan() -> Vec<Found> {
    let Ok(base) = runtime_base() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in fs::read_dir(&base).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_prefix("mimir-profile-").filter(|id| valid_id(id)) else {
            continue;
        };
        let dir = entry.path();
        if fs::symlink_metadata(&dir).map(|meta| !meta.is_dir() || meta.uid() != unsafe { libc::getuid() }).unwrap_or(true) {
            continue;
        }
        if supervisor_alive(&dir) {
            if lock_held(&dir.join(".session").join("users.lock"), false) {
                out.push(Found::Finishing);
            } else {
                out.push(Found::Live(id.to_string(), dir));
            }
        } else {
            out.push(Found::Leftover(id.to_string(), dir));
        }
    }
    out
}

pub fn take_lock(path: &Path) -> Option<File> {
    let file = fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

static USERS: OnceLock<File> = OnceLock::new();
static LAST_INPUT: AtomicU64 = AtomicU64::new(0);
static LAST_TOUCH: AtomicU64 = AtomicU64::new(0);
static LAST_TICK: AtomicU64 = AtomicU64::new(0);
static LEAVING: AtomicBool = AtomicBool::new(false);

pub fn leaving() -> bool {
    LEAVING.load(Ordering::SeqCst)
}

fn activity_path(root: &Path) -> PathBuf {
    root.join(".session").join(format!("activity-{}", std::process::id()))
}

fn touch_activity(root: &Path) {
    let stamp = now();
    let _ = fs::write(activity_path(root), stamp.to_string());
    LAST_TOUCH.store(stamp, Ordering::SeqCst);
}

pub fn join() -> Result<(), String> {
    let Some(root) = unlocked_root() else {
        return Ok(());
    };
    let session = root.join(".session");
    for _ in 0..5 {
        let file = fs::OpenOptions::new().write(true).open(session.join("users.lock")).map_err(|_| "The profile is not open.".to_string())?;
        if file.try_lock_shared().is_ok() {
            let _ = USERS.set(file);
            LAST_INPUT.store(now(), Ordering::SeqCst);
            touch_activity(root);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("The profile is being locked.".into())
}

pub fn leave() {
    if let Some(root) = unlocked_root() {
        let _ = fs::remove_file(activity_path(root));
    }
}

pub fn note_input() {
    LAST_INPUT.store(now(), Ordering::Relaxed);
}

pub fn tick() -> bool {
    let Some(root) = unlocked_root() else {
        return false;
    };
    let stamp = now();
    if LAST_TICK.swap(stamp, Ordering::SeqCst) == stamp {
        return false;
    }
    let input = LAST_INPUT.load(Ordering::Relaxed);
    let touched = LAST_TOUCH.load(Ordering::SeqCst);
    if input > touched && stamp.saturating_sub(touched) >= 10 {
        touch_activity(root);
    }
    let leave = root.join(".session").join("request").exists() || !root.join(".session").is_dir();
    if leave {
        LEAVING.store(true, Ordering::SeqCst);
    }
    leave
}

pub fn request(kind: &str) -> Result<(), String> {
    let root = unlocked_root().ok_or("No profile is open.")?;
    write_private(&root.join(".session").join("request"), kind.as_bytes()).map_err(|error| error.to_string())
}

pub fn request_restart(exe: &Path) -> Result<(), String> {
    let root = unlocked_root().ok_or("No profile is open.")?;
    LEAVING.store(true, Ordering::SeqCst);
    write_private(&root.join(".session").join("request"), format!("restart\t{}", exe.display()).as_bytes()).map_err(|error| error.to_string())
}

pub fn clear_request(dir: &Path) {
    let _ = fs::remove_file(dir.join(".session").join("request"));
}

pub fn read_request(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join(".session").join("request")).ok().map(|text| text.trim().to_string())
}

pub fn write_request(dir: &Path, kind: &str) {
    let _ = write_private(&dir.join(".session").join("request"), kind.as_bytes());
}

pub fn activity(dir: &Path) -> Vec<(u32, u64)> {
    fs::read_dir(dir.join(".session"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let pid = name.strip_prefix("activity-")?.parse::<u32>().ok()?;
            let stamp = fs::read_to_string(entry.path()).ok()?.trim().parse::<u64>().ok()?;
            Some((pid, stamp))
        })
        .collect()
}

fn test_keyring() -> Option<PathBuf> {
    if std::env::var_os("MIMIR_NO_KEYRING").is_some_and(|value| !value.is_empty()) {
        return std::env::var_os("MIMIR_TEST_KEYRING_DIR").filter(|value| !value.is_empty()).map(PathBuf::from);
    }
    None
}

fn keyring_name(id: &str) -> String {
    format!("profile-key {id}")
}

pub fn keystore_save(id: &str, key: &[u8; 32]) -> Result<(), String> {
    let text = Zeroizing::new(b64(key));
    if let Some(dir) = test_keyring() {
        private_dir(&dir).map_err(|error| error.to_string())?;
        return write_private(&dir.join(keyring_name(id).replace(' ', "-")), text.as_bytes()).map_err(|error| error.to_string());
    }
    crate::secrets::save(&keyring_name(id), &text)
}

pub fn keystore_load(id: &str) -> Option<DataKey> {
    let text = Zeroizing::new(match test_keyring() {
        Some(dir) => fs::read_to_string(dir.join(keyring_name(id).replace(' ', "-"))).ok()?,
        None => crate::secrets::load(&keyring_name(id))?,
    });
    let bytes = Zeroizing::new(unb64(text.trim())?);
    let mut key = Zeroizing::new([0u8; 32]);
    if bytes.len() != 32 {
        return None;
    }
    key.copy_from_slice(&bytes);
    Some(key)
}

pub fn keystore_forget(id: &str) {
    match test_keyring() {
        Some(dir) => {
            let _ = fs::remove_file(dir.join(keyring_name(id).replace(' ', "-")));
        },
        None => crate::secrets::forget(&keyring_name(id)),
    }
}

pub fn signed_in(profile: &Profile) -> Option<DataKey> {
    if profile.lock != LockMode::Stay {
        return None;
    }
    keystore_load(&profile.id).filter(|key| profile.key_matches(key))
}

fn legacy_base(var: &str, fallback: &str) -> Option<PathBuf> {
    if let Some(base) = std::env::var_os(var).filter(|base| !base.is_empty()) {
        return Some(PathBuf::from(base).join("mimir"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(fallback).join("mimir"))
}

pub fn legacy_data() -> Option<PathBuf> {
    legacy_base("XDG_DATA_HOME", ".local/share")
}

pub fn legacy_config() -> Option<PathBuf> {
    legacy_base("XDG_CONFIG_HOME", ".config")
}

pub fn legacy_cache() -> Option<PathBuf> {
    legacy_base("XDG_CACHE_HOME", ".cache")
}

fn has_entries(dir: Option<PathBuf>) -> bool {
    dir.and_then(|dir| fs::read_dir(dir).ok()).is_some_and(|mut entries| entries.next().is_some())
}

pub fn legacy_present() -> bool {
    has_entries(legacy_data()) || has_entries(legacy_config())
}

pub fn legacy_in_use() -> bool {
    let Some(dir) = legacy_data() else {
        return false;
    };
    fs::read_dir(&dir).into_iter().flatten().flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        (name == "instance.lock" || (name.starts_with("instance-") && name.ends_with(".lock"))) && lock_held(&entry.path(), true)
    })
}

pub fn migrate(profile: &Profile, key: &[u8; 32]) -> Result<Vec<String>, String> {
    if legacy_in_use() {
        return Err("Another Mimir window is still open. Close every Mimir window, then start Mimir again to move your data.".into());
    }
    let dir = profile.dir().ok_or("No folder for profiles was found.")?;
    let data = legacy_data();
    let config = legacy_config();
    let mut roots = Vec::new();
    if let Some(data) = data.clone().filter(|dir| dir.is_dir()) {
        roots.push(Root { dir: data, prefix: "data" });
    }
    if let Some(config) = config.clone().filter(|dir| dir.is_dir()) {
        roots.push(Root { dir: config, prefix: "config" });
    }
    let mut notes = Vec::new();
    let mut overrides = HashMap::new();
    if let Some(data) = data.as_ref() {
        if let Ok(vault) = fs::read(data.join("passwords.vault")) {
            let new = vault_key_of(key, &profile.id);
            match crate::passwords::legacy_key(data).map(Zeroizing::new) {
                Some(old) => match crate::passwords::rekey(&vault, &old, &new) {
                    Ok(bytes) => {
                        overrides.insert("data/passwords.vault".to_string(), bytes);
                    },
                    Err(error) => return Err(format!("Your saved passwords could not be moved: {error} Nothing was changed.")),
                },
                None => return Err("Your saved passwords could not be moved because their key is missing from the system keyring. Nothing was changed.".into()),
            }
        }
    }
    save(&dir, key, &roots, &overrides, true).map_err(|error| format!("Your data could not be moved into the profile: {error} Nothing was deleted."))?;
    for old in [data, config, legacy_cache()].into_iter().flatten() {
        if old.exists() && fs::remove_dir_all(&old).is_err() && old.exists() {
            notes.push(format!("Some unencrypted files could not be deleted from {}.", old.display()));
        }
    }
    Ok(notes)
}

pub enum OpenError {
    Damaged(bool),
    Other(String),
}

pub struct Opened {
    pub profile: Profile,
    pub key: DataKey,
    pub dir: PathBuf,
    pub adopted: bool,
}

pub fn open(profile: &Profile, key: DataKey, use_backup: bool) -> Result<Opened, OpenError> {
    let dir = unlocked_dir(&profile.id).map_err(OpenError::Other)?;
    let store = profile.dir().ok_or_else(|| OpenError::Other("No folder for profiles was found.".into()))?;
    let adopted = dir.exists();
    if adopted {
        if supervisor_alive(&dir) {
            return Err(OpenError::Other("This profile is already open.".into()));
        }
        prepare(&dir).map_err(|error| OpenError::Other(error.to_string()))?;
    } else {
        prepare(&dir).map_err(|error| OpenError::Other(format!("Could not make the private folder: {error}")))?;
        let source = store.join(if use_backup { "data.enc.bak" } else { "data.enc" });
        let result = if source.is_file() {
            unpack(&source, &key, &dir)
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidData, "missing"))
        };
        if let Err(error) = result {
            wipe(&dir);
            return Err(match error.kind() {
                io::ErrorKind::InvalidData => OpenError::Damaged(!use_backup && store.join("data.enc.bak").is_file()),
                _ => OpenError::Other(describe(&error)),
            });
        }
    }
    if use_backup && !adopted {
        KEEP_BACKUP.store(true, Ordering::SeqCst);
    }
    write_vault_key(&dir, &key, &profile.id).map_err(|error| OpenError::Other(error.to_string()))?;
    set_state("last", &profile.id);
    Ok(Opened { profile: profile.clone(), key, dir, adopted })
}

pub fn theme_of(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("config").join("mimir").join("settings.conf")).or_else(|_| fs::read_to_string(dir.join("config").join("settings.conf"))).ok()?;
    text.lines().find_map(|line| line.split_once('=').filter(|(key, _)| key.trim() == "theme").map(|(_, value)| value.trim().to_string()))
}
