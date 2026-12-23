// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use sha2::Digest;
use suppaftp::list::PosixPexQuery;
use suppaftp::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use suppaftp::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use suppaftp::rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use suppaftp::{RustlsConnector, RustlsFtpStream};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::oneshot;

use crate::netproxy::{self, Proxy};
use crate::remote::{self, Ask, Asker, Profile, Protocol, Question};
use crate::sitecfg::{ProxyKind, TransferMode, clean_host};
use crate::ssh;
use crate::transferq::{self, Queue};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub modified_text: String,
    pub mode: Option<u32>,
}

impl Entry {
    pub fn new(name: String, dir: bool, link: bool, size: u64, modified: Option<SystemTime>) -> Self {
        let modified_text = modified.map(format_time).unwrap_or_default();
        Self { name, dir, link, size, modified, modified_text, mode: None }
    }

    pub fn with_mode(mut self, mode: Option<u32>) -> Self {
        self.mode = mode.map(|mode| mode & 0o7777);
        self
    }
}

pub fn mode_text(mode: u32) -> String {
    let mut out = String::with_capacity(9);
    for shift in [6u32, 3, 0] {
        let bits = (mode >> shift) & 7;
        out.push(if bits & 4 != 0 { 'r' } else { '-' });
        out.push(if bits & 2 != 0 { 'w' } else { '-' });
        out.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    out
}

pub fn format_time(time: SystemTime) -> String {
    jiff::Timestamp::try_from(time)
        .map(|stamp| stamp.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

pub fn parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/".into(),
        Some((head, _)) => head.to_string(),
        None => "/".into(),
    }
}

pub type Progress<'a> = &'a mut dyn FnMut(u64) -> bool;

pub trait Fs: Send {
    fn home(&mut self) -> Result<String, String>;
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, String>;
    fn stat(&mut self, path: &str) -> Option<Entry>;
    fn mkdir(&mut self, path: &str) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
    fn remove_file(&mut self, path: &str) -> Result<(), String>;
    fn remove_dir(&mut self, path: &str) -> Result<(), String>;
    fn chmod(&mut self, path: &str, mode: u32) -> Result<(), String>;
    fn download(&mut self, remote: &str, local: &Path, offset: u64, progress: Progress) -> Result<(), String>;
    fn upload(&mut self, local: &Path, remote: &str, offset: u64, progress: Progress) -> Result<(), String>;
    fn keepalive(&mut self) -> Result<(), String>;
    fn set_modified(&mut self, _path: &str, _time: SystemTime) {}
    fn close(&mut self) {}
}

pub const CANCELLED: &str = "Cancelled";

fn ftp_error(error: suppaftp::FtpError) -> String {
    match error {
        suppaftp::FtpError::UnexpectedResponse(response) => {
            let body = String::from_utf8_lossy(&response.body).trim().to_string();
            if body.is_empty() { format!("The server answered {}", response.status.code()) } else { body }
        },
        other => other.to_string(),
    }
}

#[derive(Debug)]
struct Pinning {
    inner: Arc<rustls_platform_verifier::Verifier>,
    pinned: Option<String>,
    seen: Arc<Mutex<Option<(String, String)>>>,
}

fn fingerprint(certificate: &CertificateDer<'_>) -> String {
    let digest = sha2::Sha256::digest(certificate.as_ref());
    digest.iter().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join(":")
}

impl ServerCertVerifier for Pinning {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, suppaftp::rustls::Error> {
        match self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now) {
            Ok(verified) => Ok(verified),
            Err(error) => {
                let print = fingerprint(end_entity);
                if self.pinned.as_deref() == Some(print.as_str()) {
                    return Ok(ServerCertVerified::assertion());
                }
                let text = error.to_string();
                let problem = if text.contains("CaUsedAsEndEntity") || text.contains("UnknownIssuer") {
                    "it is self-signed or signed by an authority this computer does not trust.".to_string()
                } else if text.contains("NotValidForName") {
                    "it was issued for a different host name.".to_string()
                } else if text.contains("Expired") {
                    "it has expired.".to_string()
                } else if text.contains("NotValidYet") {
                    "it is not valid yet.".to_string()
                } else {
                    text
                };
                if let Ok(mut seen) = self.seen.lock() {
                    *seen = Some((print, problem));
                }
                Err(error)
            },
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, suppaftp::rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, suppaftp::rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn pins_path() -> Option<PathBuf> {
    crate::settings::config_dir().map(|dir| dir.join("known_certificates"))
}

pub fn load_pin(site: &str) -> Option<String> {
    let text = std::fs::read_to_string(pins_path()?).ok()?;
    text.lines().find_map(|line| line.split_once(' ').filter(|(name, _)| *name == site).map(|(_, print)| print.trim().to_string()))
}

pub fn save_pin(site: &str, print: &str) {
    let Some(path) = pins_path() else {
        return;
    };
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut out: String = text.lines().filter(|line| line.split(' ').next() != Some(site)).map(|line| format!("{line}\n")).collect();
    out.push_str(&format!("{site} {print}\n"));
    let _ = crate::settings::write_atomic(&path, &out);
}

enum FtpFailure {
    Untrusted(String, String),
    Login(String),
    Other(String),
}

struct FtpFs {
    stream: RustlsFtpStream,
    mlsd: Option<bool>,
}

#[derive(Clone)]
pub struct FtpLogin {
    pub profile: Profile,
    pub user: String,
    pub password: String,
    pub proxy: Option<Proxy>,
}

fn ftp_open(login: &FtpLogin, pinned: Option<String>) -> Result<FtpFs, FtpFailure> {
    let profile = &login.profile;
    let host = clean_host(&profile.host);
    let port = if profile.port == 0 { 21 } else { profile.port };
    let ftp_proxy = profile.extra.proxy == ProxyKind::FtpUser;
    let (connect_host, connect_port) = if ftp_proxy {
        if profile.extra.proxy_host.trim().is_empty() {
            return Err(FtpFailure::Other("Enter the FTP proxy host in the connection options.".into()));
        }
        (clean_host(&profile.extra.proxy_host), profile.extra.proxy_port)
    } else {
        (host.clone(), port)
    };
    let tcp = netproxy::connect(login.proxy.as_ref(), &connect_host, connect_port, Duration::from_secs(20)).map_err(FtpFailure::Other)?;
    let ipv6 = tcp.peer_addr().map(|address| address.is_ipv6()).unwrap_or(false);
    let mut stream = RustlsFtpStream::connect_with_stream(tcp).map_err(|error| FtpFailure::Other(format!("Could not connect to {host}:{port}: {}", ftp_error(error))))?;
    if let Some(proxy) = login.proxy.clone() {
        let target = connect_host.clone();
        stream = stream.passive_stream_builder(move |address| netproxy::connect(Some(&proxy), &target, address.port(), Duration::from_secs(20)).map_err(|error| suppaftp::FtpError::ConnectionError(std::io::Error::other(error))));
    }
    if profile.protocol == Protocol::Ftps {
        let provider = suppaftp::rustls::crypto::CryptoProvider::get_default().cloned().ok_or_else(|| FtpFailure::Other("TLS is not available".into()))?;
        let inner = rustls_platform_verifier::Verifier::new(provider).map_err(|error| FtpFailure::Other(error.to_string()))?;
        let seen = Arc::new(Mutex::new(None));
        let verifier = Pinning { inner: Arc::new(inner), pinned, seen: seen.clone() };
        let config = ClientConfig::builder().dangerous().with_custom_certificate_verifier(Arc::new(verifier)).with_no_client_auth();
        stream = match stream.into_secure(RustlsConnector::from(Arc::new(config)), &host) {
            Ok(stream) => stream,
            Err(error) => {
                if let Some((print, problem)) = seen.lock().ok().and_then(|mut seen| seen.take()) {
                    return Err(FtpFailure::Untrusted(print, problem));
                }
                return Err(FtpFailure::Other(format!("Could not start TLS: {}", ftp_error(error))));
            },
        };
    }
    if profile.active {
        if login.proxy.is_some() {
            return Err(FtpFailure::Other("Active mode cannot work through a SOCKS or HTTP proxy. Use passive mode.".into()));
        }
        stream = stream.active_mode(Duration::from_secs(30));
    } else if ipv6 {
        stream.set_mode(suppaftp::Mode::ExtendedPassive);
    } else if login.proxy.is_none() {
        stream.set_passive_nat_workaround(true);
    }
    let user = if ftp_proxy {
        let target = if host.contains(':') { format!("[{host}]") } else { host.clone() };
        if port == 21 { format!("{}@{target}", login.user) } else { format!("{}@{target}:{port}", login.user) }
    } else {
        login.user.clone()
    };
    if let Err(error) = stream.login(user.as_str(), login.password.as_str()) {
        return Err(match error {
            suppaftp::FtpError::UnexpectedResponse(_) => FtpFailure::Login(ftp_error(error)),
            other => FtpFailure::Other(ftp_error(other)),
        });
    }
    let kind = if profile.extra.mode == TransferMode::Ascii { suppaftp::types::FileType::Ascii(suppaftp::types::FormatControl::Default) } else { suppaftp::types::FileType::Binary };
    stream.transfer_type(kind).map_err(|error| FtpFailure::Other(ftp_error(error)))?;
    Ok(FtpFs { stream, mlsd: None })
}

fn parse_line(line: &str) -> Option<suppaftp::list::File> {
    suppaftp::list::ListParser::parse_posix(line)
        .ok()
        .or_else(|| suppaftp::list::ListParser::parse_dos(line).ok())
        .or_else(|| suppaftp::list::ListParser::parse_mlsd(line).ok())
}

fn ftp_mode(file: &suppaftp::list::File) -> u32 {
    let mut mode = 0;
    for (shift, who) in [(6, PosixPexQuery::Owner), (3, PosixPexQuery::Group), (0, PosixPexQuery::Others)] {
        let mut bits = 0;
        if file.can_read(who) {
            bits |= 4;
        }
        if file.can_write(who) {
            bits |= 2;
        }
        if file.can_execute(who) {
            bits |= 1;
        }
        mode |= bits << shift;
    }
    mode
}

fn open_local_for_write(local: &Path, offset: u64) -> Result<std::fs::File, String> {
    if offset == 0 {
        return std::fs::File::create(local).map_err(|error| format!("Could not create {}: {error}", local.display()));
    }
    let mut file = std::fs::OpenOptions::new().write(true).open(local).map_err(|error| format!("Could not open {}: {error}", local.display()))?;
    file.set_len(offset).map_err(|error| error.to_string())?;
    file.seek(SeekFrom::Start(offset)).map_err(|error| error.to_string())?;
    Ok(file)
}

fn open_local_for_read(local: &Path, offset: u64) -> Result<std::fs::File, String> {
    let mut file = std::fs::File::open(local).map_err(|error| format!("Could not read {}: {error}", local.display()))?;
    if offset > 0 {
        file.seek(SeekFrom::Start(offset)).map_err(|error| error.to_string())?;
    }
    Ok(file)
}

impl Fs for FtpFs {
    fn home(&mut self) -> Result<String, String> {
        self.stream.pwd().map_err(ftp_error)
    }

    fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        let mut lines = None;
        if self.mlsd != Some(false) {
            match self.stream.mlsd(Some(path)) {
                Ok(found) => {
                    self.mlsd = Some(true);
                    lines = Some((found, true));
                },
                Err(error) => {
                    if self.mlsd == Some(true) {
                        return Err(ftp_error(error));
                    }
                    self.mlsd = Some(false);
                },
            }
        }
        let (lines, mlsx) = match lines {
            Some(found) => found,
            None => (self.stream.list(Some(path)).map_err(ftp_error)?, false),
        };
        let mut entries = Vec::new();
        for line in lines {
            let parsed = if mlsx { suppaftp::list::ListParser::parse_mlsd(&line).ok() } else { parse_line(&line) };
            let Some(file) = parsed else {
                continue;
            };
            let name = file.name().to_string();
            if name == "." || name == ".." || name.is_empty() {
                continue;
            }
            let link = file.is_symlink();
            let mode = ftp_mode(&file);
            entries.push(Entry::new(name, file.is_directory(), link, file.size() as u64, Some(file.modified())).with_mode((mode != 0).then_some(mode)));
        }
        Ok(entries)
    }

    fn stat(&mut self, path: &str) -> Option<Entry> {
        let size = self.stream.size(path).ok()? as u64;
        let modified = self.stream.mdtm(path).ok().and_then(|time| time.to_string().parse::<jiff::civil::DateTime>().ok()).and_then(|time| time.to_zoned(jiff::tz::TimeZone::UTC).ok()).map(|zoned| SystemTime::from(zoned.timestamp()));
        Some(Entry::new(remote::file_name(Path::new(path)), false, false, size, modified))
    }

    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        self.stream.mkdir(path).map_err(ftp_error)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.stream.rename(from, to).map_err(ftp_error)
    }

    fn remove_file(&mut self, path: &str) -> Result<(), String> {
        self.stream.rm(path).map_err(ftp_error)
    }

    fn remove_dir(&mut self, path: &str) -> Result<(), String> {
        self.stream.rmdir(path).map_err(ftp_error)
    }

    fn chmod(&mut self, path: &str, mode: u32) -> Result<(), String> {
        self.stream.site(format!("CHMOD {:o} {path}", mode & 0o7777)).map(|_| ()).map_err(ftp_error)
    }

    fn download(&mut self, remote: &str, local: &Path, offset: u64, progress: Progress) -> Result<(), String> {
        let mut file = open_local_for_write(local, offset)?;
        if offset > 0 {
            self.stream.resume_transfer(offset as usize).map_err(ftp_error)?;
        }
        let mut stream = self.stream.retr_as_stream(remote).map_err(ftp_error)?;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let count = match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) => return Err(error.to_string()),
            };
            file.write_all(&buffer[..count]).map_err(|error| error.to_string())?;
            if !progress(count as u64) {
                let _ = self.stream.abort(stream);
                return Err(CANCELLED.into());
            }
        }
        stream.finish().map_err(ftp_error)
    }

    fn upload(&mut self, local: &Path, remote: &str, offset: u64, progress: Progress) -> Result<(), String> {
        let mut file = open_local_for_read(local, offset)?;
        let mut stream = if offset > 0 { self.stream.append_with_stream(remote).map_err(ftp_error)? } else { self.stream.put_with_stream(remote).map_err(ftp_error)? };
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            stream.write_all(&buffer[..count]).map_err(|error| error.to_string())?;
            if !progress(count as u64) {
                let _ = self.stream.abort(stream);
                return Err(CANCELLED.into());
            }
        }
        stream.finish().map_err(ftp_error)
    }

    fn keepalive(&mut self) -> Result<(), String> {
        self.stream.noop().map_err(ftp_error)
    }

    fn close(&mut self) {
        let _ = self.stream.quit();
    }
}

