// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use egui::RichText;
use russh::keys::ssh_key::private::RsaKeypair;
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, EcdsaCurve, HashAlg, PrivateKey, PublicKey};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Ed25519,
    Rsa3072,
    Rsa4096,
    Ecdsa256,
    Ecdsa384,
    Ecdsa521,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Ed25519, Kind::Rsa3072, Kind::Rsa4096, Kind::Ecdsa256, Kind::Ecdsa384, Kind::Ecdsa521];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Ed25519 => "Ed25519 (recommended)",
            Kind::Rsa3072 => "RSA 3072",
            Kind::Rsa4096 => "RSA 4096",
            Kind::Ecdsa256 => "ECDSA P-256",
            Kind::Ecdsa384 => "ECDSA P-384",
            Kind::Ecdsa521 => "ECDSA P-521",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Kind::Ed25519 => "id_ed25519",
            Kind::Rsa3072 | Kind::Rsa4096 => "id_rsa",
            Kind::Ecdsa256 | Kind::Ecdsa384 | Kind::Ecdsa521 => "id_ecdsa",
        }
    }
}

#[derive(Clone)]
pub struct KeyInfo {
    pub private: Option<PathBuf>,
    pub public: PathBuf,
    pub algorithm: String,
    pub fingerprint: String,
    pub comment: String,
    pub text: String,
}

pub fn ssh_dir() -> PathBuf {
    crate::remote::home().join(".ssh")
}

pub fn list() -> Vec<KeyInfo> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(ssh_dir()) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|extension| extension == "pub")).collect();
    paths.sort();
    for path in paths {
        if path.to_string_lossy().ends_with("-cert.pub") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(key) = PublicKey::from_openssh(text.trim()) else {
            continue;
        };
        let private = path.with_extension("");
        out.push(KeyInfo {
            private: private.is_file().then_some(private),
            public: path.clone(),
            algorithm: key.algorithm().to_string(),
            fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
            comment: key.comment().to_string(),
            text: text.trim().to_string(),
        });
    }
    out
}

fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    std::io::Write::write_all(&mut file, text.as_bytes()).map_err(|error| error.to_string())
}

