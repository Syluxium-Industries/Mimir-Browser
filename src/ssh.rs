// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use russh::client::{self, AuthResult, Handle, Handler, KeyboardInteractiveAuthResponse, Msg, Session};
use russh::keys::{self, HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{Channel, Disconnect, MethodKind};
use russh_sftp::client::SftpSession;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::netproxy::{self, Proxy};
use crate::remote::{self, Ask, Asker, Profile, Protocol};
use crate::sitecfg::clean_host;

#[derive(Clone, Default, Debug)]
pub struct Info {
    pub route: Vec<String>,
    pub user: String,
    pub method: String,
    pub kex: String,
    pub host_key: String,
    pub fingerprint: String,
    pub cipher_out: String,
    pub cipher_in: String,
    pub mac_out: String,
    pub mac_in: String,
    pub compression: String,
    pub proxy: String,
}

#[derive(Default)]
pub struct Shared {
    pub info: Mutex<Info>,
    pub remote_forwards: Mutex<HashMap<u32, (String, u16)>>,
    pub x11: Mutex<Option<crate::x11::Display>>,
    pub agent: AtomicBool,
}

pub struct Client {
    host: String,
    port: u16,
    label: String,
    asker: Asker,
    rejected: Arc<AtomicBool>,
    shared: Arc<Shared>,
}

fn known_hosts() -> PathBuf {
    remote::home().join(".ssh").join("known_hosts")
}

fn forget_line(path: &Path, line: usize) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let mut counted = 0;
    let mut out = String::with_capacity(text.len());
    for entry in text.split_inclusive('\n') {
        if !entry.starts_with('#') {
            counted += 1;
            if counted == line {
                continue;
            }
        }
        out.push_str(entry);
    }
    if out.trim().is_empty() {
        let _ = std::fs::remove_file(path);
    } else {
        let _ = std::fs::write(path, out);
    }
}

