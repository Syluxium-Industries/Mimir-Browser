// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::*;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!("mimir-dnr-{}-{}-{}", std::process::id(), tag, n));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn add_ext(e: &mut Engine, id: &str, rules: Value) {
    let mut c = ExtensionConfig::new(id, temp_dir(id));
    c.feedback_permission = true;
    e.add_extension(c).unwrap();
    let list = rules.as_array().cloned().unwrap_or_default();
    e.update_session_rules(id, &[], &list).unwrap();
}

fn engine(rules: Value) -> Engine {
    let mut l = Limits::default();
    l.max_session_rules = 100_000;
    l.max_unsafe_session_rules = 100_000;
    let mut e = Engine::with_limits(l);
    add_ext(&mut e, "a", rules);
    e
}

fn rule(id: i64, condition: Value, action: Value) -> Value {
    json!({ "id": id, "condition": condition, "action": action })
}

fn prule(id: i64, priority: i64, condition: Value, action: Value) -> Value {
    json!({ "id": id, "priority": priority, "condition": condition, "action": action })
}

fn block() -> Value {
    json!({ "type": "block" })
}

fn allow() -> Value {
    json!({ "type": "allow" })
}

fn v(e: &Engine, url: &str, rt: ResourceType) -> Verdict {
    e.evaluate(&RequestDetails::new(url, rt)).verdict
}

fn vi(e: &Engine, url: &str, rt: ResourceType, initiator: &str) -> Verdict {
    e.evaluate(&RequestDetails::new(url, rt).initiator(initiator))
        .verdict
}

fn blocks(e: &Engine, url: &str) -> bool {
    v(e, url, ResourceType::Script) == Verdict::Block
}

fn add_err(rule: Value) -> String {
    let mut e = Engine::new();
    e.add_extension(ExtensionConfig::new("a", temp_dir("err")))
        .unwrap();
    e.update_dynamic_rules("a", &[], &[rule]).unwrap_err()
}

const S: ResourceType = ResourceType::Script;

#[test]
fn url_filter_substring_and_case() {
    let e = engine(json!([rule(1, json!({"urlFilter": "AdServer"}), block())]));
    assert!(blocks(&e, "https://x.com/adserver/a.js"));
    assert!(blocks(&e, "https://x.com/ADSERVER/a.js"));
    assert!(!blocks(&e, "https://x.com/ad-server/a.js"));
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "AdServer", "isUrlFilterCaseSensitive": true}),
        block()
    )]));
    assert!(blocks(&e, "https://x.com/AdServer/a.js"));
    assert!(!blocks(&e, "https://x.com/adserver/a.js"));
}

#[test]
fn url_filter_domain_anchor() {
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "||example.com^"}),
        block()
    )]));
    assert!(blocks(&e, "https://example.com/x"));
    assert!(blocks(&e, "https://ads.example.com/x"));
    assert!(blocks(&e, "https://example.com:8080/x"));
    assert!(!blocks(&e, "https://notexample.com/x"));
    assert!(!blocks(&e, "https://example.community/x"));
    assert!(!blocks(&e, "https://other.com/?u=example.com"));
}

#[test]
fn url_filter_start_end_anchors() {
    let e = engine(json!([
        rule(1, json!({"urlFilter": "|http://a.com/"}), block()),
        rule(2, json!({"urlFilter": ".gif|"}), block())
    ]));
    assert!(blocks(&e, "http://a.com/x"));
    assert!(!blocks(&e, "https://a.com/x"));
    assert!(blocks(&e, "https://b.com/i.gif"));
    assert!(!blocks(&e, "https://b.com/i.gif?x=1"));
}

#[test]
fn url_filter_separator_and_wildcard() {
    let e = engine(json!([
        rule(1, json!({"urlFilter": "/ads^"}), block()),
        rule(2, json!({"urlFilter": "||t.com/*/pixel"}), block())
    ]));
    assert!(blocks(&e, "https://x.com/ads?x"));
    assert!(blocks(&e, "https://x.com/ads/"));
    assert!(blocks(&e, "https://x.com/ads"));
    assert!(!blocks(&e, "https://x.com/adsense"));
    assert!(!blocks(&e, "https://x.com/ads.js"));
    assert!(blocks(&e, "https://t.com/a/b/pixel.gif"));
    assert!(!blocks(&e, "https://t.com/pixel.gif"));
}

#[test]
fn url_filter_tokens_do_not_lose_matches() {
    let e = engine(json!([
        rule(1, json!({"urlFilter": "banner"}), block()),
        rule(2, json!({"urlFilter": "track*.js"}), block()),
        rule(3, json!({"urlFilter": "|https://cdn.x.org/lib/"}), block())
    ]));
    assert!(blocks(&e, "https://x.com/topbanners/1.png"));
    assert!(blocks(&e, "https://x.com/tracker/v2/a.js"));
    assert!(blocks(&e, "https://cdn.x.org/lib/jquery.js"));
}

#[test]
fn url_filter_bare_domain_anchor_matches_hosts() {
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "||", "initiatorDomains": ["portal.example"]}),
        block()
    )]));
    assert_eq!(
        vi(&e, "https://any.com/x", S, "https://portal.example"),
        Verdict::Block
    );
    assert_eq!(
        vi(&e, "data:text/plain,hi", S, "https://portal.example"),
        Verdict::Allow
    );
}

#[test]
fn url_filter_invalid_values() {
    assert!(
        add_err(rule(1, json!({"urlFilter": "||*foo"}), block()))
            .contains("invalid value for \"urlFilter\"")
    );
    assert_eq!(
        add_err(rule(1, json!({"urlFilter": ""}), block())),
        "Rule with id 1 cannot have an empty value for \"urlFilter\" key."
    );
    assert_eq!(
        add_err(rule(1, json!({"urlFilter": "ä"}), block())),
        "Rule with id 1 cannot have non-ascii characters as part of \"urlFilter\" key."
    );
}

#[test]
fn regex_filter_matching() {
    let e = engine(json!([rule(
        1,
        json!({"regexFilter": "^https://[a-z]+\\.ads\\.com/[0-9]+$"}),
        block()
    )]));
    assert!(blocks(&e, "https://foo.ads.com/123"));
    assert!(blocks(&e, "https://FOO.ads.com/123"));
    assert!(!blocks(&e, "https://foo.ads.com/abc"));
    let e = engine(json!([rule(
        1,
        json!({"regexFilter": "/Track/", "isUrlFilterCaseSensitive": true}),
        block()
    )]));
    assert!(blocks(&e, "https://x.com/Track/1"));
    assert!(!blocks(&e, "https://x.com/track/1"));
}

#[test]
fn regex_filter_rejections() {
    assert_eq!(
        add_err(rule(1, json!({"regexFilter": "foo(?=bar)"}), block())),
        "Rule with id 1 specified an incorrect value for the \"regexFilter\" key."
    );
    assert_eq!(
        add_err(rule(1, json!({"regexFilter": "(a)\\1"}), block())),
        "Rule with id 1 specified an incorrect value for the \"regexFilter\" key."
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({"urlFilter": "a", "regexFilter": "b"}),
            block()
        )),
        "Rule with id 1 can only specify one of \"urlFilter\" or \"regexFilter\" keys."
    );
    let e = Engine::new();
    assert_eq!(
        e.is_regex_supported("a(?!b)", false),
        Err(RegexUnsupported::SyntaxError)
    );
    assert_eq!(
        e.is_regex_supported("(\\w{100}){100}[a-z]{50}", false),
        Err(RegexUnsupported::MemoryLimitExceeded)
    );
    assert!(e.is_regex_supported("^https?://[^/]+/ads/", false).is_ok());
}

#[test]
fn regex_rule_count_limit() {
    let mut l = Limits::default();
    l.max_regex_rules = 2;
    let mut e = Engine::with_limits(l);
    e.add_extension(ExtensionConfig::new("a", temp_dir("rx")))
        .unwrap();
    let r = |i| rule(i, json!({"regexFilter": format!("x{i}y")}), block());
    e.update_dynamic_rules("a", &[], &[r(1), r(2)]).unwrap();
    assert_eq!(
        e.update_session_rules("a", &[], &[r(3)]).unwrap_err(),
        "Session rule count for regex rules exceeded."
    );
}

