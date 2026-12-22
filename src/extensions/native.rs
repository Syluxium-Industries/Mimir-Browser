// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use serde_json::Value;

use super::Ext;

static HOSTS: Mutex<Option<HashMap<u64, (Child, ChildStdin)>>> = Mutex::new(None);

fn folders(firefox: bool) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let mut list = Vec::new();
    let chromium = [
        config.join("mimir/NativeMessagingHosts"),
        config.join("google-chrome/NativeMessagingHosts"),
        config.join("chromium/NativeMessagingHosts"),
        config.join("BraveSoftware/Brave-Browser/NativeMessagingHosts"),
        config.join("microsoft-edge/NativeMessagingHosts"),
        config.join("vivaldi/NativeMessagingHosts"),
        PathBuf::from("/etc/opt/chrome/native-messaging-hosts"),
        PathBuf::from("/etc/chromium/native-messaging-hosts"),
    ];
    let mozilla = [
        home.join(".mozilla/native-messaging-hosts"),
        config.join("mozilla/native-messaging-hosts"),
        PathBuf::from("/usr/lib/mozilla/native-messaging-hosts"),
        PathBuf::from("/usr/lib64/mozilla/native-messaging-hosts"),
        PathBuf::from("/usr/share/mozilla/native-messaging-hosts"),
    ];
    if firefox {
        list.extend(mozilla);
        list.extend(chromium);
    } else {
        list.extend(chromium);
        list.extend(mozilla);
    }
    list
}

fn find(ext: &Ext, name: &str) -> Result<(PathBuf, Value), String> {
    if name.is_empty() || !name.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '_')) {
        return Err("Invalid native messaging host name specified.".into());
    }
    for folder in folders(ext.firefox) {
        let path = folder.join(format!("{name}.json"));
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let origin = format!("chrome-extension://{}/", ext.id);
        let allowed = manifest.get("allowed_origins").and_then(Value::as_array).is_some_and(|list| list.iter().any(|item| item.as_str() == Some(origin.as_str())))
            || manifest.get("allowed_extensions").and_then(Value::as_array).is_some_and(|list| list.iter().any(|item| item.as_str() == Some(ext.id.as_str())));
        if !allowed {
            continue;
        }
        let program = manifest.get("path").and_then(Value::as_str).ok_or("The native messaging host has no path.")?;
        let program = if program.starts_with('/') { PathBuf::from(program) } else { folder.join(program) };
        return Ok((program, manifest));
    }
    Err("Specified native messaging host not found.".into())
}

fn spawn(ext: &Ext, name: &str) -> Result<Child, String> {
    let (program, _) = find(ext, name)?;
    let origin = if ext.firefox { ext.id.clone() } else { format!("chrome-extension://{}/", ext.id) };
    Command::new(&program)
        .arg(&origin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("The native messaging host could not start: {error}"))
}

fn write_message(stdin: &mut ChildStdin, message: &Value) -> std::io::Result<()> {
    let bytes = message.to_string().into_bytes();
    stdin.write_all(&(bytes.len() as u32).to_le_bytes())?;
    stdin.write_all(&bytes)?;
    stdin.flush()
}

fn read_message(stdout: &mut impl Read) -> Option<Value> {
    let mut length = [0u8; 4];
    stdout.read_exact(&mut length).ok()?;
    let length = u32::from_le_bytes(length) as usize;
    if length > 64 * 1024 * 1024 {
        return None;
    }
    let mut body = vec![0u8; length];
    stdout.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

pub fn connect(ext: &Ext, name: &str, port: u64, deliver: impl Fn(Option<Value>) + Send + 'static) -> Result<(), String> {
    let mut child = spawn(ext, name)?;
    let stdin = child.stdin.take().ok_or("The native messaging host could not start.")?;
    let mut stdout = child.stdout.take().ok_or("The native messaging host could not start.")?;
    HOSTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(port, (child, stdin));
    std::thread::spawn(move || {
        while let Some(message) = read_message(&mut stdout) {
            deliver(Some(message));
        }
        deliver(None);
        close(port);
    });
    Ok(())
}

pub fn post(port: u64, message: &Value) -> bool {
    let mut hosts = HOSTS.lock().unwrap();
    let Some((_, stdin)) = hosts.as_mut().and_then(|map| map.get_mut(&port)) else {
        return false;
    };
    write_message(stdin, message).is_ok()
}

pub fn close(port: u64) {
    if let Some((mut child, stdin)) = HOSTS.lock().unwrap().as_mut().and_then(|map| map.remove(&port)) {
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub fn send_once(ext: &Ext, name: &str, message: &Value) -> Result<Value, String> {
    let mut child = spawn(ext, name)?;
    let mut stdin = child.stdin.take().ok_or("The native messaging host could not start.")?;
    let mut stdout = child.stdout.take().ok_or("The native messaging host could not start.")?;
    write_message(&mut stdin, message).map_err(|error| error.to_string())?;
    let reply = read_message(&mut stdout);
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    reply.ok_or_else(|| "Native host has exited.".into())
}
