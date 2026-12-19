// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use crate::remote::Profile;

const SERVICE: &str = "Mimir";

pub fn account(profile: &Profile) -> String {
    let user = profile.user.trim();
    let host = crate::sitecfg::clean_host(&profile.host);
    format!("{}://{}@{}:{}", profile.protocol_key(), user, host, profile.port)
}

pub fn proxy_account(profile: &Profile) -> String {
    format!("proxy://{}@{}:{}", profile.extra.proxy_user.trim(), crate::sitecfg::clean_host(&profile.extra.proxy_host), profile.extra.proxy_port)
}

fn entry(name: &str) -> Option<keyring::Entry> {
    if std::env::var_os("MIMIR_NO_KEYRING").is_some_and(|value| !value.is_empty()) {
        return None;
    }
    keyring::Entry::new(SERVICE, name).ok()
}

pub fn load(name: &str) -> Option<String> {
    entry(name)?.get_password().ok().filter(|password| !password.is_empty())
}

pub fn save(name: &str, password: &str) -> Result<(), String> {
    let entry = entry(name).ok_or("The system keyring is not available.")?;
    entry.set_password(password).map_err(|error| format!("Could not save the password in the system keyring: {error}"))
}

pub fn forget(name: &str) {
    if let Some(entry) = entry(name) {
        let _ = entry.delete_credential();
    }
}