#[test]
fn initiator_domains() {
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "a.js", "initiatorDomains": ["site.com"], "excludedInitiatorDomains": ["safe.site.com"]}),
        block()
    )]));
    assert_eq!(
        vi(&e, "https://cdn.com/a.js", S, "https://site.com"),
        Verdict::Block
    );
    assert_eq!(
        vi(&e, "https://cdn.com/a.js", S, "https://www.site.com"),
        Verdict::Block
    );
    assert_eq!(
        vi(&e, "https://cdn.com/a.js", S, "https://safe.site.com"),
        Verdict::Allow
    );
    assert_eq!(
        vi(&e, "https://cdn.com/a.js", S, "https://other.com"),
        Verdict::Allow
    );
    assert_eq!(v(&e, "https://cdn.com/a.js", S), Verdict::Allow);
    assert_eq!(vi(&e, "https://cdn.com/a.js", S, "null"), Verdict::Allow);
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "a.js", "excludedInitiatorDomains": ["site.com"]}),
        block()
    )]));
    assert_eq!(v(&e, "https://cdn.com/a.js", S), Verdict::Block);
    assert_eq!(
        vi(&e, "https://cdn.com/a.js", S, "https://site.com"),
        Verdict::Allow
    );
}

#[test]
fn legacy_domains_keys() {
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "a.js", "domains": ["site.com"], "excludedDomains": ["x.site.com"]}),
        block()
    )]));
    assert_eq!(
        vi(&e, "https://cdn.com/a.js", S, "https://site.com"),
        Verdict::Block
    );
    assert_eq!(
        vi(&e, "https://cdn.com/a.js", S, "https://x.site.com"),
        Verdict::Allow
    );
}

#[test]
fn request_domains() {
    let e = engine(json!([
        rule(
            1,
            json!({"requestDomains": ["tracker.com"], "excludedRequestDomains": ["ok.tracker.com"]}),
            block()
        ),
        rule(
            2,
            json!({"requestDomains": ["sub.blocked.org"], "excludedRequestDomains": ["blocked.org"]}),
            block()
        )
    ]));
    assert!(blocks(&e, "https://tracker.com/a"));
    assert!(blocks(&e, "https://x.tracker.com/a"));
    assert!(!blocks(&e, "https://ok.tracker.com/a"));
    assert!(!blocks(&e, "https://nottracker.com/a"));
    assert!(!blocks(&e, "https://sub.blocked.org/a"));
    assert_eq!(
        add_err(rule(1, json!({"requestDomains": []}), block())),
        "Rule with id 1 cannot have an empty list as the value for \"requestDomains\" key."
    );
    assert_eq!(
        add_err(rule(1, json!({"requestDomains": ["bü.com"]}), block())),
        "Rule with id 1 cannot have non-ascii characters as part of \"requestDomains\" key."
    );
}

#[test]
fn resource_types() {
    let e = engine(json!([rule(1, json!({"urlFilter": "x.com"}), block())]));
    assert_eq!(
        v(&e, "https://x.com/", ResourceType::MainFrame),
        Verdict::Allow
    );
    assert_eq!(
        v(&e, "https://x.com/", ResourceType::SubFrame),
        Verdict::Block
    );
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "x.com", "excludedResourceTypes": ["image"]}),
        block()
    )]));
    assert_eq!(
        v(&e, "https://x.com/", ResourceType::MainFrame),
        Verdict::Block
    );
    assert_eq!(v(&e, "https://x.com/", ResourceType::Image), Verdict::Allow);
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "x.com", "resourceTypes": ["image", "font"]}),
        block()
    )]));
    assert_eq!(v(&e, "https://x.com/", ResourceType::Image), Verdict::Block);
    assert_eq!(v(&e, "https://x.com/", ResourceType::Font), Verdict::Block);
    assert_eq!(
        v(&e, "https://x.com/", ResourceType::Script),
        Verdict::Allow
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({"resourceTypes": ["image"], "excludedResourceTypes": ["image"]}),
            block()
        )),
        "Rule with id 1 includes and excludes the same resource."
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({"excludedResourceTypes": ResourceType::ALL.iter().map(|t| t.as_str()).collect::<Vec<_>>()}),
            block()
        )),
        "Rule with id 1 is not applicable to any resource type."
    );
    assert!(
        add_err(rule(1, json!({"resourceTypes": ["unknown"]}), block()))
            .starts_with("Error at index 0")
    );
}

#[test]
fn request_methods() {
    let e = engine(json!([
        rule(
            1,
            json!({"urlFilter": "api", "requestMethods": ["post"]}),
            block()
        ),
        rule(
            2,
            json!({"urlFilter": "beacon", "excludedRequestMethods": ["get"]}),
            block()
        )
    ]));
    let d = |u: &str, m: &str| {
        e.evaluate(&RequestDetails::new(u, ResourceType::Xmlhttprequest).method(m))
            .verdict
    };
    assert_eq!(d("https://x.com/api", "POST"), Verdict::Block);
    assert_eq!(d("https://x.com/api", "GET"), Verdict::Allow);
    assert_eq!(d("https://x.com/beacon", "GET"), Verdict::Allow);
    assert_eq!(d("https://x.com/beacon", "PUT"), Verdict::Block);
    assert_eq!(d("https://x.com/beacon", "PROPFIND"), Verdict::Block);
    assert_eq!(d("https://x.com/api", ""), Verdict::Allow);
    assert_eq!(
        add_err(rule(
            1,
            json!({"requestMethods": ["get"], "excludedRequestMethods": ["get"]}),
            block()
        )),
        "Rule with id 1 includes and excludes the same request method."
    );
}

#[test]
fn domain_type() {
    let e = engine(json!([
        rule(
            1,
            json!({"urlFilter": "third.js", "domainType": "thirdParty"}),
            block()
        ),
        rule(
            2,
            json!({"urlFilter": "first.js", "domainType": "firstParty"}),
            block()
        )
    ]));
    assert_eq!(
        vi(
            &e,
            "https://cdn.other.com/third.js",
            S,
            "https://www.site.com"
        ),
        Verdict::Block
    );
    assert_eq!(
        vi(
            &e,
            "https://static.site.com/third.js",
            S,
            "https://www.site.com"
        ),
        Verdict::Allow
    );
    assert_eq!(
        vi(
            &e,
            "https://static.site.co.uk/first.js",
            S,
            "https://www.site.co.uk"
        ),
        Verdict::Block
    );
    assert_eq!(
        vi(&e, "https://other.co.uk/first.js", S, "https://site.co.uk"),
        Verdict::Allow
    );
    assert_eq!(
        vi(&e, "https://a.github.io/first.js", S, "https://b.github.io"),
        Verdict::Allow
    );
    assert_eq!(v(&e, "https://cdn.other.com/third.js", S), Verdict::Block);
}

#[test]
fn tab_ids_session_only() {
    let e = engine(json!([
        rule(1, json!({"urlFilter": "x.js", "tabIds": [5, 6]}), block()),
        rule(
            2,
            json!({"urlFilter": "y.js", "excludedTabIds": [5]}),
            block()
        )
    ]));
    let d = |u: &str, t: i64| e.evaluate(&RequestDetails::new(u, S).tab(t)).verdict;
    assert_eq!(d("https://a.com/x.js", 5), Verdict::Block);
    assert_eq!(d("https://a.com/x.js", 7), Verdict::Allow);
    assert_eq!(d("https://a.com/y.js", 5), Verdict::Allow);
    assert_eq!(d("https://a.com/y.js", -1), Verdict::Block);
    assert_eq!(
        add_err(rule(1, json!({"tabIds": [1]}), block())),
        "Rule with id 1 specifies a value for \"tabIds\" or \"excludedTabIds\" key. These are only supported for session-scoped rules."
    );
    let mut e2 = Engine::new();
    e2.add_extension(ExtensionConfig::new("a", temp_dir("tab")))
        .unwrap();
    assert_eq!(
        e2.update_session_rules(
            "a",
            &[],
            &[rule(
                1,
                json!({"tabIds": [1], "excludedTabIds": [1]}),
                block()
            )]
        )
        .unwrap_err(),
        "Rule with id 1 includes and excludes the same tab ID."
    );
}