struct SftpFs {
    sftp: SftpSession,
    _conn: Arc<ssh::Conn>,
}

fn block<F: std::future::Future>(future: F) -> F::Output {
    remote::runtime().block_on(future)
}

fn sftp_time(seconds: Option<u32>) -> Option<SystemTime> {
    seconds.map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds as u64))
}

impl Fs for SftpFs {
    fn home(&mut self) -> Result<String, String> {
        block(self.sftp.canonicalize(".")).map_err(|error| error.to_string())
    }

    fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        let entries = block(self.sftp.read_dir(path)).map_err(|error| error.to_string())?;
        let mut out = Vec::new();
        for entry in entries {
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let metadata = entry.metadata();
            let link = entry.file_type().is_symlink();
            let mut dir = metadata.is_dir();
            let mut size = metadata.size.unwrap_or(0);
            let mut modified = sftp_time(metadata.mtime);
            let mut mode = metadata.permissions;
            if link {
                if let Ok(target) = block(self.sftp.metadata(join(path, &name))) {
                    dir = target.is_dir();
                    size = target.size.unwrap_or(size);
                    modified = sftp_time(target.mtime).or(modified);
                    mode = target.permissions.or(mode);
                }
            }
            out.push(Entry::new(name, dir, link, size, modified).with_mode(mode));
        }
        Ok(out)
    }

    fn stat(&mut self, path: &str) -> Option<Entry> {
        let metadata = block(self.sftp.metadata(path)).ok()?;
        Some(Entry::new(remote::file_name(Path::new(path)), metadata.is_dir(), false, metadata.size.unwrap_or(0), sftp_time(metadata.mtime)).with_mode(metadata.permissions))
    }

    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        block(self.sftp.create_dir(path)).map_err(|error| error.to_string())
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        block(self.sftp.rename(from, to)).map_err(|error| error.to_string())
    }

    fn remove_file(&mut self, path: &str) -> Result<(), String> {
        block(self.sftp.remove_file(path)).map_err(|error| error.to_string())
    }

    fn remove_dir(&mut self, path: &str) -> Result<(), String> {
        block(self.sftp.remove_dir(path)).map_err(|error| error.to_string())
    }

    fn chmod(&mut self, path: &str, mode: u32) -> Result<(), String> {
        let mut attributes = FileAttributes::empty();
        attributes.permissions = Some(mode & 0o7777);
        block(self.sftp.set_metadata(path, attributes)).map_err(|error| error.to_string())
    }

    fn download(&mut self, remote: &str, local: &Path, offset: u64, progress: Progress) -> Result<(), String> {
        let mut file = open_local_for_write(local, offset)?;
        let sftp = &self.sftp;
        block(async move {
            let mut source = sftp.open(remote).await.map_err(|error| error.to_string())?;
            if offset > 0 {
                source.seek(SeekFrom::Start(offset)).await.map_err(|error| error.to_string())?;
            }
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                let count = source.read(&mut buffer).await.map_err(|error| error.to_string())?;
                if count == 0 {
                    break;
                }
                file.write_all(&buffer[..count]).map_err(|error| error.to_string())?;
                if !progress(count as u64) {
                    let _ = source.shutdown().await;
                    return Err(CANCELLED.to_string());
                }
            }
            let _ = source.shutdown().await;
            Ok(())
        })
    }

    fn upload(&mut self, local: &Path, remote: &str, offset: u64, progress: Progress) -> Result<(), String> {
        let mut file = open_local_for_read(local, offset)?;
        let sftp = &self.sftp;
        block(async move {
            let mut target = if offset > 0 {
                let mut target = sftp.open_with_flags(remote, OpenFlags::WRITE | OpenFlags::CREATE).await.map_err(|error| error.to_string())?;
                target.seek(SeekFrom::Start(offset)).await.map_err(|error| error.to_string())?;
                target
            } else {
                sftp.create(remote).await.map_err(|error| error.to_string())?
            };
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
                if count == 0 {
                    break;
                }
                target.write_all(&buffer[..count]).await.map_err(|error| error.to_string())?;
                if !progress(count as u64) {
                    let _ = target.shutdown().await;
                    return Err(CANCELLED.to_string());
                }
            }
            target.shutdown().await.map_err(|error| error.to_string())
        })
    }

    fn keepalive(&mut self) -> Result<(), String> {
        if self._conn.closed() { Err("The SSH connection has closed.".into()) } else { Ok(()) }
    }

    fn set_modified(&mut self, path: &str, time: SystemTime) {
        if let Ok(seconds) = time.duration_since(SystemTime::UNIX_EPOCH) {
            let mut attributes = FileAttributes::empty();
            attributes.mtime = Some(seconds.as_secs() as u32);
            attributes.atime = Some(seconds.as_secs() as u32);
            let _ = block(self.sftp.set_metadata(path, attributes));
        }
    }

    fn close(&mut self) {
        let _ = block(async { tokio::time::timeout(Duration::from_millis(300), self.sftp.close()).await });
    }
}

