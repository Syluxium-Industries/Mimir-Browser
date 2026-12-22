// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

use super::*;

struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        LIVE.fetch_add(n as isize - l.size() as isize, Ordering::Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn live_mib() -> f64 {
    LIVE.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0)
}

fn samples_dir() -> PathBuf {
    std::env::var_os("DNR_SAMPLES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../experiments/dnr-samples")
        })
}

fn rss_kib() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1).and_then(|n| n.parse().ok()))
        })
        .unwrap_or(0)
}

fn category(w: &str) -> String {
    let mut out = String::new();
    let mut skip_num = false;
    for part in w.split(' ') {
        if skip_num {
            out.push_str("N ");
            skip_num = false;
            continue;
        }
        if part == "id" || part == "index" {
            skip_num = true;
        }
        if part.starts_with("Ruleset") || part.ends_with(':') && out.is_empty() {
            continue;
        }
        out.push_str(part);
        out.push(' ');
    }
    let out = out.trim().to_string();
    if out.len() > 150 {
        out[..150].to_string()
    } else {
        out
    }
}

fn config_for(dir: &Path, id: &str, all: bool) -> Option<ExtensionConfig> {
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).ok()?).ok()?;
    let mut res = RuleResource::from_manifest(&manifest);
    if all {
        for r in &mut res {
            r.enabled = true;
        }
    }
    let mut c = ExtensionConfig::new(id, dir);
    c.rule_resources = res;
    c.feedback_permission = true;
    Some(c)
}