#[test]
fn response_header_conditions() {
    let e = engine(json!([
        rule(
            1,
            json!({"urlFilter": "x.com", "responseHeaders": [{"header": "content-type", "values": ["text/*"]}]}),
            block()
        ),
        rule(
            2,
            json!({"urlFilter": "y.com", "excludedResponseHeaders": [{"header": "x-safe"}]}),
            block()
        ),
        rule(
            3,
            json!({"urlFilter": "z.com", "responseHeaders": [{"header": "server", "excludedValues": ["nginx?"]}]}),
            block()
        )
    ]));
    let d = RequestDetails::new("https://x.com/a", S);
    assert_eq!(e.evaluate(&d).verdict, Verdict::Allow);
    let h = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        e.evaluate_response_headers(&d, &h(&[("Content-Type", "TEXT/html")]))
            .verdict,
        Verdict::Block
    );
    assert_eq!(
        e.evaluate_response_headers(&d, &h(&[("content-type", "image/png")]))
            .verdict,
        Verdict::Allow
    );
    let dy = RequestDetails::new("https://y.com/a", S);
    assert_eq!(e.evaluate(&dy).verdict, Verdict::Allow);
    assert_eq!(
        e.evaluate_response_headers(&dy, &h(&[])).verdict,
        Verdict::Block
    );
    assert_eq!(
        e.evaluate_response_headers(&dy, &h(&[("X-Safe", "1")]))
            .verdict,
        Verdict::Allow
    );
    let dz = RequestDetails::new("https://z.com/a", S);
    assert_eq!(
        e.evaluate_response_headers(&dz, &h(&[("server", "apache")]))
            .verdict,
        Verdict::Block
    );
    assert_eq!(
        e.evaluate_response_headers(&dz, &h(&[("server", "nginx1")]))
            .verdict,
        Verdict::Allow
    );
    assert_eq!(
        e.evaluate_response_headers(&dz, &h(&[])).verdict,
        Verdict::Allow
    );
}

#[test]
fn response_phase_respects_request_allow() {
    let e = engine(json!([
        prule(1, 5, json!({"urlFilter": "x.com"}), allow()),
        prule(
            2,
            3,
            json!({"urlFilter": "x.com", "responseHeaders": [{"header": "a"}]}),
            block()
        ),
        prule(
            3,
            9,
            json!({"urlFilter": "x.com", "responseHeaders": [{"header": "b"}]}),
            block()
        )
    ]));
    let d = RequestDetails::new("https://x.com/", S);
    let h = |n: &str| vec![(n.to_string(), "1".to_string())];
    assert_eq!(
        e.evaluate_response_headers(&d, &h("a")).verdict,
        Verdict::Allow
    );
    assert_eq!(
        e.evaluate_response_headers(&d, &h("b")).verdict,
        Verdict::Block
    );
}

#[test]
fn response_phase_header_modifications() {
    let e = engine(json!([
        rule(
            1,
            json!({"urlFilter": "x.com"}),
            json!({"type": "modifyHeaders", "responseHeaders": [{"header": "x-early", "operation": "set", "value": "1"}]})
        ),
        rule(
            2,
            json!({"urlFilter": "x.com", "resourceTypes": ["main_frame", "script"], "responseHeaders": [{"header": "content-type", "values": ["text/html"]}]}),
            json!({"type": "modifyHeaders", "responseHeaders": [{"header": "content-security-policy", "operation": "remove"}]})
        )
    ]));
    let d = RequestDetails::new("https://x.com/", ResourceType::MainFrame);
    let pre = e.evaluate(&RequestDetails::new("https://x.com/", S));
    assert_eq!(pre.response_headers.len(), 1);
    let out = e.evaluate_response_headers(&d, &[("content-type".into(), "text/html".into())]);
    let names: Vec<&str> = out
        .response_headers
        .iter()
        .map(|c| c.header.as_str())
        .collect();
    assert_eq!(names.len(), 1);
    assert_eq!(names[0], "content-security-policy");
    let out = e.evaluate_response_headers(
        &RequestDetails::new("https://x.com/", S),
        &[("content-type".into(), "text/html".into())],
    );
    assert_eq!(out.response_headers.len(), 2);
}

#[test]
fn header_value_wildcards() {
    use super::compile::header_value_matches;
    assert!(header_value_matches(b"text/*", b"text/html"));
    assert!(header_value_matches(b"a?c", b"ac"));
    assert!(header_value_matches(b"a?c", b"abc"));
    assert!(!header_value_matches(b"a?c", b"abbc"));
    assert!(header_value_matches(b"a\\*", b"a*"));
    assert!(!header_value_matches(b"a\\*", b"ab"));
}

#[test]
fn block_and_allow_actions() {
    let e = engine(json!([
        rule(1, json!({"urlFilter": "ads"}), block()),
        rule(2, json!({"urlFilter": "ads/ok"}), allow())
    ]));
    assert!(blocks(&e, "https://x.com/ads/1"));
    assert!(!blocks(&e, "https://x.com/ads/ok"));
    let out = e.evaluate(&RequestDetails::new("https://x.com/ads/ok", S));
    assert_eq!(out.matched[0].action, ActionType::Allow);
    assert_eq!(out.matched[0].rule_id, 2);
}

#[test]
fn allow_all_requests_frames() {
    let e = engine(json!([
        rule(1, json!({"urlFilter": "ads"}), block()),
        prule(
            2,
            2,
            json!({"requestDomains": ["trusted.com"], "resourceTypes": ["main_frame"]}),
            json!({"type": "allowAllRequests"})
        ),
        prule(
            3,
            1,
            json!({"urlFilter": "frame.html", "resourceTypes": ["sub_frame"]}),
            json!({"type": "allowAllRequests"})
        ),
        prule(4, 5, json!({"urlFilter": "evil"}), block())
    ]));
    let main = e.evaluate(&RequestDetails::new(
        "https://trusted.com/",
        ResourceType::MainFrame,
    ));
    assert_eq!(main.verdict, Verdict::Allow);
    assert_eq!(main.frame_allows.len(), 1);
    assert_eq!(main.frame_allows[0].rule_id, 2);
    let mut tracker = FrameTracker::new();
    tracker.on_navigation_committed(1, 0, None, "https://trusted.com/", &main);
    let mut d = RequestDetails::new("https://cdn.com/ads/1.js", S).tab(1);
    tracker.attach(&mut d, 0);
    assert_eq!(e.evaluate(&d).verdict, Verdict::Allow);
    let mut d = RequestDetails::new("https://cdn.com/evil/1.js", S).tab(1);
    tracker.attach(&mut d, 0);
    assert_eq!(e.evaluate(&d).verdict, Verdict::Block);
    let mut sub = RequestDetails::new("https://other.com/x.html", ResourceType::SubFrame).tab(1);
    tracker.attach(&mut sub, 0);
    let sub_out = e.evaluate(&sub);
    tracker.on_navigation_committed(1, 7, Some(0), "https://other.com/x.html", &sub_out);
    let mut d = RequestDetails::new("https://cdn.com/ads/2.js", S).tab(1);
    tracker.attach(&mut d, 7);
    assert_eq!(e.evaluate(&d).verdict, Verdict::Allow);
    let d = RequestDetails::new("https://cdn.com/ads/2.js", S).ancestor(AncestorFrame {
        url: "https://site.com/frame.html".into(),
        is_main_frame: false,
        ..Default::default()
    });
    assert_eq!(e.evaluate(&d).verdict, Verdict::Allow);
    let d = RequestDetails::new("https://cdn.com/ads/2.js", S).ancestor(AncestorFrame {
        url: "https://site.com/".into(),
        is_main_frame: true,
        ..Default::default()
    });
    assert_eq!(e.evaluate(&d).verdict, Verdict::Block);
    let plain = e.evaluate(&RequestDetails::new(
        "https://plain.com/",
        ResourceType::MainFrame,
    ));
    tracker.on_navigation_committed(1, 0, None, "https://plain.com/", &plain);
    let mut d = RequestDetails::new("https://cdn.com/ads/3.js", S).tab(1);
    tracker.attach(&mut d, 7);
    assert!(d.ancestors.is_empty());
    assert_eq!(e.evaluate(&d).verdict, Verdict::Block);
    assert!(
        add_err(rule(
            1,
            json!({"resourceTypes": ["script"]}),
            json!({"type": "allowAllRequests"})
        ))
        .contains("allowAllRequests")
    );
    assert!(
        add_err(rule(1, json!({}), json!({"type": "allowAllRequests"})))
            .contains("must specify the \"resourceTypes\" key")
    );
}

