// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use russh::client::Handle;
use russh_sftp::client::SftpSession;
use sha2::Digest;
use suppaftp::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use suppaftp::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use suppaftp::rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use suppaftp::{RustlsConnector, RustlsFtpStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

use crate::remote::{self, Ask, Asker, Profile, Protocol, Question};
use crate::ssh;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub modified_text: String,
}

impl Entry {
    pub fn new(name: String, dir: bool, link: bool, size: u64, modified: Option<SystemTime>) -> Self {
        let modified_text = modified.map(format_time).unwrap_or_default();
        Self { name, dir, link, size, modified, modified_text }
    }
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
    fn mkdir(&mut self, path: &str) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
    fn remove_file(&mut self, path: &str) -> Result<(), String>;
    fn remove_dir(&mut self, path: &str) -> Result<(), String>;
    fn download(&mut self, remote: &str, local: &Path, progress: Progress) -> Result<(), String>;
    fn upload(&mut self, local: &Path, remote: &str, progress: Progress) -> Result<(), String>;
    fn close(&mut self) {}
}

const CANCELLED: &str = "Cancelled";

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

fn load_pin(site: &str) -> Option<String> {
    let text = std::fs::read_to_string(pins_path()?).ok()?;
    text.lines().find_map(|line| line.split_once(' ').filter(|(name, _)| *name == site).map(|(_, print)| print.trim().to_string()))
}