fn corpus() -> Vec<RequestDetails> {
    let pages = [
        "www.cnn.com",
        "www.nytimes.com",
        "www.bbc.co.uk",
        "www.reddit.com",
        "en.wikipedia.org",
        "www.amazon.com",
        "www.youtube.com",
        "news.ycombinator.com",
        "www.theguardian.com",
        "www.espn.com",
        "www.imdb.com",
        "stackoverflow.com",
        "github.com",
        "www.forbes.com",
        "www.dailymail.co.uk",
        "www.spiegel.de",
        "www.lemonde.fr",
        "www.repubblica.it",
        "www.wired.com",
        "www.theverge.com",
        "www.foxnews.com",
        "www.weather.com",
        "www.ebay.com",
        "www.walmart.com",
        "www.yahoo.com",
        "www.msn.com",
        "www.twitch.tv",
        "www.pinterest.com",
        "www.tumblr.com",
        "www.cnet.com",
        "www.huffpost.com",
        "www.washingtonpost.com",
        "www.usatoday.com",
        "www.bloomberg.com",
        "www.reuters.com",
        "www.nbcnews.com",
        "www.buzzfeed.com",
        "www.quora.com",
        "www.etsy.com",
        "www.target.com",
    ];
    let first_party = [
        "/",
        "/static/js/main.4f2a9c.js",
        "/assets/css/site.min.css",
        "/images/hero.jpg",
        "/api/v2/feed?page=2",
        "/fonts/inter-var.woff2",
        "/favicon.ico",
        "/article/2026/12/21/story.html",
        "/media/video/clip.mp4",
        "/ads/banner_728x90.gif",
        "/tracking/pixel.gif?uid=123",
        "/wp-content/uploads/2026/12/photo.png",
    ];
    let third_party = [
        (
            "https://www.googletagmanager.com/gtm.js?id=GTM-ABC123",
            ResourceType::Script,
        ),
        (
            "https://www.google-analytics.com/analytics.js",
            ResourceType::Script,
        ),
        (
            "https://www.google-analytics.com/g/collect?v=2&tid=G-XYZ&cid=1.2",
            ResourceType::Ping,
        ),
        (
            "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
            ResourceType::Script,
        ),
        (
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js?client=ca-pub-123",
            ResourceType::Script,
        ),
        (
            "https://tpc.googlesyndication.com/simgad/123456789",
            ResourceType::Image,
        ),
        (
            "https://connect.facebook.net/en_US/fbevents.js",
            ResourceType::Script,
        ),
        (
            "https://www.facebook.com/tr/?id=123&ev=PageView",
            ResourceType::Image,
        ),
        (
            "https://static.criteo.net/js/ld/publishertag.js",
            ResourceType::Script,
        ),
        (
            "https://c.amazon-adsystem.com/aax2/apstag.js",
            ResourceType::Script,
        ),
        (
            "https://cdn.taboola.com/libtrc/site/loader.js",
            ResourceType::Script,
        ),
        (
            "https://widgets.outbrain.com/outbrain.js",
            ResourceType::Script,
        ),
        (
            "https://sb.scorecardresearch.com/beacon.js",
            ResourceType::Script,
        ),
        ("https://bat.bing.com/bat.js", ResourceType::Script),
        (
            "https://script.hotjar.com/modules.abc123.js",
            ResourceType::Script,
        ),
        (
            "https://cdn.segment.com/analytics.js/v1/key/analytics.min.js",
            ResourceType::Script,
        ),
        (
            "https://js-agent.newrelic.com/nr-1234.min.js",
            ResourceType::Script,
        ),
        (
            "https://imasdk.googleapis.com/js/sdkloader/ima3.js",
            ResourceType::Script,
        ),
        (
            "https://ajax.googleapis.com/ajax/libs/jquery/3.7.1/jquery.min.js",
            ResourceType::Script,
        ),
        (
            "https://cdnjs.cloudflare.com/ajax/libs/react/18.3.1/umd/react.production.min.js",
            ResourceType::Script,
        ),
        (
            "https://fonts.googleapis.com/css2?family=Inter:wght@400;700&display=swap",
            ResourceType::Stylesheet,
        ),
        (
            "https://fonts.gstatic.com/s/inter/v13/UcCO3FwrK3iLTeHuS_fvQtMwCp50KnMw2boKoduKmMEVuLyfAZ9hiA.woff2",
            ResourceType::Font,
        ),
        (
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg",
            ResourceType::Image,
        ),
        (
            "https://upload.wikimedia.org/wikipedia/commons/a/a9/Example.jpg",
            ResourceType::Image,
        ),
        (
            "https://cdn.jsdelivr.net/npm/bootstrap@5.3.3/dist/css/bootstrap.min.css",
            ResourceType::Stylesheet,
        ),
        (
            "https://unpkg.com/htmx.org@1.9.12/dist/htmx.min.js",
            ResourceType::Script,
        ),
        (
            "https://player.vimeo.com/video/123456",
            ResourceType::SubFrame,
        ),
        (
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
            ResourceType::SubFrame,
        ),
        (
            "https://ads.pubmatic.com/AdServer/js/pwt/123/456/pwt.js",
            ResourceType::Script,
        ),
        (
            "https://ib.adnxs.com/ut/v3/prebid",
            ResourceType::Xmlhttprequest,
        ),
        (
            "https://rtb.openx.net/openrtbb/prebidjs",
            ResourceType::Xmlhttprequest,
        ),
        ("https://s.yimg.com/aaq/c/abc.min.js", ResourceType::Script),
        (
            "https://cdn.cookielaw.org/scripttemplates/otSDKStub.js",
            ResourceType::Script,
        ),
        (
            "https://www.redditstatic.com/ads/pixel.js",
            ResourceType::Script,
        ),
        (
            "https://api.example-shop.com/v1/cart?utm_source=newsletter&utm_medium=email&id=5",
            ResourceType::Xmlhttprequest,
        ),
    ];
    let mut out = Vec::new();
    for (pi, p) in pages.iter().enumerate() {
        let origin = format!("https://{p}");
        out.push(RequestDetails::new(
            &format!("{origin}/?utm_source=twitter&fbclid=IwAR0abc"),
            ResourceType::MainFrame,
        ));
        for (i, path) in first_party.iter().enumerate() {
            let rt = match i % 6 {
                0 => ResourceType::Xmlhttprequest,
                1 => ResourceType::Script,
                2 => ResourceType::Stylesheet,
                3 => ResourceType::Image,
                4 => ResourceType::Font,
                _ => ResourceType::Other,
            };
            out.push(
                RequestDetails::new(&format!("{origin}{path}"), rt)
                    .initiator(&origin)
                    .tab(pi as i64),
            );
        }
        for (u, rt) in third_party.iter() {
            out.push(
                RequestDetails::new(u, *rt)
                    .initiator(&origin)
                    .tab(pi as i64),
            );
        }
        for k in 0..30 {
            let host = format!("cdn{}.{}", k % 7, p.trim_start_matches("www."));
            out.push(
                RequestDetails::new(
                    &format!("https://{host}/res/{k}/item-{pi}.webp?w=640&h=480"),
                    ResourceType::Image,
                )
                .initiator(&origin)
                .tab(pi as i64),
            );
        }
    }
    out
}

