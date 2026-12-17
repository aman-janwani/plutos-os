//! The tracker list's checks (Task 45e): a list is WebKit's content-blocker
//! JSON, and one bad rule refuses the whole list.

use pikko_browser_core::filters::{FilterError, MAX_RULES, filter_id, validate_filter};

const BLOCK: &str = r#"{"trigger":{"url-filter":"^https?://([^/]+\\.)?tracker\\.example[:/]"},"action":{"type":"block"}}"#;

fn list(rules: &[&str]) -> String {
    format!("[{}]", rules.join(","))
}

fn refused(json: &str) -> FilterError {
    match validate_filter(json) {
        Ok(n) => panic!("accepted ({n} rules): {json}"),
        Err(e) => e,
    }
}

#[test]
fn filter_json_is_validated() {
    // Good lists give their rule count.
    assert_eq!(validate_filter(&list(&[BLOCK])), Ok(1));
    let full = list(&[
        BLOCK,
        r#"{"trigger":{"url-filter":"^https?://ads\\.example/","url-filter-is-case-sensitive":true,"load-type":["third-party"],"resource-type":["script","image","ping","fetch"],"unless-domain":["*shop.example"]},"action":{"type":"block-cookies"}}"#,
        r#"{"trigger":{"url-filter":".*","if-domain":["news.example"],"load-context":["child-frame"]},"action":{"type":"css-display-none","selector":".tracker-banner"}}"#,
        r#"{"trigger":{"url-filter":"^https?://ok\\.example/","if-top-url":["https://a.example/"]},"action":{"type":"ignore-previous-rules"}}"#,
        r#"{"trigger":{"url-filter":"^http://"},"action":{"type":"make-https"}}"#,
    ]);
    assert_eq!(validate_filter(&full), Ok(5));

    // The test list shipped beside the browser passes.
    let test_list = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../browser/data/filters/test-trackers.json"
    ))
    .expect("the test list");
    assert!(validate_filter(&test_list).is_ok_and(|n| n > 0));

    // Not the shape: every one of these is refused.
    assert_eq!(refused("not json"), FilterError::NotJson);
    assert_eq!(refused(r#"{"rules":[]}"#), FilterError::NotAList);
    assert_eq!(refused("[]"), FilterError::Empty);
    for bad in [
        r#""block""#,
        r#"{"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x"}}"#,
        r#"{"trigger":{},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":""},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":7},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"tracker\\.example","colour":"red"},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x"},"action":{"type":"block"},"note":"extra"}"#,
        r#"{"trigger":{"url-filter":"x"},"action":{"type":"explode"}}"#,
        // A tracker list only blocks: it never rewrites a request.
        r#"{"trigger":{"url-filter":"x"},"action":{"type":"redirect","redirect":{"url":"https://evil.example/"}}}"#,
        r#"{"trigger":{"url-filter":"x"},"action":{"type":"modify-headers","request-headers":[]}}"#,
        r#"{"trigger":{"url-filter":"x"},"action":{"type":"notify","notification":"hi"}}"#,
        r#"{"trigger":{"url-filter":"x"},"action":{"type":"css-display-none"}}"#,
        r#"{"trigger":{"url-filter":"x"},"action":{"type":"block","selector":".a"}}"#,
        r#"{"trigger":{"url-filter":"x","if-domain":["a.example"],"unless-domain":["b.example"]},"action":{"type":"block"}}"#,
        // WebKit takes only one of the domain and top-url conditions.
        r#"{"trigger":{"url-filter":"x","if-domain":["a.example"],"if-top-url":["https://b.example/"]},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x","unless-domain":["a.example"],"unless-top-url":["https://b.example/"]},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x","if-domain":["a.example"],"unless-top-url":["https://b.example/"]},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x","if-domain":[]},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x","if-domain":"a.example"},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x","resource-type":["everything"]},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x","load-type":["second-party"]},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"x","url-filter-is-case-sensitive":"yes"},"action":{"type":"block"}}"#,
        // WebKit reads only ASCII patterns and domains.
        "{\"trigger\":{\"url-filter\":\"tr\u{e4}cker\"},\"action\":{\"type\":\"block\"}}",
        "{\"trigger\":{\"url-filter\":\"x\",\"if-domain\":[\"\u{0b9a}.example\"]},\"action\":{\"type\":\"block\"}}",
    ] {
        match refused(&list(&[bad])) {
            FilterError::Rule { index: 0, .. } => {}
            other => panic!("{bad}: refused for the wrong reason: {other:?}"),
        }
    }

    // Too many rules, and too big a file, are refused before anything else.
    let many = list(&vec![
        r#"{"trigger":{"url-filter":"a"},"action":{"type":"block"}}"#;
        MAX_RULES + 1
    ]);
    assert_eq!(refused(&many), FilterError::TooMany(MAX_RULES + 1));
    let big = format!("[{}]", " ".repeat(pikko_browser_core::MAX_FILTER_BYTES));
    assert_eq!(refused(&big), FilterError::TooBig);

    // The refusal is said in plain words, naming the rule (counted from 1).
    let e = refused(&list(&[
        BLOCK,
        r#"{"trigger":{"url-filter":"x"},"action":{"type":"explode"}}"#,
    ]));
    assert!(e.to_string().starts_with("Rule 2 "), "{e}");
}

#[test]
fn bad_filter_is_refused_not_half_applied() {
    // Rules 1, 2 and 4 are good; rule 3 is not. The whole list is refused
    // (no count, so nothing is compiled), and the error names rule 3.
    let mixed = list(&[
        BLOCK,
        r#"{"trigger":{"url-filter":"^https?://b\\.example/"},"action":{"type":"block"}}"#,
        r#"{"trigger":{"url-filter":"^https?://c\\.example/"},"action":{"type":"redirect","redirect":{"url":"https://c.example/"}}}"#,
        r#"{"trigger":{"url-filter":"^https?://d\\.example/"},"action":{"type":"block"}}"#,
    ]);
    match validate_filter(&mixed) {
        Err(FilterError::Rule { index: 2, .. }) => {}
        other => panic!("a list with one bad rule must be refused whole, got {other:?}"),
    }

    // A list's id follows its bytes: a changed list is compiled again under
    // a new id, never mixed with the old one; the same list keeps its id.
    let good = list(&[BLOCK]);
    assert_eq!(filter_id(&good), filter_id(&good));
    assert_ne!(filter_id(&good), filter_id(&mixed));
    let id = filter_id(&good);
    assert!(id.starts_with("trackers-"), "{id}");
    assert!(
        id.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "{id}"
    );
}