pub enum Connector {
    Ftp(FtpLogin),
    Sftp(Arc<ssh::Conn>),
}

impl Connector {
    pub fn open(&self) -> Result<Box<dyn Fs>, String> {
        match self {
            Connector::Ftp(login) => {
                let site = format!("{}:{}", clean_host(&login.profile.host), login.profile.port);
                match ftp_open(login, load_pin(&site)) {
                    Ok(fs) => Ok(Box::new(fs)),
                    Err(FtpFailure::Untrusted(_, problem)) => Err(format!("The certificate is not trusted: {problem}")),
                    Err(FtpFailure::Login(error) | FtpFailure::Other(error)) => Err(error),
                }
            },
            Connector::Sftp(conn) => {
                if conn.closed() {
                    return Err("The SSH connection has closed.".into());
                }
                let sftp = block(ssh::open_sftp(conn.handle()))?;
                Ok(Box::new(SftpFs { sftp, _conn: conn.clone() }))
            },
        }
    }
}

fn ask(asker: &Asker, question: Ask) -> Option<String> {
    asker(question).blocking_recv().ok().flatten()
}

fn ftp_proxy(profile: &Profile, asker: &Asker) -> Result<Option<Proxy>, String> {
    if !matches!(profile.extra.proxy, ProxyKind::Socks5 | ProxyKind::Http) {
        return Ok(None);
    }
    if profile.extra.proxy_host.trim().is_empty() {
        return Err("Enter the proxy host in the connection options.".into());
    }
    let mut password = String::new();
    if !profile.extra.proxy_user.trim().is_empty() {
        let account = crate::secrets::proxy_account(profile);
        password = match crate::secrets::load(&account) {
            Some(found) => found,
            None => {
                let typed = ask(asker, Ask::Secret { title: "Proxy password".into(), prompt: format!("Password for {} on the proxy {}", profile.extra.proxy_user.trim(), profile.extra.proxy_host.trim()), echo: false })
                    .ok_or("Sign-in was cancelled.")?;
                if profile.extra.remember {
                    let _ = crate::secrets::save(&account, &typed);
                }
                typed
            },
        };
    }
    Ok(Proxy::from_extra(&profile.extra, password))
}