impl Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, offered: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key = match offered {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(certificate) => PublicKey::from(certificate.public_key().clone()),
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        if let Ok(mut info) = self.shared.info.lock() {
            info.fingerprint = fingerprint.clone();
            info.host_key = key.algorithm().to_string();
        }
        let path = known_hosts();
        let changed = match keys::check_known_hosts_path(&self.host, self.port, &key, &path) {
            Ok(true) => return Ok(true),
            Ok(false) => None,
            Err(keys::Error::KeyChanged { line }) => Some(line),
            Err(_) => None,
        };
        let question = Ask::HostKey { host: self.label.clone(), algorithm: key.algorithm().to_string(), fingerprint, changed: changed.is_some() };
        let answer = (self.asker)(question).await.ok().flatten();
        match answer.as_deref() {
            Some("save") => {
                if let Some(line) = changed {
                    forget_line(&path, line);
                }
                let _ = keys::known_hosts::learn_known_hosts_path(&self.host, self.port, &key, &path);
                Ok(true)
            },
            Some("once") => Ok(true),
            _ => {
                self.rejected.store(true, Ordering::SeqCst);
                Ok(false)
            },
        }
    }

    async fn kex_done(&mut self, _shared_secret: Option<&[u8]>, names: &russh::Names, _session: &mut Session) -> Result<(), Self::Error> {
        if let Ok(mut info) = self.shared.info.lock() {
            info.kex = names.kex.as_ref().to_string();
            info.host_key = names.key.to_string();
            info.cipher_out = names.client_cipher.as_ref().to_string();
            info.cipher_in = names.server_cipher.as_ref().to_string();
            info.mac_out = names.client_mac.as_ref().to_string();
            info.mac_in = names.server_mac.as_ref().to_string();
            info.compression = format!("{:?}", names.client_compression).to_lowercase();
        }
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let target = self.shared.remote_forwards.lock().ok().and_then(|forwards| forwards.get(&connected_port).cloned());
        let Some((host, port)) = target else {
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            if let Ok(Ok(mut stream)) = tokio::time::timeout(Duration::from_secs(20), tokio::net::TcpStream::connect((host.as_str(), port))).await {
                let mut channel = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel).await;
            }
        });
        Ok(())
    }

    async fn server_channel_open_x11(&mut self, channel: Channel<Msg>, _originator_address: &str, _originator_port: u32, reply: client::ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        let display = self.shared.x11.lock().ok().and_then(|display| display.clone());
        let Some(display) = display else {
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(crate::x11::relay(display, channel.into_stream()));
        Ok(())
    }

    async fn server_channel_open_agent_forward(&mut self, channel: Channel<Msg>, reply: client::ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        if !self.shared.agent.load(Ordering::SeqCst) {
            return Ok(());
        }
        #[cfg(unix)]
        {
            let Some(socket) = std::env::var_os("SSH_AUTH_SOCK") else {
                return Ok(());
            };
            reply.accept().await;
            tokio::spawn(async move {
                if let Ok(mut agent) = tokio::net::UnixStream::connect(socket).await {
                    let mut channel = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut agent, &mut channel).await;
                }
            });
        }
        #[cfg(not(unix))]
        {
            let _ = (channel, reply);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub identities: Vec<PathBuf>,
    pub certificates: Vec<PathBuf>,
    pub label: String,
    pub jump: Option<String>,
    pub alive: Option<u32>,
}

pub fn resolve(profile: &Profile) -> Target {
    let alias = clean_host(&profile.host);
    let config = remote::ssh_config(&alias);
    let host = config.host_name.clone().map(|name| clean_host(&name)).unwrap_or_else(|| alias.clone());
    let port = if profile.port == 22 || profile.port == 0 { config.port.unwrap_or(22) } else { profile.port };
    let user = if profile.user.trim().is_empty() {
        config.user.clone().or_else(|| std::env::var("USER").ok()).unwrap_or_else(|| "root".into())
    } else {
        profile.user.trim().to_string()
    };
    let mut identities = Vec::new();
    if !profile.key.trim().is_empty() {
        identities.push(remote::expand_home(profile.key.trim()));
    } else {
        identities.extend(config.identity_files.clone());
        for name in ["id_ed25519", "id_ecdsa", "id_rsa"] {
            let path = remote::home().join(".ssh").join(name);
            if !identities.contains(&path) {
                identities.push(path);
            }
        }
    }
    let shown = if host.contains(':') { format!("[{host}]") } else { host.clone() };
    let label = if port == 22 { shown } else { format!("{shown}:{port}") };
    let jump = if profile.extra.jump.trim().is_empty() { config.proxy_jump.clone().filter(|jump| !jump.eq_ignore_ascii_case("none")) } else { Some(profile.extra.jump.trim().to_string()) };
    Target { host, port, user, identities, certificates: config.certificate_files.clone(), label, jump, alive: config.alive_interval }
}

pub fn parse_jump(text: &str) -> Profile {
    let mut profile = Profile::new(Protocol::Ssh);
    let text = text.trim().trim_start_matches("ssh://");
    let (user, rest) = match text.rsplit_once('@') {
        Some((user, rest)) => (user.to_string(), rest),
        None => (String::new(), text),
    };
    profile.user = user;
    if let Some(after) = rest.strip_prefix('[') {
        if let Some((host, tail)) = after.split_once(']') {
            profile.host = host.to_string();
            profile.port = tail.trim_start_matches(':').parse().unwrap_or(22);
            return profile;
        }
    }
    match rest.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => {
            profile.host = host.to_string();
            profile.port = port.parse().unwrap_or(22);
        },
        _ => profile.host = rest.to_string(),
    }
    profile
}

pub fn describe(error: &russh::Error) -> String {
    match error {
        russh::Error::IO(error) => match error.kind() {
            std::io::ErrorKind::ConnectionRefused => "The connection was refused. Is an SSH server running on that port?".into(),
            std::io::ErrorKind::TimedOut => "The connection timed out.".into(),
            _ => error.to_string(),
        },
        russh::Error::Disconnect => "The server closed the connection.".into(),
        russh::Error::UnknownKey => "The host key was not accepted.".into(),
        other => other.to_string(),
    }
}

fn names<T: Clone>(text: &str, all: &[&T], name: impl Fn(&T) -> &str) -> Result<Option<Vec<T>>, String> {
    let wanted: Vec<&str> = text.split([',', ' ']).map(str::trim).filter(|part| !part.is_empty()).collect();
    if wanted.is_empty() {
        return Ok(None);
    }
    let mut out = Vec::new();
    for item in wanted {
        match all.iter().find(|candidate| name(candidate) == item) {
            Some(found) => out.push((*found).clone()),
            None => return Err(format!("Mimir does not know the algorithm \u{201c}{item}\u{201d}.")),
        }
    }
    Ok(Some(out))
}

