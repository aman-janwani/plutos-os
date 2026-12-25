//! Changes to settings (text size, volume, brightness) stay in History, and
//! Undo can still put them back, after agentd restarts (issue 448).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use pikko_agent::platform::Platform;
use pikko_agent::settings_log::{MAX_SAVED, SettingsLog};
use pikko_agent::tools::default_registry_for;
use pikko_agent::undo::{FakeRunner, FallbackUndo, Snapshot, SnapshotKind};
use pikko_agent::{Executor, Policy, Submit, ToolCall};
use serde_json::json;

struct Env {
    _tmp: tempfile::TempDir,
    log: PathBuf,
    staging: PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    Env {
        log: base.join("data/settings_history.json"),
        staging: base.join("staging"),
        _tmp: tmp,
    }
}

/// One run of agentd: a new executor over the same folders.
fn start(e: &Env, runner_output: &str) -> (Executor, FakeRunner, Option<String>) {
    let runner = FakeRunner::new(runner_output);
    let reg = default_registry_for(Platform::Linux, Arc::new(runner.clone()), e.staging.clone());
    let undo = FallbackUndo::new(e.staging.clone())
        .with_platform(Platform::Linux)
        .with_runner(Arc::new(runner.clone()));
    let exec = Executor::new(Policy::defaults(), reg, Box::new(undo))
        .with_settings_log(SettingsLog::new(e.log.clone()));
    let notice = exec.load_settings_history();
    (exec, runner, notice)
}

async fn text_step(exec: &Executor, direction: &str) {
    match exec
        .submit(
            ToolCall {
                tool: "display.adjust_text_scale".into(),
                args: json!({"direction": direction}),
            },
            false,
        )
        .await
    {
        Submit::Done { .. } => {}
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_setting_change_can_still_be_put_back_after_a_restart() {
    let e = env();
    {
        // Text is at 1.0; make it bigger, then "restart".
        let (exec, _, notice) = start(&e, "1.0");
        assert!(notice.is_none());
        text_step(&exec, "bigger").await;
        assert_eq!(exec.history().len(), 1);
    }
    let (exec, runner, notice) = start(&e, "1.1");
    assert!(notice.is_none());
    let history = exec.history_with_state();
    assert_eq!(history.len(), 1, "the change is still listed");
    assert!(history[0].1, "and can still be put back");
    assert!(
        history[0].0.summary.contains("bigger"),
        "{}",
        history[0].0.summary
    );

    let message = exec.undo_last().await.unwrap();
    assert!(message.starts_with("Put back"), "{message}");
    // It went back to the size from before the change.
    let last = runner.calls().pop().unwrap();
    assert_eq!(last.last().map(String::as_str), Some("1.0"), "{last:?}");
}

#[tokio::test]
async fn a_change_that_was_put_back_does_not_come_back_after_a_restart() {
    let e = env();
    {
        let (exec, _, _) = start(&e, "1.0");
        text_step(&exec, "bigger").await;
        exec.undo_last().await.unwrap();
    }
    let (exec, _, _) = start(&e, "1.0");
    assert!(exec.history().is_empty());
    assert!(exec.undo_last().await.is_err());
}

#[tokio::test]
async fn a_damaged_file_is_kept_aside_and_never_blocks_anything() {
    let e = env();
    fs::create_dir_all(e.log.parent().unwrap()).unwrap();
    fs::write(&e.log, b"{ this is not json").unwrap();

    let (exec, _, notice) = start(&e, "1.0");
    let notice = notice.expect("it says so");
    assert!(notice.contains("couldn't read"), "{notice}");
    assert!(notice.contains(".bad"), "{notice}");
    assert!(!notice.contains("os error"), "{notice}");
    assert_eq!(
        fs::read(e.log.with_file_name("settings_history.json.bad")).unwrap(),
        b"{ this is not json"
    );
    assert!(exec.history().is_empty());

    // Settings still work, and a fresh, valid list is written.
    text_step(&exec, "bigger").await;
    assert_eq!(exec.history().len(), 1);
    let (exec, _, notice) = start(&e, "1.1");
    assert!(notice.is_none());
    assert_eq!(exec.history().len(), 1);
}

#[tokio::test]
async fn a_file_that_is_far_too_big_or_the_wrong_version_is_kept_aside_too() {
    for contents in [
        vec![b'x'; 300 * 1024],
        br#"{"version":99,"entries":[]}"#.to_vec(),
    ] {
        let e = env();
        fs::create_dir_all(e.log.parent().unwrap()).unwrap();
        fs::write(&e.log, &contents).unwrap();
        let (exec, _, notice) = start(&e, "1.0");
        assert!(notice.is_some());
        assert!(e.log.with_file_name("settings_history.json.bad").exists());
        assert!(exec.history().is_empty());
    }
}

fn setting(id: usize, key: &str, previous: &str) -> (String, SystemTime, Snapshot) {
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + id as u64);
    (
        format!("Change {id}"),
        at,
        Snapshot {
            id: format!("s{id}"),
            label: format!("Before: Change {id}"),
            created: at,
            kind: SnapshotKind::Setting {
                key: key.into(),
                previous: previous.into(),
            },
        },
    )
}

#[test]
fn only_the_newest_200_are_kept() {
    let e = env();
    let log = SettingsLog::new(e.log.clone());
    let entries: Vec<_> = (0..MAX_SAVED + 30)
        .map(|i| setting(i, "display.brightness", "50"))
        .collect();
    log.save(&entries).unwrap();
    let (loaded, notice) = log.load();
    assert!(notice.is_none());
    assert_eq!(loaded.len(), MAX_SAVED);
    assert_eq!(loaded[0].2.id, "s30", "the oldest 30 went");
    assert_eq!(loaded.last().unwrap().2.id, format!("s{}", MAX_SAVED + 29));
    assert!(fs::metadata(&e.log).unwrap().len() < 64 * 1024);
}

#[test]
fn a_value_that_is_not_a_plain_setting_value_is_never_written() {
    let e = env();
    let log = SettingsLog::new(e.log.clone());
    let entries = vec![
        setting(1, "display.text_scale", "1.20"),
        setting(2, "wifi.password", "hunter2-secret"),
        setting(3, "audio.volume", "hunter2-secret"),
        setting(4, "display.brightness", "tok_live_12345"),
        setting(5, "audio.volume", "35 muted"),
    ];
    log.save(&entries).unwrap();
    let text = fs::read_to_string(&e.log).unwrap();
    assert!(!text.contains("hunter2"), "{text}");
    assert!(!text.contains("tok_live"), "{text}");
    assert!(text.contains("[hidden]"), "a placeholder stands in");
    // Only the plain ones come back.
    let (loaded, _) = log.load();
    let ids: Vec<_> = loaded.iter().map(|(_, _, s)| s.id.as_str()).collect();
    assert_eq!(ids, ["s1", "s5"]);
}

#[test]
fn saving_leaves_no_temporary_file_behind() {
    let e = env();
    let log = SettingsLog::new(e.log.clone());
    log.save(&[setting(1, "display.brightness", "40")]).unwrap();
    log.save(&[setting(2, "display.brightness", "60")]).unwrap();
    let names: Vec<_> = fs::read_dir(e.log.parent().unwrap())
        .unwrap()
        .map(|d| d.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["settings_history.json"]);
}

#[test]
fn nothing_there_is_not_a_problem() {
    let e = env();
    let (loaded, notice) = SettingsLog::new(Path::new(&e.log).to_path_buf()).load();
    assert!(loaded.is_empty() && notice.is_none());
}
