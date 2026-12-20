//! The sandbox check (Task 45a), without a display: the probe reads fixture
//! `/proc` trees (tests/fixtures/README), and the doctor's output is rendered
//! from a hand-made report. The live check runs in the rig:
//! desktop/docker/cc-tests/t_browser_doctor.sh.

use std::path::PathBuf;

use pikko_browser::PageGate;
use pikko_browser::doctor::{
    Doctor, SandboxReport, parse_probe_output, probe, probe_all, probe_output, render,
};
use pikko_browser::env::{SANDBOX_VARIABLES, scrub_env};
use pikko_web_host::view::INSPECTOR_VARIABLES;
use serde_json::Value;

const BROWSER: u32 = 100;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn report(web_process: Option<u32>, own_pid_namespace: bool, seccomp: Option<u8>) -> SandboxReport {
    SandboxReport {
        web_process,
        own_pid_namespace,
        seccomp,
    }
}

#[test]
fn sandbox_on_means_own_pid_namespace_and_seccomp() {
    assert!(report(Some(202), true, Some(2)).safe());
    let found = probe(BROWSER, &fixture("proc-sandboxed"));
    assert_eq!(found, report(Some(202), true, Some(2)));
    assert!(found.safe());
}

#[test]
fn seccomp_1_or_missing_is_not_safe() {
    for seccomp in [None, Some(0), Some(1), Some(3)] {
        assert!(
            !report(Some(202), true, seccomp).safe(),
            "seccomp {seccomp:?} counted as safe"
        );
    }
    // A kernel without the Seccomp line: the mode is unknown, so not safe.
    let found = probe(BROWSER, &fixture("proc-no-seccomp"));
    assert_eq!(found, report(Some(202), true, None));
    assert!(!found.safe());
}

#[test]
fn same_pid_namespace_is_not_safe() {
    assert!(!report(Some(101), false, Some(2)).safe());
    let found = probe(BROWSER, &fixture("proc-same-ns"));
    assert_eq!(found, report(Some(101), false, Some(2)));
    assert!(!found.safe());
}

#[test]
fn probe_finds_web_process_below_bwrap() {
    // 150 is a sandboxed web process too, with a lower pid, but another
    // app's: only the one below the browser (through two bwraps) counts.
    let found = probe(BROWSER, &fixture("proc-sandboxed"));
    assert_eq!(found.web_process, Some(202));
    // Asked about another browser pid, that tree has no web process.
    assert_eq!(probe(201_000, &fixture("proc-sandboxed")).web_process, None);
}

#[test]
fn probe_reads_nspid_when_links_are_hidden() {
    let found = probe(BROWSER, &fixture("proc-ns-hidden"));
    assert_eq!(found, report(Some(202), true, Some(2)));
}

#[test]
fn no_web_process_is_not_safe() {
    let found = probe(BROWSER, &fixture("proc-no-web"));
    assert_eq!(found, report(None, false, None));
    assert!(!found.safe());
    // A proc root that isn't there: nothing found, never a panic.
    let gone = probe(BROWSER, &fixture("no-such-proc"));
    assert_eq!(gone, report(None, false, None));
}

// The two environment tests change this test process's environment. The
// other tests here only read files, and nothing in this binary calls C's
// getenv, so std's own lock is enough.

#[test]
fn disable_variable_is_removed() {
    assert_eq!(
        SANDBOX_VARIABLES,
        ["WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS"]
    );
    // SAFETY: see above; std::env serialises its own calls.
    unsafe {
        std::env::set_var("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS", "1");
        scrub_env();
    }
    // Removed in every build, test hooks included.
    assert!(std::env::var_os("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS").is_none());
}

#[test]
fn inspector_variables_are_removed_without_test_hooks() {
    // SAFETY: see above.
    unsafe {
        for name in INSPECTOR_VARIABLES {
            std::env::set_var(name, "1");
        }
        scrub_env();
    }
    for name in INSPECTOR_VARIABLES {
        let left = std::env::var_os(name).is_some();
        if cfg!(feature = "test-hooks") {
            assert!(
                left,
                "{name}: test-hooks builds keep the inspector variables"
            );
        } else {
            assert!(!left, "{name} is still set after scrub_env");
        }
    }
    // SAFETY: see above.
    unsafe {
        for name in INSPECTOR_VARIABLES {
            std::env::remove_var(name);
        }
    }
}

#[test]
fn no_sandbox_refuses_pages() {
    assert_eq!(
        PageGate::from(&report(Some(202), true, Some(2))),
        PageGate::Allow
    );
    for r in [
        report(Some(101), false, Some(2)),
        report(Some(202), true, Some(1)),
        report(Some(202), true, None),
        report(None, false, None),
        // A web process seen in its own namespace but with no pid is no proof.
        report(None, true, Some(2)),
    ] {
        assert_eq!(
            PageGate::from(&r),
            PageGate::Refuse,
            "{r:?} let pages through"
        );
    }
}