fn hidden_kex(name: &str) -> bool {
    name.starts_with("ext-info") || name.starts_with("kex-strict")
}

pub fn algorithm_hint() -> String {
    let kex: Vec<&str> = russh::Preferred::DEFAULT.kex.iter().map(|name| name.as_ref()).filter(|name| !hidden_kex(name)).collect();
    let ciphers: Vec<&str> = russh::Preferred::DEFAULT.cipher.iter().map(|name| name.as_ref()).collect();
    let macs: Vec<&str> = russh::Preferred::DEFAULT.mac.iter().map(|name| name.as_ref()).collect();
    format!("Comma-separated, in order of preference; empty uses the defaults. Key exchange: {}. Ciphers: {}. MACs: {}.", kex.join(", "), ciphers.join(", "), macs.join(", "))
}

pub fn preferred(extra: &crate::sitecfg::Extra) -> Result<russh::Preferred, String> {
    let mut preferred = russh::Preferred::default();
    if let Some(mut kex) = names(&extra.kex, russh::kex::ALL_KEX_ALGORITHMS, |name| name.as_ref())? {
        for name in russh::Preferred::DEFAULT.kex.iter() {
            if hidden_kex(name.as_ref()) && !kex.contains(name) {
                kex.push(*name);
            }
        }
        preferred.kex = Cow::Owned(kex);
    }
    if let Some(cipher) = names(&extra.ciphers, russh::cipher::ALL_CIPHERS, |name| name.as_ref())? {
        preferred.cipher = Cow::Owned(cipher);
    }
    if let Some(mac) = names(&extra.macs, russh::mac::ALL_MAC_ALGORITHMS, |name| name.as_ref())? {
        preferred.mac = Cow::Owned(mac);
    }
    let wanted: Vec<&str> = extra.host_keys.split([',', ' ']).map(str::trim).filter(|part| !part.is_empty()).collect();
    if !wanted.is_empty() {
        let mut list = Vec::new();
        for item in wanted {
            match item.parse::<keys::Algorithm>() {
                Ok(algorithm) => list.push(algorithm),
                Err(_) => return Err(format!("Mimir does not know the host key type \u{201c}{item}\u{201d}.")),
            }
        }
        preferred.key = Cow::Owned(list);
    }
    Ok(preferred)
}

pub struct Conn {
    handle: Option<Handle<Client>>,
    pub shared: Arc<Shared>,
    jumps: Vec<Arc<Conn>>,
    pub label: String,
    pub password: Option<String>,
}

impl Conn {
    pub fn handle(&self) -> &Handle<Client> {
        self.handle.as_ref().expect("connection handle")
    }

    pub fn closed(&self) -> bool {
        self.handle.as_ref().is_none_or(|handle| handle.is_closed())
    }

    pub fn info(&self) -> Info {
        self.shared.info.lock().map(|info| info.clone()).unwrap_or_default()
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            remote::runtime().spawn(async move {
                let _ = tokio::time::timeout(Duration::from_millis(500), handle.disconnect(Disconnect::ByApplication, "", "en")).await;
            });
        }
    }
}

static POOL: Mutex<Vec<(String, Weak<Conn>)>> = Mutex::new(Vec::new());

pub fn pool_key(profile: &Profile) -> String {
    let target = resolve(profile);
    format!("{}@{}:{}|{}|{}", target.user, target.host, target.port, profile.key.trim(), profile.extra.pool_key())
}

pub fn pooled(profile: &Profile) -> Option<Arc<Conn>> {
    let key = pool_key(profile);
    let mut pool = POOL.lock().ok()?;
    pool.retain(|(_, weak)| weak.upgrade().is_some_and(|conn| !conn.closed()));
    pool.iter().find(|(found, _)| *found == key).and_then(|(_, weak)| weak.upgrade())
}

pub async fn connect_shared(profile: &Profile, password: Option<String>, asker: Asker, status: &(dyn Fn(String) + Send + Sync)) -> Result<Arc<Conn>, String> {
    if let Some(conn) = pooled(profile) {
        status(format!("Using the open connection to {}...", conn.label));
        return Ok(conn);
    }
    let conn = Arc::new(connect(profile, password, asker, status).await?);
    if let Ok(mut pool) = POOL.lock() {
        pool.push((pool_key(profile), Arc::downgrade(&conn)));
    }
    Ok(conn)
}

