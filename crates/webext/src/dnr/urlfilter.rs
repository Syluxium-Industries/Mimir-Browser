// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    None,
    Start,
    Domain,
}

#[derive(Clone, Debug)]
pub(crate) struct UrlPattern {
    pub start: Anchor,
    pub end: bool,
    pub body: Box<[u8]>,
    pub case_sensitive: bool,
}

pub(crate) fn is_separator(b: u8) -> bool {
    !(b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' || b == b'%')
}

pub(crate) fn is_token_byte(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'%'
}

impl UrlPattern {
    pub fn parse(filter: &str, case_sensitive: bool) -> Result<UrlPattern, ()> {
        if filter.is_empty() || !filter.is_ascii() {
            return Err(());
        }
        let mut s = filter;
        let start = if let Some(rest) = s.strip_prefix("||") {
            s = rest;
            Anchor::Domain
        } else if let Some(rest) = s.strip_prefix('|') {
            s = rest;
            Anchor::Start
        } else {
            Anchor::None
        };
        let mut end = false;
        if let Some(rest) = s.strip_suffix('|') {
            s = rest;
            end = true;
        }
        if start == Anchor::Domain && s.starts_with('*') {
            return Err(());
        }
        let mut body = Vec::with_capacity(s.len());
        for &b in s.as_bytes() {
            if b == b'*' && body.last() == Some(&b'*') {
                continue;
            }
            body.push(if case_sensitive {
                b
            } else {
                b.to_ascii_lowercase()
            });
        }
        Ok(UrlPattern {
            start,
            end,
            body: body.into_boxed_slice(),
            case_sensitive,
        })
    }

    pub fn tokens(&self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let segments: Vec<&[u8]> = self.body.split(|&b| b == b'*').collect();
        let last = segments.len() - 1;
        for (si, seg) in segments.iter().enumerate() {
            let mut i = 0;
            while i < seg.len() {
                let b = seg[i].to_ascii_lowercase();
                if !is_token_byte(b) {
                    i += 1;
                    continue;
                }
                let begin = i;
                while i < seg.len() && is_token_byte(seg[i].to_ascii_lowercase()) {
                    i += 1;
                }
                let left_ok = begin > 0 || (si == 0 && self.start != Anchor::None);
                let right_ok = i < seg.len() || (si == last && self.end);
                if left_ok && right_ok {
                    out.push(
                        seg[begin..i]
                            .iter()
                            .map(|b| b.to_ascii_lowercase())
                            .collect(),
                    );
                }
            }
        }
        out
    }

    pub fn longest_literal(&self) -> Option<Vec<u8>> {
        super::regexrule::pick_literal(
            self.body
                .split(|&b| b == b'*' || b == b'^')
                .map(|s| s.to_ascii_lowercase()),
        )
    }

    pub fn matches(&self, spec: &[u8], lower: &[u8], host: (usize, usize)) -> bool {
        let url = if self.case_sensitive { spec } else { lower };
        let mut buf: [&[u8]; 12] = [&[]; 12];
        let mut n = 0;
        let mut overflow: Vec<&[u8]> = Vec::new();
        for seg in self.body.split(|&b| b == b'*') {
            if n < buf.len() {
                buf[n] = seg;
                n += 1;
            } else {
                if overflow.is_empty() {
                    overflow.extend_from_slice(&buf);
                }
                overflow.push(seg);
            }
        }
        let segments: &[&[u8]] = if overflow.is_empty() {
            &buf[..n]
        } else {
            &overflow
        };
        self.match_segments(url, segments, host)
    }

    fn match_segments(&self, url: &[u8], segments: &[&[u8]], host: (usize, usize)) -> bool {
        match self.start {
            Anchor::Start => self.match_from(url, segments, 0),
            Anchor::Domain => {
                let (hs, he) = host;
                if he <= hs {
                    return false;
                }
                let mut p = hs;
                loop {
                    if self.match_from(url, segments, p) {
                        return true;
                    }
                    match url[p..he].iter().position(|&b| b == b'.') {
                        Some(off) => p = p + off + 1,
                        None => return false,
                    }
                    if p >= he {
                        return false;
                    }
                }
            }
            Anchor::None => {
                let first = segments[0];
                if segments.len() == 1 && self.end {
                    return end_match(url, first, 0).is_some();
                }
                match find_segment(url, 0, first, segments.len() == 1) {
                    Some((_, e)) => {
                        if segments.len() == 1 {
                            return true;
                        }
                        self.match_rest(url, &segments[1..], e)
                    }
                    None => false,
                }
            }
        }
    }

    fn match_from(&self, url: &[u8], segments: &[&[u8]], pos: usize) -> bool {
        let first = segments[0];
        let only = segments.len() == 1;
        match seg_at(url, pos, first, only) {
            Some(e) => {
                if only {
                    return !self.end || e == url.len();
                }
                self.match_rest(url, &segments[1..], e)
            }
            None => false,
        }
    }

    fn match_rest(&self, url: &[u8], segments: &[&[u8]], mut pos: usize) -> bool {
        let n = segments.len();
        for (i, seg) in segments.iter().enumerate() {
            let last = i + 1 == n;
            if last && self.end {
                return end_match(url, seg, pos).is_some();
            }
            match find_segment(url, pos, seg, last) {
                Some((_, e)) => pos = e,
                None => return false,
            }
        }
        true
    }
}

fn seg_at(url: &[u8], pos: usize, seg: &[u8], last: bool) -> Option<usize> {
    let mut u = pos;
    for (k, &c) in seg.iter().enumerate() {
        if c == b'^' {
            if u < url.len() {
                if !is_separator(url[u]) {
                    return None;
                }
                u += 1;
            } else if !(last && k + 1 == seg.len()) {
                return None;
            }
        } else {
            if u >= url.len() || url[u] != c {
                return None;
            }
            u += 1;
        }
    }
    Some(u)
}

fn find_segment(url: &[u8], from: usize, seg: &[u8], last: bool) -> Option<(usize, usize)> {
    if seg.is_empty() {
        return Some((from, from));
    }
    let first = seg[0];
    let mut p = from;
    while p <= url.len() {
        if first != b'^' {
            match memchr::memchr(first, &url[p.min(url.len())..]) {
                Some(off) => p += off,
                None => return None,
            }
        }
        if let Some(e) = seg_at(url, p, seg, last) {
            return Some((p, e));
        }
        p += 1;
    }
    None
}

fn end_match(url: &[u8], seg: &[u8], from: usize) -> Option<usize> {
    let len = url.len();
    let l = seg.len();
    for cand in [len.checked_sub(l), (len + 1).checked_sub(l)] {
        if let Some(p) = cand {
            if p >= from && seg_at(url, p, seg, true) == Some(len) {
                return Some(p);
            }
        }
    }
    None
}
