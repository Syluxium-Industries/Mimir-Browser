// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;

use crate::settings::{config_dir, write_atomic};

#[derive(Default)]
pub struct SitePermissions {
    pub location: BTreeMap<String, bool>,
}

impl SitePermissions {
    pub fn load() -> Self {
        let mut permissions = SitePermissions::default();
        let Some(text) = config_dir().and_then(|dir| std::fs::read_to_string(dir.join("site-permissions.conf")).ok()) else {
            return permissions;
        };
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            if let (Some(choice), Some("location"), Some(site)) = (parts.next(), parts.next(), parts.next()) {
                match choice {
                    "allow" => {
                        permissions.location.insert(site.to_lowercase(), true);
                    },
                    "block" => {
                        permissions.location.insert(site.to_lowercase(), false);
                    },
                    _ => {},
                }
            }
        }
        permissions
    }

    fn save(&self) -> Result<(), String> {
        let dir = config_dir().ok_or("no folder for settings was found")?;
        let text: String = self.location.iter().map(|(site, allowed)| format!("{} location {site}\n", if *allowed { "allow" } else { "block" })).collect();
        write_atomic(&dir.join("site-permissions.conf"), &text)
    }

    pub fn location_for(&self, site: &str) -> Option<bool> {
        self.location.get(site).copied()
    }

    pub fn set_location(&mut self, site: &str, allowed: bool) -> Result<(), String> {
        self.location.insert(site.to_lowercase(), allowed);
        self.save()
    }

    pub fn remove_location(&mut self, site: &str) -> Result<(), String> {
        self.location.remove(site);
        self.save()
    }
}
