// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;

use webext::package::{self, InstallOptions, Store};

const SAMPLES: &[(&str, &str, &str)] = &[
    ("dark-reader-cws", "https://chromewebstore.google.com/detail/dark-reader/eimadpbcbfnmbkopoojfekhnkhdbieeh", "crx"),
    ("dark-reader-amo", "https://addons.mozilla.org/en-US/firefox/addon/darkreader/", "xpi"),
    ("ublock-origin-lite-cws", "https://chromewebstore.google.com/detail/ublock-origin-lite/ddkjiahejlhfcafbddmgiahcphecmpfh", "crx"),
    ("sponsorblock-cws", "https://chromewebstore.google.com/detail/sponsorblock-for-youtube/mnjggcdmjocbbbhaepdhchncahnbgone", "crx"),
    ("bitwarden-cws", "https://chromewebstore.google.com/detail/bitwarden-password-manager/nngceckbapebfimnlniiiahkandclblb", "crx"),
    ("return-youtube-dislike-cws", "https://chromewebstore.google.com/detail/return-youtube-dislike/gebbhagfogifgggkldgodflihgfeippi", "crx"),
    ("bitwarden-edge", "https://microsoftedge.microsoft.com/addons/detail/bitwarden-password-manager/jbkfoedolllekgbhcbcoahefnbanhhlh", "crx"),
    ("ublock-origin-opera", "https://addons.opera.com/en/extensions/details/ublock/", "crx"),
    ("multi-account-containers-amo", "https://addons.mozilla.org/en-US/firefox/addon/multi-account-containers/", "xpi"),
    ("sponsorblock-amo", "https://addons.mozilla.org/en-US/firefox/addon/sponsorblock/", "xpi"),
];

fn main() {
    let base = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../experiments"));
    let samples = base.join("ext-samples");
    let installed_root = base.join("ext-installed");
    std::fs::create_dir_all(&samples).unwrap();
    let options = InstallOptions { ui_locale: "en_US".into(), ..Default::default() };
    let mut failures = 0;
    for (label, url, extension) in SAMPLES {
        println!("== {label}");
        let file = samples.join(format!("{label}.{extension}"));
        let link = match package::parse_store_url(url) {
            Ok(link) => link,
            Err(error) => {
                println!("   link error: {error}");
                failures += 1;
                continue;
            }
        };
        let mut expected_id = link.id.clone();
        if link.store == Store::FirefoxAddons {
            if let Ok(addon) = package::amo_lookup(link.slug.as_deref().unwrap_or("")) {
                expected_id = addon.guid;
            }
        }
        if !file.is_file() {
            let result = package::direct_download_url(&link).and_then(|direct| {
                println!("   download {direct}");
                package::download(&direct)
            });
            match result {
                Ok(bytes) => std::fs::write(&file, bytes).unwrap(),
                Err(error) => {
                    println!("   download error: {error}");
                    failures += 1;
                    continue;
                }
            }
        }
        match package::install_file(&file, &installed_root, &options) {
            Ok(installed) => {
                let m = &installed.manifest;
                let id_check = match &expected_id {
                    Some(expected) if expected == &installed.id => "matches the store id".to_string(),
                    Some(expected) => {
                        failures += 1;
                        format!("DIFFERS from the store id {expected}")
                    }
                    None => "no store id to compare".to_string(),
                };
                println!("   id {} ({id_check})", installed.id);
                println!("   {:?} {:?} {:?} signature {:?}", installed.kind, installed.family, installed.format, installed.signature);
                println!("   {} {} (MV{}) at {}", m.name, m.version, m.manifest_version, installed.dir.display());
                println!(
                    "   background {:?} | content scripts {} | action {} | options {} | dnr rulesets {} | war {}",
                    m.background.as_ref().map(|b| b.service_worker.clone().or(b.page.clone()).unwrap_or_else(|| b.scripts.join(","))),
                    m.content_scripts.len(),
                    m.action.as_ref().map(|a| format!("{:?} popup={:?}", a.kind, a.default_popup)).unwrap_or_else(|| "none".into()),
                    m.options.as_ref().map(|o| o.page.clone()).unwrap_or_else(|| "none".into()),
                    m.rule_resources.len(),
                    m.web_accessible_resources.len()
                );
                println!("   permissions {:?}", m.permissions);
                println!("   host permissions {:?}", m.host_permissions);
                if !m.optional_permissions.is_empty() || !m.optional_host_permissions.is_empty() {
                    println!("   optional {:?} {:?}", m.optional_permissions, m.optional_host_permissions);
                }
                if let Some(gecko) = &m.gecko {
                    println!("   gecko {:?} min {:?}", gecko.id, gecko.strict_min_version);
                }
                for warning in &installed.warnings {
                    println!("   warning: {warning}");
                }
            }
            Err(error) => {
                println!("   install error: {error}");
                failures += 1;
            }
        }
    }
    println!("failures: {failures}");
}