async fn stored(name: String) -> Option<String> {
    tokio::task::spawn_blocking(move || crate::secrets::load(&name)).await.ok().flatten()
}

async fn proxy_for(profile: &Profile, asker: &Asker) -> Result<Option<Proxy>, String> {
    let extra = &profile.extra;
    if !matches!(extra.proxy, crate::sitecfg::ProxyKind::Socks5 | crate::sitecfg::ProxyKind::Http) {
        return Ok(None);
    }
    if extra.proxy_host.trim().is_empty() {
        return Err("Enter the proxy host in the connection options.".into());
    }
    let mut password = String::new();
    if !extra.proxy_user.trim().is_empty() {
        let account = crate::secrets::proxy_account(profile);
        password = match stored(account.clone()).await {
            Some(found) => found,
            None => {
                let typed = ask(asker, Ask::Secret { title: "Proxy password".into(), prompt: format!("Password for {} on the proxy {}", extra.proxy_user.trim(), extra.proxy_host.trim()), echo: false })
                    .await
                    .ok_or("Sign-in was cancelled.")?;
                if extra.remember {
                    let copy = typed.clone();
                    let _ = tokio::task::spawn_blocking(move || crate::secrets::save(&account, &copy)).await;
                }
                typed
            },
        };
    }
    Ok(Proxy::from_extra(extra, password))
}

async fn handshake<R>(config: Arc<client::Config>, stream: R, handler: Client, label: &str, rejected: &AtomicBool) -> Result<Handle<Client>, String>
where
    R: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    match tokio::time::timeout(Duration::from_secs(60), client::connect_stream(config, stream, handler)).await {
        Err(_) => Err(format!("{label} did not answer in time.")),
        Ok(Err(error)) => Err(if rejected.load(Ordering::SeqCst) {
            "The host key was not trusted, so Mimir closed the connection.".into()
        } else {
            format!("Could not connect to {label}: {}", describe(&error))
        }),
        Ok(Ok(handle)) => Ok(handle),
    }
}

fn chain_of(previous: Option<Arc<Conn>>) -> Vec<Arc<Conn>> {
    match previous {
        Some(jump) => {
            let mut chain = jump.jumps.clone();
            chain.push(jump);
            chain
        },
        None => Vec::new(),
    }
}