fn save_pair(key: &PrivateKey, path: &Path, passphrase: &str) -> Result<(), String> {
    let public_path = PathBuf::from(format!("{}.pub", path.display()));
    if path.exists() || public_path.exists() {
        return Err(format!("{} already exists. Choose another name.", path.display()));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if dir == ssh_dir() {
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    let stored = if passphrase.is_empty() { key.clone() } else { key.encrypt(&mut rand::rng(), passphrase).map_err(|error| format!("Could not encrypt the key: {error}"))? };
    let text = stored.to_openssh(LineEnding::LF).map_err(|error| error.to_string())?;
    write_private(path, &text)?;
    let public = key.public_key().to_openssh().map_err(|error| error.to_string())?;
    std::fs::write(&public_path, format!("{public}\n")).map_err(|error| format!("Could not write {}: {error}", public_path.display()))
}

pub fn generate(kind: Kind, comment: &str) -> Result<PrivateKey, String> {
    let mut rng = rand::rng();
    let mut key = match kind {
        Kind::Ed25519 => PrivateKey::random(&mut rng, Algorithm::Ed25519).map_err(|error| error.to_string())?,
        Kind::Rsa3072 | Kind::Rsa4096 => {
            let bits = if kind == Kind::Rsa3072 { 3072 } else { 4096 };
            PrivateKey::from(RsaKeypair::random(&mut rng, bits).map_err(|error| error.to_string())?)
        },
        Kind::Ecdsa256 => PrivateKey::random(&mut rng, Algorithm::Ecdsa { curve: EcdsaCurve::NistP256 }).map_err(|error| error.to_string())?,
        Kind::Ecdsa384 => PrivateKey::random(&mut rng, Algorithm::Ecdsa { curve: EcdsaCurve::NistP384 }).map_err(|error| error.to_string())?,
        Kind::Ecdsa521 => PrivateKey::random(&mut rng, Algorithm::Ecdsa { curve: EcdsaCurve::NistP521 }).map_err(|error| error.to_string())?,
    };
    key.set_comment(comment);
    Ok(key)
}

pub fn generate_to(kind: Kind, path: &Path, comment: &str, passphrase: &str) -> Result<String, String> {
    let key = generate(kind, comment)?;
    save_pair(&key, path, passphrase)?;
    Ok(key.public_key().fingerprint(HashAlg::Sha256).to_string())
}

pub fn import(source: &Path, name: &str, passphrase: &str, keep_passphrase: bool) -> Result<PathBuf, String> {
    let key = russh::keys::load_secret_key(source, if passphrase.is_empty() { None } else { Some(passphrase) }).map_err(|error| match error {
        russh::keys::Error::KeyIsEncrypted => "The key is protected. Enter its passphrase.".to_string(),
        other => format!("Mimir could not read that key: {other}"),
    })?;
    let target = ssh_dir().join(name);
    save_pair(&key, &target, if keep_passphrase { passphrase } else { "" })?;
    Ok(target)
}

fn default_comment() -> String {
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_else(|_| "user".into());
    let host = std::fs::read_to_string("/etc/hostname").map(|text| text.trim().to_string()).ok().filter(|text| !text.is_empty()).or_else(|| std::env::var("HOSTNAME").ok()).unwrap_or_else(|| "mimir".into());
    format!("{user}@{host}")
}

pub struct Manager {
    keys: Vec<KeyInfo>,
    kind: Kind,
    name: String,
    comment: String,
    passphrase: String,
    repeat: String,
    message: Option<(String, bool)>,
    working: Option<mpsc::Receiver<Result<String, String>>>,
    import_path: String,
    import_name: String,
    import_passphrase: String,
    import_keep: bool,
}

impl Manager {
    pub fn new() -> Self {
        Self {
            keys: list(),
            kind: Kind::Ed25519,
            name: Kind::Ed25519.file().into(),
            comment: default_comment(),
            passphrase: String::new(),
            repeat: String::new(),
            message: None,
            working: None,
            import_path: String::new(),
            import_name: String::new(),
            import_passphrase: String::new(),
            import_keep: true,
        }
    }

    pub fn window(&mut self, ctx: &egui::Context, open: &mut bool) -> Option<String> {
        let mut chosen = None;
        if let Some(receiver) = &self.working {
            if let Ok(result) = receiver.try_recv() {
                self.working = None;
                self.message = Some(match result {
                    Ok(text) => (text, false),
                    Err(error) => (error, true),
                });
                self.keys = list();
                self.passphrase.clear();
                self.repeat.clear();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        egui::Window::new("SSH Keys").id(egui::Id::unique("mimir-ssh-keys")).open(open).collapsible(false).default_width(640.0).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.label(RichText::new(format!("Keys in {}", ssh_dir().display())).strong());
            egui::ScrollArea::vertical().max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
                if self.keys.is_empty() {
                    ui.label(RichText::new("No keys yet.").weak());
                }
                egui::Grid::new(egui::Id::unique("mimir-ssh-key-list")).num_columns(4).spacing([10.0, 4.0]).striped(true).show(ui, |ui| {
                    for key in &self.keys {
                        ui.label(remote_name(&key.public));
                        ui.label(RichText::new(&key.algorithm).weak());
                        ui.add(egui::Label::new(RichText::new(&key.fingerprint).monospace().small()).selectable(true)).on_hover_text(&key.comment);
                        ui.horizontal(|ui| {
                            if ui.small_button("Copy Public Key").clicked() {
                                ui.ctx().copy_text(key.text.clone());
                                self.message = Some(("The public key is on the clipboard. Add it to ~/.ssh/authorized_keys on the server.".into(), false));
                            }
                            if let Some(private) = &key.private {
                                if ui.small_button("Use").on_hover_text("Use this key for the connection").clicked() {
                                    chosen = Some(private.display().to_string());
                                }
                            }
                        });
                        ui.end_row();
                    }
                });
            });
            ui.separator();
            ui.label(RichText::new("Generate a new key pair").strong());
            egui::Grid::new(egui::Id::unique("mimir-ssh-key-new")).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Type");
                let before = self.kind;
                egui::ComboBox::from_id_salt("mimir-key-kind").selected_text(self.kind.label()).show_ui(ui, |ui| {
                    for kind in Kind::ALL {
                        ui.selectable_value(&mut self.kind, kind, kind.label());
                    }
                });
                if before != self.kind && self.name == before.file() {
                    self.name = self.kind.file().into();
                }
                ui.end_row();
                ui.label("File name");
                ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(240.0));
                ui.end_row();
                ui.label("Comment");
                ui.add(egui::TextEdit::singleline(&mut self.comment).desired_width(240.0));
                ui.end_row();
                ui.label("Passphrase");
                ui.add(egui::TextEdit::singleline(&mut self.passphrase).password(true).hint_text("recommended").desired_width(240.0));
                ui.end_row();
                ui.label("Repeat");
                ui.add(egui::TextEdit::singleline(&mut self.repeat).password(true).desired_width(240.0));
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if self.working.is_some() {
                    ui.spinner();
                    ui.label("Generating...");
                } else if ui.button("Generate").clicked() {
                    let name = self.name.trim().to_string();
                    if name.is_empty() || name.contains('/') || name.contains('\\') {
                        self.message = Some(("Enter a file name without folders.".into(), true));
                    } else if self.passphrase != self.repeat {
                        self.message = Some(("The passphrases do not match.".into(), true));
                    } else {
                        let (sender, receiver) = mpsc::channel();
                        let (kind, comment, passphrase) = (self.kind, self.comment.clone(), self.passphrase.clone());
                        let path = ssh_dir().join(&name);
                        let wake = ui.ctx().clone();
                        std::thread::spawn(move || {
                            let result = generate_to(kind, &path, &comment, &passphrase).map(|print| format!("Created {} ({print}).", path.display()));
                            let _ = sender.send(result);
                            wake.request_repaint();
                        });
                        self.working = Some(receiver);
                    }
                }
            });
            ui.separator();
            ui.label(RichText::new("Import a private key").strong());
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.import_path).hint_text("OpenSSH, PEM or PuTTY key file").desired_width(300.0));
                if ui.button("Browse...").clicked() {
                    if let Some(path) = rfd::FileDialog::new().set_title("Choose a Private Key").pick_file() {
                        if self.import_name.is_empty() {
                            self.import_name = remote_name(&path);
                        }
                        self.import_path = path.display().to_string();
                    }
                }
            });
            egui::Grid::new(egui::Id::unique("mimir-ssh-key-import")).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Save as");
                ui.add(egui::TextEdit::singleline(&mut self.import_name).hint_text("file name in ~/.ssh").desired_width(240.0));
                ui.end_row();
                ui.label("Passphrase");
                ui.add(egui::TextEdit::singleline(&mut self.import_passphrase).password(true).hint_text("if the key has one").desired_width(240.0));
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut self.import_keep, "Keep the passphrase on the saved copy");
                ui.end_row();
            });
            if ui.button("Import").clicked() {
                let name = self.import_name.trim().to_string();
                if name.is_empty() || name.contains('/') {
                    self.message = Some(("Enter a file name without folders.".into(), true));
                } else {
                    self.message = Some(match import(Path::new(self.import_path.trim()), &name, &self.import_passphrase, self.import_keep) {
                        Ok(path) => {
                            self.import_passphrase.clear();
                            (format!("Imported as {}.", path.display()), false)
                        },
                        Err(error) => (error, true),
                    });
                    self.keys = list();
                }
            }
            if let Some((message, error)) = &self.message {
                ui.add_space(6.0);
                let color = if *error { ui.visuals().error_fg_color } else { ui.visuals().text_color() };
                ui.label(RichText::new(message.as_str()).color(color));
            }
        });
        chosen
    }
}

fn remote_name(path: &Path) -> String {
    crate::remote::file_name(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_and_reads_keys() {
        let dir = std::env::temp_dir().join(format!("mimir-keytest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (kind, name) in [(Kind::Ed25519, "ed"), (Kind::Ecdsa256, "ec"), (Kind::Rsa3072, "rsa")] {
            let path = dir.join(name);
            generate_to(kind, &path, "test@mimir", "secret pass").unwrap();
            assert!(russh::keys::load_secret_key(&path, None).is_err());
            let key = russh::keys::load_secret_key(&path, Some("secret pass")).unwrap();
            let public = std::fs::read_to_string(dir.join(format!("{name}.pub"))).unwrap();
            assert_eq!(PublicKey::from_openssh(public.trim()).unwrap().key_data(), key.public_key().key_data());
            assert!(generate_to(kind, &path, "", "").is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