#[test]
fn upgrade_scheme() {
    let e = engine(json!([rule(
        1,
        json!({"requestDomains": ["a.com"]}),
        json!({"type": "upgradeScheme"})
    )]));
    assert_eq!(
        v(&e, "http://a.com/x?y", S),
        Verdict::Upgrade("https://a.com/x?y".into())
    );
    assert_eq!(
        v(&e, "http://a.com:8080/x", S),
        Verdict::Upgrade("https://a.com:8080/x".into())
    );
    assert_eq!(
        v(&e, "ws://a.com/s", ResourceType::Websocket),
        Verdict::Upgrade("wss://a.com/s".into())
    );
    assert_eq!(v(&e, "https://a.com/x", S), Verdict::Allow);
}

#[test]
fn redirect_url_and_extension_path() {
    let e = engine(json!([
        rule(
            1,
            json!({"urlFilter": "||a.com/ga.js"}),
            json!({"type": "redirect", "redirect": {"url": "https://b.com/noop.js"}})
        ),
        rule(
            2,
            json!({"urlFilter": "||a.com/gpt.js"}),
            json!({"type": "redirect", "redirect": {"extensionPath": "/web_accessible_resources/noop.js"}})
        )
    ]));
    assert_eq!(
        v(&e, "https://a.com/ga.js", S),
        Verdict::Redirect("https://b.com/noop.js".into())
    );
    assert_eq!(
        v(&e, "https://a.com/gpt.js", S),
        Verdict::Redirect("chrome-extension://a/web_accessible_resources/noop.js".into())
    );
}

#[test]
fn redirect_transform_parts() {
    let t = json!({"scheme": "https", "host": "new.com", "port": "8443", "path": "/p", "query": "?q=1", "fragment": "#f", "username": "u", "password": "pw"});
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "||old.com"}),
        json!({"type": "redirect", "redirect": {"transform": t}})
    )]));
    assert_eq!(
        v(&e, "http://old.com:81/x?a=b#z", S),
        Verdict::Redirect("https://u:pw@new.com:8443/p?q=1#f".into())
    );
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "||old.com"}),
        json!({"type": "redirect", "redirect": {"transform": {"port": "", "query": "", "fragment": ""}}})
    )]));
    assert_eq!(
        v(&e, "http://old.com:81/x?a=b#z", S),
        Verdict::Redirect("http://old.com/x".into())
    );
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "|http://old.com"}),
        json!({"type": "redirect", "redirect": {"transform": {"scheme": "https"}}})
    )]));
    assert_eq!(
        v(&e, "http://old.com:443/x", S),
        Verdict::Redirect("https://old.com/x".into())
    );
}

#[test]
fn redirect_query_transform() {
    let qt = json!({"removeParams": ["utm_source", "fbclid"], "addOrReplaceParams": [{"key": "a", "value": "new"}, {"key": "only", "value": "x", "replaceOnly": true}, {"key": "add", "value": "v w"}]});
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "||shop.com"}),
        json!({"type": "redirect", "redirect": {"transform": {"queryTransform": qt}}})
    )]));
    assert_eq!(
        v(
            &e,
            "https://shop.com/p?utm_source=x&a=1&b=2&fbclid=y",
            ResourceType::MainFrame
        ),
        Verdict::Allow
    );
    assert_eq!(
        v(&e, "https://shop.com/p?utm_source=x&a=1&b=2&fbclid=y", S),
        Verdict::Redirect("https://shop.com/p?a=new&b=2&add=v%20w".into())
    );
    let qt = json!({"removeParams": ["utm_source"]});
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "utm_source=", "resourceTypes": ["main_frame"]}),
        json!({"type": "redirect", "redirect": {"transform": {"queryTransform": qt}}})
    )]));
    assert_eq!(
        v(&e, "https://n.com/a?utm_source=t", ResourceType::MainFrame),
        Verdict::Redirect("https://n.com/a".into())
    );
}

#[test]
fn redirect_regex_substitution() {
    let e = engine(json!([rule(
        1,
        json!({"regexFilter": "^https://www\\.google\\.com/url\\?.*q=([^&]+).*$", "resourceTypes": ["main_frame"]}),
        json!({"type": "redirect", "redirect": {"regexSubstitution": "\\1"}})
    )]));
    assert_eq!(
        v(
            &e,
            "https://www.google.com/url?sa=t&q=https://example.org/&x=1",
            ResourceType::MainFrame
        ),
        Verdict::Redirect("https://example.org/".into())
    );
    let e = engine(json!([rule(
        1,
        json!({"regexFilter": "(cdn)\\.old\\.com/a\\.js"}),
        json!({"type": "redirect", "redirect": {"regexSubstitution": "\\1.new.com/b.js?l=\\\\0&w=\\0"}})
    )]));
    assert_eq!(
        v(&e, "https://cdn.old.com/a.js", S),
        Verdict::Redirect("https://cdn.new.com/b.js?l=\\0&w=cdn.old.com/a.js".into())
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({"urlFilter": "a"}),
            json!({"type": "redirect", "redirect": {"regexSubstitution": "\\1"}})
        )),
        "Rule with id 1 can't specify the \"action.redirect.regexSubstitution\" key without specifying the \"condition.regexFilter\" key."
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({"regexFilter": "(a)"}),
            json!({"type": "redirect", "redirect": {"regexSubstitution": "\\2"}})
        )),
        "Rule with id 1 specified an incorrect value for the \"action.redirect.regexSubstitution\" key."
    );
}

#[test]
fn redirect_validation_errors() {
    assert_eq!(
        add_err(rule(1, json!({}), json!({"type": "redirect"}))),
        "Rule with id 1 does not specify the value for \"action.redirect\" key. This is required for \"redirect\" rules."
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "redirect", "redirect": {"url": "not a url"}})
        )),
        "Rule with id 1 does not provide a valid URL for \"action.redirect.url\" key."
    );
    assert!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "redirect", "redirect": {"url": "javascript:alert(1)"}})
        ))
        .contains("javascript")
    );
    assert!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "redirect", "redirect": {"extensionPath": "x.js"}})
        ))
        .contains("should start with '/'")
    );
    assert!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "redirect", "redirect": {"transform": {"scheme": "javascript"}}})
        ))
        .contains("Allowed schemes")
    );
    assert!(add_err(rule(1, json!({}), json!({"type": "redirect", "redirect": {"transform": {"query": "?a", "queryTransform": {"removeParams": ["a"]}}}}))).contains("cannot specify both"));
    assert!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "redirect", "redirect": {"transform": {"query": "a"}}})
        ))
        .contains("transform.query")
    );
}