pub async fn connect(profile: &Profile, password: Option<String>, asker: Asker, status: &(dyn Fn(String) + Send + Sync)) -> Result<Conn, String> {
    let target = resolve(profile);
    let mut hops: Vec<Target> = Vec::new();
    if let Some(jump) = &target.jump {
        for part in jump.split(',').map(str::trim).filter(|part| !part.is_empty()) {
            hops.push(resolve(&parse_jump(part)));
        }
        if hops.len() > 8 {
            return Err("Mimir follows at most eight jump hosts.".into());
        }
    }
    hops.push(target.clone());
    let proxy = proxy_for(profile, &asker).await?;
    let preferred = preferred(&profile.extra)?;
    let alive = if profile.extra.keepalive > 0 { Some(profile.extra.keepalive) } else { target.alive.filter(|seconds| *seconds > 0) };
    let mut password = password.filter(|password| !password.is_empty());
    let mut from_keyring = false;
    if password.is_none() && profile.extra.remember {
        password = stored(crate::secrets::account(profile)).await;
        from_keyring = password.is_some();
    }
    let mut previous: Option<Arc<Conn>> = None;
    let mut route = Vec::new();
    let count = hops.len();
    for (index, hop) in hops.into_iter().enumerate() {
        let last = index + 1 == count;
        let config = Arc::new(client::Config {
            inactivity_timeout: None,
            keepalive_interval: alive.map(|seconds| Duration::from_secs(seconds as u64)),
            keepalive_max: 3,
            nodelay: true,
            preferred: preferred.clone(),
            ..Default::default()
        });
        let shared = Arc::new(Shared::default());
        if let Ok(mut info) = shared.info.lock() {
            info.proxy = proxy.as_ref().map(|proxy| format!("{} {}", if proxy.kind == crate::sitecfg::ProxyKind::Socks5 { "SOCKS5" } else { "HTTP CONNECT" }, proxy.label())).unwrap_or_default();
        }
        if last {
            shared.agent.store(profile.extra.agent_forward, Ordering::SeqCst);
        }
        let rejected = Arc::new(AtomicBool::new(false));
        let handler = Client { host: hop.host.clone(), port: hop.port, label: hop.label.clone(), asker: asker.clone(), rejected: rejected.clone(), shared: shared.clone() };
        let mut handle = match &previous {
            None => {
                status(match &proxy {
                    Some(proxy) => format!("Connecting to {} through {}...", hop.label, proxy.label()),
                    None => format!("Connecting to {}...", hop.label),
                });
                let stream = netproxy::connect_async(proxy.clone(), hop.host.clone(), hop.port, Duration::from_secs(30)).await?;
                handshake(config, stream, handler, &hop.label, &rejected).await?
            },
            Some(jump) => {
                status(format!("Connecting to {} through {}...", hop.label, jump.label));
                let channel = jump
                    .handle()
                    .channel_open_direct_tcpip(hop.host.clone(), hop.port as u32, "127.0.0.1", 0)
                    .await
                    .map_err(|error| format!("{} could not reach {}: {}", jump.label, hop.label, describe(&error)))?;
                handshake(config, channel.into_stream(), handler, &hop.label, &rejected).await?
            },
        };
        status(format!("Signing in to {} as {}...", hop.label, hop.user));
        let given = if last { password.clone() } else { None };
        let (method, used) = authenticate(&mut handle, &hop, given, &asker).await?;
        route.push(format!("{}@{}", hop.user, hop.label));
        if let Ok(mut info) = shared.info.lock() {
            info.route = route.clone();
            info.user = hop.user.clone();
            info.method = method;
        }
        if last {
            if let Some(used) = used.clone() {
                if profile.extra.remember && !(from_keyring && password.as_deref() == Some(used.as_str())) {
                    let account = crate::secrets::account(profile);
                    let _ = tokio::task::spawn_blocking(move || crate::secrets::save(&account, &used)).await;
                }
            }
            return Ok(Conn { handle: Some(handle), shared, jumps: chain_of(previous.take()), label: hop.label.clone(), password: used.or(password) });
        }
        let jumps = chain_of(previous.take());
        previous = Some(Arc::new(Conn { handle: Some(handle), shared, jumps, label: hop.label.clone(), password: None }));
    }
    Err("No host to connect to.".into())
}

async fn rsa_hash(handle: &Handle<Client>, key: &PublicKey) -> Option<HashAlg> {
    if matches!(key.algorithm(), keys::Algorithm::Rsa { .. }) {
        handle.best_supported_rsa_hash().await.ok().flatten().flatten()
    } else {
        None
    }
}

async fn ask(asker: &Asker, question: Ask) -> Option<String> {
    asker(question).await.ok().flatten()
}

enum Step {
    Done,
    Partial(Vec<MethodKind>),
    Failed(Vec<MethodKind>),
}

fn step(result: AuthResult) -> Step {
    match result {
        AuthResult::Success => Step::Done,
        AuthResult::Failure { remaining_methods, partial_success: true } => Step::Partial(remaining_methods.to_vec()),
        AuthResult::Failure { remaining_methods, .. } => Step::Failed(remaining_methods.to_vec()),
    }
}

async fn keyboard(handle: &mut Handle<Client>, user: &str, password: Option<&str>, asker: &Asker) -> Result<Step, String> {
    let mut reply = match handle.authenticate_keyboard_interactive_start(user, None).await {
        Ok(reply) => reply,
        Err(_) => return Ok(Step::Failed(Vec::new())),
    };
    let mut used = password.is_none();
    for _ in 0..12 {
        match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(Step::Done),
            KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success } => {
                let methods = remaining_methods.to_vec();
                return Ok(if partial_success { Step::Partial(methods) } else { Step::Failed(methods) });
            },
            KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => {
                let mut answers = Vec::new();
                for prompt in prompts {
                    if !used && !prompt.echo && prompt.prompt.to_lowercase().contains("password") {
                        answers.push(password.unwrap_or_default().to_string());
                        used = true;
                    } else {
                        let title = if name.trim().is_empty() { "Sign in".to_string() } else { name.clone() };
                        let text = if instructions.trim().is_empty() { prompt.prompt.clone() } else { format!("{}\n{}", instructions.trim(), prompt.prompt) };
                        match ask(asker, Ask::Secret { title, prompt: text, echo: prompt.echo }).await {
                            Some(answer) => answers.push(answer),
                            None => return Err("Sign-in was cancelled.".into()),
                        }
                    }
                }
                reply = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(|error| describe(&error))?;
            },
        }
    }
    Ok(Step::Failed(Vec::new()))
}

