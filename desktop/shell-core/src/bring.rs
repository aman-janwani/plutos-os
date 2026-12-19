//! Bring things over (first-run): the importer's replies made into what the
//! page shows. The importer (`pikko-import call`, os/import) answers in JSON;
//! everything from it is outside text, made plain and short here, and its
//! tokens are passed on only if they look like its own (12 hex digits).

use chrono::DateTime;
use pikko_bridge::{BringState, BringView, BundleChoice};
use serde_json::Value;

use crate::menubar::plain_text;

/// At most this many bundles are listed.
pub const MAX_BUNDLES: usize = 8;

pub const NONE_FOUND: &str =
    "No bundle was found. Plug in the drive you saved it to, then look again.";
pub const LOOK_FAILED: &str = "Plutos couldn't look on your drives. Try again.";
pub const GONE: &str = "That bundle isn't there any more. Look again.";
pub const NOT_STARTED: &str = "The copy didn't start. Try again.";
pub const STOPPED: &str = "The copy stopped before the end. Look again and bring it over to carry on: nothing is copied twice.";
pub const DONE: &str = "Your files are in your home folder. Anything with the same name as a file you already had got \"(from Windows)\" added.";

fn token_ok(t: &str) -> bool {
    t.len() == 12
        && t.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// "3 Feb 2027", from seconds since 1970 (UTC; a day is enough here).
pub fn made_date(unix: u64) -> String {
    i64::try_from(unix)
        .ok()
        .and_then(|s| DateTime::from_timestamp(s, 0))
        .map(|d| d.format("%-d %b %Y").to_string())
        .unwrap_or_default()
}

fn u32_of(v: &Value) -> u32 {
    v.as_u64()
        .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// The view after a `Find` or `FindAsking` reply. `None`: the reply wasn't
/// one (the page then says [`LOOK_FAILED`]).
pub fn found(reply: &Value) -> Option<BringView> {
    let f = reply.get("Found")?;
    let bundles: Vec<BundleChoice> = f
        .get("bundles")?
        .as_array()?
        .iter()
        .filter_map(|b| {
            let token = b.get("token")?.as_str()?;
            if !token_ok(token) {
                return None;
            }
            Some(BundleChoice {
                token: token.to_owned(),
                drive: plain_text(b.get("label").and_then(Value::as_str).unwrap_or(""), 40),
                windows_user: plain_text(
                    b.get("windows_user").and_then(Value::as_str).unwrap_or(""),
                    40,
                ),
                made: made_date(b.get("created_unix").and_then(Value::as_u64).unwrap_or(0)),
            })
        })
        .take(MAX_BUNDLES)
        .collect();
    let words = bundles.is_empty().then(|| NONE_FOUND.to_owned());
    Some(BringView {
        state: BringState::Found,
        bundles,
        locked: f.get("locked").map_or(0, u32_of),
        words,
        ..BringView::default()
    })
}

/// What a `Run` reply means: started (or one already running), or the words.
pub fn started(reply: &Value) -> Result<(), &'static str> {
    match reply.as_str() {
        Some("Started" | "Busy") => Ok(()),
        Some("NotFound") => Err(GONE),
        _ => Err(NOT_STARTED),
    }
}

/// The view after a `Status` reply, while copying. `prev` keeps the bundles
/// (for looking again) and is returned as it was if the reply wasn't one.
pub fn status(reply: &Value, prev: &BringView) -> BringView {
    let Some(s) = reply.get("Status") else {
        return prev.clone();
    };
    let state = match s.get("state").and_then(Value::as_str) {
        Some("done") => BringState::Done,
        Some("failed" | "interrupted") => BringState::Stopped,
        // "idle" just after the start: the copy hasn't written its first note.
        _ => BringState::Copying,
    };
    let words = match state {
        BringState::Done => Some(DONE.to_owned()),
        BringState::Stopped => Some(STOPPED.to_owned()),
        _ => None,
    };
    BringView {
        state,
        bundles: prev.bundles.clone(),
        locked: prev.locked,
        done_files: s.get("done_files").map_or(0, u32_of),
        total_files: s.get("total_files").map_or(0, u32_of),
        renamed: s.get("renamed").map_or(0, u32_of),
        left_out: s
            .get("skipped")
            .and_then(Value::as_array)
            .map_or(0, |a| u32::try_from(a.len()).unwrap_or(u32::MAX)),
        words,
    }
}

/// The copy is over (no more looking at its progress).
pub fn finished(v: &BringView) -> bool {
    matches!(v.state, BringState::Done | BringState::Stopped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn found_bundles_are_plain_and_only_with_the_importers_tokens() {
        let r = json!({"Found": {"locked": 1, "bundles": [
            {"token": "0123456789ab", "label": "USB\u{202e}gpj.exe", "windows_user": "Asha", "created_unix": 1_801_008_000u64},
            {"token": "../../etc", "label": "x", "windows_user": "y", "created_unix": 0},
        ]}});
        let v = found(&r).unwrap();
        assert_eq!(v.state, BringState::Found);
        assert_eq!(v.locked, 1);
        assert_eq!(v.bundles.len(), 1);
        assert_eq!(v.bundles[0].drive, "USBgpj.exe");
        assert_eq!(v.bundles[0].windows_user, "Asha");
        assert_eq!(v.bundles[0].made, "27 Jan 2027");
        assert_eq!(v.words, None);
    }

    #[test]
    fn nothing_found_says_what_to_do() {
        let v = found(&json!({"Found": {"locked": 0, "bundles": []}})).unwrap();
        assert!(v.bundles.is_empty());
        assert_eq!(v.words.as_deref(), Some(NONE_FOUND));
        assert!(found(&json!("NotFound")).is_none());
        assert!(found(&json!({"Failed": {"message": "x"}})).is_none());
    }

    #[test]
    fn run_replies() {
        assert_eq!(started(&json!("Started")), Ok(()));
        assert_eq!(started(&json!("Busy")), Ok(()));
        assert_eq!(started(&json!("NotFound")), Err(GONE));
        assert_eq!(
            started(&json!({"Failed": {"message": "could not start"}})),
            Err(NOT_STARTED)
        );
    }

    #[test]
    fn status_follows_the_copy() {
        let prev = found(&json!({"Found": {"locked": 0, "bundles": [
            {"token": "0123456789ab", "label": "USB", "windows_user": "Asha", "created_unix": 0}
        ]}}))
        .unwrap();
        let running = status(
            &json!({"Status": {"state": "running", "total_files": 10, "done_files": 4, "renamed": 1, "skipped": []}}),
            &prev,
        );
        assert_eq!(running.state, BringState::Copying);
        assert_eq!(
            (running.done_files, running.total_files, running.renamed),
            (4, 10, 1)
        );
        assert!(!finished(&running));
        assert_eq!(running.bundles, prev.bundles);

        let done = status(
            &json!({"Status": {"state": "done", "total_files": 10, "done_files": 9, "renamed": 1,
                "skipped": [{"what": "a.jpg", "reason": "damaged"}]}}),
            &running,
        );
        assert_eq!(done.state, BringState::Done);
        assert_eq!(done.left_out, 1);
        assert_eq!(done.words.as_deref(), Some(DONE));
        assert!(finished(&done));

        let cut = status(&json!({"Status": {"state": "interrupted"}}), &running);
        assert_eq!(cut.state, BringState::Stopped);
        assert_eq!(cut.words.as_deref(), Some(STOPPED));

        // A reply that isn't a status changes nothing.
        assert_eq!(status(&json!("Busy"), &running), running);
    }

    #[test]
    fn dates_are_plain() {
        assert_eq!(made_date(981_158_400), "3 Feb 2001");
        assert_eq!(made_date(u64::MAX), "");
    }
}