#[test]
fn modify_headers_action() {
    let e = engine(json!([rule(
        1,
        json!({"urlFilter": "x.com"}),
        json!({"type": "modifyHeaders",
               "requestHeaders": [{"header": "Cookie", "operation": "remove"}, {"header": "user-agent", "operation": "append", "value": "Extra"}],
               "responseHeaders": [{"header": "set-cookie", "operation": "remove"}, {"header": "x-new", "operation": "set", "value": "1"}]})
    )]));
    let out = e.evaluate(&RequestDetails::new("https://x.com/", S));
    assert_eq!(out.verdict, Verdict::Allow);
    assert_eq!(out.request_headers.len(), 2);
    let mut req = vec![
        ("Cookie".to_string(), "a=b".to_string()),
        ("User-Agent".to_string(), "UA".to_string()),
    ];
    apply_request_header_changes(&mut req, &out.request_headers);
    assert_eq!(
        req,
        vec![("User-Agent".to_string(), "UA, Extra".to_string())]
    );
    let mut resp = vec![
        ("Set-Cookie".to_string(), "s=1".to_string()),
        ("Server".to_string(), "x".to_string()),
    ];
    apply_response_header_changes(&mut resp, &out.response_headers);
    assert_eq!(
        resp,
        vec![
            ("Server".to_string(), "x".to_string()),
            ("x-new".to_string(), "1".to_string())
        ]
    );
    assert_eq!(out.matched.len(), 1);
    assert_eq!(out.matched[0].action, ActionType::ModifyHeaders);
}

#[test]
fn modify_headers_validation() {
    assert_eq!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "modifyHeaders", "requestHeaders": [{"header": "x-a", "operation": "append", "value": "1"}]})
        )),
        "Rule with id 1 must not specify the request header \"x-a\" to be appended."
    );
    assert_eq!(
        add_err(rule(1, json!({}), json!({"type": "modifyHeaders"}))),
        "Rule with id 1 does not specify the value for \"action.requestHeaders\" or \"action.responseHeaders\" key. This is required for \"modifyHeaders\" rules."
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "modifyHeaders", "responseHeaders": [{"header": "a", "operation": "remove", "value": "1"}]})
        )),
        "Rule with id 1 must not provide a header value for a header to be removed."
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "modifyHeaders", "responseHeaders": [{"header": "a", "operation": "set"}]})
        )),
        "Rule with id 1 must provide a value for a header to be appended/set."
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "modifyHeaders", "responseHeaders": [{"header": "bad header", "operation": "remove"}]})
        )),
        "Rule with id 1 must specify a valid header name to be modified."
    );
    assert_eq!(
        add_err(rule(
            1,
            json!({}),
            json!({"type": "modifyHeaders", "responseHeaders": [{"header": "a", "operation": "set", "value": "x\r\ny"}]})
        )),
        "Rule with id 1 must provide a valid header value to be appended/set."
    );
}

#[test]
fn generic_validation_errors() {
    assert_eq!(
        add_err(rule(0, json!({}), block())),
        "Rule with id 0 has an invalid value for id key. This should be greater than or equal to 1."
    );
    assert_eq!(
        add_err(prule(3, 0, json!({}), block())),
        "Rule with id 3 has an invalid value for priority key. This should be greater than or equal to 1."
    );
    let mut e = Engine::new();
    e.add_extension(ExtensionConfig::new("a", temp_dir("dup")))
        .unwrap();
    assert_eq!(
        e.update_dynamic_rules(
            "a",
            &[],
            &[rule(1, json!({}), block()), rule(1, json!({}), block())]
        )
        .unwrap_err(),
        "Rule with id 1 does not have a unique ID."
    );
    e.update_dynamic_rules("a", &[], &[rule(1, json!({}), block())])
        .unwrap();
    assert!(
        e.update_dynamic_rules("a", &[], &[rule(1, json!({}), block())])
            .is_err()
    );
    e.update_dynamic_rules("a", &[1], &[rule(1, json!({"urlFilter": "z"}), block())])
        .unwrap();
}

#[test]
fn precedence_priority_then_action() {
    let e = engine(json!([
        prule(1, 1, json!({"urlFilter": "x"}), allow()),
        prule(2, 2, json!({"urlFilter": "x"}), block())
    ]));
    assert!(blocks(&e, "https://a.com/x"));
    let e = engine(json!([
        prule(1, 2, json!({"urlFilter": "x"}), allow()),
        prule(2, 2, json!({"urlFilter": "x"}), block())
    ]));
    assert!(!blocks(&e, "https://a.com/x"));
    let e = engine(json!([
        prule(1, 3, json!({"urlFilter": "x"}), block()),
        prule(
            2,
            3,
            json!({"urlFilter": "x"}),
            json!({"type": "upgradeScheme"})
        ),
        prule(
            3,
            3,
            json!({"urlFilter": "x"}),
            json!({"type": "redirect", "redirect": {"url": "https://r.com/"}})
        )
    ]));
    assert_eq!(v(&e, "http://a.com/x", S), Verdict::Block);
    let e = engine(json!([
        prule(
            2,
            3,
            json!({"urlFilter": "x"}),
            json!({"type": "upgradeScheme"})
        ),
        prule(
            3,
            3,
            json!({"urlFilter": "x"}),
            json!({"type": "redirect", "redirect": {"url": "https://r.com/"}})
        )
    ]));
    assert_eq!(
        v(&e, "http://a.com/x", S),
        Verdict::Upgrade("https://a.com/x".into())
    );
    let e = engine(json!([
        prule(
            2,
            3,
            json!({"urlFilter": "x"}),
            json!({"type": "upgradeScheme"})
        ),
        prule(
            3,
            4,
            json!({"urlFilter": "x"}),
            json!({"type": "redirect", "redirect": {"url": "https://r.com/"}})
        )
    ]));
    assert_eq!(
        v(&e, "http://a.com/x", S),
        Verdict::Redirect("https://r.com/".into())
    );
    let e = engine(json!([
        prule(
            1,
            1,
            json!({"urlFilter": "x", "resourceTypes": ["main_frame"]}),
            json!({"type": "allowAllRequests"})
        ),
        prule(
            2,
            1,
            json!({"urlFilter": "x", "resourceTypes": ["main_frame"]}),
            block()
        )
    ]));
    assert_eq!(
        v(&e, "https://a.com/x", ResourceType::MainFrame),
        Verdict::Allow
    );
    let e = engine(json!([
        prule(
            1,
            1,
            json!({"urlFilter": "x", "resourceTypes": ["main_frame"]}),
            json!({"type": "allowAllRequests"})
        ),
        prule(
            2,
            1,
            json!({"urlFilter": "x", "resourceTypes": ["main_frame"]}),
            allow()
        )
    ]));
    let out = e.evaluate(&RequestDetails::new(
        "https://a.com/x",
        ResourceType::MainFrame,
    ));
    assert_eq!(out.matched[0].action, ActionType::Allow);
}

#[test]
fn precedence_modify_headers_vs_allow() {
    let mh = |h: &str| json!({"type": "modifyHeaders", "requestHeaders": [{"header": h, "operation": "set", "value": "1"}]});
    let e = engine(json!([
        prule(1, 5, json!({"urlFilter": "x"}), allow()),
        prule(2, 5, json!({"urlFilter": "x"}), mh("x-low")),
        prule(3, 6, json!({"urlFilter": "x"}), mh("x-high")),
        prule(4, 1, json!({"urlFilter": "x"}), mh("x-lower"))
    ]));
    let out = e.evaluate(&RequestDetails::new("https://a.com/x", S));
    let names: Vec<&str> = out
        .request_headers
        .iter()
        .map(|c| c.header.as_str())
        .collect();
    assert_eq!(names, vec!["x-high"]);
    let e = engine(json!([
        prule(1, 5, json!({"urlFilter": "x"}), block()),
        prule(2, 9, json!({"urlFilter": "x"}), mh("x-a"))
    ]));
    let out = e.evaluate(&RequestDetails::new("https://a.com/x", S));
    assert_eq!(out.verdict, Verdict::Block);
    assert!(out.request_headers.is_empty());
}

