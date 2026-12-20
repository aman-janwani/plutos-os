//! EasyPrivacy, the tracker list Plutos Browser ships (ADR-0037), turned from
//! Adblock Plus's filter syntax into WebKit's content-blocker JSON
//! (`pikko_browser_core::easylist`). The live check, on WebKit with the real
//! pinned list, is desktop/docker/cc-tests/t_browser_easyprivacy.sh.

use pikko_browser_core::easylist::{ALL_BUT_PAGES, convert};
use pikko_browser_core::filters::validate_filter;
use serde_json::{Value, json};

/// What WebKit would do with `url` (a load of `kind`, `third` party or not,
/// from a page on `site`): the action of the last rule that matches, as
/// WebKit applies them in order (`ignore-previous-rules` undoes the blocks
/// before it). Only the conditions the converter writes are read.
fn verdict(rules: &[Value], url: &str, kind: &str, third: bool, site: &str) -> &'static str {
    let mut blocked = false;
    for r in rules {
        let t = &r["trigger"];
        let filter = t["url-filter"].as_str().unwrap();
        let case = if t["url-filter-is-case-sensitive"] == true {
            ""
        } else {
            "(?i)"
        };
        let re = regex::Regex::new(&format!("{case}{filter}"))
            .unwrap_or_else(|e| panic!("{filter}: {e}"));
        if !re.is_match(url) {
            continue;
        }
        if let Some(types) = t["resource-type"].as_array()
            && !types.iter().any(|x| x == kind)
        {
            continue;
        }
        if let Some(load) = t["load-type"].as_array() {
            let want = if third { "third-party" } else { "first-party" };
            if !load.iter().any(|x| x == want) {
                continue;
            }
        }
        let on = |list: &Value| {
            list.as_array().unwrap().iter().any(|d| {
                let d = d.as_str().unwrap();
                match d.strip_prefix('*') {
                    Some(base) => site == base || site.ends_with(&format!(".{base}")),
                    None => site == d,
                }
            })
        };
        if !t["if-domain"].is_null() && !on(&t["if-domain"]) {
            continue;
        }
        if !t["unless-domain"].is_null() && on(&t["unless-domain"]) {
            continue;
        }
        match r["action"]["type"].as_str().unwrap() {
            "block" => blocked = true,
            "ignore-previous-rules" => blocked = false,
            other => panic!("the converter wrote a {other} rule"),
        }
    }
    if blocked { "block" } else { "load" }
}

/// A few real lines of EasyPrivacy, as its file has them.
const SAMPLE: &str = "[Adblock Plus 1.1]
! Version: 202612191551
! Title: EasyPrivacy
! Licence: https://easylist.to/pages/licence.html

||scorecardresearch.com^$third-party
||google-analytics.com^$script,third-party,xmlhttprequest
/pixel.gif?ref=
-analytics/track.
||stats.example^$image,domain=news.example|blog.example
@@||stats.example^$image,domain=blog.example
@@||cdn.example/consent.js$script,~third-party
||beacon.example^$~image,~script
news.example##.tracker-banner
news.example#@#.ad
||redirect.example^$script,redirect=noop.js
||csp.example^$csp=script-src 'none'
/^https?:\\/\\/[a-z]+\\.track\\.example\\//$script
||mixed.example^$domain=a.example|~b.a.example
||wild.example^$domain=shop.*
||பக்கம்.example^
||method.example^$method=post
";

#[test]
fn easyprivacy_lines_become_webkit_rules() {
    let out = convert(SAMPLE);
    let rules = &out.rules;
    // Comments and the header are not rules; cosmetic rules, redirects, CSP,
    // regular expressions, mixed or wildcard domains, non-ASCII and methods
    // are left out, and counted.
    assert_eq!(out.skipped, 9, "{rules:#?}");
    assert_eq!(rules.len(), 8);

    let host = "^[^:]+://+([^:/]+\\.)?";
    let sep = "[^a-zA-Z0-9_.%-]";
    assert_eq!(
        rules[0],
        json!({"trigger": {"url-filter": format!("{host}scorecardresearch\\.com{sep}"),
                           "load-type": ["third-party"],
                           "resource-type": ALL_BUT_PAGES},
               "action": {"type": "block"}})
    );
    assert_eq!(
        rules[1]["trigger"]["resource-type"],
        json!(["script", "fetch"])
    );
    assert_eq!(rules[2]["trigger"]["url-filter"], "/pixel\\.gif\\?ref=");
    assert_eq!(rules[3]["trigger"]["url-filter"], "-analytics/track\\.");
    assert_eq!(
        rules[4]["trigger"]["if-domain"],
        json!(["*news.example", "*blog.example"])
    );
    assert_eq!(
        rules[5]["trigger"]["resource-type"],
        json!([
            "style-sheet",
            "font",
            "raw",
            "svg-document",
            "media",
            "ping",
            "fetch",
            "websocket",
            "other"
        ])
    );
    // The exceptions come last, so each undoes the blocks before it.
    assert_eq!(rules[6]["action"]["type"], "ignore-previous-rules");
    assert_eq!(rules[6]["trigger"]["if-domain"], json!(["*blog.example"]));
    assert_eq!(rules[7]["action"]["type"], "ignore-previous-rules");
    assert_eq!(rules[7]["trigger"]["load-type"], json!(["first-party"]));
    for r in &rules[..6] {
        assert_eq!(r["action"]["type"], "block");
    }

    // The whole list passes the browser's own check, as the build requires.
    assert_eq!(validate_filter(&out.to_json()), Ok(8));
}

