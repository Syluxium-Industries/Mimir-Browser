// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use base64::Engine;
use sha2::Digest;

pub fn check_json(text: &str) -> Result<(), String> {
    serde_json::from_str::<serde::de::IgnoredAny>(text)
        .map(|_| ())
        .map_err(|error| format!("Not valid JSON: {} (line {}, column {})", error, error.line(), error.column()))
}

pub fn json(text: &str, indent: Option<&str>) -> Result<String, String> {
    check_json(text)?;
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        if let Some(unit) = indent {
            out.push('\n');
            for _ in 0..depth {
                out.push_str(unit);
            }
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(inner) = chars.next() {
                    out.push(inner);
                    if inner == '\\' {
                        if let Some(escaped) = chars.next() {
                            out.push(escaped);
                        }
                    } else if inner == '"' {
                        break;
                    }
                }
            },
            '{' | '[' => {
                out.push(c);
                while chars.peek().is_some_and(|next| next.is_whitespace()) {
                    chars.next();
                }
                let closing = if c == '{' { '}' } else { ']' };
                if chars.peek() == Some(&closing) {
                    out.push(closing);
                    chars.next();
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            },
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            },
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            },
            ':' => {
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
            },
            c if c.is_whitespace() => {},
            c => out.push(c),
        }
    }
    if indent.is_some() {
        out.push('\n');
    }
    Ok(out)
}

enum Token {
    Open(String, String),
    Close(String, String),
    Empty(String),
    Text(String),
    Other(String),
}

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('<') {
            let (end, kind) = if after.starts_with("!--") {
                (after.find("-->").map(|index| index + 3), 0)
            } else if after.starts_with("![CDATA[") {
                (after.find("]]>").map(|index| index + 3), 0)
            } else if after.starts_with('?') || after.starts_with('!') {
                (after.find('>').map(|index| index + 1), 0)
            } else {
                let mut quote = None;
                let mut found = None;
                for (index, c) in after.char_indices() {
                    match (quote, c) {
                        (Some(open), c) if c == open => quote = None,
                        (Some(_), _) => {},
                        (None, '"' | '\'') => quote = Some(c),
                        (None, '>') => {
                            found = Some(index + 1);
                            break;
                        },
                        _ => {},
                    }
                }
                (found, 1)
            };
            let end = end.ok_or("A tag is not closed")?;
            let whole = format!("<{}", &after[..end]);
            rest = &after[end..];
            if kind == 0 {
                tokens.push(Token::Other(whole));
            } else if let Some(name) = whole.strip_prefix("</") {
                let name = name.trim_end_matches('>').trim().to_lowercase();
                tokens.push(Token::Close(name, whole));
            } else if whole.ends_with("/>") {
                tokens.push(Token::Empty(whole));
            } else {
                let name: String = whole[1..].chars().take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/').collect::<String>().to_lowercase();
                const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
                if VOID.contains(&name.as_str()) {
                    tokens.push(Token::Empty(whole));
                } else {
                    tokens.push(Token::Open(name, whole));
                }
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let piece = &rest[..end];
            if !piece.trim().is_empty() {
                tokens.push(Token::Text(piece.trim().to_string()));
            }
            rest = &rest[end..];
        }
    }
    Ok(tokens)
}