#[test]
fn modify_headers_order_within_extension() {
    let mh = |op: &str, val: Option<&str>| {
        let mut h = json!({"header": "accept-language", "operation": op});
        if let Some(v) = val {
            h["value"] = json!(v);
        }
        json!({"type": "modifyHeaders", "requestHeaders": [h]})
    };
    let e = engine(json!([
        prule(1, 3, json!({"urlFilter": "x"}), mh("set", Some("fr"))),
        prule(2, 2, json!({"urlFilter": "x"}), mh("append", Some("de"))),
        prule(3, 1, json!({"urlFilter": "x"}), mh("remove", None))
    ]));
    let out = e.evaluate(&RequestDetails::new("https://a.com/x", S));
    let ops: Vec<(HeaderOperation, Option<String>)> = out
        .request_headers
        .iter()
        .map(|c| (c.operation, c.value.clone()))
        .collect();
    assert_eq!(
        ops,
        vec![
            (HeaderOperation::Set, Some("fr".into())),
            (HeaderOperation::Append, Some("de".into()))
        ]
    );
}

#[test]
fn multi_extension_block_allow() {
    let mut e = Engine::new();
    add_ext(
        &mut e,
        "old",
        json!([rule(1, json!({"urlFilter": "ads"}), block())]),
    );
    add_ext(
        &mut e,
        "new",
        json!([prule(1, 9, json!({"urlFilter": "ads"}), allow())]),
    );
    let out = e.evaluate(&RequestDetails::new("https://x.com/ads", S));
    assert_eq!(out.verdict, Verdict::Block);
    assert_eq!(out.matched[0].extension_id, "old");
    let mut e = Engine::new();
    add_ext(
        &mut e,
        "a",
        json!([
            rule(1, json!({"urlFilter": "ads"}), block()),
            prule(2, 2, json!({"urlFilter": "ads/ok"}), allow())
        ]),
    );
    add_ext(&mut e, "b", json!([]));
    assert_eq!(v(&e, "https://x.com/ads/ok", S), Verdict::Allow);
}

#[test]
fn multi_extension_block_beats_redirect() {
    let mut e = Engine::new();
    add_ext(
        &mut e,
        "a",
        json!([rule(1, json!({"urlFilter": "ads"}), block())]),
    );
    add_ext(
        &mut e,
        "b",
        json!([prule(
            1,
            99,
            json!({"urlFilter": "ads"}),
            json!({"type": "redirect", "redirect": {"url": "https://r.com/"}})
        )]),
    );
    assert_eq!(v(&e, "https://x.com/ads", S), Verdict::Block);
}

#[test]
fn multi_extension_redirect_most_recent_wins() {
    let mut e = Engine::new();
    let r = |u: &str, p: i64| {
        json!([prule(
            1,
            p,
            json!({"urlFilter": "lib.js"}),
            json!({"type": "redirect", "redirect": {"url": u}})
        )])
    };
    add_ext(&mut e, "first", r("https://one.com/", 50));
    add_ext(&mut e, "second", r("https://two.com/", 1));
    assert_eq!(
        v(&e, "https://x.com/lib.js", S),
        Verdict::Redirect("https://two.com/".into())
    );
    add_ext(
        &mut e,
        "third",
        json!([rule(
            1,
            json!({"urlFilter": "lib.js"}),
            json!({"type": "upgradeScheme"})
        )]),
    );
    assert_eq!(
        v(&e, "http://x.com/lib.js", S),
        Verdict::Upgrade("https://x.com/lib.js".into())
    );
    assert_eq!(
        v(&e, "https://x.com/lib.js", S),
        Verdict::Redirect("https://two.com/".into())
    );
    assert!(e.remove_extension("second"));
    assert_eq!(
        v(&e, "https://x.com/lib.js", S),
        Verdict::Redirect("https://one.com/".into())
    );
}