async fn password_step(handle: &mut Handle<Client>, user: &str, password: &str, asker: &Asker, methods: &[MethodKind]) -> Result<Step, String> {
    if methods.is_empty() || methods.contains(&MethodKind::Password) {
        match handle.authenticate_password(user, password).await {
            Ok(result) => match step(result) {
                Step::Failed(_) => {},
                other => return Ok(other),
            },
            Err(error) => return Err(describe(&error)),
        }
    }
    if methods.is_empty() || methods.contains(&MethodKind::KeyboardInteractive) {
        return keyboard(handle, user, Some(password), asker).await;
    }
    Ok(Step::Failed(methods.to_vec()))
}

fn certificate_for(path: &Path, extra: &[PathBuf]) -> Option<keys::Certificate> {
    let mut candidates = vec![PathBuf::from(format!("{}-cert.pub", path.display()))];
    candidates.extend(extra.iter().cloned());
    candidates.into_iter().filter(|candidate| candidate.is_file()).find_map(|candidate| std::fs::read_to_string(&candidate).ok().and_then(|text| keys::Certificate::from_openssh(text.trim()).ok()))
}

fn join_methods(done: &[&str], last: &str) -> String {
    let mut all: Vec<&str> = done.to_vec();
    all.push(last);
    all.join(" + ")
}