fn doctor(sandbox: SandboxReport) -> Doctor {
    Doctor {
        webkit: (2, 52, 6),
        sandbox,
        features: vec![
            ("PeerConnectionEnabled".into(), true),
            ("EncryptedMediaAPIEnabled".into(), false),
            ("WebGPUEnabled".into(), false),
            ("SiteIsolationEnabled".into(), false),
        ],
        codecs: vec![
            ("avdec_h264".into(), false),
            ("avdec_aac".into(), false),
            ("vp9dec".into(), true),
            ("opusdec".into(), true),
        ],
    }
}

#[test]
fn doctor_json_has_version_sandbox_features_codecs() {
    let on = render(&doctor(report(Some(202), true, Some(2))), true);
    assert!(on.contains("\"sandbox\":\"on\""), "{on}");
    let v: Value = serde_json::from_str(&on).expect("the JSON form is JSON");
    assert_eq!(v["webkit"], "2.52.6");
    assert_eq!(v["sandbox"], "on");
    assert_eq!(v["web_process"], 202);
    assert_eq!(v["own_pid_namespace"], true);
    assert_eq!(v["seccomp"], 2);
    assert_eq!(v["features"]["PeerConnectionEnabled"], true);
    assert_eq!(v["features"]["SiteIsolationEnabled"], false);
    assert_eq!(v["features"].as_object().map(|o| o.len()), Some(4));
    assert_eq!(v["codecs"]["avdec_h264"], false);
    assert_eq!(v["codecs"]["vp9dec"], true);
    assert_eq!(v["codecs"].as_object().map(|o| o.len()), Some(4));

    let off = render(&doctor(report(None, false, None)), true);
    let v: Value = serde_json::from_str(&off).expect("the JSON form is JSON");
    assert_eq!(v["sandbox"], "off");
    assert_eq!(v["web_process"], Value::Null);
    assert_eq!(v["seccomp"], Value::Null);

    // The text form names the same things, in words.
    let text = render(&doctor(report(Some(202), true, Some(2))), false);
    assert!(text.contains("WebKitGTK 2.52.6"), "{text}");
    assert!(text.contains("Sandbox: on"), "{text}");
    assert!(text.contains("avdec_h264: missing"), "{text}");
    assert!(text.contains("vp9dec: yes"), "{text}");
    let text = render(&doctor(report(Some(101), false, Some(2))), false);
    assert!(text.contains("Sandbox: off"), "{text}");
    assert!(
        text.contains("This computer can't run web pages safely."),
        "{text}"
    );
}

// ---- Task 45b: the window's own gate --------------------------------------

#[test]
fn window_gate_checks_every_web_process_below_the_browser() {
    let all = probe_all(BROWSER, &fixture("proc-sandboxed"));
    // 150 is another app's web process: not ours, not checked.
    assert_eq!(all, vec![report(Some(202), true, Some(2))]);
    assert_eq!(PageGate::from_all(&all), PageGate::Allow);
    // One web process outside the sandbox refuses pages, however many are in it.
    let mixed = vec![
        report(Some(202), true, Some(2)),
        report(Some(203), false, Some(2)),
    ];
    assert_eq!(PageGate::from_all(&mixed), PageGate::Refuse);
    assert_eq!(
        PageGate::from_all(&[]),
        PageGate::Refuse,
        "no web process, no pages"
    );
    let same = probe_all(BROWSER, &fixture("proc-same-ns"));
    assert_eq!(PageGate::from_all(&same), PageGate::Refuse);
    assert_eq!(probe(BROWSER, &fixture("proc-sandboxed")), all[0]);
}

// The live probe runs in a child process (`--doctor-probe`): when WebKit's
// sandbox can't start, WebKit aborts the whole process, so the doctor itself
// must outlive it and still say "off".

#[test]
fn probe_child_output_round_trips() {
    for r in [
        report(Some(202), true, Some(2)),
        report(Some(101), false, Some(0)),
        report(None, false, None),
    ] {
        assert_eq!(parse_probe_output(&probe_output(&r)), r);
    }
}

#[test]
fn bad_probe_child_output_is_not_safe() {
    for out in [
        "",
        "Aborted",
        "{\"web_process\":202,\"own_pid_namespace\":true}",
        "{\"web_process\":\"202\",\"own_pid_namespace\":true,\"seccomp\":2}",
    ] {
        let r = parse_probe_output(out);
        assert_eq!(r, report(None, false, None), "{out:?}");
        assert!(!r.safe());
    }
}

#[test]
fn probe_output_reads_the_last_json_line() {
    // GLib may print to stdout before the report; only the last JSON line counts.
    let on = probe_output(&report(Some(202), true, Some(2)));
    let off = probe_output(&report(Some(101), false, Some(0)));
    let noisy = format!("(process:1): GLib-DEBUG: hello\n{off}{on}\n");
    assert_eq!(parse_probe_output(&noisy), report(Some(202), true, Some(2)));
    // A report followed by a line that isn't JSON still reads the report.
    assert_eq!(
        parse_probe_output(&format!("{on}GLib-DEBUG: bye\n")),
        report(Some(202), true, Some(2))
    );
}
