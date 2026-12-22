// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::compile::{CompileOptions, CompiledRule, RuleScope, compile_rule};
use super::index::{Index, IndexStats};
use super::rule::{Rule, RuleResource};

pub const DYNAMIC_RULESET_ID: &str = "_dynamic";
pub const SESSION_RULESET_ID: &str = "_session";

#[derive(Clone, Debug)]
pub struct Limits {
    pub guaranteed_static_rules: usize,
    pub global_static_rules: usize,
    pub max_static_rulesets: usize,
    pub max_enabled_static_rulesets: usize,
    pub max_regex_rules: usize,
    pub max_dynamic_rules: usize,
    pub max_unsafe_dynamic_rules: usize,
    pub max_session_rules: usize,
    pub max_unsafe_session_rules: usize,
    pub max_disabled_static_rules: usize,
    pub regex_size_limit: usize,
    pub matched_rule_lifetime: Duration,
    pub max_matched_records: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            guaranteed_static_rules: 30_000,
            global_static_rules: 300_000,
            max_static_rulesets: 100,
            max_enabled_static_rulesets: 50,
            max_regex_rules: 1_000,
            max_dynamic_rules: 30_000,
            max_unsafe_dynamic_rules: 5_000,
            max_session_rules: 5_000,
            max_unsafe_session_rules: 5_000,
            max_disabled_static_rules: 5_000,
            regex_size_limit: 256 * 1024,
            matched_rule_lifetime: Duration::from_secs(300),
            max_matched_records: 20_000,
        }
    }
}