fn report(engine: &Engine, ids: &[&str], reports: &[(String, LoadReport)]) {
    for (id, rep) in reports {
        let st = engine.stats(id).unwrap();
        let mut cats: BTreeMap<String, usize> = BTreeMap::new();
        for w in &rep.warnings {
            *cats.entry(category(w)).or_insert(0) += 1;
        }
        println!(
            "[{id}] rulesets enabled: {}  rules loaded: {}  regex: {}  rejected/warnings: {}  load: {:.1} ms",
            rep.enabled_rulesets.len(),
            rep.rules_loaded,
            rep.regex_rules,
            rep.warnings.len(),
            rep.load_time.as_secs_f64() * 1000.0
        );
        println!(
            "      index: token {}  requestDomain {}  initiatorDomain {}  literal {}  unindexed {}  index heap {:.1} MiB",
            st.indexed_by_token,
            st.indexed_by_request_domain,
            st.indexed_by_initiator_domain,
            st.indexed_by_literal,
            st.unindexed,
            st.index_heap_bytes as f64 / 1048576.0
        );
        for (c, n) in cats.iter().take(12) {
            println!("      {n:>6} x {c}");
        }
    }
    let _ = ids;
}

fn time_corpus(
    engine: &Engine,
    reqs: &[RequestDetails],
    rounds: usize,
) -> (f64, BTreeMap<&'static str, usize>) {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for r in reqs {
        let k = match engine.evaluate(r).verdict {
            Verdict::Allow => "allow",
            Verdict::Block => "block",
            Verdict::Redirect(_) => "redirect",
            Verdict::Upgrade(_) => "upgrade",
        };
        *counts.entry(k).or_insert(0) += 1;
    }
    let start = Instant::now();
    for _ in 0..rounds {
        for r in reqs {
            std::hint::black_box(engine.evaluate(r));
        }
    }
    let per = start.elapsed().as_secs_f64() * 1e6 / (rounds * reqs.len()) as f64;
    (per, counts)
}

