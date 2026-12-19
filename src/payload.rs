// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use crate::codepage::CodePage;

pub fn parse_hex(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut digits = String::new();
    for token in text.split(|c: char| c.is_whitespace() || c == ',' || c == ':' || c == '-') {
        let token = token.trim_start_matches("0x").trim_start_matches("0X");
        if token.is_empty() {
            continue;
        }
        digits.clear();
        digits.push_str(token);
        if digits.len() % 2 == 1 {
            digits.insert(0, '0');
        }
        for index in (0..digits.len()).step_by(2) {
            let pair = &digits[index..index + 2];
            out.push(u8::from_str_radix(pair, 16).map_err(|_| format!("\u{201c}{token}\u{201d} is not hexadecimal."))?);
        }
    }
    Ok(out)
}

fn counter_value(spec: &str, counter: u64, hex: bool, codepage: CodePage, out: &mut Vec<u8>) -> bool {
    let Some(rest) = spec.strip_prefix("counter") else {
        return false;
    };
    if hex {
        match rest {
            "" | "8" => out.push(counter as u8),
            "16" => out.extend_from_slice(&(counter as u16).to_be_bytes()),
            "16le" => out.extend_from_slice(&(counter as u16).to_le_bytes()),
            "32" => out.extend_from_slice(&(counter as u32).to_be_bytes()),
            "32le" => out.extend_from_slice(&(counter as u32).to_le_bytes()),
            _ => return false,
        }
        return true;
    }
    match rest.strip_prefix(':') {
        None if rest.is_empty() => out.extend(codepage.encode(&counter.to_string())),
        Some(width) => match width.parse::<usize>() {
            Ok(width) => out.extend(codepage.encode(&format!("{counter:0width$}"))),
            Err(_) => return false,
        },
        None => return false,
    }
    true
}

pub fn uses_counter(text: &str) -> bool {
    text.contains("{counter")
}

pub fn build(text: &str, hex: bool, counter: u64) -> Result<Vec<u8>, String> {
    build_in(text, hex, counter, CodePage::Utf8)
}

pub fn build_in(text: &str, hex: bool, counter: u64, codepage: CodePage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('{') {
            if let Some(close) = after.find('}') {
                if counter_value(&after[..close], counter, hex, codepage, &mut out) {
                    rest = &after[close + 1..];
                    continue;
                }
            }
        }
        if hex {
            let end = rest[1..].find('{').map(|index| index + 1).unwrap_or(rest.len());
            out.extend(parse_hex(&rest[..end])?);
            rest = &rest[end..];
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        if c == '\\' {
            let mut chars = rest[1..].chars();
            let next = chars.next();
            let (bytes, used): (Vec<u8>, usize) = match next {
                Some('r') => (vec![b'\r'], 2),
                Some('n') => (vec![b'\n'], 2),
                Some('t') => (vec![b'\t'], 2),
                Some('0') => (vec![0], 2),
                Some('e') => (vec![0x1b], 2),
                Some('\\') => (vec![b'\\'], 2),
                Some('{') => (vec![b'{'], 2),
                Some('x') => {
                    let digits = rest.get(2..4).unwrap_or("");
                    match u8::from_str_radix(digits, 16) {
                        Ok(value) if digits.len() == 2 => (vec![value], 4),
                        _ => return Err("\\x needs two hexadecimal digits, for example \\x0D.".into()),
                    }
                },
                _ => (vec![b'\\'], 1),
            };
            out.extend(bytes);
            rest = &rest[used..];
            continue;
        }
        let mut buffer = [0u8; 4];
        out.extend(codepage.encode(c.encode_utf8(&mut buffer)));
        rest = &rest[c.len_utf8()..];
    }
    Ok(out)
}

pub fn hex_string(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(&format!("{byte:02X}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds() {
        assert_eq!(build("AT\\r\\n", false, 0).unwrap(), b"AT\r\n");
        assert_eq!(build("N{counter}\\x00", false, 42).unwrap(), b"N42\x00");
        assert_eq!(build("{counter:4}", false, 7).unwrap(), b"0007");
        assert_eq!(build("01 03 {counter16} 0a", true, 258).unwrap(), vec![1, 3, 1, 2, 10]);
        assert_eq!(build("0103000A", true, 0).unwrap(), vec![1, 3, 0, 10]);
        assert!(build("zz", true, 0).is_err());
        assert_eq!(hex_string(&[0, 255]), "00 FF");
        assert_eq!(build_in("A{counter}\\r", false, 1, CodePage::Cp037).unwrap(), vec![0xC1, 0xF1, b'\r']);
    }
}
