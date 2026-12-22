// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use sha2::{Digest, Sha256};

pub use crate::manifest::Family;
use crate::manifest::{self, Manifest};

pub const CHROME_PRODVERSION: &str = "158.0.0.0";
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Chromium,
    Firefox,
    Unpacked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Crx2,
    Crx3,
    Xpi,
    Zip,
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureStatus {
    Verified,
    Invalid(String),
    Unsigned,
    NotChecked,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_files: usize,
    pub max_total_bytes: u64,
    pub max_file_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_files: 20_000, max_total_bytes: 1024 * 1024 * 1024, max_file_bytes: 512 * 1024 * 1024 }
    }
}

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub limits: Limits,
    pub ui_locale: String,
    pub replace: bool,
    pub require_valid_signature: bool,
}

impl Default for InstallOptions {
    fn default() -> Self {
        InstallOptions { limits: Limits::default(), ui_locale: manifest::ui_locale_from_env(), replace: true, require_valid_signature: true }
    }
}

#[derive(Debug, Clone)]
pub struct Installed {
    pub id: String,
    pub kind: Kind,
    pub family: Family,
    pub format: Format,
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub public_key: Option<String>,
    pub signature: SignatureStatus,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CrxInfo {
    pub version: u32,
    pub public_keys: Vec<Vec<u8>>,
    pub developer_key: Option<Vec<u8>>,
    pub crx_id: Option<String>,
    pub zip_offset: usize,
    pub signature: SignatureStatus,
}

pub fn chromium_id_from_hash(digest: &[u8]) -> String {
    digest.iter().take(16).flat_map(|byte| [byte >> 4, byte & 0x0f]).map(|nibble| (b'a' + nibble) as char).collect()
}

pub fn chromium_id_from_public_key(der: &[u8]) -> String {
    chromium_id_from_hash(&Sha256::digest(der))
}

pub fn chromium_id_from_key(key_base64: &str) -> Result<String, String> {
    let der = decode_key(key_base64)?;
    Ok(chromium_id_from_public_key(&der))
}

pub fn chromium_id_from_path(dir: &Path) -> String {
    let absolute = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    chromium_id_from_hash(&Sha256::digest(absolute.as_os_str().as_encoded_bytes()))
}

pub fn is_chromium_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

fn decode_key(key_base64: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = key_base64.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(cleaned.as_bytes()).map_err(|error| format!("manifest key is not valid base64: {error}"))
}

fn base64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn generated_firefox_id(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{{{}-{}-{}-{}-{}}}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

pub fn is_crx(bytes: &[u8]) -> bool {
    bytes.starts_with(b"Cr24")
}

pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| "file is truncated".to_string())
}

fn read_u16(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "file is truncated".to_string())
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64, String> {
    bytes.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "file is truncated".to_string())
}

pub fn parse_crx(bytes: &[u8]) -> Result<CrxInfo, String> {
    if !is_crx(bytes) {
        return Err("not a CRX file (no Cr24 magic)".into());
    }
    let version = read_u32(bytes, 4)?;
    match version {
        2 => {
            let key_len = read_u32(bytes, 8)? as usize;
            let sig_len = read_u32(bytes, 12)? as usize;
            let key_end = 16usize.checked_add(key_len).ok_or("CRX2 header overflows")?;
            let sig_end = key_end.checked_add(sig_len).ok_or("CRX2 header overflows")?;
            if sig_end > bytes.len() {
                return Err("CRX2 header is truncated".into());
            }
            let key = bytes[16..key_end].to_vec();
            let signature = &bytes[key_end..sig_end];
            let archive = &bytes[sig_end..];
            let status = verify_rsa(&key, signature, archive, &ring::signature::RSA_PKCS1_1024_8192_SHA1_FOR_LEGACY_USE_ONLY);
            let id = chromium_id_from_public_key(&key);
            Ok(CrxInfo { version, public_keys: vec![key.clone()], developer_key: Some(key), crx_id: Some(id), zip_offset: sig_end, signature: status })
        }
        3 => {
            let header_len = read_u32(bytes, 8)? as usize;
            let header_end = 12usize.checked_add(header_len).ok_or("CRX3 header overflows")?;
            if header_end > bytes.len() {
                return Err("CRX3 header is truncated".into());
            }
            let header = parse_crx3_header(&bytes[12..header_end])?;
            let archive = &bytes[header_end..];
            let crx_id = header.crx_id.as_ref().map(|raw| chromium_id_from_hash(raw));
            let mut public_keys = Vec::new();
            let mut developer_key = None;
            let mut message = Vec::with_capacity(archive.len() + header.signed_data.len() + 32);
            message.extend_from_slice(b"CRX3 SignedData\x00");
            message.extend_from_slice(&(header.signed_data.len() as u32).to_le_bytes());
            message.extend_from_slice(&header.signed_data);
            message.extend_from_slice(archive);
            let mut problems = Vec::new();
            let mut developer_verified = false;
            for (key, signature, ecdsa) in &header.proofs {
                let id = chromium_id_from_public_key(key);
                let status = if *ecdsa { verify_ecdsa(key, signature, &message) } else { verify_rsa(key, signature, &message, &ring::signature::RSA_PKCS1_1024_8192_SHA256_FOR_LEGACY_USE_ONLY) };
                let is_developer = crx_id.as_deref() == Some(id.as_str());
                match status {
                    SignatureStatus::Verified => developer_verified |= is_developer,
                    SignatureStatus::Invalid(reason) => problems.push(format!("proof for key {id}: {reason}")),
                    _ => {}
                }
                if is_developer && developer_key.is_none() {
                    developer_key = Some(key.clone());
                }
                public_keys.push(key.clone());
            }
            let signature = if crx_id.is_none() {
                SignatureStatus::Invalid("CRX3 header has no crx_id".into())
            } else if developer_key.is_none() {
                SignatureStatus::Invalid("no public key in the CRX3 header matches its crx_id".into())
            } else if !problems.is_empty() {
                SignatureStatus::Invalid(problems.join("; "))
            } else if developer_verified {
                SignatureStatus::Verified
            } else {
                SignatureStatus::Invalid("the developer key proof did not verify".into())
            };
            Ok(CrxInfo { version, public_keys, developer_key, crx_id, zip_offset: header_end, signature })
        }
        other => Err(format!("CRX version {other} is not supported")),
    }
}