pub fn connect(profile: &Profile, password: Option<String>, asker: &Asker, status: &(dyn Fn(String) + Send + Sync)) -> Result<(Box<dyn Fs>, Connector), String> {
    match profile.protocol {
        Protocol::Sftp | Protocol::Ssh => {
            let conn = block(ssh::connect_shared(profile, password, asker.clone(), status))?;
            status("Starting SFTP...".into());
            let sftp = block(ssh::open_sftp(conn.handle()))?;
            Ok((Box::new(SftpFs { sftp, _conn: conn.clone() }), Connector::Sftp(conn)))
        },
        Protocol::Ftp | Protocol::Ftps => {
            let host = clean_host(&profile.host);
            let site = format!("{host}:{}", profile.port);
            let user = if profile.user.trim().is_empty() { "anonymous".to_string() } else { profile.user.trim().to_string() };
            let proxy = ftp_proxy(profile, asker)?;
            let account = crate::secrets::account(profile);
            let mut from_keyring = false;
            let mut password = match password.filter(|password| !password.is_empty()) {
                Some(password) => password,
                None if user == "anonymous" || user == "ftp" => "mimir@".to_string(),
                None => match crate::secrets::load(&account).filter(|_| profile.extra.remember) {
                    Some(found) => {
                        from_keyring = true;
                        found
                    },
                    None => ask(asker, Ask::Secret { title: "Password".into(), prompt: format!("Password for {user} on {host}"), echo: false }).ok_or("Sign-in was cancelled.")?,
                },
            };
            let mut attempts = 0;
            loop {
                status(match &proxy {
                    Some(proxy) => format!("Connecting to {host} through {}...", proxy.label()),
                    None => format!("Connecting to {host}..."),
                });
                let login = FtpLogin { profile: profile.clone(), user: user.clone(), password: password.clone(), proxy: proxy.clone() };
                match ftp_open(&login, load_pin(&site)) {
                    Ok(fs) => {
                        if profile.extra.remember && !from_keyring && user != "anonymous" {
                            let _ = crate::secrets::save(&account, &password);
                        }
                        return Ok((Box::new(fs), Connector::Ftp(login)));
                    },
                    Err(FtpFailure::Untrusted(print, problem)) => {
                        let answer = ask(asker, Ask::Certificate { host: site.clone(), fingerprint: print.clone(), problem });
                        if answer.as_deref() != Some("save") {
                            return Err("The certificate was not trusted, so Mimir did not connect.".into());
                        }
                        save_pin(&site, &print);
                    },
                    Err(FtpFailure::Login(error)) => {
                        attempts += 1;
                        from_keyring = false;
                        if attempts >= 3 {
                            return Err(format!("Could not sign in: {error}"));
                        }
                        password = ask(asker, Ask::Secret { title: "Password".into(), prompt: format!("Sign-in failed ({error}). Password for {user} on {host}"), echo: false }).ok_or("Sign-in was cancelled.")?;
                    },
                    Err(FtpFailure::Other(error)) => return Err(error),
                }
            }
        },
        _ => Err("Not a file transfer protocol.".into()),
    }
}

