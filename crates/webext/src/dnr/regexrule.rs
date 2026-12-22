// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::OnceLock;

use regex::bytes::{Regex, RegexBuilder};
use regex_syntax::hir::{Hir, HirKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegexUnsupported {
    SyntaxError,
    MemoryLimitExceeded,
}

impl RegexUnsupported {
    pub fn as_str(self) -> &'static str {
        match self {
            RegexUnsupported::SyntaxError => "syntaxError",
            RegexUnsupported::MemoryLimitExceeded => "memoryLimitExceeded",
        }
    }
}

#[derive(Debug)]
pub(crate) struct RegexFilter {
    pub source: Box<str>,
    pub case_sensitive: bool,
    pub literal: Option<Box<[u8]>>,
    pub size_limit: usize,
    compiled: OnceLock<Option<Regex>>,
}

pub(crate) struct ParsedRegex {
    pub captures: usize,
    pub literal: Option<Vec<u8>>,
}

pub(crate) fn parse_regex(source: &str) -> Result<ParsedRegex, RegexUnsupported> {
    let hir = regex_syntax::ParserBuilder::new()
        .utf8(false)
        .unicode(false)
        .build()
        .parse(source)
        .or_else(|_| regex_syntax::ParserBuilder::new().build().parse(source))
        .map_err(|_| RegexUnsupported::SyntaxError)?;
    let captures = hir.properties().explicit_captures_len();
    let mut lits = Vec::new();
    required_literals(&hir, &mut lits);
    let literal = pick_literal(lits.into_iter().map(|l| l.to_ascii_lowercase()));
    Ok(ParsedRegex { captures, literal })
}

const BOILERPLATE: &[&[u8]] = &[
    b"https://www.",
    b"http://www.",
    b".com/",
    b".html",
    b".php",
    b".js?",
    b"/index.",
];

pub(crate) fn pick_literal(lits: impl Iterator<Item = Vec<u8>>) -> Option<Vec<u8>> {
    lits.filter(|l| l.len() >= 3)
        .filter(|l| {
            !BOILERPLATE
                .iter()
                .any(|b| memchr::memmem::find(b, l).is_some())
        })
        .max_by_key(|l| l.len())
}

fn required_literals(h: &Hir, out: &mut Vec<Vec<u8>>) {
    match h.kind() {
        HirKind::Literal(l) => out.push(l.0.to_vec()),
        HirKind::Capture(c) => required_literals(&c.sub, out),
        HirKind::Repetition(r) if r.min >= 1 => required_literals(&r.sub, out),
        HirKind::Concat(items) => {
            let mut cur: Vec<u8> = Vec::new();
            for x in items {
                if let HirKind::Literal(l) = x.kind() {
                    cur.extend_from_slice(&l.0);
                } else {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                    required_literals(x, out);
                }
            }
            if !cur.is_empty() {
                out.push(cur);
            }
        }
        _ => {}
    }
}

pub(crate) fn build_regex(
    source: &str,
    case_sensitive: bool,
    size_limit: usize,
) -> Result<Regex, RegexUnsupported> {
    let attempt = |unicode: bool| {
        RegexBuilder::new(source)
            .case_insensitive(!case_sensitive)
            .unicode(unicode)
            .size_limit(size_limit)
            .dfa_size_limit(size_limit.max(1 << 20))
            .build()
    };
    match attempt(false).or_else(|_| attempt(true)) {
        Ok(r) => Ok(r),
        Err(regex::Error::CompiledTooBig(_)) => Err(RegexUnsupported::MemoryLimitExceeded),
        Err(_) => Err(RegexUnsupported::SyntaxError),
    }
}

pub fn check_regex(
    source: &str,
    case_sensitive: bool,
    size_limit: usize,
) -> Result<(), RegexUnsupported> {
    parse_regex(source)?;
    build_regex(source, case_sensitive, size_limit).map(|_| ())
}

impl RegexFilter {
    pub fn new(
        source: &str,
        case_sensitive: bool,
        literal: Option<Vec<u8>>,
        size_limit: usize,
    ) -> RegexFilter {
        RegexFilter {
            source: source.into(),
            case_sensitive,
            literal: literal.map(|l| l.into_boxed_slice()),
            size_limit,
            compiled: OnceLock::new(),
        }
    }

    pub fn regex(&self) -> Option<&Regex> {
        self.compiled
            .get_or_init(|| build_regex(&self.source, self.case_sensitive, self.size_limit).ok())
            .as_ref()
    }

    pub fn is_match(&self, spec: &[u8], lower: &[u8]) -> bool {
        if let Some(lit) = &self.literal {
            if memchr::memmem::find(lower, lit).is_none() {
                return false;
            }
        }
        match self.regex() {
            Some(r) => r.is_match(spec),
            None => false,
        }
    }
}

pub(crate) fn check_substitution(sub: &str, captures: usize) -> bool {
    let b = sub.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            if i + 1 >= b.len() {
                return false;
            }
            let c = b[i + 1];
            if c.is_ascii_digit() {
                if (c - b'0') as usize > captures {
                    return false;
                }
            } else if c != b'\\' {
                return false;
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    true
}

pub(crate) fn substitute(re: &Regex, spec: &str, sub: &str) -> Option<String> {
    let caps = re.captures(spec.as_bytes())?;
    let whole = caps.get(0)?;
    let mut rep = Vec::with_capacity(sub.len() + 16);
    let b = sub.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            let c = b[i + 1];
            if c.is_ascii_digit() {
                if let Some(m) = caps.get((c - b'0') as usize) {
                    rep.extend_from_slice(m.as_bytes());
                }
            } else {
                rep.push(c);
            }
            i += 2;
        } else {
            rep.push(b[i]);
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(spec.len() + rep.len());
    out.extend_from_slice(&spec.as_bytes()[..whole.start()]);
    out.extend_from_slice(&rep);
    out.extend_from_slice(&spec.as_bytes()[whole.end()..]);
    String::from_utf8(out).ok()
}