struct Crx3Header {
    proofs: Vec<(Vec<u8>, Vec<u8>, bool)>,
    signed_data: Vec<u8>,
    crx_id: Option<Vec<u8>>,
}

fn read_varint(bytes: &[u8], pos: &mut usize) -> Result<u64, String> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*pos).ok_or("protobuf varint is truncated")?;
        *pos += 1;
        value |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("protobuf varint is too long".into())
}

fn proto_fields(bytes: &[u8]) -> Result<Vec<(u64, &[u8])>, String> {
    let mut fields = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let tag = read_varint(bytes, &mut pos)?;
        let field = tag >> 3;
        match tag & 7 {
            0 => {
                read_varint(bytes, &mut pos)?;
            }
            1 => pos += 8,
            2 => {
                let len = read_varint(bytes, &mut pos)? as usize;
                let end = pos.checked_add(len).filter(|end| *end <= bytes.len()).ok_or("protobuf field is truncated")?;
                fields.push((field, &bytes[pos..end]));
                pos = end;
            }
            5 => pos += 4,
            wire => return Err(format!("protobuf wire type {wire} is not supported")),
        }
        if pos > bytes.len() {
            return Err("protobuf message is truncated".into());
        }
    }
    Ok(fields)
}

fn parse_crx3_header(bytes: &[u8]) -> Result<Crx3Header, String> {
    let mut header = Crx3Header { proofs: Vec::new(), signed_data: Vec::new(), crx_id: None };
    for (field, data) in proto_fields(bytes)? {
        match field {
            2 | 3 => {
                let mut key = Vec::new();
                let mut signature = Vec::new();
                for (inner, value) in proto_fields(data)? {
                    match inner {
                        1 => key = value.to_vec(),
                        2 => signature = value.to_vec(),
                        _ => {}
                    }
                }
                if !key.is_empty() {
                    header.proofs.push((key, signature, field == 3));
                }
            }
            10000 => {
                header.signed_data = data.to_vec();
                for (inner, value) in proto_fields(data)? {
                    if inner == 1 && value.len() == 16 {
                        header.crx_id = Some(value.to_vec());
                    }
                }
            }
            _ => {}
        }
    }
    Ok(header)
}

fn der_element(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *bytes.first()?;
    let first = *bytes.get(1)? as usize;
    let (len, start) = if first < 0x80 {
        (first, 2)
    } else {
        let count = first & 0x7f;
        if count == 0 || count > 4 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..count {
            len = (len << 8) | *bytes.get(2 + i)? as usize;
        }
        (len, 2 + count)
    };
    let end = start.checked_add(len)?;
    Some((tag, bytes.get(start..end)?, bytes.get(end..)?))
}

fn spki_key_bits(spki: &[u8]) -> Option<&[u8]> {
    let (tag, body, _) = der_element(spki)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, _, rest) = der_element(body)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, bits, _) = der_element(rest)?;
    if tag != 0x03 || bits.first() != Some(&0) {
        return None;
    }
    Some(&bits[1..])
}

fn verify_rsa(spki: &[u8], signature: &[u8], message: &[u8], algorithm: &'static ring::signature::RsaParameters) -> SignatureStatus {
    let Some(key) = spki_key_bits(spki) else {
        return SignatureStatus::Invalid("public key is not a valid SubjectPublicKeyInfo".into());
    };
    match ring::signature::UnparsedPublicKey::new(algorithm, key).verify(message, signature) {
        Ok(()) => SignatureStatus::Verified,
        Err(_) => SignatureStatus::Invalid("RSA signature does not match".into()),
    }
}

fn verify_ecdsa(spki: &[u8], signature: &[u8], message: &[u8]) -> SignatureStatus {
    let Some(key) = spki_key_bits(spki) else {
        return SignatureStatus::Invalid("public key is not a valid SubjectPublicKeyInfo".into());
    };
    match ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, key).verify(message, signature) {
        Ok(()) => SignatureStatus::Verified,
        Err(_) => SignatureStatus::Invalid("ECDSA signature does not match".into()),
    }
}

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub method: u16,
    pub flags: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub size: u64,
    pub local_offset: u64,
    pub external_attributes: u32,
    pub made_by: u16,
}

impl ZipEntry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/') || self.name.ends_with('\\')
    }

    pub fn is_symlink(&self) -> bool {
        let host = self.made_by >> 8;
        let mode = self.external_attributes >> 16;
        matches!(host, 3 | 19) && mode & 0o170000 == 0o120000
    }
}

pub struct ZipArchive<'a> {
    data: &'a [u8],
    base: i64,
    pub entries: Vec<ZipEntry>,
}

