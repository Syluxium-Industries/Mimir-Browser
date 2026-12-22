// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use url::Url;

const ALL_URLS_SCHEMES: &[&str] = &["http", "https", "ws", "wss", "ftp", "file", "data"];
const KNOWN_SCHEMES: &[&str] = &["http", "https", "ws", "wss", "ftp", "file", "data", "urn", "chrome-extension", "moz-extension"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Chromium,
    Firefox,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostPattern {
    Any,
    Exact(String),
    Subdomains(String),
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchPattern {
    source: String,
    all_urls: bool,
    schemes: Vec<String>,
    host: HostPattern,
    port: Option<u16>,
    path: String,
}

impl MatchPattern {
    pub fn parse(pattern: &str) -> Result<MatchPattern, String> {
        Self::parse_for(pattern, Flavor::Firefox)
    }

    pub fn parse_for(pattern: &str, flavor: Flavor) -> Result<MatchPattern, String> {
        let source = pattern.to_string();
        let pattern = pattern.trim();
        if pattern == "<all_urls>" {
            return Ok(MatchPattern { source, all_urls: true, schemes: ALL_URLS_SCHEMES.iter().map(|s| s.to_string()).collect(), host: HostPattern::Any, port: None, path: "/*".into() });
        }
        let Some((scheme, rest)) = pattern.split_once(':') else {
            return Err(format!("\"{pattern}\" has no scheme"));
        };
        let scheme = scheme.to_ascii_lowercase();
        let schemes: Vec<String> = if scheme == "*" {
            match flavor {
                Flavor::Chromium => vec!["http".into(), "https".into()],
                Flavor::Firefox => vec!["http".into(), "https".into(), "ws".into(), "wss".into()],
            }
        } else if KNOWN_SCHEMES.contains(&scheme.as_str()) {
            vec![scheme.clone()]
        } else {
            return Err(format!("\"{pattern}\" uses an unsupported scheme \"{scheme}\""));
        };
        if scheme == "data" || scheme == "urn" {
            let path = rest.to_string();
            if path.is_empty() {
                return Err(format!("\"{pattern}\" has an empty path"));
            }
            return Ok(MatchPattern { source, all_urls: false, schemes, host: HostPattern::Empty, port: None, path });
        }
        let Some(rest) = rest.strip_prefix("//") else {
            return Err(format!("\"{pattern}\" is missing \"//\" after the scheme"));
        };
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => return Err(format!("\"{pattern}\" has no path")),
        };
        if scheme == "file" {
            let host = authority.to_ascii_lowercase();
            let host = if host.is_empty() || host == "*" || host == "localhost" { HostPattern::Empty } else { return Err(format!("\"{pattern}\" has a host in a file pattern")) };
            return Ok(MatchPattern { source, all_urls: false, schemes, host, port: None, path: path.to_string() });
        }
        if authority.is_empty() {
            return Err(format!("\"{pattern}\" has an empty host"));
        }
        if authority.contains('@') {
            return Err(format!("\"{pattern}\" contains user info"));
        }
        let (host_part, port) = split_port(authority).map_err(|error| format!("\"{pattern}\" {error}"))?;
        let host = if host_part == "*" {
            HostPattern::Any
        } else if let Some(domain) = host_part.strip_prefix("*.") {
            if domain.is_empty() || domain.contains('*') {
                return Err(format!("\"{pattern}\" has an invalid wildcard host"));
            }
            HostPattern::Subdomains(normalize_host(domain).ok_or_else(|| format!("\"{pattern}\" has an invalid host"))?)
        } else if host_part.contains('*') {
            return Err(format!("\"{pattern}\" may only use \"*\" at the start of the host"));
        } else {
            HostPattern::Exact(normalize_host(host_part).ok_or_else(|| format!("\"{pattern}\" has an invalid host"))?)
        };
        Ok(MatchPattern { source, all_urls: false, schemes, host, port, path: path.to_string() })
    }

    pub fn as_str(&self) -> &str {
        &self.source
    }

    pub fn is_all_urls(&self) -> bool {
        self.all_urls
    }

    pub fn schemes(&self) -> &[String] {
        &self.schemes
    }

    pub fn host(&self) -> &HostPattern {
        &self.host
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn matches_all_hosts(&self) -> bool {
        self.all_urls || self.host == HostPattern::Any
    }

    pub fn matches_str(&self, url: &str) -> bool {
        Url::parse(url).map(|url| self.matches(&url)).unwrap_or(false)
    }

    pub fn matches(&self, url: &Url) -> bool {
        self.matches_origin(url) && self.matches_path(url)
    }

    pub fn matches_origin(&self, url: &Url) -> bool {
        let scheme = url.scheme();
        if !self.schemes.iter().any(|s| s == scheme) {
            return false;
        }
        if self.all_urls {
            return true;
        }
        if let Some(port) = self.port {
            if url.port_or_known_default() != Some(port) {
                return false;
            }
        }
        let host = url.host_str().unwrap_or("").to_ascii_lowercase();
        let host = host.trim_end_matches('.');
        match &self.host {
            HostPattern::Any => true,
            HostPattern::Empty => host.is_empty() || host == "localhost" || scheme == "data" || scheme == "urn",
            HostPattern::Exact(expected) => host == expected,
            HostPattern::Subdomains(domain) => host == domain || (host.len() > domain.len() && host.ends_with(domain.as_str()) && host.as_bytes()[host.len() - domain.len() - 1] == b'.'),
        }
    }

    fn matches_path(&self, url: &Url) -> bool {
        if self.all_urls {
            return true;
        }
        let scheme = url.scheme();
        if scheme == "data" || scheme == "urn" {
            let full = url.as_str();
            let rest = full.split_once(':').map(|(_, rest)| rest).unwrap_or("");
            return glob_star(&self.path, rest);
        }
        let mut target = url.path().to_string();
        if let Some(query) = url.query() {
            target.push('?');
            target.push_str(query);
        }
        glob_star(&self.path, &target)
    }

    pub fn overlaps_host(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        match &self.host {
            _ if self.all_urls => true,
            HostPattern::Any => true,
            HostPattern::Empty => host.is_empty(),
            HostPattern::Exact(expected) => &host == expected,
            HostPattern::Subdomains(domain) => &host == domain || host.ends_with(&format!(".{domain}")),
        }
    }
}

impl std::fmt::Display for MatchPattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.source)
    }
}