async fn authenticate(handle: &mut Handle<Client>, target: &Target, password: Option<String>, asker: &Asker) -> Result<(String, Option<String>), String> {
    let user = target.user.clone();
    let mut done_methods: Vec<&str> = Vec::new();
    let mut methods: Vec<MethodKind> = match handle.authenticate_none(user.clone()).await {
        Ok(result) => match step(result) {
            Step::Done => return Ok(("none".into(), None)),
            Step::Partial(remaining) | Step::Failed(remaining) => remaining,
        },
        Err(error) => return Err(describe(&error)),
    };
    let allows = |methods: &[MethodKind], kind: MethodKind| methods.is_empty() || methods.contains(&kind);
    if let Some(password) = password.as_deref() {
        if allows(&methods, MethodKind::Password) || allows(&methods, MethodKind::KeyboardInteractive) {
            match password_step(handle, &user, password, asker, &methods).await? {
                Step::Done => return Ok(("password".into(), Some(password.to_string()))),
                Step::Partial(remaining) => {
                    methods = remaining;
                    done_methods.push("password");
                },
                Step::Failed(_) => {},
            }
        }
    }
    let mut key_done = false;
    if allows(&methods, MethodKind::PublicKey) {
        #[cfg(unix)]
        let agent = keys::agent::client::AgentClient::connect_env().await.ok();
        #[cfg(windows)]
        let agent = keys::agent::client::AgentClient::connect_pageant().await.ok();
        if let Some(mut agent) = agent {
            if let Ok(identities) = agent.request_identities().await {
                for identity in identities {
                    let key = identity.public_key().into_owned();
                    let hash = rsa_hash(handle, &key).await;
                    if let Ok(result) = handle.authenticate_publickey_with(user.clone(), key, hash, &mut agent).await {
                        match step(result) {
                            Step::Done => return Ok((join_methods(&done_methods, "public key from ssh-agent"), None)),
                            Step::Partial(remaining) => {
                                methods = remaining;
                                done_methods.push("public key from ssh-agent");
                                key_done = true;
                                break;
                            },
                            Step::Failed(_) => {},
                        }
                    }
                }
            }
        }
    }
    if allows(&methods, MethodKind::PublicKey) && !key_done {
        'keys: for path in &target.identities {
            if !path.is_file() {
                continue;
            }
            let key = match keys::load_secret_key(path, None) {
                Ok(key) => Some(key),
                Err(keys::Error::KeyIsEncrypted) => {
                    let mut found = None;
                    let mut prompt = format!("Enter the passphrase for {}.", path.display());
                    for _ in 0..3 {
                        let Some(passphrase) = ask(asker, Ask::Secret { title: "Key passphrase".into(), prompt: prompt.clone(), echo: false }).await else {
                            break;
                        };
                        match keys::load_secret_key(path, Some(&passphrase)) {
                            Ok(key) => {
                                found = Some(key);
                                break;
                            },
                            Err(_) => prompt = format!("That passphrase did not unlock {}. Try again.", path.display()),
                        }
                    }
                    found
                },
                Err(_) => None,
            };
            let Some(key) = key else {
                continue;
            };
            let key = Arc::new(key);
            if let Some(certificate) = certificate_for(path, &target.certificates) {
                let hash = rsa_hash(handle, key.public_key()).await;
                if let Ok(result) = handle.authenticate_openssh_cert(user.clone(), PrivateKeyWithHashAlg::new(key.clone(), hash), certificate).await {
                    match step(result) {
                        Step::Done => return Ok((join_methods(&done_methods, "OpenSSH certificate"), None)),
                        Step::Partial(remaining) => {
                            methods = remaining;
                            done_methods.push("OpenSSH certificate");
                            break 'keys;
                        },
                        Step::Failed(_) => {},
                    }
                }
            }
            let hash = rsa_hash(handle, key.public_key()).await;
            match handle.authenticate_publickey(user.clone(), PrivateKeyWithHashAlg::new(key, hash)).await {
                Ok(result) => match step(result) {
                    Step::Done => return Ok((join_methods(&done_methods, "public key"), None)),
                    Step::Partial(remaining) => {
                        methods = remaining;
                        done_methods.push("public key");
                        break 'keys;
                    },
                    Step::Failed(_) => {},
                },
                Err(error) => return Err(describe(&error)),
            }
        }
    }
    if methods.contains(&MethodKind::KeyboardInteractive) && !methods.contains(&MethodKind::Password) {
        match keyboard(handle, &user, None, asker).await? {
            Step::Done => return Ok((join_methods(&done_methods, "keyboard-interactive"), None)),
            Step::Partial(remaining) => methods = remaining,
            Step::Failed(_) => {},
        }
    }
    if !allows(&methods, MethodKind::Password) && !allows(&methods, MethodKind::KeyboardInteractive) {
        let accepted: Vec<&str> = methods.iter().map(<&str>::from).collect();
        return Err(format!("Could not sign in to {} as {user}: the server only accepts {}.", target.label, accepted.join(", ")));
    }
    let mut prompt = format!("Password for {user}@{}", target.label);
    for _ in 0..3 {
        let Some(password) = ask(asker, Ask::Secret { title: "Password".into(), prompt: prompt.clone(), echo: false }).await else {
            return Err("Sign-in was cancelled.".into());
        };
        match password_step(handle, &user, &password, asker, &methods).await? {
            Step::Done => return Ok((join_methods(&done_methods, "password"), Some(password))),
            Step::Partial(remaining) => {
                methods = remaining;
                done_methods.push("password");
                if methods.contains(&MethodKind::KeyboardInteractive) {
                    if let Step::Done = keyboard(handle, &user, None, asker).await? {
                        return Ok((join_methods(&done_methods, "keyboard-interactive"), Some(password)));
                    }
                }
            },
            Step::Failed(_) => {},
        }
        prompt = format!("Wrong password for {user}@{}. Try again.", target.label);
    }
    Err(format!("Could not sign in to {} as {user}.", target.label))
}

pub async fn open_sftp(handle: &Handle<Client>) -> Result<SftpSession, String> {
    let channel = handle.channel_open_session().await.map_err(|error| describe(&error))?;
    channel.request_subsystem(true, "sftp").await.map_err(|error| describe(&error))?;
    SftpSession::new(channel.into_stream()).await.map_err(|error| format!("The server did not start SFTP: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jumps() {
        let hop = parse_jump("anna@jump.example:2222");
        assert_eq!(hop.user, "anna");
        assert_eq!(hop.host, "jump.example");
        assert_eq!(hop.port, 2222);
        let hop = parse_jump("[::1]:2200");
        assert_eq!(hop.host, "::1");
        assert_eq!(hop.port, 2200);
        let hop = parse_jump("bastion");
        assert_eq!(hop.host, "bastion");
        assert_eq!(hop.port, 22);
    }

    #[test]
    fn reads_algorithms() {
        let extra = crate::sitecfg::Extra { ciphers: "aes256-ctr, aes128-ctr".into(), ..Default::default() };
        assert_eq!(preferred(&extra).unwrap().cipher.len(), 2);
        let extra = crate::sitecfg::Extra { macs: "nonsense".into(), ..Default::default() };
        assert!(preferred(&extra).is_err());
    }
}