#[test]
fn known_trackers_are_blocked_and_ordinary_pages_load() {
    let rules = convert(SAMPLE).rules;
    let v = |url, kind, third, site| verdict(&rules, url, kind, third, site);
    // Known trackers, from any site.
    assert_eq!(
        v(
            "http://b.scorecardresearch.com/p?c1=2",
            "image",
            true,
            "news.example"
        ),
        "block"
    );
    assert_eq!(
        v(
            "https://www.google-analytics.com/analytics.js",
            "script",
            true,
            "news.example"
        ),
        "block"
    );
    assert_eq!(
        v(
            "https://www.google-analytics.com/g/collect?v=2",
            "fetch",
            true,
            "news.example"
        ),
        "block"
    );
    assert_eq!(
        v(
            "https://news.example/img/pixel.gif?ref=home",
            "image",
            false,
            "news.example"
        ),
        "block"
    );
    // A page itself is never blocked: the rules name every load but pages.
    assert_eq!(
        v(
            "https://www.scorecardresearch.com/",
            "document",
            false,
            "www.scorecardresearch.com"
        ),
        "load"
    );
    // Ordinary loads go through.
    assert_eq!(
        v("https://news.example/", "document", false, "news.example"),
        "load"
    );
    assert_eq!(
        v(
            "https://news.example/img/cat.gif",
            "image",
            false,
            "news.example"
        ),
        "load"
    );
    assert_eq!(
        v(
            "https://fonts.example/inter.woff2",
            "font",
            true,
            "news.example"
        ),
        "load"
    );
    // google-analytics.com's rule names scripts and fetches: not its images.
    assert_eq!(
        v(
            "https://www.google-analytics.com/logo.png",
            "image",
            true,
            "news.example"
        ),
        "load"
    );
    // The separator: a longer name is another site.
    assert_eq!(
        v(
            "https://scorecardresearch.company/a.png",
            "image",
            true,
            "news.example"
        ),
        "load"
    );
    // First party: the scorecard rule is for third parties only.
    assert_eq!(
        v(
            "https://www.scorecardresearch.com/beacon.js",
            "script",
            false,
            "www.scorecardresearch.com"
        ),
        "load"
    );
    // Domains: blocked on news, allowed again on blog by the exception.
    assert_eq!(
        v(
            "https://stats.example/s.gif",
            "image",
            true,
            "www.news.example"
        ),
        "block"
    );
    assert_eq!(
        v("https://stats.example/s.gif", "image", true, "blog.example"),
        "load"
    );
    assert_eq!(
        v(
            "https://stats.example/s.gif",
            "image",
            true,
            "other.example"
        ),
        "load"
    );
    // Negated types: images and scripts of beacon.example load, its pings don't.
    assert_eq!(
        v(
            "https://beacon.example/b.png",
            "image",
            true,
            "news.example"
        ),
        "load"
    );
    assert_eq!(
        v("https://beacon.example/b", "ping", true, "news.example"),
        "block"
    );
}

#[test]
fn a_rule_that_would_block_everything_is_left_out() {
    // A rule with no address and no site would block every load of its kind.
    let out = convert("$third-party\n*$image\n|\n||\n");
    assert!(out.rules.is_empty(), "{:#?}", out.rules);
    assert_eq!(out.skipped, 4);
    // With a site, an empty address means "everything on that site".
    let out = convert("$third-party,domain=news.example\n");
    assert_eq!(out.rules[0]["trigger"]["url-filter"], ".*");
    assert_eq!(
        out.rules[0]["trigger"]["if-domain"],
        json!(["*news.example"])
    );
}

#[test]
fn a_separator_at_the_end_of_a_path_matches_the_end_of_the_address() {
    let rules = convert("/fingerprint.js^\n||stats.example/collect^$image\n").rules;
    let sep = "[^a-zA-Z0-9_.%-]";
    assert_eq!(
        rules[0]["trigger"]["url-filter"],
        format!("/fingerprint\\.js({sep}.*)?$")
    );
    let v = |url, kind| verdict(&rules, url, kind, true, "news.example");
    for url in [
        "https://cdn.example/fingerprint.js",
        "https://cdn.example/fingerprint.js?v=3",
        "https://cdn.example/fingerprint.js/x",
    ] {
        assert_eq!(v(url, "script"), "block", "{url}");
    }
    assert_eq!(v("https://cdn.example/fingerprint.jsx", "script"), "load");
    assert_eq!(
        v("https://cdn.example/fingerprint.js.map", "script"),
        "load"
    );
    assert_eq!(v("https://stats.example/collect", "image"), "block");
    assert_eq!(v("https://stats.example/collector.gif", "image"), "load");
}

#[test]
fn anchors_and_case() {
    let out = convert("|https://track.example/a|\n/Pixel.GIF$match-case\n");
    assert_eq!(
        out.rules[0]["trigger"]["url-filter"],
        "^https://track\\.example/a$"
    );
    assert_eq!(out.rules[1]["trigger"]["url-filter"], "/Pixel\\.GIF");
    assert_eq!(
        out.rules[1]["trigger"]["url-filter-is-case-sensitive"],
        true
    );
    // Every rule stays in the small regular-expression language WebKit reads:
    // no alternation, no counted repeats, no escapes of letters.
    for r in convert(SAMPLE).rules.iter().chain(&out.rules) {
        let f = r["trigger"]["url-filter"].as_str().unwrap();
        assert!(
            !f.contains('{') && !f.contains("\\d") && !f.contains("\\w"),
            "{f}"
        );
        let unescaped_bar = f
            .match_indices('|')
            .any(|(i, _)| i == 0 || &f[i - 1..i] != "\\");
        assert!(!unescaped_bar, "{f}");
    }
}
