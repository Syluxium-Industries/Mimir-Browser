// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::{Position, Url};

use super::compile::{
    CAction, CompiledRule, DomainCond, Filter, HeaderCond, METHOD_NONE_BIT, RuleScope,
    header_value_matches,
};
use super::headers::{HeaderChange, HeaderMerger};
use super::index::{Lookup, hash_bytes, token_bit};
use super::redirect::{is_upgradeable, redirect_url, upgrade_url};
use super::regexrule::{RegexUnsupported, check_regex};
use super::rule::{ActionType, DomainType, RequestMethod, ResourceType, Rule};
use super::store::{
    ExtState, ExtensionConfig, KEY_SHIFT, Limits, LoadReport, RULE_MASK, Ruleset,
    load_static_ruleset, new_ext_state, update_rules,
};
use super::urlfilter::is_token_byte;

pub type HostAccessFn = dyn Fn(&str, &Url, Option<&Url>) -> bool + Send + Sync;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Allow,
    Block,
    Redirect(String),
    Upgrade(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchedRule {
    pub extension_id: String,
    pub ruleset_id: String,
    pub rule_id: u32,
    pub action: ActionType,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameAllow {
    pub extension_id: String,
    pub ruleset_id: String,
    pub rule_id: u32,
    pub priority: u32,
}

#[derive(Clone, Debug, Default)]
pub struct AncestorFrame {
    pub url: String,
    pub initiator: Option<String>,
    pub is_main_frame: bool,
    pub allows: Option<Vec<FrameAllow>>,
}

#[derive(Clone, Debug)]
pub struct RequestDetails {
    pub url: String,
    pub method: String,
    pub resource_type: ResourceType,
    pub initiator: Option<String>,
    pub tab_id: i64,
    pub ancestors: Vec<AncestorFrame>,
}

impl RequestDetails {
    pub fn new(url: &str, resource_type: ResourceType) -> Self {
        RequestDetails {
            url: url.to_string(),
            method: "get".to_string(),
            resource_type,
            initiator: None,
            tab_id: -1,
            ancestors: Vec::new(),
        }
    }

    pub fn initiator(mut self, initiator: &str) -> Self {
        self.initiator = Some(initiator.to_string());
        self
    }

    pub fn method(mut self, method: &str) -> Self {
        self.method = method.to_string();
        self
    }

    pub fn tab(mut self, tab_id: i64) -> Self {
        self.tab_id = tab_id;
        self
    }

    pub fn ancestor(mut self, frame: AncestorFrame) -> Self {
        self.ancestors.push(frame);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub verdict: Verdict,
    pub request_headers: Vec<HeaderChange>,
    pub response_headers: Vec<HeaderChange>,
    pub matched: Vec<MatchedRule>,
    pub frame_allows: Vec<FrameAllow>,
}

impl Outcome {
    fn allow() -> Outcome {
        Outcome {
            verdict: Verdict::Allow,
            request_headers: Vec::new(),
            response_headers: Vec::new(),
            matched: Vec::new(),
            frame_allows: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchedRuleInfo {
    pub rule_id: u32,
    pub ruleset_id: String,
    pub tab_id: i64,
    pub time_stamp: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ExtensionStats {
    pub enabled_rulesets: Vec<(String, usize)>,
    pub static_rules: usize,
    pub dynamic_rules: usize,
    pub session_rules: usize,
    pub regex_rules: usize,
    pub indexed_by_token: usize,
    pub indexed_by_request_domain: usize,
    pub indexed_by_initiator_domain: usize,
    pub indexed_by_literal: usize,
    pub unindexed: usize,
    pub index_heap_bytes: usize,
}

pub(crate) struct Prepared {
    pub url: Url,
    lower: Vec<u8>,
    host: (usize, usize),
    host_str: String,
    host_is_ip: bool,
    tokens: Vec<u64>,
    host_suffixes: Vec<u64>,
    initiator: Option<Url>,
    initiator_host: Option<String>,
    initiator_is_ip: bool,
    initiator_suffixes: Vec<u64>,
    bloom: u64,
    third_party: bool,
    rtype: u16,
    method: u16,
    tab_id: i64,
}

impl Prepared {
    pub(crate) fn lookup(&self) -> Lookup<'_> {
        Lookup {
            lower: &self.lower,
            tokens: &self.tokens,
            host_suffixes: &self.host_suffixes,
            initiator_suffixes: &self.initiator_suffixes,
            bloom: self.bloom,
            rtype: self.rtype,
            third_party: self.third_party,
            has_initiator: self.initiator_host.is_some(),
            only_allow_all: false,
        }
    }
}

fn is_ip(url: &Url) -> bool {
    matches!(
        url.host(),
        Some(url::Host::Ipv4(_)) | Some(url::Host::Ipv6(_))
    )
}

fn suffixes(host: &str, ip: bool) -> Vec<&str> {
    let mut out = vec![host];
    if ip {
        return out;
    }
    let mut rest = host;
    while let Some(i) = rest.find('.') {
        rest = &rest[i + 1..];
        if !rest.is_empty() {
            out.push(rest);
        }
    }
    out
}

fn registrable(host: &str, ip: bool) -> &str {
    if ip {
        return host;
    }
    psl::domain_str(host).unwrap_or(host)
}

pub(crate) fn prepare(
    url: &str,
    method: &str,
    rt: ResourceType,
    initiator: Option<&str>,
    tab_id: i64,
) -> Option<Prepared> {
    let url = Url::parse(url).ok()?;
    let spec = url.as_str();
    let lower = spec.as_bytes().to_ascii_lowercase();
    let host_start = url[..Position::BeforeHost].len();
    let host_end = url[..Position::AfterHost].len();
    let host_str = url.host_str().unwrap_or("").to_ascii_lowercase();
    let host_is_ip = is_ip(&url);
    let mut tokens = Vec::with_capacity(16);
    let mut i = 0;
    while i < lower.len() {
        if is_token_byte(lower[i]) {
            let s = i;
            while i < lower.len() && is_token_byte(lower[i]) {
                i += 1;
            }
            tokens.push(hash_bytes(&lower[s..i]));
        } else {
            i += 1;
        }
    }
    tokens.sort_unstable();
    tokens.dedup();
    let bloom = tokens.iter().fold(0u64, |b, &t| b | token_bit(t));
    let host_suffixes = if host_str.is_empty() {
        Vec::new()
    } else {
        suffixes(&host_str, host_is_ip)
            .iter()
            .map(|s| hash_bytes(s.as_bytes()))
            .collect()
    };
    let initiator = initiator
        .and_then(|i| Url::parse(i).ok())
        .filter(|u| u.host_str().is_some());
    let initiator_host = initiator
        .as_ref()
        .and_then(|u| u.host_str())
        .map(|h| h.to_ascii_lowercase());
    let initiator_is_ip = initiator.as_ref().is_some_and(is_ip);
    let initiator_suffixes = initiator_host
        .as_deref()
        .map(|h| {
            suffixes(h, initiator_is_ip)
                .iter()
                .map(|s| hash_bytes(s.as_bytes()))
                .collect()
        })
        .unwrap_or_default();
    let third_party = match &initiator_host {
        None => true,
        Some(ih) => {
            host_str.is_empty()
                || registrable(&host_str, host_is_ip) != registrable(ih, initiator_is_ip)
        }
    };
    let method = match RequestMethod::from_http(method) {
        Some(m) if matches!(url.scheme(), "http" | "https" | "ws" | "wss") => m.bit(),
        _ => METHOD_NONE_BIT,
    };
    Some(Prepared {
        lower,
        host: (host_start, host_end),
        host_str,
        host_is_ip,
        tokens,
        host_suffixes,
        initiator,
        initiator_host,
        initiator_is_ip,
        initiator_suffixes,
        bloom,
        third_party,
        rtype: rt.bit(),
        method,
        tab_id,
        url,
    })
}

fn domain_ok(d: &DomainCond, host: Option<&str>, ip: bool) -> bool {
    let Some(host) = host.filter(|h| !h.is_empty()) else {
        return d.include.is_none();
    };
    if let Some(inc) = &d.include {
        if !inc.has_suffix_of(host, ip) {
            return false;
        }
    }
    if let Some(exc) = &d.exclude {
        if exc.has_suffix_of(host, ip) {
            return false;
        }
    }
    true
}

fn header_cond_matches(c: &HeaderCond, headers: &[(String, String)]) -> bool {
    let mut present = false;
    let mut value_hit = c.values.is_none();
    for (n, v) in headers {
        if !n.eq_ignore_ascii_case(&c.name) {
            continue;
        }
        present = true;
        if let Some(ex) = &c.excluded {
            if ex.iter().any(|p| header_value_matches(p, v.as_bytes())) {
                return false;
            }
        }
        if let Some(vals) = &c.values {
            if vals.iter().any(|p| header_value_matches(p, v.as_bytes())) {
                value_hit = true;
            }
        }
    }
    present && value_hit
}

pub(crate) fn rule_matches(
    r: &CompiledRule,
    p: &Prepared,
    headers: Option<&[(String, String)]>,
) -> bool {
    if r.types & p.rtype == 0 || r.methods & p.method == 0 {
        return false;
    }
    if let Some(t) = &r.tabs {
        if let Some(inc) = &t.include {
            if !inc.contains(&p.tab_id) {
                return false;
            }
        }
        if let Some(exc) = &t.exclude {
            if exc.contains(&p.tab_id) {
                return false;
            }
        }
    }
    match r.domain_type {
        Some(DomainType::FirstParty) if p.third_party => return false,
        Some(DomainType::ThirdParty) if !p.third_party => return false,
        _ => {}
    }
    if matches!(r.action, CAction::Upgrade) && !is_upgradeable(&p.url) {
        return false;
    }
    if let Filter::Url(pat) = &r.filter {
        if !pat.matches(p.url.as_str().as_bytes(), &p.lower, p.host) {
            return false;
        }
    }
    if let Some(d) = &r.request {
        if !domain_ok(d, Some(&p.host_str), p.host_is_ip) {
            return false;
        }
    }
    if let Some(d) = &r.initiator {
        if !domain_ok(d, p.initiator_host.as_deref(), p.initiator_is_ip) {
            return false;
        }
    }
    if let Filter::Regex(rx) = &r.filter {
        if !rx.is_match(p.url.as_str().as_bytes(), &p.lower) {
            return false;
        }
    }
    if let Some(rc) = &r.response {
        let hs = headers.unwrap_or(&[]);
        if let Some(inc) = &rc.include {
            if !inc.iter().any(|c| header_cond_matches(c, hs)) {
                return false;
            }
        }
        if let Some(exc) = &rc.exclude {
            if exc.iter().any(|c| header_cond_matches(c, hs)) {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Copy, Debug)]
struct Hit {
    set: u16,
    rule: u32,
    priority: u32,
    late: bool,
}

#[derive(Default)]
struct ExtEval {
    allow: Option<Hit>,
    allow_all: Option<Hit>,
    block: Option<Hit>,
    upgrade: Option<Hit>,
    redirect: Option<(Hit, String)>,
    modify: Vec<Hit>,
}

impl ExtEval {
    fn max_allow_priority(&self, inherited: Option<&FrameAllow>) -> Option<u32> {
        [
            self.allow.map(|h| h.priority),
            self.allow_all.map(|h| h.priority),
            inherited.map(|f| f.priority),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Request,
    Response,
    AllowAllOnly,
}

fn better(cur: &mut Option<Hit>, h: Hit) {
    if cur.is_none_or(|c| h.priority > c.priority) {
        *cur = Some(h);
    }
}

#[derive(Clone, Debug)]
enum Win {
    Allow(Hit),
    AllowAll(Option<Hit>, Option<FrameAllow>),
    Block(Hit),
    Upgrade(Hit, String),
    Redirect(Hit, String),
}

impl Win {
    fn class(&self) -> u8 {
        match self {
            Win::Block(_) => 3,
            Win::Upgrade(..) | Win::Redirect(..) => 2,
            Win::Allow(_) | Win::AllowAll(..) => 1,
        }
    }

    fn is_allow(&self) -> bool {
        self.class() == 1
    }
}

fn winner(ev: &ExtEval, inherited: Option<&FrameAllow>, p: &Prepared) -> Option<(u32, u8, Win)> {
    let mut best: Option<(u32, u8, Win)> = None;
    let mut consider = |prio: u32, rank: u8, w: Win| {
        if best
            .as_ref()
            .is_none_or(|(bp, br, _)| (prio, rank) > (*bp, *br))
        {
            best = Some((prio, rank, w));
        }
    };
    if let Some(h) = ev.allow {
        consider(h.priority, 5, Win::Allow(h));
    }
    let own = ev.allow_all.map(|h| h.priority);
    let inh = inherited.map(|f| f.priority);
    if own.is_some() || inh.is_some() {
        if own >= inh {
            consider(own.unwrap_or(0), 4, Win::AllowAll(ev.allow_all, None));
        } else {
            consider(inh.unwrap_or(0), 4, Win::AllowAll(None, inherited.cloned()));
        }
    }
    if let Some(h) = ev.block {
        consider(h.priority, 3, Win::Block(h));
    }
    if let Some(h) = ev.upgrade {
        if let Some(u) = upgrade_url(&p.url) {
            consider(h.priority, 2, Win::Upgrade(h, u));
        }
    }
    if let Some((h, u)) = &ev.redirect {
        consider(h.priority, 1, Win::Redirect(*h, u.clone()));
    }
    best
}

#[derive(Default)]
struct Record {
    rule_id: u32,
    ruleset_id: String,
    tab_id: i64,
    ts: f64,
    inactive_since: Option<f64>,
}

#[derive(Default)]
struct Tracker {
    records: FxHashMap<String, Vec<Record>>,
    counts: FxHashMap<String, BTreeMap<i64, i64>>,
}

pub(crate) fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub struct Engine {
    pub(crate) limits: Limits,
    pub(crate) exts: Vec<ExtState>,
    host_access: Box<HostAccessFn>,
    tracker: Mutex<Tracker>,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

impl Engine {
    pub fn new() -> Engine {
        Engine::with_limits(Limits::default())
    }

    pub fn with_limits(limits: Limits) -> Engine {
        Engine {
            limits,
            exts: Vec::new(),
            host_access: Box::new(|_, _, _| true),
            tracker: Mutex::new(Tracker::default()),
        }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    pub fn set_host_access(&mut self, f: Box<HostAccessFn>) {
        self.host_access = f;
    }

    pub fn extension_ids(&self) -> Vec<String> {
        self.exts.iter().map(|e| e.id.clone()).collect()
    }

    pub(crate) fn ext_index(&self, id: &str) -> Result<usize, String> {
        self.exts
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| format!("Unknown extension: {id}."))
    }

    pub fn add_extension(&mut self, config: ExtensionConfig) -> Result<LoadReport, String> {
        let start = Instant::now();
        let id = config.id.clone();
        let manifest_enabled: Vec<String> = config
            .rule_resources
            .iter()
            .filter(|r| r.enabled)
            .map(|r| r.id.clone())
            .collect();
        let (ext, persisted, mut report) = new_ext_state(config, &self.limits)?;
        let pos = match self.exts.iter().position(|e| e.id == id) {
            Some(p) => {
                self.exts[p] = ext;
                p
            }
            None => {
                self.exts.push(ext);
                self.exts.len() - 1
            }
        };
        let wanted = persisted.unwrap_or(manifest_enabled);
        for rid in wanted {
            let Some(slot) = self.exts[pos]
                .statics
                .iter()
                .position(|s| s.resource.id == rid)
            else {
                continue;
            };
            if self.exts[pos]
                .statics
                .iter()
                .filter(|s| s.loaded.is_some())
                .count()
                >= self.limits.max_enabled_static_rulesets
            {
                report.warnings.push(format!(
                    "Ruleset {rid} not enabled: the enabled ruleset count limit was reached."
                ));
                continue;
            }
            match load_static_ruleset(&self.exts[pos], slot, &self.limits, &mut report.warnings) {
                Ok(rs) => {
                    let available = self.available_static_rules(pos);
                    let regex_after = self.exts[pos].static_regex_count() + rs.regex_count;
                    if rs.rules.len() > available {
                        report.warnings.push(format!("Ruleset {rid} not enabled: The set of enabled rulesets exceeds the rule count limit."));
                    } else if regex_after > self.limits.max_regex_rules {
                        report.warnings.push(format!("Ruleset {rid} not enabled: The set of enabled rulesets exceeds the regular expression rule count limit."));
                    } else {
                        self.exts[pos].statics[slot].loaded = Some(rs);
                    }
                }
                Err(e) => report.warnings.push(e),
            }
        }
        self.exts[pos].rebuild_static_index();
        let ext = &self.exts[pos];
        report.enabled_rulesets = ext.enabled_ids();
        report.rules_loaded = ext.static_rule_count() + ext.dynamic.rules.len();
        report.regex_rules = ext.static_regex_count() + ext.dynamic.regex_count;
        report.load_time = start.elapsed();
        Ok(report)
    }

    pub fn remove_extension(&mut self, id: &str) -> bool {
        let before = self.exts.len();
        self.exts.retain(|e| e.id != id);
        if let Ok(mut t) = self.tracker.lock() {
            t.records.remove(id);
            t.counts.remove(id);
        }
        before != self.exts.len()
    }

    pub fn available_static_rules(&self, ext_idx: usize) -> usize {
        let g = self.limits.guaranteed_static_rules;
        let others: usize = self
            .exts
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != ext_idx)
            .map(|(_, e)| e.static_rule_count().saturating_sub(g))
            .sum();
        let global_left = self.limits.global_static_rules.saturating_sub(others);
        g.saturating_add(global_left)
            .saturating_sub(self.exts[ext_idx].static_rule_count())
    }

    pub fn stats(&self, ext_id: &str) -> Result<ExtensionStats, String> {
        let ext = &self.exts[self.ext_index(ext_id)?];
        let mut s = ExtensionStats {
            static_rules: ext.static_rule_count(),
            dynamic_rules: ext.dynamic.rules.len(),
            session_rules: ext.session.rules.len(),
            ..Default::default()
        };
        for (_, rs, _) in ext.active() {
            s.regex_rules += rs.regex_count;
            if !rs.id.starts_with('_') {
                s.enabled_rulesets.push((rs.id.clone(), rs.rules.len()));
            }
        }
        for g in ext.index_groups() {
            let (a, b) = g.stats();
            for st in [a, b] {
                s.indexed_by_token += st.by_token;
                s.indexed_by_request_domain += st.by_request_domain;
                s.indexed_by_initiator_domain += st.by_initiator_domain;
                s.indexed_by_literal += st.by_literal;
                s.unindexed += st.always;
                s.index_heap_bytes += st.heap_bytes;
            }
        }
        Ok(s)
    }

    fn eval_ext(
        &self,
        ext: &ExtState,
        p: &Prepared,
        mode: Mode,
        headers: Option<&[(String, String)]>,
        scratch: &mut Vec<u32>,
    ) -> ExtEval {
        let mut lookup = p.lookup();
        lookup.only_allow_all = mode == Mode::AllowAllOnly;
        let mut ev = ExtEval::default();
        let mut access: Option<bool> = None;
        let mut redirects: Vec<Hit> = Vec::new();
        for group in ext.index_groups() {
            let index = if mode == Mode::Response {
                &group.response
            } else {
                &group.request
            };
            if index.is_empty() {
                continue;
            }
            scratch.clear();
            index.candidates(&lookup, scratch);
            if scratch.is_empty() {
                continue;
            }
            scratch.sort_unstable();
            scratch.dedup();
            let mut cur_key = u16::MAX;
            let mut rs = &ext.session;
            let mut disabled = None;
            for &packed in scratch.iter() {
                let key = (packed >> KEY_SHIFT) as u16;
                let ri = packed & RULE_MASK;
                if key != cur_key {
                    cur_key = key;
                    rs = ext.ruleset(key);
                    disabled = ext.disabled_for(key);
                }
                let r = &rs.rules[ri as usize];
                if mode == Mode::AllowAllOnly && !matches!(r.action, CAction::AllowAll) {
                    continue;
                }
                if disabled.is_some_and(|d: &rustc_hash::FxHashSet<u32>| d.contains(&r.id)) {
                    continue;
                }
                if !rule_matches(r, p, headers) {
                    continue;
                }
                if r.action.needs_host_access() {
                    let ok = *access.get_or_insert_with(|| {
                        (self.host_access)(&ext.id, &p.url, p.initiator.as_ref())
                    });
                    if !ok {
                        continue;
                    }
                }
                let hit = Hit {
                    set: key,
                    rule: ri,
                    priority: r.priority,
                    late: mode == Mode::Response,
                };
                match r.action {
                    CAction::Block => better(&mut ev.block, hit),
                    CAction::Allow => better(&mut ev.allow, hit),
                    CAction::AllowAll => better(&mut ev.allow_all, hit),
                    CAction::Upgrade => better(&mut ev.upgrade, hit),
                    CAction::Redirect(_) => redirects.push(hit),
                    CAction::ModifyHeaders(_) => ev.modify.push(hit),
                }
            }
        }
        if !redirects.is_empty() {
            redirects.sort_by(|a, b| b.priority.cmp(&a.priority));
            for h in redirects {
                let r = &ext.ruleset(h.set).rules[h.rule as usize];
                if let CAction::Redirect(spec) = &r.action {
                    if let Some(u) = redirect_url(spec, &r.filter, &p.url, &ext.base_url) {
                        ev.redirect = Some((h, u));
                        break;
                    }
                }
            }
        }
        ev
    }

    fn inherited_allows(
        &self,
        d: &RequestDetails,
        only: Option<usize>,
        scratch: &mut Vec<u32>,
    ) -> FxHashMap<usize, FrameAllow> {
        let mut out: FxHashMap<usize, FrameAllow> = FxHashMap::default();
        let offer = |out: &mut FxHashMap<usize, FrameAllow>, idx: usize, fa: FrameAllow| {
            if out.get(&idx).is_none_or(|c| fa.priority > c.priority) {
                out.insert(idx, fa);
            }
        };
        for anc in &d.ancestors {
            if let Some(allows) = &anc.allows {
                for fa in allows {
                    if let Some(idx) = self.exts.iter().position(|e| e.id == fa.extension_id) {
                        if only.is_none_or(|o| o == idx) {
                            offer(&mut out, idx, fa.clone());
                        }
                    }
                }
                continue;
            }
            let rt = if anc.is_main_frame {
                ResourceType::MainFrame
            } else {
                ResourceType::SubFrame
            };
            let Some(p) = prepare(&anc.url, "get", rt, anc.initiator.as_deref(), d.tab_id) else {
                continue;
            };
            for (idx, ext) in self.exts.iter().enumerate() {
                if only.is_some_and(|o| o != idx) {
                    continue;
                }
                let ev = self.eval_ext(ext, &p, Mode::AllowAllOnly, None, scratch);
                if let Some(h) = ev.allow_all {
                    let r = &ext.ruleset(h.set).rules[h.rule as usize];
                    offer(
                        &mut out,
                        idx,
                        FrameAllow {
                            extension_id: ext.id.clone(),
                            ruleset_id: ext.ruleset(h.set).id.clone(),
                            rule_id: r.id,
                            priority: h.priority,
                        },
                    );
                }
            }
        }
        out
    }

    fn matched_for(&self, idx: usize, h: Hit) -> MatchedRule {
        let ext = &self.exts[idx];
        let rs = ext.ruleset(h.set);
        let r = &rs.rules[h.rule as usize];
        MatchedRule {
            extension_id: ext.id.clone(),
            ruleset_id: rs.id.clone(),
            rule_id: r.id,
            action: r.action.kind(),
        }
    }

    fn win_matched(&self, idx: usize, w: &Win) -> Option<MatchedRule> {
        match w {
            Win::Allow(h) | Win::Block(h) | Win::Upgrade(h, _) | Win::Redirect(h, _) => {
                Some(self.matched_for(idx, *h))
            }
            Win::AllowAll(Some(h), _) => Some(self.matched_for(idx, *h)),
            Win::AllowAll(None, Some(fa)) => Some(MatchedRule {
                extension_id: fa.extension_id.clone(),
                ruleset_id: fa.ruleset_id.clone(),
                rule_id: fa.rule_id,
                action: ActionType::AllowAllRequests,
            }),
            Win::AllowAll(None, None) => None,
        }
    }

    fn merge_headers(
        &self,
        per_ext: &[(usize, Vec<Hit>, Option<u32>)],
        request: bool,
    ) -> (Vec<HeaderChange>, Vec<(usize, Hit)>) {
        let mut merger = HeaderMerger::default();
        let mut applied = Vec::new();
        for (idx, hits, cutoff) in per_ext {
            let ext = &self.exts[*idx];
            let mut hits: Vec<Hit> = hits
                .iter()
                .copied()
                .filter(|h| cutoff.is_none_or(|c| h.priority > c))
                .collect();
            hits.sort_by(|a, b| {
                b.priority
                    .cmp(&a.priority)
                    .then(a.set.cmp(&b.set))
                    .then(a.rule.cmp(&b.rule))
            });
            hits.dedup_by(|a, b| a.set == b.set && a.rule == b.rule);
            for h in hits {
                let rs = ext.ruleset(h.set);
                let r = &rs.rules[h.rule as usize];
                let CAction::ModifyHeaders(m) = &r.action else {
                    continue;
                };
                let mods = if request { &m.request } else { &m.response };
                if merger.apply(*idx, &ext.id, &rs.id, r.id, mods) {
                    applied.push((*idx, h));
                }
            }
        }
        (merger.changes, applied)
    }

    fn evaluate_inner(
        &self,
        d: &RequestDetails,
        headers: Option<&[(String, String)]>,
        only: Option<usize>,
        record: bool,
    ) -> Outcome {
        let Some(p) = prepare(
            &d.url,
            &d.method,
            d.resource_type,
            d.initiator.as_deref(),
            d.tab_id,
        ) else {
            return Outcome::allow();
        };
        let mut scratch = Vec::with_capacity(64);
        let inherited = if d.ancestors.is_empty() {
            FxHashMap::default()
        } else {
            self.inherited_allows(d, only, &mut scratch)
        };
        let response_phase = headers.is_some();
        let mut final_win: Option<(usize, Win, bool)> = None;
        let mut evals: Vec<(usize, ExtEval, Option<ExtEval>)> = Vec::new();
        for idx in (0..self.exts.len()).rev() {
            if only.is_some_and(|o| o != idx) {
                continue;
            }
            let ext = &self.exts[idx];
            let inh = inherited.get(&idx);
            let ev_a = self.eval_ext(ext, &p, Mode::Request, None, &mut scratch);
            let wa = winner(&ev_a, inh, &p);
            let (action, from_b, ev_b) = if response_phase {
                let ev_b = self.eval_ext(ext, &p, Mode::Response, headers, &mut scratch);
                let wb = winner(&ev_b, None, &p);
                let pick = match (&wa, wb) {
                    (_, Some(b)) if wa.as_ref().is_none_or(|a| (b.0, b.1) > (a.0, a.1)) => {
                        Some((b.2, true))
                    }
                    (Some(a), _) if a.2.is_allow() => Some((a.2.clone(), false)),
                    _ => None,
                };
                match pick {
                    Some((w, fb)) => (Some(w), fb, Some(ev_b)),
                    None => (None, false, Some(ev_b)),
                }
            } else {
                (wa.map(|w| w.2), false, None)
            };
            if let Some(w) = action {
                if final_win
                    .as_ref()
                    .is_none_or(|(_, fw, _)| w.class() > fw.class())
                {
                    final_win = Some((idx, w, from_b));
                }
            }
            evals.push((idx, ev_a, ev_b));
        }

        let mut out = Outcome::allow();
        let mut to_record: Vec<(usize, MatchedRule)> = Vec::new();
        if d.resource_type.is_frame() && !response_phase {
            for (idx, ev, _) in &evals {
                let ext = &self.exts[*idx];
                let own = ev.allow_all.map(|h| {
                    let rs = ext.ruleset(h.set);
                    FrameAllow {
                        extension_id: ext.id.clone(),
                        ruleset_id: rs.id.clone(),
                        rule_id: rs.rules[h.rule as usize].id,
                        priority: h.priority,
                    }
                });
                let inh = inherited.get(idx).cloned();
                let best = match (own, inh) {
                    (Some(a), Some(b)) => Some(if b.priority > a.priority { b } else { a }),
                    (a, b) => a.or(b),
                };
                if let Some(fa) = best {
                    out.frame_allows.push(fa);
                }
            }
        }
        if let Some((idx, w, from_b)) = &final_win {
            match w {
                Win::Block(_) => out.verdict = Verdict::Block,
                Win::Redirect(_, u) => out.verdict = Verdict::Redirect(u.clone()),
                Win::Upgrade(_, u) => out.verdict = Verdict::Upgrade(u.clone()),
                _ => {}
            }
            if let Some(m) = self.win_matched(*idx, w) {
                if !response_phase || *from_b {
                    to_record.push((*idx, m.clone()));
                }
                out.matched.push(m);
            }
        }
        if out.verdict == Verdict::Allow {
            let per_ext_a: Vec<(usize, Vec<Hit>, Option<u32>)> = evals
                .iter()
                .map(|(idx, a, b)| {
                    let inh = inherited.get(idx);
                    let mut cutoff = a.max_allow_priority(inh);
                    if let Some(b) = b {
                        cutoff = cutoff.max(b.max_allow_priority(None));
                    }
                    (*idx, a.modify.clone(), cutoff)
                })
                .collect();
            if !response_phase {
                let (req, applied_req) = self.merge_headers(&per_ext_a, true);
                let (resp, applied_resp) = self.merge_headers(&per_ext_a, false);
                out.request_headers = req;
                out.response_headers = resp;
                let mut seen: Vec<(usize, u16, u32)> = Vec::new();
                for (idx, h) in applied_req.into_iter().chain(applied_resp) {
                    if seen.contains(&(idx, h.set, h.rule)) {
                        continue;
                    }
                    seen.push((idx, h.set, h.rule));
                    let m = self.matched_for(idx, h);
                    to_record.push((idx, m.clone()));
                    out.matched.push(m);
                }
            } else {
                let both: Vec<(usize, Vec<Hit>, Option<u32>)> = per_ext_a
                    .iter()
                    .zip(evals.iter())
                    .map(|((idx, a_hits, cutoff), (_, _, b))| {
                        let mut hits = a_hits.clone();
                        if let Some(b) = b {
                            hits.extend(b.modify.iter().copied());
                        }
                        (*idx, hits, *cutoff)
                    })
                    .collect();
                let (resp, applied) = self.merge_headers(&both, false);
                out.response_headers = resp;
                for (idx, h) in applied {
                    let m = self.matched_for(idx, h);
                    if h.late {
                        to_record.push((idx, m.clone()));
                    }
                    out.matched.push(m);
                }
            }
        }
        if record && !to_record.is_empty() {
            self.record(&to_record, d.tab_id);
        }
        out
    }

    fn record(&self, items: &[(usize, MatchedRule)], tab_id: i64) {
        let Ok(mut t) = self.tracker.lock() else {
            return;
        };
        let now = now_ms();
        let lifetime = self.limits.matched_rule_lifetime.as_secs_f64() * 1000.0;
        let cap = self.limits.max_matched_records;
        for (idx, m) in items {
            let ext = &self.exts[*idx];
            if m.action != ActionType::Allow && m.action != ActionType::AllowAllRequests {
                *t.counts
                    .entry(ext.id.clone())
                    .or_default()
                    .entry(tab_id)
                    .or_insert(0) += 1;
            }
            if ext.config.feedback_permission {
                let recs = t.records.entry(ext.id.clone()).or_default();
                if recs.len() >= cap {
                    recs.retain(|r| {
                        (r.tab_id >= 0 && r.inactive_since.is_none()) || now - r.ts <= lifetime
                    });
                    if recs.len() >= cap {
                        let drop = recs.len() - cap + 1;
                        recs.drain(..drop);
                    }
                }
                recs.push(Record {
                    rule_id: m.rule_id,
                    ruleset_id: m.ruleset_id.clone(),
                    tab_id,
                    ts: now,
                    inactive_since: None,
                });
            }
        }
    }

    pub fn evaluate(&self, details: &RequestDetails) -> Outcome {
        self.evaluate_inner(details, None, None, true)
    }

    pub fn evaluate_response_headers(
        &self,
        details: &RequestDetails,
        response_headers: &[(String, String)],
    ) -> Outcome {
        self.evaluate_inner(details, Some(response_headers), None, true)
    }

    pub fn test_match_outcome(
        &self,
        ext_id: &str,
        details: &RequestDetails,
        response_headers: Option<&[(String, String)]>,
    ) -> Result<Vec<MatchedRule>, String> {
        let idx = self.ext_index(ext_id)?;
        let mut out = self.evaluate_inner(details, None, Some(idx), false).matched;
        if let Some(h) = response_headers {
            for m in self
                .evaluate_inner(details, Some(h), Some(idx), false)
                .matched
            {
                if !out.contains(&m) {
                    out.push(m);
                }
            }
        }
        Ok(out)
    }

    pub fn on_tab_navigated(&self, tab_id: i64) {
        let Ok(mut t) = self.tracker.lock() else {
            return;
        };
        let now = now_ms();
        for recs in t.records.values_mut() {
            for r in recs
                .iter_mut()
                .filter(|r| r.tab_id == tab_id && r.inactive_since.is_none())
            {
                r.inactive_since = Some(now);
            }
        }
        for c in t.counts.values_mut() {
            c.remove(&tab_id);
        }
    }

    pub fn on_tab_removed(&self, tab_id: i64) {
        self.on_tab_navigated(tab_id);
    }

    pub fn action_counts(&self, ext_id: &str) -> BTreeMap<i64, i64> {
        self.tracker
            .lock()
            .ok()
            .and_then(|t| t.counts.get(ext_id).cloned())
            .unwrap_or_default()
    }

    pub fn badge_text(&self, ext_id: &str, tab_id: i64) -> Option<String> {
        let ext = self.exts.iter().find(|e| e.id == ext_id)?;
        if !ext.badge_text {
            return None;
        }
        let n = self
            .action_counts(ext_id)
            .get(&tab_id)
            .copied()
            .unwrap_or(0);
        Some(if n <= 0 { String::new() } else { n.to_string() })
    }

    pub fn matched_rules(
        &self,
        ext_id: &str,
        tab_id: Option<i64>,
        min_time_stamp: Option<f64>,
    ) -> Result<Vec<MatchedRuleInfo>, String> {
        let idx = self.ext_index(ext_id)?;
        if !self.exts[idx].config.feedback_permission {
            return Err("The extension must have the declarativeNetRequestFeedback permission to call getMatchedRules.".to_string());
        }
        let Ok(mut t) = self.tracker.lock() else {
            return Ok(Vec::new());
        };
        let now = now_ms();
        let lifetime = self.limits.matched_rule_lifetime.as_secs_f64() * 1000.0;
        let Some(recs) = t.records.get_mut(ext_id) else {
            return Ok(Vec::new());
        };
        recs.retain(|r| (r.tab_id >= 0 && r.inactive_since.is_none()) || now - r.ts <= lifetime);
        Ok(recs
            .iter()
            .filter(|r| tab_id.is_none_or(|t| t == r.tab_id))
            .filter(|r| min_time_stamp.is_none_or(|m| r.ts >= m))
            .map(|r| MatchedRuleInfo {
                rule_id: r.rule_id,
                ruleset_id: r.ruleset_id.clone(),
                tab_id: r.tab_id,
                time_stamp: r.ts,
            })
            .collect())
    }

    pub fn set_extension_action_options(
        &mut self,
        ext_id: &str,
        display_count: Option<bool>,
        tab_update: Option<(i64, i64)>,
    ) -> Result<(), String> {
        let idx = self.ext_index(ext_id)?;
        if let Some(d) = display_count {
            self.exts[idx].badge_text = d;
            self.exts[idx].persist_state()?;
        }
        if let Some((tab, inc)) = tab_update {
            if !self.exts[idx].badge_text {
                return Err(
                    "Cannot use tabUpdate unless displayActionCountAsBadgeText is enabled."
                        .to_string(),
                );
            }
            if let Ok(mut t) = self.tracker.lock() {
                *t.counts
                    .entry(ext_id.to_string())
                    .or_default()
                    .entry(tab)
                    .or_insert(0) += inc;
            }
        }
        Ok(())
    }

    pub fn update_dynamic_rules(
        &mut self,
        ext_id: &str,
        remove_rule_ids: &[i64],
        add_rules: &[Value],
    ) -> Result<(), String> {
        let idx = self.ext_index(ext_id)?;
        let ext = &self.exts[idx];
        let rs = update_rules(
            &ext.dynamic,
            remove_rule_ids,
            add_rules,
            RuleScope::Dynamic,
            &self.limits,
            ext.session.regex_count,
        )?;
        let old = std::mem::replace(&mut self.exts[idx].dynamic, rs);
        if let Err(e) = self.exts[idx].persist_dynamic() {
            self.exts[idx].dynamic = old;
            return Err(e);
        }
        self.exts[idx].rebuild_dynamic_index();
        Ok(())
    }

    pub fn update_session_rules(
        &mut self,
        ext_id: &str,
        remove_rule_ids: &[i64],
        add_rules: &[Value],
    ) -> Result<(), String> {
        let idx = self.ext_index(ext_id)?;
        let ext = &self.exts[idx];
        let rs = update_rules(
            &ext.session,
            remove_rule_ids,
            add_rules,
            RuleScope::Session,
            &self.limits,
            ext.dynamic.regex_count,
        )?;
        self.exts[idx].session = rs;
        self.exts[idx].rebuild_session_index();
        Ok(())
    }

    fn filter_rules(rs: &Ruleset, ids: Option<&[i64]>) -> Vec<Rule> {
        rs.raw
            .iter()
            .filter(|r| ids.is_none_or(|ids| ids.contains(&r.id)))
            .cloned()
            .collect()
    }

    pub fn get_dynamic_rules(
        &self,
        ext_id: &str,
        rule_ids: Option<&[i64]>,
    ) -> Result<Vec<Rule>, String> {
        Ok(Self::filter_rules(
            &self.exts[self.ext_index(ext_id)?].dynamic,
            rule_ids,
        ))
    }

    pub fn get_session_rules(
        &self,
        ext_id: &str,
        rule_ids: Option<&[i64]>,
    ) -> Result<Vec<Rule>, String> {
        Ok(Self::filter_rules(
            &self.exts[self.ext_index(ext_id)?].session,
            rule_ids,
        ))
    }

    pub fn get_enabled_rulesets(&self, ext_id: &str) -> Result<Vec<String>, String> {
        Ok(self.exts[self.ext_index(ext_id)?].enabled_ids())
    }

    pub fn update_enabled_rulesets(
        &mut self,
        ext_id: &str,
        disable: &[String],
        enable: &[String],
    ) -> Result<(), String> {
        let idx = self.ext_index(ext_id)?;
        let ext = &self.exts[idx];
        let slot_of = |id: &str| ext.statics.iter().position(|s| s.resource.id == id);
        for id in disable.iter().chain(enable) {
            if slot_of(id).is_none() {
                return Err(format!("Invalid ruleset id: {id}."));
            }
        }
        let mut target: Vec<bool> = ext.statics.iter().map(|s| s.loaded.is_some()).collect();
        for id in disable {
            target[slot_of(id).unwrap_or(0)] = false;
        }
        for id in enable {
            target[slot_of(id).unwrap_or(0)] = true;
        }
        if target.iter().filter(|t| **t).count() > self.limits.max_enabled_static_rulesets {
            return Err(
                "The number of enabled static rulesets exceeds the enabled ruleset count limit."
                    .to_string(),
            );
        }
        let mut new_sets: Vec<(usize, Ruleset)> = Vec::new();
        let mut warnings = Vec::new();
        for (slot, want) in target.iter().enumerate() {
            if *want && ext.statics[slot].loaded.is_none() {
                new_sets.push((
                    slot,
                    load_static_ruleset(ext, slot, &self.limits, &mut warnings)?,
                ));
            }
        }
        let kept_rules: usize = ext
            .statics
            .iter()
            .enumerate()
            .filter(|(i, s)| target[*i] && s.loaded.is_some())
            .map(|(_, s)| s.loaded.as_ref().map(|r| r.rules.len()).unwrap_or(0))
            .sum();
        let kept_regex: usize = ext
            .statics
            .iter()
            .enumerate()
            .filter(|(i, _)| target[*i])
            .filter_map(|(_, s)| s.loaded.as_ref())
            .map(|r| r.regex_count)
            .sum();
        let total = kept_rules + new_sets.iter().map(|(_, r)| r.rules.len()).sum::<usize>();
        let regex = kept_regex + new_sets.iter().map(|(_, r)| r.regex_count).sum::<usize>();
        let capacity = self.available_static_rules(idx) + ext.static_rule_count();
        if total > capacity {
            return Err("The set of enabled rulesets exceeds the rule count limit.".to_string());
        }
        if regex > self.limits.max_regex_rules {
            return Err(
                "The set of enabled rulesets exceeds the regular expression rule count limit."
                    .to_string(),
            );
        }
        let ext = &mut self.exts[idx];
        for (slot, want) in target.iter().enumerate() {
            if !*want {
                ext.statics[slot].loaded = None;
            }
        }
        for (slot, rs) in new_sets {
            ext.statics[slot].loaded = Some(rs);
        }
        ext.enabled_overridden = true;
        ext.rebuild_static_index();
        ext.persist_state()
    }

    pub fn update_static_rules(
        &mut self,
        ext_id: &str,
        ruleset_id: &str,
        disable: &[u32],
        enable: &[u32],
    ) -> Result<(), String> {
        let idx = self.ext_index(ext_id)?;
        let ext = &self.exts[idx];
        let slot = ext
            .statics
            .iter()
            .position(|s| s.resource.id == ruleset_id)
            .ok_or_else(|| format!("Invalid ruleset id: {ruleset_id}."))?;
        let mut next = ext.statics[slot].disabled.clone();
        next.extend(disable.iter().copied());
        for id in enable {
            next.remove(id);
        }
        let others: usize = ext
            .statics
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != slot)
            .map(|(_, s)| s.disabled.len())
            .sum();
        if others + next.len() > self.limits.max_disabled_static_rules {
            return Err(
                "The number of disabled static rules exceeds the disabled rule count limit."
                    .to_string(),
            );
        }
        self.exts[idx].statics[slot].disabled = next;
        self.exts[idx].persist_state()
    }

    pub fn get_disabled_rule_ids(
        &self,
        ext_id: &str,
        ruleset_id: &str,
    ) -> Result<Vec<u32>, String> {
        let ext = &self.exts[self.ext_index(ext_id)?];
        let slot = ext
            .statics
            .iter()
            .find(|s| s.resource.id == ruleset_id)
            .ok_or_else(|| format!("Invalid ruleset id: {ruleset_id}."))?;
        let mut v: Vec<u32> = slot.disabled.iter().copied().collect();
        v.sort_unstable();
        Ok(v)
    }

    pub fn get_available_static_rule_count(&self, ext_id: &str) -> Result<usize, String> {
        Ok(self.available_static_rules(self.ext_index(ext_id)?))
    }

    pub fn is_regex_supported(
        &self,
        regex: &str,
        case_sensitive: bool,
    ) -> Result<(), RegexUnsupported> {
        check_regex(regex, case_sensitive, self.limits.regex_size_limit)
    }
}