pub fn markup(text: &str, unit: &str) -> Result<String, String> {
    let tokens = tokens(text)?;
    let mut out = String::new();
    let mut depth = 0usize;
    let mut stack: Vec<String> = Vec::new();
    let mut index = 0;
    let pad = |depth: usize| unit.repeat(depth);
    while index < tokens.len() {
        match &tokens[index] {
            Token::Open(name, whole) => {
                if let (Some(Token::Text(inner)), Some(Token::Close(close, end))) = (tokens.get(index + 1), tokens.get(index + 2)) {
                    if close == name && !inner.contains('\n') && inner.len() < 100 {
                        out.push_str(&format!("{}{whole}{inner}{end}\n", pad(depth)));
                        index += 3;
                        continue;
                    }
                }
                if matches!(name.as_str(), "script" | "style" | "pre" | "textarea") {
                    let mut raw = String::new();
                    let mut cursor = index + 1;
                    while cursor < tokens.len() {
                        match &tokens[cursor] {
                            Token::Close(close, end) if close == name => {
                                out.push_str(&format!("{}{whole}{raw}{end}\n", pad(depth)));
                                break;
                            },
                            Token::Open(_, piece) | Token::Close(_, piece) | Token::Empty(piece) | Token::Text(piece) | Token::Other(piece) => raw.push_str(piece),
                        }
                        cursor += 1;
                    }
                    index = cursor + 1;
                    continue;
                }
                out.push_str(&format!("{}{whole}\n", pad(depth)));
                stack.push(name.clone());
                depth += 1;
            },
            Token::Close(name, whole) => {
                if let Some(position) = stack.iter().rposition(|open| open == name) {
                    stack.truncate(position);
                    depth = position;
                }
                out.push_str(&format!("{}{whole}\n", pad(depth)));
            },
            Token::Empty(whole) | Token::Other(whole) => out.push_str(&format!("{}{whole}\n", pad(depth))),
            Token::Text(inner) => {
                for line in inner.lines().map(str::trim).filter(|line| !line.is_empty()) {
                    out.push_str(&format!("{}{line}\n", pad(depth)));
                }
            },
        }
        index += 1;
    }
    Ok(out)
}

pub fn base64_encode(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
}

pub fn base64_decode(text: &str) -> Result<String, String> {
    let cleaned: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(cleaned.as_bytes()))
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(cleaned.as_bytes()))
        .map_err(|error| format!("Not valid Base64: {error}"))?;
    String::from_utf8(bytes).map_err(|_| "The decoded data is not text".to_string())
}

pub fn url_encode(text: &str) -> String {
    percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC).to_string().replace("%2D", "-").replace("%2E", ".").replace("%5F", "_").replace("%7E", "~")
}

pub fn url_decode(text: &str) -> String {
    percent_encoding::percent_decode_str(&text.replace('+', " ")).decode_utf8_lossy().into_owned()
}

pub fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

pub fn html_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let Some(end) = after.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let entity = &after[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            "copy" => Some('\u{a9}'),
            "reg" => Some('\u{ae}'),
            "mdash" => Some('\u{2014}'),
            "ndash" => Some('\u{2013}'),
            "hellip" => Some('\u{2026}'),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32),
            _ if entity.starts_with('#') => entity[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &after[end + 1..];
            },
            None => {
                out.push('&');
                rest = &after[1..];
            },
        }
    }
    out.push_str(rest);
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn hashes(bytes: &[u8]) -> Vec<(&'static str, String)> {
    vec![
        ("CRC-32", format!("{:08x}", crc32fast::hash(bytes))),
        ("MD5", hex(&md5::Md5::digest(bytes))),
        ("SHA-1", hex(&sha1::Sha1::digest(bytes))),
        ("SHA-256", hex(&sha2::Sha256::digest(bytes))),
        ("SHA-512", hex(&sha2::Sha512::digest(bytes))),
    ]
}

pub fn statistics(text: &str) -> String {
    let words = text.split_whitespace().count();
    let characters = text.chars().count();
    let without_spaces = text.chars().filter(|c| !c.is_whitespace()).count();
    let lines = text.lines().count().max(1);
    format!("{words} words, {characters} characters ({without_spaces} without spaces), {lines} lines, {} bytes as UTF-8", text.len())
}

pub fn now_text() -> String {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|time| time.as_secs() as i64).unwrap_or(0);
    let offset = local_offset();
    let local = seconds + offset;
    let days = local.div_euclid(86400);
    let rest = local.rem_euclid(86400);
    let (year, month, day) = civil(days);
    let sign = if offset < 0 { '-' } else { '+' };
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} {sign}{:02}{:02}",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60,
        offset.abs() / 3600,
        (offset.abs() % 3600) / 60
    )
}

fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

fn local_offset() -> i64 {
    std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|text| {
            let text = text.trim();
            let sign = if text.starts_with('-') { -1 } else { 1 };
            let digits = text.trim_start_matches(['+', '-']);
            let hours: i64 = digits.get(0..2)?.parse().ok()?;
            let minutes: i64 = digits.get(2..4)?.parse().ok()?;
            Some(sign * (hours * 3600 + minutes * 60))
        })
        .unwrap_or(0)
}
