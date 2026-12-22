// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use url::{Position, Url};

use super::compile::Filter;
use super::regexrule::substitute;
use super::rule::{QueryTransform, Redirect, UrlTransform};

pub(crate) fn upgrade_url(url: &Url) -> Option<String> {
    let new_scheme = match url.scheme() {
        "http" | "ftp" => "https",
        "ws" => "wss",
        _ => return None,
    };
    let rest = &url[Position::AfterScheme..];
    let mut u = Url::parse(&format!("{new_scheme}{rest}")).ok()?;
    if url.scheme() == "ftp" && url.port().is_none() {
        let _ = u.set_port(None);
    }
    Some(u.to_string())
}

pub(crate) fn is_upgradeable(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "ftp" | "ws")
}

pub(crate) fn redirect_url(
    r: &Redirect,
    filter: &Filter,
    url: &Url,
    base_url: &str,
) -> Option<String> {
    let out = if let Some(u) = &r.url {
        Url::parse(u).ok()?.to_string()
    } else if let Some(p) = &r.extension_path {
        let base = base_url.trim_end_matches('/');
        Url::parse(&format!("{base}{p}")).ok()?.to_string()
    } else if let Some(t) = &r.transform {
        apply_transform(url, t)?
    } else if let Some(sub) = &r.regex_substitution {
        let Filter::Regex(rx) = filter else {
            return None;
        };
        let re = rx.regex()?;
        let s = substitute(re, url.as_str(), sub)?;
        Url::parse(&s).ok()?.to_string()
    } else {
        return None;
    };
    if out == url.as_str() {
        return None;
    }
    if out.to_ascii_lowercase().starts_with("javascript:") {
        return None;
    }
    Some(out)
}

fn escape_query_part(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn transform_query(query: Option<&str>, qt: &QueryTransform) -> Option<String> {
    let remove = qt.remove_params.as_deref().unwrap_or(&[]);
    let adds = qt.add_or_replace_params.as_deref().unwrap_or(&[]);
    let mut used = vec![false; adds.len()];
    let mut parts: Vec<String> = Vec::new();
    if let Some(q) = query {
        for piece in q.split('&') {
            if piece.is_empty() {
                continue;
            }
            let raw_key = piece.split('=').next().unwrap_or("");
            let key = percent_decode(raw_key);
            let key_matches = |k: &str| k == raw_key || k == key;
            if remove.iter().any(|r| key_matches(r)) {
                continue;
            }
            if let Some(ai) = (0..adds.len()).find(|&i| !used[i] && key_matches(&adds[i].key)) {
                used[ai] = true;
                parts.push(format!(
                    "{}={}",
                    escape_query_part(&adds[ai].key),
                    escape_query_part(&adds[ai].value)
                ));
                continue;
            }
            parts.push(piece.to_string());
        }
    }
    for (i, a) in adds.iter().enumerate() {
        if !used[i] && !a.replace_only.unwrap_or(false) {
            parts.push(format!(
                "{}={}",
                escape_query_part(&a.key),
                escape_query_part(&a.value)
            ));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("&"))
    }
}

fn apply_transform(url: &Url, t: &UrlTransform) -> Option<String> {
    let mut u = url.clone();
    if let Some(s) = &t.scheme {
        let s = s.to_ascii_lowercase();
        if u.set_scheme(&s).is_err() {
            let rest = &u[Position::AfterScheme..];
            u = Url::parse(&format!("{s}{rest}")).ok()?;
        }
        let default = match s.as_str() {
            "http" => Some(80),
            "https" => Some(443),
            "ftp" => Some(21),
            _ => None,
        };
        if u.port().is_some() && u.port() == default {
            let _ = u.set_port(None);
        }
    }
    if let Some(h) = &t.host {
        u.set_host(Some(h)).ok()?;
    }
    if let Some(p) = &t.port {
        if p.is_empty() {
            u.set_port(None).ok()?;
        } else {
            u.set_port(Some(p.parse().ok()?)).ok()?;
        }
    }
    if let Some(p) = &t.path {
        u.set_path(p);
    }
    if let Some(q) = &t.query {
        if q.is_empty() {
            u.set_query(None);
        } else {
            u.set_query(Some(&q[1..]));
        }
    } else if let Some(qt) = &t.query_transform {
        let nq = transform_query(u.query(), qt);
        u.set_query(nq.as_deref());
    }
    if let Some(f) = &t.fragment {
        if f.is_empty() {
            u.set_fragment(None);
        } else {
            u.set_fragment(Some(&f[1..]));
        }
    }
    if let Some(n) = &t.username {
        u.set_username(n).ok()?;
    }
    if let Some(p) = &t.password {
        u.set_password(if p.is_empty() { None } else { Some(p) })
            .ok()?;
    }
    Some(u.to_string())
}
