// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::hash::Hasher;

use aho_corasick::{AhoCorasick, MatchKind};
use rustc_hash::{FxHashMap, FxHasher};

use super::compile::{CAction, CompiledRule, Filter};
use super::rule::DomainType;

pub(crate) fn hash_bytes(b: &[u8]) -> u64 {
    let mut h = FxHasher::default();
    h.write(b);
    h.write_u8(0xff);
    h.finish()
}

const COMMON_TOKENS: &[&str] = &[
    "http", "https", "www", "com", "net", "org", "html", "js", "php", "css", "png", "jpg", "gif",
    "cdn", "static", "assets", "img", "images", "api", "min", "v1", "v2", "index", "js%",
];

const F_THIRD: u16 = 1;
const F_FIRST: u16 = 2;
const F_NEEDS_INITIATOR: u16 = 4;
const F_ALLOW_ALL: u16 = 8;

pub(crate) fn token_bit(h: u64) -> u64 {
    1u64 << (h >> 58)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    id: u32,
    types: u16,
    flags: u16,
    bloom: u64,
}

impl Entry {
    fn of(id: u32, r: &CompiledRule, tokens: &[u64]) -> Entry {
        let mut flags = 0;
        match r.domain_type {
            Some(DomainType::ThirdParty) => flags |= F_THIRD,
            Some(DomainType::FirstParty) => flags |= F_FIRST,
            None => {}
        }
        if r.initiator.as_ref().is_some_and(|d| d.include.is_some()) {
            flags |= F_NEEDS_INITIATOR;
        }
        if matches!(r.action, CAction::AllowAll) {
            flags |= F_ALLOW_ALL;
        }
        let bloom = tokens.iter().fold(0u64, |b, &t| b | token_bit(t));
        Entry {
            id,
            types: r.types,
            flags,
            bloom,
        }
    }

    #[inline]
    fn passes(&self, q: &Lookup) -> bool {
        self.types & q.rtype != 0
            && self.bloom & q.bloom == self.bloom
            && (self.flags & F_THIRD == 0 || q.third_party)
            && (self.flags & F_FIRST == 0 || !q.third_party)
            && (self.flags & F_NEEDS_INITIATOR == 0 || q.has_initiator)
            && (!q.only_allow_all || self.flags & F_ALLOW_ALL != 0)
    }
}

pub(crate) struct Lookup<'a> {
    pub lower: &'a [u8],
    pub tokens: &'a [u64],
    pub host_suffixes: &'a [u64],
    pub initiator_suffixes: &'a [u64],
    pub bloom: u64,
    pub rtype: u16,
    pub third_party: bool,
    pub has_initiator: bool,
    pub only_allow_all: bool,
}

#[derive(Default)]
struct Postings {
    map: FxHashMap<u64, (u32, u32)>,
    flat: Box<[Entry]>,
}

impl Postings {
    fn build(mut pairs: Vec<(u64, Entry)>) -> Postings {
        pairs.sort_unstable();
        pairs.dedup();
        let mut map = FxHashMap::with_capacity_and_hasher(pairs.len(), Default::default());
        let mut flat = Vec::with_capacity(pairs.len());
        let mut i = 0;
        while i < pairs.len() {
            let key = pairs[i].0;
            let start = flat.len() as u32;
            while i < pairs.len() && pairs[i].0 == key {
                flat.push(pairs[i].1);
                i += 1;
            }
            map.insert(key, (start, flat.len() as u32 - start));
        }
        map.shrink_to_fit();
        Postings {
            map,
            flat: flat.into_boxed_slice(),
        }
    }

    fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    fn get(&self, key: u64) -> &[Entry] {
        match self.map.get(&key) {
            Some(&(s, n)) => &self.flat[s as usize..(s + n) as usize],
            None => &[],
        }
    }

    fn heap_bytes(&self) -> usize {
        self.map.capacity() * 25 + self.flat.len() * std::mem::size_of::<Entry>()
    }
}