#[test]
#[ignore]
fn real_rulesets() {
    let dir = samples_dir();
    if !dir.join("ubol/manifest.json").exists() {
        println!("samples not found at {}", dir.display());
        return;
    }
    let reqs = corpus();
    println!("corpus: {} requests", reqs.len());

    let rss0 = rss_kib();
    let heap0 = live_mib();
    let mut def = Engine::new();
    let rep = def
        .add_extension(config_for(&dir.join("ubol"), "ubol", false).unwrap())
        .unwrap();
    let rss1 = rss_kib();
    println!("\n== uBlock Origin Lite, default rulesets, default limits ==");
    report(&def, &["ubol"], &[("ubol".to_string(), rep)]);
    println!(
        "      RSS growth: {:.1} MiB  live heap: {:.1} MiB",
        (rss1.saturating_sub(rss0)) as f64 / 1024.0,
        live_mib() - heap0
    );
    let (per, counts) = time_corpus(&def, &reqs, 5);
    println!("      evaluate: {per:.2} us/request  verdicts: {counts:?}");

    let check = |e: &Engine, url: &str, rt: ResourceType, init: Option<&str>| -> Verdict {
        let mut d = RequestDetails::new(url, rt);
        d.initiator = init.map(|s| s.to_string());
        e.evaluate(&d).verdict
    };
    let ad = check(
        &def,
        "https://securepubads.g.doubleclick.net/pagead/ads?gdfp_req=1&iu=/123/x",
        ResourceType::Xmlhttprequest,
        Some("https://www.cnn.com"),
    );
    println!("      ad request -> {ad:?}");
    assert_ne!(ad, Verdict::Allow);
    let crit = check(
        &def,
        "https://static.criteo.net/js/ld/publishertag.js",
        ResourceType::Script,
        Some("https://www.cnn.com"),
    );
    println!("      criteo publishertag.js -> {crit:?}");
    assert_eq!(crit, Verdict::Block);
    let ga = check(
        &def,
        "https://www.google-analytics.com/analytics.js",
        ResourceType::Script,
        Some("https://www.example.com"),
    );
    println!("      analytics.js -> {ga:?}");
    assert_eq!(
        ga,
        Verdict::Redirect(
            "chrome-extension://ubol/web_accessible_resources/google-analytics_analytics.js".into()
        )
    );
    let ima = check(
        &def,
        "https://imasdk.googleapis.com/js/sdkloader/ima3.js",
        ResourceType::Script,
        Some("https://www.cbc.ca"),
    );
    println!("      ima3.js from cbc.ca -> {ima:?}");
    assert_eq!(
        ima,
        Verdict::Redirect("chrome-extension://ubol/web_accessible_resources/google-ima.js".into())
    );
    let page = check(
        &def,
        "https://en.wikipedia.org/wiki/Rust_(programming_language)",
        ResourceType::MainFrame,
        None,
    );
    let img = check(
        &def,
        "https://upload.wikimedia.org/wikipedia/commons/a/a9/Example.jpg",
        ResourceType::Image,
        Some("https://en.wikipedia.org"),
    );
    println!("      wikipedia page -> {page:?}, image -> {img:?}");
    assert_eq!(page, Verdict::Allow);
    assert_eq!(img, Verdict::Allow);
    let rp = check(
        &def,
        "https://www.reddit.com/r/rust/?utm_content=t3_abc&sort=new",
        ResourceType::MainFrame,
        None,
    );
    println!("      reddit utm_content -> {rp:?}");
    assert_eq!(
        rp,
        Verdict::Redirect("https://www.reddit.com/r/rust/?sort=new".into())
    );

    let mut all = Engine::with_limits(Limits::unlimited());
    let mut reports = Vec::new();
    let rss2 = rss_kib();
    let mut mem = Vec::new();
    for (folder, id) in [
        ("ubol", "ubol"),
        ("adguard", "adguard"),
        ("ghostery", "ghostery"),
        ("privacybadger", "privacybadger"),
        ("duckduckgo", "duckduckgo"),
    ] {
        let Some(c) = config_for(&dir.join(folder), id, true) else {
            continue;
        };
        let before = rss_kib();
        let h = live_mib();
        let rep = all.add_extension(c).unwrap();
        mem.push((id, rss_kib().saturating_sub(before), live_mib() - h));
        reports.push((id.to_string(), rep));
    }
    let rss3 = rss_kib();
    println!("\n== All five extensions, every ruleset enabled, no limits ==");
    report(&all, &[], &reports);
    for (id, kib, heap) in &mem {
        println!(
            "      {id}: RSS growth {:.1} MiB, live heap {:.1} MiB",
            *kib as f64 / 1024.0,
            heap
        );
    }
    println!(
        "      RSS growth total: {:.1} MiB",
        (rss3.saturating_sub(rss2)) as f64 / 1024.0
    );
    let (per, counts) = time_corpus(&all, &reqs, 3);
    println!("      evaluate (5 extensions): {per:.2} us/request  verdicts: {counts:?}");

    let up = check(
        &all,
        "http://en.wikipedia.org/wiki/Main_Page",
        ResourceType::MainFrame,
        None,
    );
    println!("      http wikipedia -> {up:?}");
    assert_eq!(
        up,
        Verdict::Upgrade("https://en.wikipedia.org/wiki/Main_Page".into())
    );
    let gr = check(
        &all,
        "https://www.google.com/url?sa=t&q=https://example.org/page&usg=x",
        ResourceType::MainFrame,
        None,
    );
    println!("      google /url unwrap -> {gr:?}");
    assert_eq!(gr, Verdict::Redirect("https://example.org/page".into()));
    let mut adguard_only = Engine::with_limits(Limits::unlimited());
    adguard_only
        .add_extension(config_for(&dir.join("adguard"), "adguard", true).unwrap())
        .unwrap();
    let ag = check(
        &adguard_only,
        "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
        ResourceType::Script,
        Some("https://www.cnn.com"),
    );
    println!("      adguard gpt.js -> {ag:?}");
    assert_eq!(ag, Verdict::Block);
    let (per, counts) = time_corpus(&adguard_only, &reqs, 3);
    println!("      evaluate (adguard, all rulesets): {per:.2} us/request  verdicts: {counts:?}");
}