pub enum Job {
    List(String),
    Mkdir(String),
    Rename(String, String),
    Delete(Vec<(String, bool)>),
    Chmod { paths: Vec<String>, mode: u32, recursive: bool },
    Edit { remote: String, local: PathBuf },
    SaveBack { local: PathBuf, remote: String },
    Find { root: String, pattern: String, stop: Arc<AtomicBool> },
}

pub struct Found {
    pub path: String,
    pub entry: Entry,
}

pub enum Note {
    Status(String),
    Connected { home: String },
    Listing { path: String, entries: Vec<Entry> },
    ListFailed { path: String, error: String },
    Error(String),
    Info(String),
    Changed,
    Ask(Question),
    Opened { local: PathBuf, remote: String },
    Closed(Option<String>),
    Found(Vec<Found>),
    FindDone { error: Option<String>, scanned: usize },
    Transferred { upload: bool, local_dir: PathBuf, remote_dir: String },
}

#[derive(Clone)]
pub struct Out(mpsc::Sender<Note>);

impl Out {
    pub fn send(&self, note: Note) {
        let _ = self.0.send(note);
        remote::wake();
    }
}

pub struct Session {
    pub jobs: mpsc::Sender<Job>,
    pub notes: mpsc::Receiver<Note>,
}

pub fn start(profile: Profile, password: Option<String>, queue: Queue) -> Session {
    let (jobs, job_rx) = mpsc::channel::<Job>();
    let (note_tx, notes) = mpsc::channel();
    let out = Out(note_tx);
    let worker_queue = queue;
    let _ = std::thread::Builder::new().name("mimir-files".into()).spawn(move || {
        let asker_out = out.clone();
        let asker: Asker = Arc::new(move |question: Ask| {
            let (reply, answer) = oneshot::channel();
            asker_out.send(Note::Ask(Question::new(question, reply)));
            answer
        });
        let status_out = out.clone();
        let status = move |text: String| status_out.send(Note::Status(text));
        let (mut fs, connector) = match connect(&profile, password, &asker, &status) {
            Ok(found) => found,
            Err(error) => {
                out.send(Note::Closed(Some(error)));
                return;
            },
        };
        let home = if profile.path.trim().is_empty() { fs.home().unwrap_or_else(|_| "/".into()) } else { profile.path.trim().to_string() };
        out.send(Note::Connected { home });
        let connector = Arc::new(connector);
        let keepalive = Duration::from_secs(profile.extra.keepalive.max(1) as u64);
        let use_keepalive = profile.extra.keepalive > 0;
        transferq::spawn_workers(worker_queue.clone(), connector.clone(), out.clone(), keepalive, use_keepalive);
        let mut last = Instant::now();
        loop {
            let job = match job_rx.recv_timeout(Duration::from_secs(1)) {
                Ok(job) => job,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if use_keepalive && last.elapsed() >= keepalive {
                        last = Instant::now();
                        if let Err(error) = fs.keepalive() {
                            match connector.open() {
                                Ok(fresh) => {
                                    fs.close();
                                    fs = fresh;
                                },
                                Err(_) => {
                                    out.send(Note::Closed(Some(format!("The connection was lost: {error}"))));
                                    break;
                                },
                            }
                        }
                    }
                    continue;
                },
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            last = Instant::now();
            if let Job::Find { root, pattern, stop } = job {
                let connector = connector.clone();
                let out = out.clone();
                let _ = std::thread::Builder::new().name("mimir-find".into()).spawn(move || find(&connector, &root, &pattern, &stop, &out));
                continue;
            }
            if let Err(error) = run_job(fs.as_mut(), job, &out) {
                out.send(Note::Error(error.clone()));
                if fs.keepalive().is_err() {
                    match connector.open() {
                        Ok(fresh) => {
                            fs.close();
                            fs = fresh;
                        },
                        Err(_) => {
                            out.send(Note::Closed(Some(format!("The connection was lost: {error}"))));
                            break;
                        },
                    }
                }
            }
        }
        worker_queue.shutdown();
        fs.close();
    });
    Session { jobs, notes }
}