impl<'a> ZipArchive<'a> {
    pub fn open(data: &'a [u8]) -> Result<ZipArchive<'a>, String> {
        if data.len() < 22 {
            return Err("archive is too small to be a zip file".into());
        }
        let lowest = data.len().saturating_sub(22 + 65535);
        let mut eocd = None;
        let mut pos = data.len() - 22;
        loop {
            if &data[pos..pos + 4] == b"PK\x05\x06" {
                eocd = Some(pos);
                break;
            }
            if pos == lowest {
                break;
            }
            pos -= 1;
        }
        let eocd = eocd.ok_or("zip end-of-central-directory record not found")?;
        let mut count = read_u16(data, eocd + 10)? as u64;
        let mut cd_size = read_u32(data, eocd + 12)? as u64;
        let mut cd_offset = read_u32(data, eocd + 16)? as u64;
        let mut cd_end = eocd as u64;
        if (count == 0xffff || cd_size == 0xffff_ffff || cd_offset == 0xffff_ffff) && eocd >= 20 && &data[eocd - 20..eocd - 16] == b"PK\x06\x07" {
            let record = read_u64(data, eocd - 12)? as usize;
            let actual = (eocd - 20).checked_sub(56).ok_or("zip64 record is out of range")?;
            let at = if data.get(record..record + 4) == Some(b"PK\x06\x06") { record } else { actual };
            if data.get(at..at + 4) != Some(b"PK\x06\x06") {
                return Err("zip64 end-of-central-directory record not found".into());
            }
            count = read_u64(data, at + 32)?;
            cd_size = read_u64(data, at + 40)?;
            cd_offset = read_u64(data, at + 48)?;
            cd_end = at as u64;
        }
        let cd_start = cd_end.checked_sub(cd_size).ok_or("zip central directory size is out of range")?;
        let base = cd_start as i64 - cd_offset as i64;
        let mut entries = Vec::new();
        let mut pos = cd_start as usize;
        for _ in 0..count {
            if data.get(pos..pos + 4) != Some(b"PK\x01\x02") {
                return Err("zip central directory is damaged".into());
            }
            let made_by = read_u16(data, pos + 4)?;
            let flags = read_u16(data, pos + 8)?;
            let method = read_u16(data, pos + 10)?;
            let crc32 = read_u32(data, pos + 16)?;
            let mut compressed_size = read_u32(data, pos + 20)? as u64;
            let mut size = read_u32(data, pos + 24)? as u64;
            let name_len = read_u16(data, pos + 28)? as usize;
            let extra_len = read_u16(data, pos + 30)? as usize;
            let comment_len = read_u16(data, pos + 32)? as usize;
            let external_attributes = read_u32(data, pos + 38)?;
            let mut local_offset = read_u32(data, pos + 42)? as u64;
            let name_bytes = data.get(pos + 46..pos + 46 + name_len).ok_or("zip entry name is truncated")?;
            let extra = data.get(pos + 46 + name_len..pos + 46 + name_len + extra_len).ok_or("zip entry extra field is truncated")?;
            let mut at = 0;
            while at + 4 <= extra.len() {
                let id = u16::from_le_bytes([extra[at], extra[at + 1]]);
                let len = u16::from_le_bytes([extra[at + 2], extra[at + 3]]) as usize;
                let body = extra.get(at + 4..at + 4 + len).unwrap_or(&[]);
                if id == 1 {
                    let mut cursor = 0;
                    let mut take = |value: &mut u64| {
                        if *value == 0xffff_ffff && cursor + 8 <= body.len() {
                            *value = u64::from_le_bytes(body[cursor..cursor + 8].try_into().unwrap());
                            cursor += 8;
                        }
                    };
                    take(&mut size);
                    take(&mut compressed_size);
                    take(&mut local_offset);
                }
                at += 4 + len;
            }
            let name = if flags & 0x800 != 0 { String::from_utf8_lossy(name_bytes).into_owned() } else { decode_cp437(name_bytes) };
            entries.push(ZipEntry { name, method, flags, crc32, compressed_size, size, local_offset, external_attributes, made_by });
            pos += 46 + name_len + extra_len + comment_len;
        }
        Ok(ZipArchive { data, base, entries })
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.iter().any(|e| e.name == name)
    }

    pub fn read(&self, entry: &ZipEntry, max: u64) -> Result<Vec<u8>, String> {
        if entry.flags & 1 != 0 {
            return Err(format!("{} is encrypted", entry.name));
        }
        if entry.size > max {
            return Err(format!("{} is larger than the allowed {} bytes", entry.name, max));
        }
        let local = usize::try_from(entry.local_offset as i64 + self.base).map_err(|_| format!("{} has a bad offset", entry.name))?;
        if self.data.get(local..local + 4) != Some(b"PK\x03\x04") {
            return Err(format!("{} has no local header", entry.name));
        }
        let name_len = read_u16(self.data, local + 26)? as usize;
        let extra_len = read_u16(self.data, local + 28)? as usize;
        let start = local + 30 + name_len + extra_len;
        let end = start.checked_add(entry.compressed_size as usize).ok_or("zip entry size overflows")?;
        let raw = self.data.get(start..end).ok_or_else(|| format!("{} is truncated", entry.name))?;
        let out = match entry.method {
            0 => raw.to_vec(),
            8 => {
                let mut out = Vec::with_capacity(entry.size.min(max) as usize);
                flate2::read::DeflateDecoder::new(raw).take(max + 1).read_to_end(&mut out).map_err(|error| format!("{}: {error}", entry.name))?;
                out
            }
            other => return Err(format!("{} uses unsupported compression method {other}", entry.name)),
        };
        if out.len() as u64 > max {
            return Err(format!("{} is larger than the allowed {} bytes", entry.name, max));
        }
        if out.len() as u64 != entry.size {
            return Err(format!("{} has the wrong size", entry.name));
        }
        if crc32fast::hash(&out) != entry.crc32 {
            return Err(format!("{} fails its CRC check", entry.name));
        }
        Ok(out)
    }

    pub fn read_name(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        let entry = self.entries.iter().find(|e| e.name == name)?;
        self.read(entry, max).ok()
    }
}

fn decode_cp437(bytes: &[u8]) -> String {
    if bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| if b < 0x80 { b as char } else { char::from_u32(0x2500 + b as u32).unwrap_or('_') }).collect(),
    }
}

pub fn safe_relative_path(name: &str) -> Result<PathBuf, String> {
    if name.contains('\0') {
        return Err(format!("entry \"{}\" contains a NUL byte", name.escape_debug()));
    }
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(format!("entry \"{name}\" has an absolute path"));
    }
    let mut out = PathBuf::new();
    for (index, part) in normalized.split('/').enumerate() {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(format!("entry \"{name}\" leaves the extension folder"));
        }
        if index == 0 && part.len() >= 2 && part.as_bytes()[1] == b':' {
            return Err(format!("entry \"{name}\" has a drive letter"));
        }
        out.push(part);
    }
    for component in out.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(format!("entry \"{name}\" is not a plain relative path"));
        }
    }
    Ok(out)
}