fn split_port(authority: &str) -> Result<(&str, Option<u16>), String> {
    if authority.starts_with('[') {
        let end = authority.find(']').ok_or("has an unclosed IPv6 host")?;
        let host = &authority[..=end];
        let rest = &authority[end + 1..];
        if rest.is_empty() {
            return Ok((host, None));
        }
        let port = rest.strip_prefix(':').ok_or("has junk after the IPv6 host")?;
        return parse_port(port).map(|port| (host, port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => parse_port(port).map(|port| (host, port)),
        None => Ok((authority, None)),
    }
}

fn parse_port(port: &str) -> Result<Option<u16>, String> {
    if port == "*" || port.is_empty() {
        return Ok(None);
    }
    port.parse::<u16>().map(Some).map_err(|_| format!("has an invalid port \"{port}\""))
}

fn normalize_host(host: &str) -> Option<String> {
    if host.is_empty() {
        return None;
    }
    let url = Url::parse(&format!("http://{host}/")).ok()?;
    let normalized = url.host_str()?.to_ascii_lowercase();
    let normalized = normalized.trim_end_matches('.');
    if normalized.is_empty() {
        return None;
    }
    Some(normalized.to_string())
}

pub fn glob_star(pattern: &str, text: &str) -> bool {
    glob(pattern, text, false)
}

pub fn glob_match(pattern: &str, text: &str) -> bool {
    glob(pattern, text, true)
}

fn glob(pattern: &str, text: &str, question: bool) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if pi < p.len() && ((question && p[pi] == '?') || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[derive(Debug, Clone, Default)]
pub struct MatchSet {
    pub matches: Vec<MatchPattern>,
    pub exclude_matches: Vec<MatchPattern>,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
}

impl MatchSet {
    pub fn parse(matches: &[String], exclude_matches: &[String], include_globs: &[String], exclude_globs: &[String], flavor: Flavor) -> (MatchSet, Vec<String>) {
        let mut warnings = Vec::new();
        let mut parse_all = |list: &[String]| -> Vec<MatchPattern> {
            list.iter()
                .filter_map(|pattern| match MatchPattern::parse_for(pattern, flavor) {
                    Ok(parsed) => Some(parsed),
                    Err(error) => {
                        warnings.push(error);
                        None
                    }
                })
                .collect()
        };
        let matches = parse_all(matches);
        let exclude_matches = parse_all(exclude_matches);
        (MatchSet { matches, exclude_matches, include_globs: include_globs.to_vec(), exclude_globs: exclude_globs.to_vec() }, warnings)
    }

    pub fn from_patterns(matches: &[&str]) -> Result<MatchSet, String> {
        let matches = matches.iter().map(|pattern| MatchPattern::parse(pattern)).collect::<Result<Vec<_>, _>>()?;
        Ok(MatchSet { matches, ..Default::default() })
    }

    pub fn matches(&self, url: &Url) -> bool {
        if !self.matches.iter().any(|pattern| pattern.matches(url)) {
            return false;
        }
        if self.exclude_matches.iter().any(|pattern| pattern.matches(url)) {
            return false;
        }
        let text = url.as_str();
        if !self.include_globs.is_empty() && !self.include_globs.iter().any(|g| glob_match(g, text)) {
            return false;
        }
        !self.exclude_globs.iter().any(|g| glob_match(g, text))
    }

    pub fn matches_str(&self, url: &str) -> bool {
        Url::parse(url).map(|url| self.matches(&url)).unwrap_or(false)
    }

    pub fn matches_frame(&self, url: &Url, creator: Option<&Url>, match_about_blank: bool, match_origin_as_fallback: bool) -> bool {
        if self.matches(url) {
            return true;
        }
        let Some(creator) = creator else { return false };
        let scheme = url.scheme();
        let about_blank = scheme == "about" && (url.path() == "blank" || url.path() == "srcdoc");
        let opaque = matches!(scheme, "about" | "data" | "blob" | "filesystem");
        if (match_about_blank && about_blank) || (match_origin_as_fallback && opaque) {
            if match_origin_as_fallback {
                let origin = creator.origin().ascii_serialization();
                if let Ok(origin) = Url::parse(&format!("{origin}/")) {
                    return self.matches_origin_only(&origin);
                }
                return false;
            }
            return self.matches(creator);
        }
        false
    }

    fn matches_origin_only(&self, url: &Url) -> bool {
        self.matches.iter().any(|pattern| pattern.matches_origin(url) && (pattern.path == "/*" || pattern.is_all_urls())) && !self.exclude_matches.iter().any(|pattern| pattern.matches(url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pattern: &str) -> MatchPattern {
        MatchPattern::parse(pattern).unwrap_or_else(|error| panic!("{error}"))
    }

    fn pc(pattern: &str) -> MatchPattern {
        MatchPattern::parse_for(pattern, Flavor::Chromium).unwrap()
    }

    #[test]
    fn all_urls() {
        let pattern = p("<all_urls>");
        assert!(pattern.matches_str("http://example.com/"));
        assert!(pattern.matches_str("https://a.b.c/x?y#z"));
        assert!(pattern.matches_str("ws://example.com/"));
        assert!(pattern.matches_str("ftp://example.com/file"));
        assert!(pattern.matches_str("file:///home/user/file.html"));
        assert!(pattern.matches_str("data:text/plain,hello"));
        assert!(!pattern.matches_str("chrome://settings/"));
        assert!(!pattern.matches_str("about:blank"));
        assert!(!pattern.matches_str("moz-extension://abc/page.html"));
        assert!(pattern.matches_all_hosts());
    }

    #[test]
    fn star_scheme() {
        let pattern = pc("*://*/*");
        assert!(pattern.matches_str("http://example.com/"));
        assert!(pattern.matches_str("https://example.com/a/b"));
        assert!(!pattern.matches_str("ftp://example.com/"));
        assert!(!pattern.matches_str("file:///etc/hosts"));
        assert!(!pattern.matches_str("ws://example.com/"));
        let firefox = p("*://*/*");
        assert!(firefox.matches_str("ws://example.com/"));
        assert!(firefox.matches_str("wss://example.com/"));
        assert!(!firefox.matches_str("ftp://example.com/"));
    }

    #[test]
    fn chrome_doc_examples() {
        let pattern = p("https://*/*");
        assert!(pattern.matches_str("https://www.google.com/"));
        assert!(pattern.matches_str("https://example.org/foo/bar.html"));
        assert!(!pattern.matches_str("http://www.google.com/"));

        let pattern = p("https://*/foo*");
        assert!(pattern.matches_str("https://example.com/foo/bar.html"));
        assert!(pattern.matches_str("https://www.google.com/foo"));
        assert!(!pattern.matches_str("https://www.google.com/bar/foo"));

        let pattern = p("https://*.google.com/foo*bar");
        assert!(pattern.matches_str("https://www.google.com/foo/baz/bar"));
        assert!(pattern.matches_str("https://docs.google.com/foobar"));
        assert!(pattern.matches_str("https://google.com/foobar"));
        assert!(!pattern.matches_str("https://www.google.com/foo/baz/bar/qux"));

        let pattern = p("file:///foo*");
        assert!(pattern.matches_str("file:///foo/bar.html"));
        assert!(pattern.matches_str("file:///foo"));
        assert!(!pattern.matches_str("file:///bar/foo"));

        let pattern = p("http://127.0.0.1/*");
        assert!(pattern.matches_str("http://127.0.0.1/"));
        assert!(pattern.matches_str("http://127.0.0.1/foo/bar.html"));
        assert!(pattern.matches_str("http://127.0.0.1:8080/foo"));

        let pattern = p("*://mail.google.com/*");
        assert!(pattern.matches_str("http://mail.google.com/foo/baz/bar"));
        assert!(pattern.matches_str("https://mail.google.com/foobar"));
        assert!(!pattern.matches_str("https://gmail.google.com/"));

        let pattern = p("urn:*");
        assert!(pattern.matches_str("urn:uuid:54723bea-c94e-480e-80c8-a69846c3f582"));
    }

    #[test]
    fn mdn_examples() {
        let pattern = p("*://*.mozilla.org/*");
        assert!(pattern.matches_str("http://mozilla.org/"));
        assert!(pattern.matches_str("https://mozilla.org/"));
        assert!(pattern.matches_str("http://a.mozilla.org/"));
        assert!(pattern.matches_str("http://a.b.mozilla.org/"));
        assert!(pattern.matches_str("https://b.mozilla.org/path/"));
        assert!(!pattern.matches_str("ftp://mozilla.org/"));
        assert!(!pattern.matches_str("http://mozilla.com/"));
        assert!(!pattern.matches_str("http://firefox.org/"));
        assert!(!pattern.matches_str("http://evilmozilla.org/"));

        let pattern = p("*://mozilla.org/");
        assert!(pattern.matches_str("http://mozilla.org/"));
        assert!(!pattern.matches_str("http://a.mozilla.org/"));
        assert!(!pattern.matches_str("http://mozilla.org/path"));

        let pattern = p("https://*/path");
        assert!(pattern.matches_str("https://mozilla.org/path"));
        assert!(pattern.matches_str("https://a.mozilla.org/path"));
        assert!(!pattern.matches_str("https://mozilla.org/path/"));
        assert!(!pattern.matches_str("https://mozilla.org/path?foo=1"));

        let pattern = p("https://mozilla.org/*/b/*/");
        assert!(pattern.matches_str("https://mozilla.org/a/b/c/"));
        assert!(pattern.matches_str("https://mozilla.org/d/b/f/"));
        assert!(pattern.matches_str("https://mozilla.org/a/b/c/d/"));
        assert!(pattern.matches_str("https://mozilla.org/a/b/c/d/#section1"));
        assert!(pattern.matches_str("https://mozilla.org/a/b/c/d/?foo=/"));
        assert!(pattern.matches_str("https://mozilla.org/a?foo=21314&bar=/b/&extra=c/"));
        assert!(!pattern.matches_str("https://mozilla.org/b/*/"));
        assert!(!pattern.matches_str("https://mozilla.org/a/b/"));
        assert!(!pattern.matches_str("https://mozilla.org/a/b/c/d/?foo=bar"));

        let pattern = p("https://mozilla.org/?*");
        assert!(pattern.matches_str("https://mozilla.org/?foo"));
        assert!(!pattern.matches_str("https://mozilla.org/"));

        let pattern = p("https://*.mozilla.org/");
        assert!(pattern.matches_str("https://mozilla.org/"));
        assert!(pattern.matches_str("https://www.mozilla.org/"));
    }

    #[test]
    fn invalid_patterns() {
        for bad in [
            "",
            "resource://path/",
            "https://mozilla.org",
            "https://mozilla.*.org/",
            "https://*zilla.org/",
            "http*://mozilla.org/",
            "https://mozilla.org:80000/",
            "file://*.example.com/",
            "*://*",
            "http:/example.com/",
            "https://*./",
            "https://user@example.com/*",
            "chrome://settings/*",
            "foo",
        ] {
            assert!(MatchPattern::parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn ports_and_case() {
        let pattern = p("*://localhost/*");
        assert!(pattern.matches_str("http://localhost:3000/app"));
        assert!(pattern.matches_str("https://localhost/"));
        let pattern = p("http://localhost:8080/*");
        assert!(pattern.matches_str("http://localhost:8080/"));
        assert!(!pattern.matches_str("http://localhost:9090/"));
        let pattern = p("http://example.com:*/*");
        assert!(pattern.matches_str("http://example.com:81/"));
        let pattern = p("HTTPS://WWW.Example.COM/*");
        assert!(pattern.matches_str("https://www.example.com/x"));
        let pattern = p("https://example.com/Path*");
        assert!(!pattern.matches_str("https://example.com/path"));
        assert!(pattern.matches_str("https://example.com/PathX"));
    }

    #[test]
    fn idn_and_ipv6() {
        let pattern = p("https://*.bücher.de/*");
        assert!(pattern.matches_str("https://www.xn--bcher-kva.de/"));
        assert!(pattern.matches_str("https://bücher.de/"));
        let pattern = p("http://[::1]/*");
        assert!(pattern.matches_str("http://[::1]:8000/x"));
        assert!(!pattern.matches_str("http://127.0.0.1/x"));
        let pattern = p("https://example.com/*");
        assert!(pattern.matches_str("https://example.com./"));
    }

    #[test]
    fn file_patterns() {
        assert!(p("file:///*").matches_str("file:///home/a.txt"));
        assert!(p("file://*/*").matches_str("file:///home/a.txt"));
        assert!(!p("file:///*").matches_str("http://example.com/"));
        assert!(p("ftp://ftp.example.com/*").matches_str("ftp://ftp.example.com/pub/"));
    }

    #[test]
    fn globs() {
        assert!(glob_match("*", ""));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "ac"));
        assert!(glob_match("*nytimes.com/???s/*", "https://www.nytimes.com/arts/index.html"));
        assert!(glob_match("*nytimes.com/???s/*", "https://www.nytimes.com/jobs/index.html"));
        assert!(!glob_match("*nytimes.com/???s/*", "https://www.nytimes.com/sports/index.html"));
        assert!(glob_match("https://???.example.com/foo/*", "https://www.example.com/foo/bar"));
        assert!(!glob_match("https://???.example.com/foo/*", "https://ww.example.com/foo/"));
        assert!(glob_match("*.example.com/*foo*", "http://www.example.com/barfoo/baz"));
        assert!(glob_star("/a?c", "/a?c"));
        assert!(!glob_star("/a?c", "/abc"));
        assert!(glob_match("**a**", "xxaxx"));
        assert!(glob_match("ü?", "üß"));
    }

    #[test]
    fn match_set() {
        let strings = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (set, warnings) = MatchSet::parse(
            &strings(&["https://*.nytimes.com/*"]),
            &strings(&["*://*/*business*"]),
            &strings(&["*nytimes.com/???s/*"]),
            &strings(&["*science*"]),
            Flavor::Chromium,
        );
        assert!(warnings.is_empty());
        assert!(set.matches_str("https://www.nytimes.com/arts/index.html"));
        assert!(!set.matches_str("https://www.nytimes.com/sports/index.html"));
        assert!(!set.matches_str("https://www.nytimes.com/jobs/business.html"));
        assert!(!set.matches_str("https://www.nytimes.com/arts/science.html"));
        assert!(!set.matches_str("https://example.com/arts/"));

        let (set, warnings) = MatchSet::parse(&strings(&["https://ok.com/*", "bogus"]), &[], &[], &[], Flavor::Chromium);
        assert_eq!(warnings.len(), 1);
        assert_eq!(set.matches.len(), 1);
        assert!(!MatchSet::default().matches_str("https://ok.com/"));
    }

    #[test]
    fn frames() {
        let set = MatchSet::from_patterns(&["https://example.com/*"]).unwrap();
        let blank = Url::parse("about:blank").unwrap();
        let creator = Url::parse("https://example.com/page").unwrap();
        let other = Url::parse("https://other.com/page").unwrap();
        assert!(!set.matches_frame(&blank, Some(&creator), false, false));
        assert!(set.matches_frame(&blank, Some(&creator), true, false));
        assert!(!set.matches_frame(&blank, Some(&other), true, false));
        let data = Url::parse("data:text/html,hi").unwrap();
        assert!(!set.matches_frame(&data, Some(&creator), true, false));
        assert!(set.matches_frame(&data, Some(&creator), false, true));
        let narrow = MatchSet::from_patterns(&["https://example.com/page"]).unwrap();
        assert!(!narrow.matches_frame(&data, Some(&creator), false, true));
    }

    #[test]
    fn origin_only_and_hosts() {
        let pattern = p("https://example.com/specific/path");
        assert!(pattern.matches_origin(&Url::parse("https://example.com/other").unwrap()));
        assert!(pattern.overlaps_host("example.com"));
        assert!(!pattern.overlaps_host("www.example.com"));
        assert!(p("*://*.example.com/*").overlaps_host("a.example.com"));
        assert_eq!(p("https://*.example.com/*").host(), &HostPattern::Subdomains("example.com".into()));
        assert_eq!(p("<all_urls>").to_string(), "<all_urls>");
    }
}