fn chmod_tree(fs: &mut dyn Fs, path: &str, mode: u32, depth: usize) -> Result<(), String> {
    fs.chmod(path, mode).map_err(|error| format!("Could not change {path}: {error}"))?;
    if depth > 32 {
        return Ok(());
    }
    if let Ok(entries) = fs.list(path) {
        for entry in entries {
            let child = join(path, &entry.name);
            if entry.dir && !entry.link {
                chmod_tree(fs, &child, mode, depth + 1)?;
            } else if !entry.link {
                fs.chmod(&child, mode).map_err(|error| format!("Could not change {child}: {error}"))?;
            }
        }
    }
    Ok(())
}

fn run_job(fs: &mut dyn Fs, job: Job, out: &Out) -> Result<(), String> {
    match job {
        Job::List(path) => match fs.list(&path) {
            Ok(entries) => out.send(Note::Listing { path, entries }),
            Err(error) => out.send(Note::ListFailed { path, error }),
        },
        Job::Mkdir(path) => {
            fs.mkdir(&path).map_err(|error| format!("Could not create {path}: {error}"))?;
            out.send(Note::Changed);
        },
        Job::Rename(from, to) => {
            fs.rename(&from, &to).map_err(|error| format!("Could not rename {from}: {error}"))?;
            out.send(Note::Changed);
        },
        Job::Delete(items) => {
            let result = items.iter().try_for_each(|(path, dir)| if *dir { remove_tree(fs, path) } else { fs.remove_file(path).map_err(|error| format!("Could not delete {path}: {error}")) });
            out.send(Note::Changed);
            result?;
        },
        Job::Chmod { paths, mode, recursive } => {
            let result = paths.iter().try_for_each(|path| if recursive { chmod_tree(fs, path, mode, 0) } else { fs.chmod(path, mode).map_err(|error| format!("Could not change {path}: {error}")) });
            out.send(Note::Changed);
            result?;
            out.send(Note::Info(format!("Permissions set to {:o}.", mode)));
        },
        Job::Edit { remote, local } => {
            if let Some(dir) = local.parent() {
                std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
            }
            fs.download(&remote, &local, 0, &mut |_| true).map_err(|error| format!("Could not open {remote}: {error}"))?;
            out.send(Note::Opened { local, remote });
        },
        Job::SaveBack { local, remote } => {
            fs.upload(&local, &remote, 0, &mut |_| true).map_err(|error| format!("Could not save {remote} to the server: {error}"))?;
            out.send(Note::Info(format!("Saved {} to the server.", remote::file_name(Path::new(&remote)))));
            out.send(Note::Changed);
        },
        Job::Find { .. } => {},
    }
    Ok(())
}