pub fn extract_zip(data: &[u8], dest: &Path, limits: &Limits) -> Result<Vec<String>, String> {
    let archive = ZipArchive::open(data)?;
    let mut warnings = Vec::new();
    if archive.entries.len() > limits.max_files {
        return Err(format!("archive has {} entries; the limit is {}", archive.entries.len(), limits.max_files));
    }
    let declared: u64 = archive.entries.iter().map(|e| e.size).sum();
    if declared > limits.max_total_bytes {
        return Err(format!("archive unpacks to {declared} bytes; the limit is {}", limits.max_total_bytes));
    }
    fs::create_dir_all(dest).map_err(|error| format!("could not create {}: {error}", dest.display()))?;
    let mut total = 0u64;
    for entry in &archive.entries {
        if entry.is_symlink() {
            return Err(format!("entry \"{}\" is a symbolic link", entry.name));
        }
        let relative = safe_relative_path(&entry.name)?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|error| format!("could not create {}: {error}", target.display()))?;
            continue;
        }
        let remaining = limits.max_total_bytes.saturating_sub(total);
        let bytes = archive.read(entry, limits.max_file_bytes.min(remaining))?;
        total += bytes.len() as u64;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        match fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(mut file) => std::io::Write::write_all(&mut file, &bytes).map_err(|error| format!("could not write {}: {error}", target.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => warnings.push(format!("duplicate entry \"{}\" ignored", entry.name)),
            Err(error) => return Err(format!("could not write {}: {error}", target.display())),
        }
    }
    Ok(warnings)
}

fn mozilla_signer_id(archive: &ZipArchive) -> Option<String> {
    let der = archive.read_name("META-INF/mozilla.rsa", 4 * 1024 * 1024)?;
    let oid = [0x06, 0x03, 0x55, 0x04, 0x03];
    let mut names = Vec::new();
    let mut pos = 0;
    while pos + oid.len() + 2 <= der.len() {
        if der[pos..pos + oid.len()] == oid {
            let at = pos + oid.len();
            let tag = der[at];
            let len = der[at + 1] as usize;
            if matches!(tag, 0x0c | 0x13 | 0x16) && len < 0x80 {
                if let Some(value) = der.get(at + 2..at + 2 + len) {
                    names.push(String::from_utf8_lossy(value).into_owned());
                }
            }
            pos = at;
        } else {
            pos += 1;
        }
    }
    names.into_iter().find(|name| (name.contains('@') || name.starts_with('{')) && !name.contains(' '))
}

fn safe_dir_name(id: &str) -> String {
    let ok = !id.is_empty() && id.len() <= 200 && id.chars().all(|c| c.is_ascii_alphanumeric() || "._@{}+-".contains(c)) && !id.starts_with('.');
    if ok { id.to_string() } else { format!("id-{}", chromium_id_from_hash(&Sha256::digest(id.as_bytes()))) }
}

fn locate_root(staging: &Path) -> Result<PathBuf, String> {
    if staging.join("manifest.json").is_file() {
        return Ok(staging.to_path_buf());
    }
    let dirs: Vec<PathBuf> = fs::read_dir(staging).map_err(|error| error.to_string())?.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.ends_with("__MACOSX")).collect();
    if dirs.len() == 1 && dirs[0].join("manifest.json").is_file() {
        return Ok(dirs[0].clone());
    }
    Err("the package has no manifest.json".into())
}

fn staging_dir(root: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    root.join(format!(".staging-{}-{nanos}", std::process::id()))
}

pub fn install_file(path: &Path, extensions_root: &Path, options: &InstallOptions) -> Result<Installed, String> {
    if path.is_dir() {
        return install_unpacked(path, options);
    }
    let bytes = fs::read(path).map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let hint = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
    install_bytes_with_hint(&bytes, hint.as_deref(), extensions_root, options)
}

pub fn install_bytes(bytes: &[u8], extensions_root: &Path, options: &InstallOptions) -> Result<Installed, String> {
    install_bytes_with_hint(bytes, None, extensions_root, options)
}

