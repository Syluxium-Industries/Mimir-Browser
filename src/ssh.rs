// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use russh::client::{self, Handle, Handler, KeyboardInteractiveAuthResponse};
use russh::keys::{self, HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;

use crate::remote::{self, Ask, Asker, Profile};

pub struct Client {
    host: String,
    port: u16,
    label: String,
    asker: Asker,
    rejected: Arc<AtomicBool>,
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
        let path = known_hosts();
        let changed = match keys::check_known_hosts_path(&self.host, self.port, &key, &path) {
            Ok(true) => return Ok(true),
            Ok(false) => None,
            Err(keys::Error::KeyChanged { line }) => Some(line),
            Err(_) => None,
        };
        let question = Ask::HostKey {
            host: self.label.clone(),
            algorithm: key.algorithm().to_string(),
            fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
            changed: changed.is_some(),
        };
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
}

pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub identities: Vec<PathBuf>,
    pub label: String,
}

pub fn resolve(profile: &Profile) -> Target {
    let alias = profile.host.trim().to_string();
    let config = remote::ssh_config(&alias);
    let host = config.host_name.clone().unwrap_or_else(|| alias.clone());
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
        identities.extend(config.identity_files);
        for name in ["id_ed25519", "id_ecdsa", "id_rsa"] {
            let path = remote::home().join(".ssh").join(name);
            if !identities.contains(&path) {
                identities.push(path);
            }
        }
    }
    let label = if port == 22 { host.clone() } else { format!("{host}:{port}") };
    Target { host, port, user, identities, label }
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

pub async fn connect(profile: &Profile, password: Option<String>, asker: Asker, status: &(dyn Fn(String) + Send + Sync)) -> Result<Handle<Client>, String> {
    let target = resolve(profile);
    status(format!("Connecting to {}...", target.label));
    let config = Arc::new(client::Config {
        inactivity_timeout: None,
        keepalive_interval: Some(Duration::from_secs(30)),
        nodelay: true,
        ..Default::default()
    });
    let rejected = Arc::new(AtomicBool::new(false));
    let handler = Client { host: target.host.clone(), port: target.port, label: target.label.clone(), asker: asker.clone(), rejected: rejected.clone() };
    let address = (target.host.clone(), target.port);
    let mut handle = match tokio::time::timeout(Duration::from_secs(60), client::connect(config, address, handler)).await {
        Err(_) => return Err(format!("{} did not answer in time.", target.label)),
        Ok(Err(error)) => {
            return Err(if rejected.load(Ordering::SeqCst) {
                "The host key was not trusted, so Mimir closed the connection.".into()
            } else {
                format!("Could not connect to {}: {}", target.label, describe(&error))
            });
        },
        Ok(Ok(handle)) => handle,
    };
    status(format!("Signing in to {} as {}...", target.label, target.user));
    authenticate(&mut handle, &target, password, &asker).await?;
    Ok(handle)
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

async fn try_password(handle: &mut Handle<Client>, user: &str, password: &str, asker: &Asker) -> Result<bool, String> {
    match handle.authenticate_password(user, password).await {
        Ok(result) if result.success() => return Ok(true),
        Ok(_) => {},
        Err(error) => return Err(describe(&error)),
    }
    let mut reply = match handle.authenticate_keyboard_interactive_start(user, None).await {
        Ok(reply) => reply,
        Err(_) => return Ok(false),
    };
    let mut used = false;
    for _ in 0..8 {
        match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => {
                let mut answers = Vec::new();
                for prompt in prompts {
                    if !used && prompt.prompt.to_lowercase().contains("password") {
                        answers.push(password.to_string());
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
                reply = match handle.authenticate_keyboard_interactive_respond(answers).await {
                    Ok(reply) => reply,
                    Err(error) => return Err(describe(&error)),
                };
            },
        }
    }
    Ok(false)
}

async fn authenticate(handle: &mut Handle<Client>, target: &Target, password: Option<String>, asker: &Asker) -> Result<(), String> {
    let user = target.user.clone();
    if let Some(password) = password.as_deref().filter(|password| !password.is_empty()) {
        if try_password(handle, &user, password, asker).await? {
            return Ok(());
        }
    }
    if let Ok(mut agent) = keys::agent::client::AgentClient::connect_env().await {
        if let Ok(identities) = agent.request_identities().await {
            for identity in identities {
                let key = identity.public_key().into_owned();
                let hash = rsa_hash(handle, &key).await;
                if let Ok(result) = handle.authenticate_publickey_with(user.clone(), key, hash, &mut agent).await {
                    if result.success() {
                        return Ok(());
                    }
                }
            }
        }
    }
    for path in &target.identities {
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
        let hash = rsa_hash(handle, key.public_key()).await;
        match handle.authenticate_publickey(user.clone(), PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await {
            Ok(result) if result.success() => return Ok(()),
            Ok(_) => {},
            Err(error) => return Err(describe(&error)),
        }
    }
    let mut prompt = format!("Password for {user}@{}", target.label);
    for _ in 0..3 {
        let Some(password) = ask(asker, Ask::Secret { title: "Password".into(), prompt: prompt.clone(), echo: false }).await else {
            return Err("Sign-in was cancelled.".into());
        };
        if try_password(handle, &user, &password, asker).await? {
            return Ok(());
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