pub fn remove_tree(fs: &mut dyn Fs, path: &str) -> Result<(), String> {
    for entry in fs.list(path)? {
        let child = join(path, &entry.name);
        if entry.dir && !entry.link {
            remove_tree(fs, &child)?;
        } else {
            fs.remove_file(&child).map_err(|error| format!("Could not delete {child}: {error}"))?;
        }
    }
    fs.remove_dir(path).map_err(|error| format!("Could not delete {path}: {error}"))
}

pub fn wildcard(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if let Some(position) = star {
            p = position + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

pub fn matches_filter(filter: &str, name: &str) -> bool {
    let patterns: Vec<&str> = filter.split([';', ',', ' ']).map(str::trim).filter(|part| !part.is_empty()).collect();
    if patterns.is_empty() {
        return true;
    }
    let (exclude, include): (Vec<&str>, Vec<&str>) = patterns.into_iter().partition(|pattern| pattern.starts_with('!'));
    if exclude.iter().any(|pattern| wildcard(&pattern[1..], name)) {
        return false;
    }
    include.is_empty() || include.iter().any(|pattern| if pattern.contains(['*', '?']) { wildcard(pattern, name) } else { name.to_lowercase().contains(&pattern.to_lowercase()) })
}

fn find(connector: &Connector, root: &str, pattern: &str, stop: &AtomicBool, out: &Out) {
    let mut fs = match connector.open() {
        Ok(fs) => fs,
        Err(error) => {
            out.send(Note::FindDone { error: Some(error), scanned: 0 });
            return;
        },
    };
    let pattern = if pattern.contains(['*', '?']) { pattern.to_string() } else { format!("*{pattern}*") };
    let mut pending = vec![(root.to_string(), 0usize)];
    let mut scanned = 0usize;
    let mut found = 0usize;
    let mut batch = Vec::new();
    let mut last = Instant::now();
    let mut error = None;
    while let Some((dir, depth)) = pending.pop() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let entries = match fs.list(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        scanned += 1;
        for entry in entries {
            let path = join(&dir, &entry.name);
            if wildcard(&pattern, &entry.name) {
                found += 1;
                batch.push(Found { path: path.clone(), entry: entry.clone() });
            }
            if entry.dir && !entry.link && depth < 40 {
                pending.push((path, depth + 1));
            }
        }
        if found >= 5000 {
            error = Some("Stopped after 5000 matches.".to_string());
            break;
        }
        if last.elapsed() >= Duration::from_millis(250) && !batch.is_empty() {
            last = Instant::now();
            out.send(Note::Found(std::mem::take(&mut batch)));
        }
    }
    if !batch.is_empty() {
        out.send(Note::Found(batch));
    }
    out.send(Note::FindDone { error, scanned });
    fs.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_paths() {
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/home/x", "a"), "/home/x/a");
        assert_eq!(parent("/home/x"), "/home");
        assert_eq!(parent("/home"), "/");
        assert_eq!(parent("/"), "/");
    }

    #[test]
    fn matches_wildcards() {
        assert!(wildcard("*.txt", "notes.TXT"));
        assert!(wildcard("a?c", "abc"));
        assert!(!wildcard("*.txt", "notes.txt.bak"));
        assert!(matches_filter("*.rs;*.toml", "main.rs"));
        assert!(!matches_filter("*.rs;!test*", "test_one.rs"));
        assert!(matches_filter("", "anything"));
        assert!(matches_filter("note", "My Notes.txt"));
        assert_eq!(mode_text(0o754), "rwxr-xr--");
    }
}