#[test]
fn multi_extension_header_merge() {
    let set = |h: &str, val: &str| json!({"type": "modifyHeaders", "requestHeaders": [{"header": h, "operation": "set", "value": val}]});
    let app = |h: &str, val: &str| json!({"type": "modifyHeaders", "requestHeaders": [{"header": h, "operation": "append", "value": val}]});
    let rm = |h: &str| json!({"type": "modifyHeaders", "requestHeaders": [{"header": h, "operation": "remove"}]});
    let mut e = Engine::new();
    add_ext(
        &mut e,
        "old",
        json!([
            rule(1, json!({"urlFilter": "x"}), set("referer", "old")),
            rule(2, json!({"urlFilter": "x"}), app("user-agent", "Old")),
            rule(3, json!({"urlFilter": "x"}), set("x-only-old", "1")),
            rule(4, json!({"urlFilter": "x"}), app("accept", "old/*"))
        ]),
    );
    add_ext(
        &mut e,
        "new",
        json!([
            prule(1, 2, json!({"urlFilter": "x"}), set("referer", "new")),
            prule(2, 2, json!({"urlFilter": "x"}), set("user-agent", "New")),
            prule(3, 1, json!({"urlFilter": "x"}), app("user-agent", "Same")),
            prule(4, 1, json!({"urlFilter": "x"}), rm("accept"))
        ]),
    );
    let out = e.evaluate(&RequestDetails::new("https://a.com/x", S));
    let got: Vec<(String, String, HeaderOperation, Option<String>)> = out
        .request_headers
        .iter()
        .map(|c| {
            (
                c.extension_id.clone(),
                c.header.clone(),
                c.operation,
                c.value.clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (
                "new".into(),
                "referer".into(),
                HeaderOperation::Set,
                Some("new".into())
            ),
            (
                "new".into(),
                "user-agent".into(),
                HeaderOperation::Set,
                Some("New".into())
            ),
            (
                "new".into(),
                "user-agent".into(),
                HeaderOperation::Append,
                Some("Same".into())
            ),
            ("new".into(), "accept".into(), HeaderOperation::Remove, None),
            (
                "old".into(),
                "x-only-old".into(),
                HeaderOperation::Set,
                Some("1".into())
            ),
        ]
    );
}

#[test]
fn multi_extension_appends_combine() {
    let app = |val: &str| json!({"type": "modifyHeaders", "requestHeaders": [{"header": "accept-language", "operation": "append", "value": val}]});
    let mut e = Engine::new();
    add_ext(
        &mut e,
        "a",
        json!([rule(1, json!({"urlFilter": "x"}), app("fr"))]),
    );
    add_ext(
        &mut e,
        "b",
        json!([rule(1, json!({"urlFilter": "x"}), app("de"))]),
    );
    let out = e.evaluate(&RequestDetails::new("https://a.com/x", S));
    let mut h = vec![("Accept-Language".to_string(), "en".to_string())];
    apply_request_header_changes(&mut h, &out.request_headers);
    assert_eq!(h[0].1, "en, de, fr");
}

#[test]
fn multi_extension_allow_keeps_other_headers() {
    let mut e = Engine::new();
    add_ext(
        &mut e,
        "a",
        json!([rule(
            1,
            json!({"urlFilter": "x"}),
            json!({"type": "modifyHeaders", "responseHeaders": [{"header": "x-a", "operation": "set", "value": "1"}]})
        )]),
    );
    add_ext(
        &mut e,
        "b",
        json!([prule(1, 9, json!({"urlFilter": "x"}), allow())]),
    );
    let out = e.evaluate(&RequestDetails::new("https://a.com/x", S));
    assert_eq!(out.verdict, Verdict::Allow);
    assert_eq!(out.response_headers.len(), 1);
    assert_eq!(out.matched.len(), 2);
}

#[test]
fn host_access_gate() {
    let mut e = engine(json!([
        rule(
            1,
            json!({"urlFilter": "x.js"}),
            json!({"type": "redirect", "redirect": {"url": "https://r.com/"}})
        ),
        rule(2, json!({"urlFilter": "y.js"}), block())
    ]));
    e.set_host_access(Box::new(|_, url, _| url.host_str() != Some("private.com")));
    assert_eq!(
        v(&e, "https://open.com/x.js", S),
        Verdict::Redirect("https://r.com/".into())
    );
    assert_eq!(v(&e, "https://private.com/x.js", S), Verdict::Allow);
    assert_eq!(v(&e, "https://private.com/y.js", S), Verdict::Block);
}

fn write_ext(dir: &PathBuf, sets: &[(&str, bool, Value)]) -> Vec<RuleResource> {
    std::fs::create_dir_all(dir.join("rules")).unwrap();
    sets.iter()
        .map(|(id, enabled, rules)| {
            let path = format!("rules/{id}.json");
            std::fs::write(dir.join(&path), serde_json::to_string(rules).unwrap()).unwrap();
            RuleResource {
                id: id.to_string(),
                enabled: *enabled,
                path: format!("/{path}"),
            }
        })
        .collect()
}

#[test]
fn static_rulesets_enable_disable() {
    let root = temp_dir("static");
    let res = write_ext(
        &root,
        &[
            (
                "one",
                true,
                json!([
                    rule(1, json!({"urlFilter": "one"}), block()),
                    rule(2, json!({"urlFilter": "two"}), block()),
                    rule(3, json!({"urlFilter": ""}), block()),
                    json!({"id": 4, "action": {"type": "bogus"}})
                ]),
            ),
            (
                "two",
                false,
                json!([rule(1, json!({"urlFilter": "three"}), block())]),
            ),
        ],
    );
    let mut c = ExtensionConfig::new("s", &root);
    c.rule_resources = res;
    c.storage_dir = Some(root.join("state"));
    let mut e = Engine::new();
    let rep = e.add_extension(c.clone()).unwrap();
    assert_eq!(rep.enabled_rulesets, vec!["one"]);
    assert_eq!(rep.rules_loaded, 2);
    assert_eq!(rep.warnings.len(), 2);
    assert!(blocks(&e, "https://a.com/one"));
    assert!(!blocks(&e, "https://a.com/three"));
    e.update_enabled_rulesets("s", &["one".into()], &["two".into()])
        .unwrap();
    assert_eq!(e.get_enabled_rulesets("s").unwrap(), vec!["two"]);
    assert!(!blocks(&e, "https://a.com/one"));
    assert!(blocks(&e, "https://a.com/three"));
    assert_eq!(
        e.update_enabled_rulesets("s", &[], &["nope".into()])
            .unwrap_err(),
        "Invalid ruleset id: nope."
    );
    e.update_enabled_rulesets("s", &[], &["one".into()])
        .unwrap();
    e.update_static_rules("s", "one", &[1], &[]).unwrap();
    assert!(!blocks(&e, "https://a.com/one"));
    assert!(blocks(&e, "https://a.com/two"));
    assert_eq!(e.get_disabled_rule_ids("s", "one").unwrap(), vec![1]);
    let mut e2 = Engine::new();
    e2.add_extension(c.clone()).unwrap();
    assert_eq!(e2.get_enabled_rulesets("s").unwrap(), vec!["one", "two"]);
    assert_eq!(e2.get_disabled_rule_ids("s", "one").unwrap(), vec![1]);
    assert!(!blocks(&e2, "https://a.com/one"));
    e2.update_static_rules("s", "one", &[], &[1]).unwrap();
    assert!(blocks(&e2, "https://a.com/one"));
    assert_eq!(
        e2.update_static_rules("s", "zzz", &[1], &[]).unwrap_err(),
        "Invalid ruleset id: zzz."
    );
}

#[test]
fn static_rule_limits_and_pool() {
    let mk = |n: usize| {
        Value::Array(
            (1..=n as i64)
                .map(|i| rule(i, json!({"urlFilter": format!("r{i}x")}), block()))
                .collect(),
        )
    };
    let mut l = Limits::default();
    l.guaranteed_static_rules = 10;
    l.global_static_rules = 15;
    let mut e = Engine::with_limits(l);
    let root_a = temp_dir("pa");
    let mut a = ExtensionConfig::new("a", &root_a);
    a.rule_resources = write_ext(&root_a, &[("big", true, mk(20)), ("small", false, mk(5))]);
    let rep = e.add_extension(a).unwrap();
    assert_eq!(rep.enabled_rulesets, vec!["big"]);
    assert_eq!(e.get_available_static_rule_count("a").unwrap(), 5);
    assert!(
        e.update_enabled_rulesets("a", &[], &["small".into()])
            .is_ok()
    );
    assert_eq!(e.get_available_static_rule_count("a").unwrap(), 0);
    let root_b = temp_dir("pb");
    let mut b = ExtensionConfig::new("b", &root_b);
    b.rule_resources = write_ext(&root_b, &[("mid", true, mk(12))]);
    let rep = e.add_extension(b).unwrap();
    assert!(rep.enabled_rulesets.is_empty());
    assert!(
        rep.warnings
            .iter()
            .any(|w| w.contains("exceeds the rule count limit"))
    );
    assert_eq!(e.get_available_static_rule_count("b").unwrap(), 10);
    e.update_enabled_rulesets("a", &["small".into()], &[])
        .unwrap();
    e.update_enabled_rulesets("b", &[], &["mid".into()])
        .unwrap();
    assert_eq!(e.get_available_static_rule_count("a").unwrap(), 3);
    assert_eq!(
        e.update_enabled_rulesets("a", &[], &["small".into()])
            .unwrap_err(),
        "The set of enabled rulesets exceeds the rule count limit."
    );
}

#[test]
fn dynamic_rules_persist_and_session_do_not() {
    let root = temp_dir("dyn");
    let mut c = ExtensionConfig::new("d", &root);
    c.storage_dir = Some(root.join("state"));
    let mut e = Engine::new();
    e.add_extension(c.clone()).unwrap();
    e.update_dynamic_rules("d", &[], &[rule(5, json!({"urlFilter": "dyn"}), block())])
        .unwrap();
    e.update_session_rules("d", &[], &[rule(6, json!({"urlFilter": "ses"}), block())])
        .unwrap();
    assert!(blocks(&e, "https://a.com/dyn"));
    assert!(blocks(&e, "https://a.com/ses"));
    let mut e2 = Engine::new();
    e2.add_extension(c).unwrap();
    assert!(blocks(&e2, "https://a.com/dyn"));
    assert!(!blocks(&e2, "https://a.com/ses"));
    assert_eq!(e2.get_dynamic_rules("d", None).unwrap()[0].id, 5);
    assert!(e2.get_dynamic_rules("d", Some(&[7])).unwrap().is_empty());
}

#[test]
fn dynamic_rule_count_limits() {
    let mut l = Limits::default();
    l.max_dynamic_rules = 2;
    l.max_unsafe_dynamic_rules = 1;
    let mut e = Engine::with_limits(l);
    e.add_extension(ExtensionConfig::new("a", temp_dir("lim")))
        .unwrap();
    let b = |i| rule(i, json!({"urlFilter": "x"}), block());
    let r = |i| {
        rule(
            i,
            json!({"urlFilter": "x"}),
            json!({"type": "redirect", "redirect": {"url": "https://r.com/"}}),
        )
    };
    assert_eq!(
        e.update_dynamic_rules("a", &[], &[b(1), b(2), b(3)])
            .unwrap_err(),
        "Dynamic rule count exceeded."
    );
    assert_eq!(
        e.update_dynamic_rules("a", &[], &[r(1), r(2)]).unwrap_err(),
        "Dynamic unsafe rule count exceeded."
    );
    e.update_dynamic_rules("a", &[], &[b(1), r(2)]).unwrap();
}

#[test]
fn api_dispatch_roundtrip() {
    let mut e = Engine::new();
    let mut c = ExtensionConfig::new("x", temp_dir("api"));
    c.feedback_permission = true;
    e.add_extension(c).unwrap();
    let r = e.call("x", "updateDynamicRules", &json!({"addRules": [{"id": 1, "condition": {"urlFilter": "ad"}, "action": {"type": "block"}}]})).unwrap();
    assert_eq!(r, Value::Null);
    let rules = e.call("x", "getDynamicRules", &Value::Null).unwrap();
    assert_eq!(rules[0]["priority"], json!(1));
    assert_eq!(rules[0]["action"]["type"], json!("block"));
    assert_eq!(
        e.call("x", "getDynamicRules", &json!({"ruleIds": [2]}))
            .unwrap(),
        json!([])
    );
    e.call("x", "updateSessionRules", &json!({"addRules": [{"id": 3, "condition": {"urlFilter": "zz", "tabIds": [4]}, "action": {"type": "block"}}]})).unwrap();
    assert_eq!(
        e.call("x", "getSessionRules", &json!({})).unwrap()[0]["id"],
        json!(3)
    );
    assert_eq!(
        e.call("x", "getEnabledRulesets", &Value::Null).unwrap(),
        json!([])
    );
    assert_eq!(
        e.call("x", "getAvailableStaticRuleCount", &Value::Null)
            .unwrap(),
        json!(330000)
    );
    assert_eq!(
        e.call("x", "isRegexSupported", &json!({"regex": "a(?=b)"}))
            .unwrap(),
        json!({"isSupported": false, "reason": "syntaxError"})
    );
    assert_eq!(
        e.call("x", "isRegexSupported", &json!({"regex": "^a.*b$"}))
            .unwrap(),
        json!({"isSupported": true})
    );
    let t = e
        .call(
            "x",
            "testMatchOutcome",
            &json!({"url": "https://a.com/ad.js", "type": "script"}),
        )
        .unwrap();
    assert_eq!(
        t,
        json!({"matchedRules": [{"ruleId": 1, "rulesetId": "_dynamic"}]})
    );
    assert!(
        e.call(
            "x",
            "testMatchOutcome",
            &json!({"url": "https://a.com/", "type": "nope"})
        )
        .is_err()
    );
    assert_eq!(
        e.call("x", "getMatchedRules", &Value::Null).unwrap(),
        json!({"rulesMatchedInfo": []})
    );
    e.evaluate(&RequestDetails::new("https://a.com/ad.js", S).tab(9));
    let m = e
        .call("x", "getMatchedRules", &json!({"tabId": 9}))
        .unwrap();
    assert_eq!(
        m["rulesMatchedInfo"][0]["rule"],
        json!({"ruleId": 1, "rulesetId": "_dynamic"})
    );
    assert_eq!(m["rulesMatchedInfo"][0]["tabId"], json!(9));
    assert!(m["rulesMatchedInfo"][0]["timeStamp"].as_f64().unwrap() > 1.0e12);
    assert_eq!(
        e.call("x", "getMatchedRules", &json!({"tabId": 8}))
            .unwrap(),
        json!({"rulesMatchedInfo": []})
    );
    assert!(e.call("x", "frobnicate", &Value::Null).is_err());
    assert!(
        e.call("nobody", "getEnabledRulesets", &Value::Null)
            .is_err()
    );
    assert_eq!(e.constants()["DYNAMIC_RULESET_ID"], json!("_dynamic"));
}

#[test]
fn matched_rules_need_feedback_permission() {
    let mut e = Engine::new();
    e.add_extension(ExtensionConfig::new("n", temp_dir("fb")))
        .unwrap();
    assert_eq!(
        e.call("n", "getMatchedRules", &Value::Null).unwrap_err(),
        "The extension must have the declarativeNetRequestFeedback permission to call getMatchedRules."
    );
}

#[test]
fn matched_rules_age_out_after_navigation() {
    let mut l = Limits::default();
    l.matched_rule_lifetime = std::time::Duration::from_millis(0);
    let mut e = Engine::with_limits(l);
    add_ext(
        &mut e,
        "a",
        json!([rule(1, json!({"urlFilter": "ad"}), block())]),
    );
    e.evaluate(&RequestDetails::new("https://a.com/ad", S).tab(2));
    e.evaluate(&RequestDetails::new("https://a.com/ad", S));
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(e.matched_rules("a", None, None).unwrap().len(), 1);
    e.on_tab_navigated(2);
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(e.matched_rules("a", None, None).unwrap().len(), 0);
}

#[test]
fn badge_counts() {
    let mut e = engine(json!([
        rule(1, json!({"urlFilter": "ad"}), block()),
        rule(2, json!({"urlFilter": "ok"}), allow())
    ]));
    for _ in 0..3 {
        e.evaluate(&RequestDetails::new("https://a.com/ad", S).tab(4));
    }
    e.evaluate(&RequestDetails::new("https://a.com/ok", S).tab(4));
    assert_eq!(e.action_counts("a").get(&4), Some(&3));
    assert_eq!(e.badge_text("a", 4), None);
    assert_eq!(
        e.call(
            "a",
            "setExtensionActionOptions",
            &json!({"tabUpdate": {"tabId": 4, "increment": 1}})
        )
        .unwrap_err(),
        "Cannot use tabUpdate unless displayActionCountAsBadgeText is enabled."
    );
    e.call(
        "a",
        "setExtensionActionOptions",
        &json!({"displayActionCountAsBadgeText": true}),
    )
    .unwrap();
    assert_eq!(e.badge_text("a", 4), Some("3".into()));
    e.call(
        "a",
        "setExtensionActionOptions",
        &json!({"tabUpdate": {"tabId": 4, "increment": 2}}),
    )
    .unwrap();
    assert_eq!(e.badge_text("a", 4), Some("5".into()));
    e.on_tab_navigated(4);
    assert_eq!(e.badge_text("a", 4), Some(String::new()));
}

#[test]
fn test_match_outcome_is_scoped_and_unrecorded() {
    let mut e = Engine::new();
    add_ext(
        &mut e,
        "a",
        json!([rule(1, json!({"urlFilter": "ad"}), block())]),
    );
    add_ext(
        &mut e,
        "b",
        json!([rule(7, json!({"urlFilter": "ad"}), block())]),
    );
    let m = e
        .test_match_outcome("a", &RequestDetails::new("https://a.com/ad", S), None)
        .unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].rule_id, 1);
    assert!(e.matched_rules("a", None, None).unwrap().is_empty());
}