fn save_pin(site: &str, print: &str) {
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

fn ftp_open(profile: &Profile, user: &str, password: &str, pinned: Option<String>) -> Result<FtpFs, FtpFailure> {
    let host = profile.host.trim();
    let port = if profile.port == 0 { 21 } else { profile.port };
    let address = (host, port)
        .to_socket_addrs()
        .map_err(|error| FtpFailure::Other(format!("Could not find {host}: {error}")))?
        .next()
        .ok_or_else(|| FtpFailure::Other(format!("Could not find {host}")))?;
    let mut stream = RustlsFtpStream::connect_timeout(address, Duration::from_secs(20)).map_err(|error| FtpFailure::Other(format!("Could not connect to {host}:{port}: {}", ftp_error(error))))?;
    if profile.protocol == Protocol::Ftps {
        let provider = suppaftp::rustls::crypto::CryptoProvider::get_default().cloned().ok_or_else(|| FtpFailure::Other("TLS is not available".into()))?;
        let inner = rustls_platform_verifier::Verifier::new(provider).map_err(|error| FtpFailure::Other(error.to_string()))?;
        let seen = Arc::new(Mutex::new(None));
        let verifier = Pinning { inner: Arc::new(inner), pinned, seen: seen.clone() };
        let config = ClientConfig::builder().dangerous().with_custom_certificate_verifier(Arc::new(verifier)).with_no_client_auth();
        stream = match stream.into_secure(RustlsConnector::from(Arc::new(config)), host) {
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
        stream = stream.active_mode(Duration::from_secs(30));
    } else {
        stream.set_passive_nat_workaround(true);
    }
    if let Err(error) = stream.login(user, password) {
        return Err(match error {
            suppaftp::FtpError::UnexpectedResponse(_) => FtpFailure::Login(ftp_error(error)),
            other => FtpFailure::Other(ftp_error(other)),
        });
    }
    stream.transfer_type(suppaftp::types::FileType::Binary).map_err(|error| FtpFailure::Other(ftp_error(error)))?;
    Ok(FtpFs { stream, mlsd: None })
}

fn parse_line(line: &str) -> Option<suppaftp::list::File> {
    suppaftp::list::ListParser::parse_posix(line)
        .ok()
        .or_else(|| suppaftp::list::ListParser::parse_dos(line).ok())
        .or_else(|| suppaftp::list::ListParser::parse_mlsd(line).ok())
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
            entries.push(Entry::new(name, file.is_directory(), link, file.size() as u64, Some(file.modified())));
        }
        Ok(entries)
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

    fn download(&mut self, remote: &str, local: &Path, progress: Progress) -> Result<(), String> {
        let mut file = std::fs::File::create(local).map_err(|error| format!("Could not create {}: {error}", local.display()))?;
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

    fn upload(&mut self, local: &Path, remote: &str, progress: Progress) -> Result<(), String> {
        let mut file = std::fs::File::open(local).map_err(|error| format!("Could not read {}: {error}", local.display()))?;
        let mut stream = self.stream.put_with_stream(remote).map_err(ftp_error)?;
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

    fn close(&mut self) {
        let _ = self.stream.quit();
    }
}

struct SftpFs {
    sftp: SftpSession,
    _handle: Arc<Handle<ssh::Client>>,
}

fn block<F: std::future::Future>(future: F) -> F::Output {
    remote::runtime().block_on(future)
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
            let mut modified = metadata.mtime.map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds as u64));
            if link {
                if let Ok(target) = block(self.sftp.metadata(join(path, &name))) {
                    dir = target.is_dir();
                    size = target.size.unwrap_or(size);
                    modified = target.mtime.map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds as u64)).or(modified);
                }
            }
            out.push(Entry::new(name, dir, link, size, modified));
        }
        Ok(out)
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

    fn download(&mut self, remote: &str, local: &Path, progress: Progress) -> Result<(), String> {
        let mut file = std::fs::File::create(local).map_err(|error| format!("Could not create {}: {error}", local.display()))?;
        let sftp = &self.sftp;
        block(async move {
            let mut source = sftp.open(remote).await.map_err(|error| error.to_string())?;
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

    fn upload(&mut self, local: &Path, remote: &str, progress: Progress) -> Result<(), String> {
        let mut file = std::fs::File::open(local).map_err(|error| format!("Could not read {}: {error}", local.display()))?;
        let sftp = &self.sftp;
        block(async move {
            let mut target = sftp.create(remote).await.map_err(|error| error.to_string())?;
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

    fn close(&mut self) {
        let _ = block(async { tokio::time::timeout(Duration::from_millis(300), self.sftp.close()).await });
    }
}

pub enum Connector {
    Ftp { profile: Profile, user: String, password: String },
    Sftp(Arc<Handle<ssh::Client>>),
}

impl Connector {
    pub fn open(&self) -> Result<Box<dyn Fs>, String> {
        match self {
            Connector::Ftp { profile, user, password } => {
                let site = format!("{}:{}", profile.host.trim(), profile.port);
                match ftp_open(profile, user, password, load_pin(&site)) {
                    Ok(fs) => Ok(Box::new(fs)),
                    Err(FtpFailure::Untrusted(_, problem)) => Err(format!("The certificate is not trusted: {problem}")),
                    Err(FtpFailure::Login(error) | FtpFailure::Other(error)) => Err(error),
                }
            },
            Connector::Sftp(handle) => {
                let sftp = block(ssh::open_sftp(handle))?;
                Ok(Box::new(SftpFs { sftp, _handle: handle.clone() }))
            },
        }
    }
}

fn ask(asker: &Asker, question: Ask) -> Option<String> {
    asker(question).blocking_recv().ok().flatten()
}

pub fn connect(profile: &Profile, password: Option<String>, asker: &Asker, status: &(dyn Fn(String) + Send + Sync)) -> Result<(Box<dyn Fs>, Connector), String> {
    match profile.protocol {
        Protocol::Sftp | Protocol::Ssh => {
            let handle = block(ssh::connect(profile, password, asker.clone(), status))?;
            status("Starting SFTP...".into());
            let sftp = block(ssh::open_sftp(&handle))?;
            let handle = Arc::new(handle);
            Ok((Box::new(SftpFs { sftp, _handle: handle.clone() }), Connector::Sftp(handle)))
        },
        Protocol::Ftp | Protocol::Ftps => {
            let host = profile.host.trim().to_string();
            let site = format!("{host}:{}", profile.port);
            let user = if profile.user.trim().is_empty() { "anonymous".to_string() } else { profile.user.trim().to_string() };
            let mut password = match password.filter(|password| !password.is_empty()) {
                Some(password) => password,
                None if user == "anonymous" || user == "ftp" => "mimir@".to_string(),
                None => ask(asker, Ask::Secret { title: "Password".into(), prompt: format!("Password for {user} on {host}"), echo: false })
                    .ok_or("Sign-in was cancelled.")?,
            };
            let mut attempts = 0;
            loop {
                status(format!("Connecting to {host}..."));
                match ftp_open(profile, &user, &password, load_pin(&site)) {
                    Ok(fs) => {
                        let connector = Connector::Ftp { profile: profile.clone(), user, password };
                        return Ok((Box::new(fs), connector));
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
                        if attempts >= 3 {
                            return Err(format!("Could not sign in: {error}"));
                        }
                        password = ask(asker, Ask::Secret { title: "Password".into(), prompt: format!("Sign-in failed ({error}). Password for {user} on {host}"), echo: false })
                            .ok_or("Sign-in was cancelled.")?;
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
    Edit { remote: String, local: PathBuf },
    SaveBack { local: PathBuf, remote: String },
}

pub struct Transfer {
    pub id: u64,
    pub upload: bool,
    pub local: PathBuf,
    pub remote: String,
    pub dir: bool,
    pub cancel: Arc<AtomicBool>,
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
    Progress { id: u64, done: u64, total: u64 },
    Finished { id: u64, error: Option<String> },
}

#[derive(Clone)]
struct Out(mpsc::Sender<Note>);

impl Out {
    fn send(&self, note: Note) {
        let _ = self.0.send(note);
        remote::wake();
    }
}

pub struct Session {
    pub jobs: mpsc::Sender<Job>,
    pub transfers: mpsc::Sender<Transfer>,
    pub notes: mpsc::Receiver<Note>,
}

pub fn start(profile: Profile, password: Option<String>) -> Session {
    let (jobs, job_rx) = mpsc::channel::<Job>();
    let (transfers, transfer_rx) = mpsc::channel::<Transfer>();
    let (note_tx, notes) = mpsc::channel();
    let out = Out(note_tx);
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
        let transfer_out = out.clone();
        let transfer_connector = connector.clone();
        let _ = std::thread::Builder::new().name("mimir-transfers".into()).spawn(move || run_transfers(transfer_rx, transfer_connector, transfer_out));
        while let Ok(job) = job_rx.recv() {
            let result = run_job(fs.as_mut(), job, &out);
            if let Err(error) = result {
                out.send(Note::Error(error));
            }
        }
        fs.close();
    });
    Session { jobs, transfers, notes }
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
        Job::Edit { remote, local } => {
            if let Some(dir) = local.parent() {
                std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
            }
            fs.download(&remote, &local, &mut |_| true).map_err(|error| format!("Could not open {remote}: {error}"))?;
            out.send(Note::Opened { local, remote });
        },
        Job::SaveBack { local, remote } => {
            fs.upload(&local, &remote, &mut |_| true).map_err(|error| format!("Could not save {remote} to the server: {error}"))?;
            out.send(Note::Info(format!("Saved {} to the server.", remote::file_name(Path::new(&remote)))));
            out.send(Note::Changed);
        },
    }
    Ok(())
}

fn remove_tree(fs: &mut dyn Fs, path: &str) -> Result<(), String> {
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

fn remote_total(fs: &mut dyn Fs, path: &str, depth: usize) -> u64 {
    if depth > 32 {
        return 0;
    }
    let Ok(entries) = fs.list(path) else {
        return 0;
    };
    entries.iter().map(|entry| if entry.dir && !entry.link { remote_total(fs, &join(path, &entry.name), depth + 1) } else { entry.size }).sum()
}

fn local_total(path: &Path) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.is_dir() {
        std::fs::read_dir(path).map(|entries| entries.flatten().map(|entry| local_total(&entry.path())).sum()).unwrap_or(0)
    } else {
        metadata.len()
    }
}

fn download_tree(fs: &mut dyn Fs, remote: &str, local: &Path, progress: Progress, depth: usize) -> Result<(), String> {
    if depth > 32 {
        return Ok(());
    }
    std::fs::create_dir_all(local).map_err(|error| format!("Could not create {}: {error}", local.display()))?;
    for entry in fs.list(remote)? {
        let source = join(remote, &entry.name);
        let target = local.join(&entry.name);
        if entry.dir && !entry.link {
            download_tree(fs, &source, &target, progress, depth + 1)?;
        } else {
            fs.download(&source, &target, progress)?;
        }
    }
    Ok(())
}

fn upload_tree(fs: &mut dyn Fs, local: &Path, remote: &str, progress: Progress, depth: usize) -> Result<(), String> {
    if depth > 32 {
        return Ok(());
    }
    if let Err(error) = fs.mkdir(remote) {
        if fs.list(remote).is_err() {
            return Err(format!("Could not create {remote}: {error}"));
        }
    }
    let entries = std::fs::read_dir(local).map_err(|error| format!("Could not read {}: {error}", local.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let source = entry.path();
        let target = join(remote, &name);
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        if is_dir {
            upload_tree(fs, &source, &target, progress, depth + 1)?;
        } else {
            fs.upload(&source, &target, progress)?;
        }
    }
    Ok(())
}

fn run_transfers(queue: mpsc::Receiver<Transfer>, connector: Arc<Connector>, out: Out) {
    let mut fs: Option<Box<dyn Fs>> = None;
    while let Ok(transfer) = queue.recv() {
        if transfer.cancel.load(Ordering::SeqCst) {
            out.send(Note::Finished { id: transfer.id, error: Some(CANCELLED.into()) });
            continue;
        }
        if fs.is_none() {
            match connector.open() {
                Ok(opened) => fs = Some(opened),
                Err(error) => {
                    out.send(Note::Finished { id: transfer.id, error: Some(error) });
                    continue;
                },
            }
        }
        let Some(active) = fs.as_mut() else {
            continue;
        };
        let active = active.as_mut();
        let total = if transfer.upload {
            local_total(&transfer.local)
        } else if transfer.dir {
            remote_total(active, &transfer.remote, 0)
        } else {
            0
        };
        let mut done = 0u64;
        let mut last = Instant::now();
        let id = transfer.id;
        let cancel = transfer.cancel.clone();
        let progress_out = out.clone();
        let mut progress = |count: u64| {
            done += count;
            if last.elapsed() >= Duration::from_millis(120) {
                last = Instant::now();
                progress_out.send(Note::Progress { id, done, total });
            }
            !cancel.load(Ordering::SeqCst)
        };
        let result = match (transfer.upload, transfer.dir) {
            (true, true) => upload_tree(active, &transfer.local, &transfer.remote, &mut progress, 0),
            (true, false) => active.upload(&transfer.local, &transfer.remote, &mut progress),
            (false, true) => download_tree(active, &transfer.remote, &transfer.local, &mut progress, 0),
            (false, false) => active.download(&transfer.remote, &transfer.local, &mut progress),
        };
        out.send(Note::Progress { id, done, total: total.max(done) });
        if let Err(error) = &result {
            if error != CANCELLED {
                if let Some(mut broken) = fs.take() {
                    broken.close();
                }
            } else if !transfer.dir && !transfer.upload {
                let _ = std::fs::remove_file(&transfer.local);
            }
        }
        out.send(Note::Finished { id, error: result.err() });
    }
    if let Some(mut active) = fs {
        active.close();
    }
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
}