#[derive(Default)]
pub(crate) struct Index {
    by_token: Postings,
    by_request_domain: Postings,
    by_initiator_domain: Postings,
    literal_ac: Option<AhoCorasick>,
    literal_rules: Vec<Box<[Entry]>>,
    always: Box<[Entry]>,
    pub stats: IndexStats,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct IndexStats {
    pub rules: usize,
    pub by_token: usize,
    pub by_request_domain: usize,
    pub by_initiator_domain: usize,
    pub by_literal: usize,
    pub always: usize,
    pub heap_bytes: usize,
}

fn push_filtered(out: &mut Vec<u32>, entries: &[Entry], q: &Lookup) {
    for e in entries {
        if e.passes(q) {
            out.push(e.id);
        }
    }
}

impl Index {
    pub fn build(items: &[(u32, &CompiledRule)]) -> Index {
        let mut stats = IndexStats {
            rules: items.len(),
            ..Default::default()
        };
        let mut rule_tokens: Vec<Vec<u64>> = Vec::with_capacity(items.len());
        let mut freq: FxHashMap<u64, u32> = FxHashMap::default();
        let common: Vec<u64> = COMMON_TOKENS
            .iter()
            .map(|t| hash_bytes(t.as_bytes()))
            .collect();
        for (_, r) in items {
            let toks: Vec<u64> = match &r.filter {
                Filter::Url(p) => {
                    let mut t: Vec<u64> = p.tokens().iter().map(|t| hash_bytes(t)).collect();
                    t.sort_unstable();
                    t.dedup();
                    t
                }
                _ => Vec::new(),
            };
            for &t in &toks {
                *freq.entry(t).or_insert(0) += 1;
            }
            rule_tokens.push(toks);
        }
        let mut by_token: Vec<(u64, Entry)> = Vec::with_capacity(items.len());
        let mut by_req: Vec<(u64, Entry)> = Vec::new();
        let mut by_init: Vec<(u64, Entry)> = Vec::new();
        let mut lits: Vec<Vec<u8>> = Vec::new();
        let mut lit_ids: FxHashMap<Vec<u8>, usize> = FxHashMap::default();
        let mut lit_rules: Vec<Vec<Entry>> = Vec::new();
        let mut always = Vec::new();
        for (k, (id, r)) in items.iter().enumerate() {
            let entry = Entry::of(*id, r, &rule_tokens[k]);
            let best = rule_tokens[k]
                .iter()
                .map(|&t| {
                    let penalty = if common.contains(&t) { 1_000_000 } else { 0 };
                    (freq[&t] + penalty, t)
                })
                .min();
            let req_inc = r.request.as_ref().and_then(|d| d.include.as_ref());
            let init_inc = r.initiator.as_ref().and_then(|d| d.include.as_ref());
            if let Some(list) = req_inc {
                if best.is_none_or(|(f, _)| f > 64 || list.len() <= 8) {
                    for d in list.iter() {
                        by_req.push((hash_bytes(d.as_bytes()), entry));
                    }
                    stats.by_request_domain += 1;
                    continue;
                }
            }
            if let (Some((f, _)), Some(list)) = (best, init_inc) {
                if f > 64 && list.len() <= 16 {
                    for d in list.iter() {
                        by_init.push((hash_bytes(d.as_bytes()), entry));
                    }
                    stats.by_initiator_domain += 1;
                    continue;
                }
            }
            let literal = match &r.filter {
                Filter::Regex(rx) => rx.literal.as_ref().map(|l| l.to_vec()),
                Filter::Url(p) => p.longest_literal(),
                Filter::Any => None,
            };
            let literal_better = match (&best, &literal) {
                (Some((f, _)), Some(l)) => *f > 128 && l.len() >= 5,
                _ => false,
            };
            if let Some((_, t)) = best.filter(|_| !literal_better) {
                by_token.push((t, entry));
                stats.by_token += 1;
                continue;
            }
            if let Some(l) = literal {
                let lid = *lit_ids.entry(l.clone()).or_insert_with(|| {
                    lits.push(l);
                    lit_rules.push(Vec::new());
                    lits.len() - 1
                });
                lit_rules[lid].push(entry);
                stats.by_literal += 1;
                continue;
            }
            if let Some(list) = init_inc {
                for d in list.iter() {
                    by_init.push((hash_bytes(d.as_bytes()), entry));
                }
                stats.by_initiator_domain += 1;
                continue;
            }
            always.push(entry);
        }
        stats.always = always.len();
        let literal_ac = if lits.is_empty() {
            None
        } else {
            AhoCorasick::builder()
                .match_kind(MatchKind::Standard)
                .build(&lits)
                .ok()
        };
        let index = Index {
            by_token: Postings::build(by_token),
            by_request_domain: Postings::build(by_req),
            by_initiator_domain: Postings::build(by_init),
            literal_ac,
            literal_rules: lit_rules
                .into_iter()
                .map(|v| v.into_boxed_slice())
                .collect(),
            always: always.into_boxed_slice(),
            stats,
        };
        let heap = index.by_token.heap_bytes()
            + index.by_request_domain.heap_bytes()
            + index.by_initiator_domain.heap_bytes()
            + index
                .literal_ac
                .as_ref()
                .map(|a| a.memory_usage())
                .unwrap_or(0)
            + index
                .literal_rules
                .iter()
                .map(|v| v.len() * std::mem::size_of::<Entry>() + 16)
                .sum::<usize>()
            + index.always.len() * std::mem::size_of::<Entry>();
        Index {
            stats: IndexStats {
                heap_bytes: heap,
                ..index.stats
            },
            ..index
        }
    }

    pub fn is_empty(&self) -> bool {
        self.stats.rules == 0
    }

    pub fn candidates(&self, q: &Lookup, out: &mut Vec<u32>) {
        push_filtered(out, &self.always, q);
        if !self.by_token.is_empty() {
            for &t in q.tokens {
                push_filtered(out, self.by_token.get(t), q);
            }
        }
        if !self.by_request_domain.is_empty() {
            for &h in q.host_suffixes {
                push_filtered(out, self.by_request_domain.get(h), q);
            }
        }
        if !self.by_initiator_domain.is_empty() {
            for &h in q.initiator_suffixes {
                push_filtered(out, self.by_initiator_domain.get(h), q);
            }
        }
        if let Some(ac) = &self.literal_ac {
            for m in ac.find_overlapping_iter(q.lower) {
                push_filtered(out, &self.literal_rules[m.pattern().as_usize()], q);
            }
        }
    }
}