impl Limits {
    pub fn unlimited() -> Self {
        Limits {
            guaranteed_static_rules: usize::MAX / 4,
            global_static_rules: usize::MAX / 4,
            max_static_rulesets: usize::MAX,
            max_enabled_static_rulesets: usize::MAX,
            max_regex_rules: usize::MAX,
            max_dynamic_rules: usize::MAX,
            max_unsafe_dynamic_rules: usize::MAX,
            max_session_rules: usize::MAX,
            max_unsafe_session_rules: usize::MAX,
            max_disabled_static_rules: usize::MAX,
            ..Limits::default()
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExtensionConfig {
    pub id: String,
    pub root: PathBuf,
    pub rule_resources: Vec<RuleResource>,
    pub storage_dir: Option<PathBuf>,
    pub feedback_permission: bool,
    pub base_url: Option<String>,
}

impl ExtensionConfig {
    pub fn new(id: &str, root: impl Into<PathBuf>) -> Self {
        ExtensionConfig {
            id: id.to_string(),
            root: root.into(),
            rule_resources: Vec::new(),
            storage_dir: None,
            feedback_permission: false,
            base_url: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LoadReport {
    pub enabled_rulesets: Vec<String>,
    pub rules_loaded: usize,
    pub regex_rules: usize,
    pub warnings: Vec<String>,
    pub load_time: Duration,
}

pub(crate) struct Ruleset {
    pub id: String,
    pub rules: Vec<CompiledRule>,
    pub regex_count: usize,
    pub raw: Vec<Rule>,
}

impl Ruleset {
    pub fn build(id: &str, rules: Vec<CompiledRule>, raw: Vec<Rule>) -> Ruleset {
        let regex_count = rules.iter().filter(|r| r.is_regex()).count();
        Ruleset {
            id: id.to_string(),
            rules,
            regex_count,
            raw,
        }
    }

    pub fn empty(id: &str) -> Ruleset {
        Ruleset::build(id, Vec::new(), Vec::new())
    }
}

pub(crate) const KEY_SHIFT: u32 = 25;
pub(crate) const RULE_MASK: u32 = (1 << KEY_SHIFT) - 1;
pub(crate) const MAX_STATIC_SLOTS: usize = 125;

#[derive(Default)]
pub(crate) struct Indexes {
    pub request: Index,
    pub response: Index,
}

impl Indexes {
    pub fn build(sets: &[(u16, &Ruleset)]) -> Indexes {
        let mut req = Vec::new();
        let mut resp = Vec::new();
        for (key, rs) in sets {
            for (i, r) in rs.rules.iter().enumerate() {
                let id = ((*key as u32) << KEY_SHIFT) | i as u32;
                if r.response.is_some() {
                    resp.push((id, r));
                } else {
                    req.push((id, r));
                }
            }
        }
        Indexes {
            request: Index::build(&req),
            response: Index::build(&resp),
        }
    }

    pub fn stats(&self) -> (IndexStats, IndexStats) {
        (self.request.stats, self.response.stats)
    }
}

pub(crate) struct StaticSlot {
    pub resource: RuleResource,
    pub loaded: Option<Ruleset>,
    pub disabled: FxHashSet<u32>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PersistedState {
    #[serde(default)]
    enabled_rulesets: Option<Vec<String>>,
    #[serde(default)]
    disabled_rule_ids: BTreeMap<String, BTreeSet<u32>>,
    #[serde(default)]
    display_action_count_as_badge_text: bool,
}

pub(crate) struct ExtState {
    pub id: String,
    pub config: ExtensionConfig,
    pub base_url: String,
    pub statics: Vec<StaticSlot>,
    pub dynamic: Ruleset,
    pub session: Ruleset,
    pub badge_text: bool,
    pub enabled_overridden: bool,
    pub session_ix: Indexes,
    pub dynamic_ix: Indexes,
    pub static_ix: Indexes,
}

pub(crate) const SESSION_KEY: u16 = 0;
pub(crate) const DYNAMIC_KEY: u16 = 1;

impl ExtState {
    pub fn active(&self) -> impl Iterator<Item = (u16, &Ruleset, Option<&FxHashSet<u32>>)> {
        let fixed = [
            (SESSION_KEY, &self.session, None),
            (DYNAMIC_KEY, &self.dynamic, None),
        ];
        fixed
            .into_iter()
            .chain(self.statics.iter().enumerate().filter_map(|(i, s)| {
                s.loaded.as_ref().map(|r| {
                    (
                        (i + 2) as u16,
                        r,
                        if s.disabled.is_empty() {
                            None
                        } else {
                            Some(&s.disabled)
                        },
                    )
                })
            }))
    }

    pub fn rebuild_static_index(&mut self) {
        let sets: Vec<(u16, &Ruleset)> = self
            .statics
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.loaded.as_ref().map(|r| ((i + 2) as u16, r)))
            .collect();
        self.static_ix = Indexes::build(&sets);
    }

    pub fn rebuild_dynamic_index(&mut self) {
        self.dynamic_ix = Indexes::build(&[(DYNAMIC_KEY, &self.dynamic)]);
    }

    pub fn rebuild_session_index(&mut self) {
        self.session_ix = Indexes::build(&[(SESSION_KEY, &self.session)]);
    }

    pub fn index_groups(&self) -> [&Indexes; 3] {
        [&self.session_ix, &self.dynamic_ix, &self.static_ix]
    }

    pub fn disabled_for(&self, key: u16) -> Option<&FxHashSet<u32>> {
        if key < 2 {
            return None;
        }
        let d = &self.statics[(key - 2) as usize].disabled;
        if d.is_empty() { None } else { Some(d) }
    }

    pub fn ruleset(&self, key: u16) -> &Ruleset {
        match key {
            SESSION_KEY => &self.session,
            DYNAMIC_KEY => &self.dynamic,
            k => self.statics[(k - 2) as usize]
                .loaded
                .as_ref()
                .expect("loaded ruleset"),
        }
    }

    pub fn static_rule_count(&self) -> usize {
        self.statics
            .iter()
            .filter_map(|s| s.loaded.as_ref())
            .map(|r| r.rules.len())
            .sum()
    }

    pub fn static_regex_count(&self) -> usize {
        self.statics
            .iter()
            .filter_map(|s| s.loaded.as_ref())
            .map(|r| r.regex_count)
            .sum()
    }

    pub fn enabled_ids(&self) -> Vec<String> {
        self.statics
            .iter()
            .filter(|s| s.loaded.is_some())
            .map(|s| s.resource.id.clone())
            .collect()
    }

    fn state_path(&self) -> Option<PathBuf> {
        self.config
            .storage_dir
            .as_ref()
            .map(|d| d.join("dnr-state.json"))
    }

    fn dynamic_path(&self) -> Option<PathBuf> {
        self.config
            .storage_dir
            .as_ref()
            .map(|d| d.join("dnr-dynamic-rules.json"))
    }

    pub fn persist_state(&self) -> Result<(), String> {
        let Some(path) = self.state_path() else {
            return Ok(());
        };
        let mut st = PersistedState {
            enabled_rulesets: if self.enabled_overridden {
                Some(self.enabled_ids())
            } else {
                None
            },
            display_action_count_as_badge_text: self.badge_text,
            ..Default::default()
        };
        for s in &self.statics {
            if !s.disabled.is_empty() {
                st.disabled_rule_ids
                    .insert(s.resource.id.clone(), s.disabled.iter().copied().collect());
            }
        }
        write_atomic(
            &path,
            &serde_json::to_vec_pretty(&st).map_err(|e| e.to_string())?,
        )
    }

    pub fn persist_dynamic(&self) -> Result<(), String> {
        let Some(path) = self.dynamic_path() else {
            return Ok(());
        };
        write_atomic(
            &path,
            &serde_json::to_vec(&self.dynamic.raw).map_err(|e| e.to_string())?,
        )
    }

    pub fn ruleset_path(&self, resource: &RuleResource) -> Option<PathBuf> {
        resolve_path(&self.config.root, &resource.path)
    }
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Internal error while persisting rules: {e}"))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, data)
        .map_err(|e| format!("Internal error while persisting rules: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("Internal error while persisting rules: {e}"))
}

fn resolve_path(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim_start_matches('/');
    let p = Path::new(rel);
    if p.components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    Some(root.join(p))
}

pub(crate) fn parse_rules_json(
    text: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<Rule>, String> {
    if let Ok(rules) = serde_json::from_str::<Vec<Rule>>(text) {
        return Ok(rules);
    }
    let values: Vec<Value> =
        serde_json::from_str(text).map_err(|e| format!("Invalid JSON: {e}"))?;
    let mut out = Vec::with_capacity(values.len());
    for (i, v) in values.into_iter().enumerate() {
        match serde_json::from_value::<Rule>(v) {
            Ok(r) => out.push(r),
            Err(e) => warnings.push(format!("Rule at index {i} failed to parse: {e}")),
        }
    }
    Ok(out)
}

pub(crate) fn compile_static(
    ruleset_id: &str,
    rules: &[Rule],
    limits: &Limits,
    warnings: &mut Vec<String>,
) -> Vec<CompiledRule> {
    let opts = CompileOptions {
        scope: RuleScope::Static,
        regex_size_limit: limits.regex_size_limit,
        build_regex_now: false,
    };
    let mut seen: FxHashSet<i64> = FxHashSet::default();
    let mut out = Vec::with_capacity(rules.len());
    let mut regex = 0usize;
    let mut regex_dropped = 0usize;
    for r in rules {
        if !seen.insert(r.id) {
            warnings.push(format!(
                "Ruleset {ruleset_id}: Rule with id {} does not have a unique ID.",
                r.id
            ));
            continue;
        }
        match compile_rule(r, &opts) {
            Ok(c) => {
                if c.is_regex() {
                    if regex >= limits.max_regex_rules {
                        regex_dropped += 1;
                        continue;
                    }
                    regex += 1;
                }
                out.push(c);
            }
            Err(e) => warnings.push(format!("Ruleset {ruleset_id}: {e}")),
        }
    }
    if regex_dropped > 0 {
        warnings.push(format!(
            "Ruleset {ruleset_id}: {regex_dropped} regex rules ignored because the regex rule count limit was exceeded."
        ));
    }
    out
}

pub(crate) fn load_static_ruleset(
    ext: &ExtState,
    slot: usize,
    limits: &Limits,
    warnings: &mut Vec<String>,
) -> Result<Ruleset, String> {
    let res = &ext.statics[slot].resource;
    let path = ext
        .ruleset_path(res)
        .ok_or_else(|| format!("Invalid ruleset path: {}.", res.path))?;
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "Ruleset with id {}: could not read {}: {e}",
            res.id, res.path
        )
    })?;
    let rules = parse_rules_json(&text, warnings)
        .map_err(|e| format!("Ruleset with id {}: {e}", res.id))?;
    let compiled = compile_static(&res.id, &rules, limits, warnings);
    Ok(Ruleset::build(&res.id, compiled, Vec::new()))
}

pub(crate) fn new_ext_state(
    config: ExtensionConfig,
    limits: &Limits,
) -> Result<(ExtState, Option<Vec<String>>, LoadReport), String> {
    let start = Instant::now();
    let mut report = LoadReport::default();
    let mut ids = FxHashSet::default();
    if config.rule_resources.len() > limits.max_static_rulesets.min(MAX_STATIC_SLOTS) {
        return Err("The number of static rulesets exceeds the ruleset count limit.".to_string());
    }
    for r in &config.rule_resources {
        if r.id.is_empty() || r.id.starts_with('_') || !ids.insert(r.id.clone()) {
            return Err(format!("Invalid ruleset id: {}.", r.id));
        }
        if resolve_path(&config.root, &r.path).is_none() {
            return Err(format!("Invalid ruleset path: {}.", r.path));
        }
    }
    let base_url = config
        .base_url
        .clone()
        .unwrap_or_else(|| format!("chrome-extension://{}", config.id));
    let mut st = PersistedState::default();
    if let Some(dir) = &config.storage_dir {
        if let Ok(text) = std::fs::read_to_string(dir.join("dnr-state.json")) {
            st = serde_json::from_str(&text).unwrap_or_default();
        }
    }
    let statics = config
        .rule_resources
        .iter()
        .map(|r| StaticSlot {
            resource: r.clone(),
            loaded: None,
            disabled: st
                .disabled_rule_ids
                .get(&r.id)
                .map(|s| s.iter().copied().collect())
                .unwrap_or_default(),
        })
        .collect();
    let mut dynamic_raw = Vec::new();
    if let Some(dir) = &config.storage_dir {
        if let Ok(text) = std::fs::read_to_string(dir.join("dnr-dynamic-rules.json")) {
            dynamic_raw = parse_rules_json(&text, &mut report.warnings).unwrap_or_default();
        }
    }
    let opts = CompileOptions {
        scope: RuleScope::Dynamic,
        regex_size_limit: limits.regex_size_limit,
        build_regex_now: false,
    };
    let mut kept_raw = Vec::new();
    let mut compiled = Vec::new();
    for r in dynamic_raw {
        match compile_rule(&r, &opts) {
            Ok(c) => {
                compiled.push(c);
                kept_raw.push(r);
            }
            Err(e) => report.warnings.push(format!("Dynamic rule dropped: {e}")),
        }
    }
    let mut ext = ExtState {
        id: config.id.clone(),
        base_url,
        statics,
        dynamic: Ruleset::build(DYNAMIC_RULESET_ID, compiled, kept_raw),
        session: Ruleset::empty(SESSION_RULESET_ID),
        badge_text: st.display_action_count_as_badge_text,
        enabled_overridden: st.enabled_rulesets.is_some(),
        session_ix: Indexes::default(),
        dynamic_ix: Indexes::default(),
        static_ix: Indexes::default(),
        config,
    };
    ext.rebuild_dynamic_index();
    report.load_time = start.elapsed();
    Ok((ext, st.enabled_rulesets, report))
}

pub(crate) fn update_rules(
    current: &Ruleset,
    remove_ids: &[i64],
    add: &[Value],
    scope: RuleScope,
    limits: &Limits,
    other_regex: usize,
) -> Result<Ruleset, String> {
    let opts = CompileOptions {
        scope,
        regex_size_limit: limits.regex_size_limit,
        build_regex_now: true,
    };
    let lazy = CompileOptions {
        build_regex_now: false,
        ..opts
    };
    let remove: FxHashSet<i64> = remove_ids.iter().copied().collect();
    let mut raw: Vec<Rule> = Vec::with_capacity(current.raw.len() + add.len());
    let mut compiled: Vec<CompiledRule> = Vec::with_capacity(current.raw.len() + add.len());
    for r in current.raw.iter().filter(|r| !remove.contains(&r.id)) {
        compiled.push(compile_rule(r, &lazy)?);
        raw.push(r.clone());
    }
    let mut ids: FxHashSet<i64> = raw.iter().map(|r| r.id).collect();
    for (i, v) in add.iter().enumerate() {
        let r: Rule =
            serde_json::from_value(v.clone()).map_err(|e| format!("Error at index {i}: {e}"))?;
        let c = compile_rule(&r, &opts)?;
        if !ids.insert(r.id) {
            return Err(format!("Rule with id {} does not have a unique ID.", r.id));
        }
        compiled.push(c);
        raw.push(r);
    }
    let (max, max_unsafe, label) = match scope {
        RuleScope::Session => (
            limits.max_session_rules,
            limits.max_unsafe_session_rules,
            "Session",
        ),
        _ => (
            limits.max_dynamic_rules,
            limits.max_unsafe_dynamic_rules,
            "Dynamic",
        ),
    };
    let unsafe_count = raw.iter().filter(|r| !r.action.kind.is_safe()).count();
    let regex_count = raw
        .iter()
        .filter(|r| r.condition.regex_filter.is_some())
        .count();
    if raw.len() > max {
        return Err(format!("{label} rule count exceeded."));
    }
    if unsafe_count > max_unsafe {
        return Err(format!("{label} unsafe rule count exceeded."));
    }
    if regex_count + other_regex > limits.max_regex_rules {
        return Err(format!("{label} rule count for regex rules exceeded."));
    }
    let id = if scope == RuleScope::Session {
        SESSION_RULESET_ID
    } else {
        DYNAMIC_RULESET_ID
    };
    Ok(Ruleset::build(id, compiled, raw))
}