#[test]
fn invalid_manifest_ruleset_ids() {
    let root = temp_dir("man");
    let mut c = ExtensionConfig::new("m", &root);
    c.rule_resources = vec![RuleResource {
        id: "_x".into(),
        enabled: true,
        path: "a.json".into(),
    }];
    assert_eq!(
        Engine::new().add_extension(c.clone()).unwrap_err(),
        "Invalid ruleset id: _x."
    );
    c.rule_resources = vec![RuleResource {
        id: "x".into(),
        enabled: true,
        path: "../a.json".into(),
    }];
    assert!(Engine::new().add_extension(c).is_err());
    let m = json!({"declarative_net_request": {"rule_resources": [{"id": "r", "enabled": true, "path": "r.json"}]}});
    assert_eq!(RuleResource::from_manifest(&m).len(), 1);
}

#[test]
fn many_rules_lookup_is_correct() {
    let mut rules = Vec::new();
    for i in 1..=5000i64 {
        rules.push(rule(
            i,
            json!({"urlFilter": format!("||host{i}.com^")}),
            block(),
        ));
    }
    rules.push(rule(
        9001,
        json!({"requestDomains": ["deep.example.org"]}),
        block(),
    ));
    rules.push(rule(
        9002,
        json!({"urlFilter": "/generic-ad-path/", "initiatorDomains": ["pub.com"]}),
        block(),
    ));
    let e = engine(Value::Array(rules));
    assert!(blocks(&e, "https://host4321.com/x"));
    assert!(blocks(&e, "https://cdn.host17.com/x"));
    assert!(!blocks(&e, "https://host5001.com/x"));
    assert!(blocks(&e, "https://a.deep.example.org/"));
    assert!(!blocks(&e, "https://example.org/"));
    assert_eq!(
        vi(&e, "https://x.com/generic-ad-path/1", S, "https://pub.com"),
        Verdict::Block
    );
    assert_eq!(
        vi(
            &e,
            "https://x.com/generic-ad-path/1",
            S,
            "https://other.com"
        ),
        Verdict::Allow
    );
}

#[test]
fn engine_is_shareable_across_threads() {
    fn check<T: Send + Sync>() {}
    check::<Engine>();
    let e = std::sync::Arc::new(engine(json!([rule(
        1,
        json!({"regexFilter": "ad[0-9]+"}),
        block()
    )])));
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let e = e.clone();
            std::thread::spawn(move || {
                e.evaluate(&RequestDetails::new(&format!("https://x.com/ad{i}"), S))
                    .verdict
            })
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap(), Verdict::Block);
    }
}
