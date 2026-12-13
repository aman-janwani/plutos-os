//! The name a remote client's request is labelled with.

use pikko_agent::asker::{MAX_NAME_CHARS, clean_name, current, scope};

#[test]
fn names_are_made_plain_and_short() {
    assert_eq!(clean_name("Pixel 8").as_deref(), Some("Pixel 8"));
    assert_eq!(clean_name("  Pixel\u{7} 8 ").as_deref(), Some("Pixel 8"));
    assert_eq!(clean_name("\u{202e}Evil").as_deref(), Some("Evil"));
    assert_eq!(clean_name("\n\t "), None);
    assert_eq!(clean_name(""), None);
    assert_eq!(
        clean_name(&"x".repeat(500)).unwrap().chars().count(),
        MAX_NAME_CHARS
    );
}

#[tokio::test]
async fn the_asker_lasts_only_as_long_as_the_request() {
    assert_eq!(current(), None);
    scope(Some("Pixel 8".into()), async {
        assert_eq!(current().as_deref(), Some("Pixel 8"));
        // Passed down through awaits and nested scopes.
        scope(None, async { assert_eq!(current(), None) }).await;
        assert_eq!(current().as_deref(), Some("Pixel 8"));
    })
    .await;
    assert_eq!(current(), None);
}
