// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use super::compile::HeaderMod;
use super::rule::HeaderOperation;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderChange {
    pub header: String,
    pub operation: HeaderOperation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub extension_id: String,
    pub ruleset_id: String,
    pub rule_id: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Appended,
    Set(usize),
    Removed,
}

#[derive(Default)]
pub(crate) struct HeaderMerger {
    state: FxHashMap<String, State>,
    pub changes: Vec<HeaderChange>,
}

impl HeaderMerger {
    pub fn apply(
        &mut self,
        ext_idx: usize,
        ext_id: &str,
        ruleset_id: &str,
        rule_id: u32,
        mods: &[HeaderMod],
    ) -> bool {
        let mut any = false;
        for m in mods {
            let cur = self.state.get(&*m.name).copied();
            let allowed = match (m.op, cur) {
                (_, None) => true,
                (HeaderOperation::Append, Some(State::Appended)) => true,
                (HeaderOperation::Append, Some(State::Set(e))) => e == ext_idx,
                _ => false,
            };
            if !allowed {
                continue;
            }
            let next = match (m.op, cur) {
                (HeaderOperation::Append, Some(s)) => s,
                (HeaderOperation::Append, None) => State::Appended,
                (HeaderOperation::Set, _) => State::Set(ext_idx),
                (HeaderOperation::Remove, _) => State::Removed,
            };
            self.state.insert(m.name.to_string(), next);
            self.changes.push(HeaderChange {
                header: m.name.to_string(),
                operation: m.op,
                value: m.value.as_ref().map(|v| v.to_string()),
                extension_id: ext_id.to_string(),
                ruleset_id: ruleset_id.to_string(),
                rule_id,
            });
            any = true;
        }
        any
    }
}

pub fn apply_request_header_changes(headers: &mut Vec<(String, String)>, changes: &[HeaderChange]) {
    for c in changes {
        match c.operation {
            HeaderOperation::Remove => headers.retain(|(n, _)| !n.eq_ignore_ascii_case(&c.header)),
            HeaderOperation::Set => {
                headers.retain(|(n, _)| !n.eq_ignore_ascii_case(&c.header));
                headers.push((c.header.clone(), c.value.clone().unwrap_or_default()));
            }
            HeaderOperation::Append => {
                let v = c.value.clone().unwrap_or_default();
                let sep = if c.header == "cookie" { "; " } else { ", " };
                match headers
                    .iter_mut()
                    .find(|(n, _)| n.eq_ignore_ascii_case(&c.header))
                {
                    Some((_, existing)) if !existing.is_empty() => {
                        existing.push_str(sep);
                        existing.push_str(&v);
                    }
                    Some((_, existing)) => *existing = v,
                    None => headers.push((c.header.clone(), v)),
                }
            }
        }
    }
}

pub fn apply_response_header_changes(
    headers: &mut Vec<(String, String)>,
    changes: &[HeaderChange],
) {
    for c in changes {
        match c.operation {
            HeaderOperation::Remove => headers.retain(|(n, _)| !n.eq_ignore_ascii_case(&c.header)),
            HeaderOperation::Set => {
                headers.retain(|(n, _)| !n.eq_ignore_ascii_case(&c.header));
                headers.push((c.header.clone(), c.value.clone().unwrap_or_default()));
            }
            HeaderOperation::Append => {
                headers.push((c.header.clone(), c.value.clone().unwrap_or_default()))
            }
        }
    }
}