pub fn install_bytes_with_hint(bytes: &[u8], extension_hint: Option<&str>, extensions_root: &Path, options: &InstallOptions) -> Result<Installed, String> {
    let mut warnings = Vec::new();
    let (format, zip, crx) = if is_crx(bytes) {
        let info = parse_crx(bytes)?;
        let format = if info.version == 2 { Format::Crx2 } else { Format::Crx3 };
        if let SignatureStatus::Invalid(reason) = &info.signature {
            if options.require_valid_signature {
                return Err(format!("CRX signature check failed: {reason}"));
            }
            warnings.push(format!("CRX signature check failed: {reason}"));
        }
        (format, &bytes[info.zip_offset..], Some(info))
    } else if is_zip(bytes) || ZipArchive::open(bytes).is_ok() {
        let archive = ZipArchive::open(bytes)?;
        let signed = archive.has("META-INF/mozilla.rsa") || archive.has("META-INF/cose.sig");
        let format = if extension_hint == Some("xpi") || signed { Format::Xpi } else { Format::Zip };
        (format, bytes, None)
    } else {
        return Err("the file is neither a CRX nor a zip/xpi archive".into());
    };
    let archive = ZipArchive::open(zip)?;
    let signer_id = if format == Format::Xpi { mozilla_signer_id(&archive) } else { None };
    let xpi_signed = archive.has("META-INF/mozilla.rsa") || archive.has("META-INF/cose.sig");
    drop(archive);
    fs::create_dir_all(extensions_root).map_err(|error| format!("could not create {}: {error}", extensions_root.display()))?;
    let staging = staging_dir(extensions_root);
    let result = (|| -> Result<Installed, String> {
        warnings.extend(extract_zip(zip, &staging, &options.limits)?);
        let root = locate_root(&staging)?;
        if root != staging {
            warnings.push("manifest.json was inside a single top-level folder".into());
        }
        let raw = manifest::read_manifest_value(&root)?;
        let probe = Manifest::from_value(raw.clone())?;
        let mut public_key = None;
        let (id, kind, family, signature) = match &crx {
            Some(info) => {
                let key = info.developer_key.clone().or_else(|| info.public_keys.first().cloned());
                let id = info.crx_id.clone().or_else(|| key.as_ref().map(|k| chromium_id_from_public_key(k))).ok_or("CRX has no public key")?;
                if let Some(manifest_key) = &probe.key {
                    match chromium_id_from_key(manifest_key) {
                        Ok(manifest_id) if manifest_id != id => warnings.push(format!("manifest key gives id {manifest_id}, the CRX header gives {id}")),
                        Err(error) => warnings.push(error),
                        _ => {}
                    }
                }
                public_key = key.map(|k| base64_encode(&k));
                (id, Kind::Chromium, Family::Chromium, info.signature.clone())
            }
            None => {
                let family = if format == Format::Xpi { Family::Firefox } else { probe.family() };
                if family == Family::Firefox {
                    let gecko_id = probe.gecko.as_ref().and_then(|g| g.id.clone());
                    let id = match (gecko_id, signer_id.clone()) {
                        (Some(id), signer) => {
                            if let Some(signer) = signer {
                                if signer != id {
                                    warnings.push(format!("gecko id {id} differs from the signing certificate's {signer}"));
                                }
                            }
                            id
                        }
                        (None, Some(signer)) => signer,
                        (None, None) => {
                            let id = generated_firefox_id(&format!("{}\u{0}{}", probe.name, probe.author.clone().unwrap_or_default()));
                            warnings.push(format!("no add-on id in the manifest; generated {id}"));
                            id
                        }
                    };
                    let signature = if xpi_signed { SignatureStatus::NotChecked } else { SignatureStatus::Unsigned };
                    (id, Kind::Firefox, Family::Firefox, signature)
                } else {
                    let id = match &probe.key {
                        Some(key) => {
                            public_key = Some(key.chars().filter(|c| !c.is_whitespace()).collect());
                            chromium_id_from_key(key)?
                        }
                        None => {
                            warnings.push("archive has no key; id derived from the extension name".into());
                            chromium_id_from_hash(&Sha256::digest(format!("zip:{}", probe.name).as_bytes()))
                        }
                    };
                    (id, Kind::Chromium, Family::Chromium, SignatureStatus::Unsigned)
                }
            }
        };
        let final_dir = extensions_root.join(safe_dir_name(&id));
        if final_dir.exists() {
            if !options.replace {
                return Err(format!("{} is already installed", id));
            }
            fs::remove_dir_all(&final_dir).map_err(|error| format!("could not remove the old copy: {error}"))?;
        }
        fs::rename(&root, &final_dir).map_err(|error| format!("could not move the extension into place: {error}"))?;
        let manifest_id = if family == Family::Chromium { Some(id.as_str()) } else { None };
        let mut manifest = Manifest::load_dir(&final_dir, &options.ui_locale, manifest_id)?;
        warnings.append(&mut manifest.warnings.clone());
        check_referenced_files(&manifest, &final_dir, &mut warnings);
        manifest.warnings.clear();
        Ok(Installed { id, kind, family, format, dir: final_dir, manifest, public_key, signature, warnings: std::mem::take(&mut warnings) })
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

pub fn install_unpacked(dir: &Path, options: &InstallOptions) -> Result<Installed, String> {
    let dir = fs::canonicalize(dir).map_err(|error| format!("could not open {}: {error}", dir.display()))?;
    let raw = manifest::read_manifest_value(&dir)?;
    let probe = Manifest::from_value(raw)?;
    let mut warnings = Vec::new();
    let family = probe.family();
    let mut public_key = None;
    let id = if family == Family::Firefox {
        match probe.gecko.as_ref().and_then(|g| g.id.clone()) {
            Some(id) => id,
            None => format!("{}@temporary-addon", chromium_id_from_path(&dir)),
        }
    } else {
        match &probe.key {
            Some(key) => match chromium_id_from_key(key) {
                Ok(id) => {
                    public_key = Some(key.chars().filter(|c| !c.is_whitespace()).collect());
                    id
                }
                Err(error) => {
                    warnings.push(error);
                    chromium_id_from_path(&dir)
                }
            },
            None => chromium_id_from_path(&dir),
        }
    };
    let manifest_id = if family == Family::Chromium { Some(id.as_str()) } else { None };
    let mut manifest = Manifest::load_dir(&dir, &options.ui_locale, manifest_id)?;
    warnings.append(&mut manifest.warnings.clone());
    check_referenced_files(&manifest, &dir, &mut warnings);
    manifest.warnings.clear();
    Ok(Installed { id, kind: Kind::Unpacked, family, format: Format::Directory, dir, manifest, public_key, signature: SignatureStatus::Unsigned, warnings })
}

fn check_referenced_files(manifest: &Manifest, dir: &Path, warnings: &mut Vec<String>) {
    for file in manifest.referenced_files() {
        let clean = file.split(['?', '#']).next().unwrap_or("").trim_start_matches('/');
        if clean.is_empty() || clean.contains('*') {
            continue;
        }
        match safe_relative_path(clean) {
            Ok(relative) => {
                if !dir.join(&relative).exists() {
                    warnings.push(format!("manifest refers to missing file {clean}"));
                }
            }
            Err(error) => warnings.push(format!("manifest file reference rejected: {error}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Store {
    ChromeWebStore,
    EdgeAddons,
    FirefoxAddons,
    OperaAddons,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreLink {
    pub store: Store,
    pub id: Option<String>,
    pub slug: Option<String>,
}

impl StoreLink {
    pub fn family(&self) -> Family {
        if self.store == Store::FirefoxAddons { Family::Firefox } else { Family::Chromium }
    }
}

pub fn parse_store_url(input: &str) -> Result<StoreLink, String> {
    let input = input.trim();
    if is_chromium_id(input) {
        return Ok(StoreLink { store: Store::ChromeWebStore, id: Some(input.to_string()), slug: None });
    }
    let with_scheme = if input.contains("://") { input.to_string() } else { format!("https://{input}") };
    let url = url::Url::parse(&with_scheme).map_err(|error| format!("not a valid link: {error}"))?;
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let segments: Vec<String> = url.path_segments().map(|s| s.filter(|p| !p.is_empty()).map(|p| percent_decode(p)).collect()).unwrap_or_default();
    let find_id = |segments: &[String]| segments.iter().rev().find(|s| is_chromium_id(s)).cloned();
    match host.as_str() {
        "chromewebstore.google.com" | "chrome.google.com" => {
            let id = find_id(&segments).or_else(|| url.query_pairs().find(|(k, _)| k == "id").map(|(_, v)| v.to_string()).filter(|v| is_chromium_id(v))).ok_or("no extension id in the Chrome Web Store link")?;
            let slug = segments.iter().position(|s| s == "detail").and_then(|i| segments.get(i + 1)).filter(|s| !is_chromium_id(s)).cloned();
            Ok(StoreLink { store: Store::ChromeWebStore, id: Some(id), slug })
        }
        "microsoftedge.microsoft.com" => {
            let id = find_id(&segments).ok_or("no extension id in the Edge Add-ons link")?;
            let slug = segments.iter().position(|s| s == "detail").and_then(|i| segments.get(i + 1)).filter(|s| !is_chromium_id(s)).cloned();
            Ok(StoreLink { store: Store::EdgeAddons, id: Some(id), slug })
        }
        "addons.mozilla.org" | "addons.allizom.org" => {
            let index = segments.iter().position(|s| s == "addon").ok_or("not a Firefox add-on link")?;
            let slug = segments.get(index + 1).cloned().ok_or("no add-on name in the Firefox Add-ons link")?;
            Ok(StoreLink { store: Store::FirefoxAddons, id: None, slug: Some(slug) })
        }
        "addons.opera.com" => {
            let index = segments.iter().position(|s| s == "details" || s == "download").ok_or("not an Opera extension link")?;
            let slug = segments.get(index + 1).cloned().ok_or("no extension name in the Opera link")?;
            Ok(StoreLink { store: Store::OperaAddons, id: None, slug: Some(slug) })
        }
        _ => Err(format!("{host} is not a supported extension store")),
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(value) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn url_component(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn chrome_download_url(id: &str) -> String {
    format!("https://clients2.google.com/service/update2/crx?response=redirect&prodversion={CHROME_PRODVERSION}&acceptformat=crx2,crx3&x=id%3D{id}%26installsource%3Dondemand%26uc")
}

pub fn edge_download_url(id: &str) -> String {
    format!("https://edge.microsoft.com/extensionwebstorebase/v1/crx?response=redirect&prod=chromiumcrx&prodchannel=&prodversion={CHROME_PRODVERSION}&acceptformat=crx3&x=id%3D{id}%26installsource%3Dondemand%26uc")
}

pub fn opera_download_url(slug: &str) -> String {
    format!("https://addons.opera.com/extensions/download/{}/", url_component(slug))
}

pub fn amo_api_url(slug: &str) -> String {
    format!("https://addons.mozilla.org/api/v5/addons/addon/{}/", url_component(slug))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmoAddon {
    pub guid: Option<String>,
    pub slug: Option<String>,
    pub version: Option<String>,
    pub file_url: String,
    pub file_hash: Option<String>,
}

pub fn parse_amo_response(text: &str) -> Result<AmoAddon, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|error| format!("Firefox Add-ons answered with bad JSON: {error}"))?;
    if let Some(detail) = value.get("detail").and_then(|d| d.as_str()) {
        return Err(format!("Firefox Add-ons: {detail}"));
    }
    let version = value.get("current_version").ok_or("Firefox Add-ons answer has no current_version")?;
    let file = version.get("file").or_else(|| version.get("files").and_then(|f| f.get(0))).ok_or("Firefox Add-ons answer has no file")?;
    let file_url = file.get("url").and_then(|u| u.as_str()).ok_or("Firefox Add-ons answer has no file url")?.to_string();
    Ok(AmoAddon {
        guid: value.get("guid").and_then(|g| g.as_str()).map(str::to_string),
        slug: value.get("slug").and_then(|g| g.as_str()).map(str::to_string),
        version: version.get("version").and_then(|g| g.as_str()).map(str::to_string),
        file_url,
        file_hash: file.get("hash").and_then(|g| g.as_str()).map(str::to_string),
    })
}

pub fn amo_lookup(slug: &str) -> Result<AmoAddon, String> {
    let bytes = download(&amo_api_url(slug))?;
    parse_amo_response(&String::from_utf8_lossy(&bytes))
}

pub fn direct_download_url(link: &StoreLink) -> Result<String, String> {
    match link.store {
        Store::ChromeWebStore => Ok(chrome_download_url(link.id.as_deref().ok_or("no extension id")?)),
        Store::EdgeAddons => Ok(edge_download_url(link.id.as_deref().ok_or("no extension id")?)),
        Store::OperaAddons => Ok(opera_download_url(link.slug.as_deref().ok_or("no extension name")?)),
        Store::FirefoxAddons => Ok(amo_lookup(link.slug.as_deref().ok_or("no add-on name")?)?.file_url),
    }
}

pub fn resolve_download_url(pasted: &str) -> Result<String, String> {
    direct_download_url(&parse_store_url(pasted)?)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent(format!("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{CHROME_PRODVERSION} Safari/537.36 Mimir"))
        .http_status_as_error(false)
        .build()
        .into()
}

pub fn download(url: &str) -> Result<Vec<u8>, String> {
    let mut response = agent().get(url).call().map_err(|error| format!("download failed: {error}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let body = response.body_mut().with_config().limit(4096).read_to_string().unwrap_or_default();
        let detail: String = body.chars().take(200).collect();
        return Err(format!("the server answered {status} {}", detail.trim()));
    }
    let bytes = response.body_mut().with_config().limit(MAX_DOWNLOAD).read_to_vec().map_err(|error| format!("download failed: {error}"))?;
    if bytes.is_empty() {
        return Err("the server sent an empty file (the extension may not be available for this browser)".into());
    }
    Ok(bytes)
}

pub fn download_from_store(pasted: &str) -> Result<(StoreLink, Vec<u8>), String> {
    let link = parse_store_url(pasted)?;
    let url = direct_download_url(&link)?;
    let bytes = download(&url)?;
    Ok((link, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(entries: &[(&str, &[u8])]) -> Vec<u8> {
        build_zip(entries.iter().map(|(n, d)| (n.to_string(), d.to_vec(), 0o100644u32)).collect())
    }

    fn build_zip(entries: Vec<(String, Vec<u8>, u32)>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, mode) in &entries {
            let offset = out.len() as u32;
            let crc = crc32fast::hash(data);
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&[20, 3, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&(mode << 16).to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("webext-package-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn options() -> InstallOptions {
        InstallOptions { ui_locale: "en_US".into(), ..Default::default() }
    }

    #[test]
    fn id_mapping() {
        let key = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDcBHwzDvyBQ6bDppkIs9MP4ksKqCMyXQ/A52JivHZKh4YO/9vJsT3oaYhSpDCE9RPocOEQvwsHsFReW2nUEc6OLLyoCFFxIb7KkLGsmfakkut/fFdNJYh0xOTbSN8YvLWcqph09XAY2Y/f0AL7vfO1cuCqtkMt8hFrBGWxDdf9CQIDAQAB";
        assert_eq!(chromium_id_from_key(key).unwrap(), "knldjmfmopnpolahpmmgbagdohdnhkik");
        assert_eq!(chromium_id_from_hash(&[0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0xff]), "abcdefghijklmnopaaaaaaaaaaaaaapp");
        assert!(is_chromium_id("ddkjiahejlhfcafbddmgiahcphecmpfh"));
        assert!(!is_chromium_id("ddkjiahejlhfcafbddmgiahcphecmpfz"));
        let generated = generated_firefox_id("x");
        assert_eq!(generated.len(), 38);
        assert_eq!(generated, generated_firefox_id("x"));
    }

    #[test]
    fn paths() {
        assert!(safe_relative_path("../evil").is_err());
        assert!(safe_relative_path("a/../../evil").is_err());
        assert!(safe_relative_path("/etc/passwd").is_err());
        assert!(safe_relative_path("\\windows\\x").is_err());
        assert!(safe_relative_path("C:/x").is_err());
        assert!(safe_relative_path("a\\..\\..\\b").is_err());
        assert_eq!(safe_relative_path("./a/b.js").unwrap(), PathBuf::from("a/b.js"));
        assert_eq!(safe_relative_path("a\\b.js").unwrap(), PathBuf::from("a/b.js"));
    }

    #[test]
    fn rejects_bad_archives() {
        let limits = Limits::default();
        let dir = scratch("bad");
        assert!(extract_zip(&store(&[("../escape.txt", b"x")]), &dir.join("a"), &limits).is_err());
        assert!(extract_zip(&store(&[("/abs.txt", b"x")]), &dir.join("b"), &limits).is_err());
        let link = build_zip(vec![("link".into(), b"/etc/passwd".to_vec(), 0o120777)]);
        assert!(extract_zip(&link, &dir.join("c"), &limits).unwrap_err().contains("symbolic link"));
        let small = Limits { max_files: 1, ..Limits::default() };
        assert!(extract_zip(&store(&[("a", b"1"), ("b", b"2")]), &dir.join("d"), &small).is_err());
        let tiny = Limits { max_total_bytes: 3, ..Limits::default() };
        assert!(extract_zip(&store(&[("a", b"1234")]), &dir.join("e"), &tiny).is_err());
        let mut corrupt = store(&[("a.txt", b"hello")]);
        corrupt[30 + 5] = b'j';
        assert!(extract_zip(&corrupt, &dir.join("f"), &limits).unwrap_err().contains("CRC"));
        assert!(!dir.join("escape.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deflate_entries() {
        use std::io::Write;
        let data = b"deflated content deflated content deflated content".to_vec();
        let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&data).unwrap();
        let compressed = encoder.finish().unwrap();
        let mut zip = store(&[("f.txt", &compressed)]);
        zip[8] = 8;
        let crc = crc32fast::hash(&data).to_le_bytes();
        zip[14..18].copy_from_slice(&crc);
        zip[22..26].copy_from_slice(&(data.len() as u32).to_le_bytes());
        let cd = zip.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        zip[cd + 10] = 8;
        zip[cd + 16..cd + 20].copy_from_slice(&crc);
        zip[cd + 24..cd + 28].copy_from_slice(&(data.len() as u32).to_le_bytes());
        let archive = ZipArchive::open(&zip).unwrap();
        assert_eq!(archive.read(&archive.entries[0], 1000).unwrap(), data);
        assert!(archive.read(&archive.entries[0], 10).is_err());
    }

    #[test]
    fn install_zip_chromium_and_firefox() {
        let root = scratch("install");
        let manifest = br#"{"manifest_version": 3, "name": "__MSG_n__", "version": "1.0", "default_locale": "en", "background": {"service_worker": "sw.js"}, "action": {"default_popup": "missing.html"}}"#;
        let zip = store(&[("manifest.json", manifest), ("sw.js", b"1"), ("_locales/en/messages.json", br#"{"n": {"message": "Zipped"}}"#)]);
        let installed = install_bytes(&zip, &root, &options()).unwrap();
        assert_eq!(installed.kind, Kind::Chromium);
        assert_eq!(installed.format, Format::Zip);
        assert_eq!(installed.manifest.name, "Zipped");
        assert!(is_chromium_id(&installed.id));
        assert!(installed.dir.join("sw.js").is_file());
        assert!(installed.warnings.iter().any(|w| w.contains("missing.html")));
        let again = install_bytes(&zip, &root, &options()).unwrap();
        assert_eq!(again.id, installed.id);
        let no_replace = InstallOptions { replace: false, ..options() };
        assert!(install_bytes(&zip, &root, &no_replace).is_err());

        let ff = br#"{"manifest_version": 2, "name": "Fox", "version": "1", "browser_specific_settings": {"gecko": {"id": "fox@example.com"}}}"#;
        let installed = install_bytes_with_hint(&store(&[("manifest.json", ff)]), Some("xpi"), &root, &options()).unwrap();
        assert_eq!(installed.id, "fox@example.com");
        assert_eq!(installed.family, Family::Firefox);
        assert_eq!(installed.signature, SignatureStatus::Unsigned);
        assert!(root.join("fox@example.com/manifest.json").is_file());

        let nested = store(&[("ext/manifest.json", br#"{"manifest_version": 2, "name": "Nested", "version": "1"}"#)]);
        let installed = install_bytes(&nested, &root, &options()).unwrap();
        assert_eq!(installed.manifest.name, "Nested");
        assert!(!fs::read_dir(&root).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".staging")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_unpacked_dir() {
        let dir = scratch("unpacked");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest.json"), br#"{"manifest_version": 3, "name": "U", "version": "1"}"#).unwrap();
        let installed = install_unpacked(&dir, &options()).unwrap();
        assert_eq!(installed.kind, Kind::Unpacked);
        assert_eq!(installed.id, chromium_id_from_path(&dir));
        let mut path_hash = Sha256::new();
        path_hash.update(fs::canonicalize(&dir).unwrap().to_str().unwrap().as_bytes());
        assert_eq!(installed.id, chromium_id_from_hash(&path_hash.finalize()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn crx3_header_round_trip() {
        fn field(number: u64, data: &[u8]) -> Vec<u8> {
            let mut out = Vec::new();
            let mut tag = (number << 3) | 2;
            loop {
                let byte = (tag & 0x7f) as u8;
                tag >>= 7;
                if tag == 0 {
                    out.push(byte);
                    break;
                }
                out.push(byte | 0x80);
            }
            let mut len = data.len() as u64;
            loop {
                let byte = (len & 0x7f) as u8;
                len >>= 7;
                if len == 0 {
                    out.push(byte);
                    break;
                }
                out.push(byte | 0x80);
            }
            out.extend_from_slice(data);
            out
        }
        let key = b"not really a key".to_vec();
        let digest = Sha256::digest(&key);
        let mut proof = field(1, &key);
        proof.extend(field(2, b"sig"));
        let mut header = field(2, &proof);
        header.extend(field(10000, &field(1, &digest[..16])));
        let mut crx = b"Cr24".to_vec();
        crx.extend_from_slice(&3u32.to_le_bytes());
        crx.extend_from_slice(&(header.len() as u32).to_le_bytes());
        crx.extend_from_slice(&header);
        crx.extend(store(&[("manifest.json", br#"{"manifest_version": 3, "name": "C", "version": "1"}"#)]));
        let info = parse_crx(&crx).unwrap();
        assert_eq!(info.crx_id.as_deref(), Some(chromium_id_from_public_key(&key).as_str()));
        assert_eq!(info.developer_key.as_deref(), Some(key.as_slice()));
        assert!(matches!(info.signature, SignatureStatus::Invalid(_)));
        let root = scratch("crx");
        assert!(install_bytes(&crx, &root, &options()).is_err());
        let lax = InstallOptions { require_valid_signature: false, ..options() };
        let installed = install_bytes(&crx, &root, &lax).unwrap();
        assert_eq!(installed.id, chromium_id_from_public_key(&key));
        assert_eq!(installed.format, Format::Crx3);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn store_links() {
        let link = parse_store_url("https://chromewebstore.google.com/detail/ublock-origin-lite/ddkjiahejlhfcafbddmgiahcphecmpfh?hl=en").unwrap();
        assert_eq!(link.store, Store::ChromeWebStore);
        assert_eq!(link.id.as_deref(), Some("ddkjiahejlhfcafbddmgiahcphecmpfh"));
        assert_eq!(link.slug.as_deref(), Some("ublock-origin-lite"));
        let link = parse_store_url("https://chrome.google.com/webstore/detail/dark-reader/eimadpbcbfnmbkopoojfekhnkhdbieeh").unwrap();
        assert_eq!(link.id.as_deref(), Some("eimadpbcbfnmbkopoojfekhnkhdbieeh"));
        let link = parse_store_url("chromewebstore.google.com/detail/eimadpbcbfnmbkopoojfekhnkhdbieeh").unwrap();
        assert_eq!(link.id.as_deref(), Some("eimadpbcbfnmbkopoojfekhnkhdbieeh"));
        let link = parse_store_url("https://microsoftedge.microsoft.com/addons/detail/ublock-origin/odfafepnkmbhccpbejgmiehpchacaeak").unwrap();
        assert_eq!(link.store, Store::EdgeAddons);
        assert!(edge_download_url(link.id.as_deref().unwrap()).contains("odfafepnkmbhccpbejgmiehpchacaeak"));
        let link = parse_store_url("https://addons.mozilla.org/en-US/firefox/addon/darkreader/?utm_source=x").unwrap();
        assert_eq!(link.store, Store::FirefoxAddons);
        assert_eq!(link.slug.as_deref(), Some("darkreader"));
        assert_eq!(link.family(), Family::Firefox);
        let link = parse_store_url("https://addons.mozilla.org/firefox/addon/multi-account-containers").unwrap();
        assert_eq!(link.slug.as_deref(), Some("multi-account-containers"));
        let link = parse_store_url("https://addons.opera.com/en/extensions/details/dark-reader/").unwrap();
        assert_eq!(link.store, Store::OperaAddons);
        assert_eq!(opera_download_url("dark-reader"), "https://addons.opera.com/extensions/download/dark-reader/");
        assert_eq!(parse_store_url("ddkjiahejlhfcafbddmgiahcphecmpfh").unwrap().store, Store::ChromeWebStore);
        assert!(parse_store_url("https://example.com/x").is_err());
        assert!(parse_store_url("https://chromewebstore.google.com/category/extensions").is_err());
        let url = chrome_download_url("ddkjiahejlhfcafbddmgiahcphecmpfh");
        assert!(url.starts_with("https://clients2.google.com/service/update2/crx?response=redirect&prodversion="));
        assert!(url.contains("acceptformat=crx2,crx3") && url.contains("x=id%3Dddkjiahejlhfcafbddmgiahcphecmpfh%26"));
        assert_eq!(amo_api_url("darkreader"), "https://addons.mozilla.org/api/v5/addons/addon/darkreader/");
        assert_eq!(percent_decode("a%20b"), "a b");
    }

    #[test]
    fn signer_id_from_local_samples() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../experiments/ext-samples");
        for (file, id) in [("dark-reader-amo.xpi", "addon@darkreader.org"), ("multi-account-containers-amo.xpi", "@testpilot-containers")] {
            let Ok(bytes) = fs::read(samples.join(file)) else { continue };
            let archive = ZipArchive::open(&bytes).unwrap();
            assert_eq!(mozilla_signer_id(&archive).as_deref(), Some(id));
        }
    }

    #[test]
    fn amo_json() {
        let addon = parse_amo_response(r#"{"guid": "addon@darkreader.org", "slug": "darkreader", "current_version": {"version": "4.9.99", "file": {"url": "https://addons.mozilla.org/firefox/downloads/file/1/x.xpi", "hash": "sha256:ab"}}}"#).unwrap();
        assert_eq!(addon.guid.as_deref(), Some("addon@darkreader.org"));
        assert!(addon.file_url.ends_with(".xpi"));
        assert!(parse_amo_response(r#"{"detail": "Not found."}"#).is_err());
    }
}
