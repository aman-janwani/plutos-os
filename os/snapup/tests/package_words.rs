//! The package descriptions say what installing them changes (#506). pikko-system ships the
//! watchdog settings (snapup/data/pikko-watchdog.conf and pikko-softdog.conf), and pikko-os brings
//! in pikko-system and pikko-desktop (text smoothing and journal settings), so neither may claim
//! that installing it "changes nothing about the running desktop".

use std::path::{Path, PathBuf};

fn packaging() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging")
}

fn read(rel: &str) -> String {
    let p = packaging().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The words people read: the control file's Description and the README.
fn words(pkg: &str) -> Vec<(String, String)> {
    ["control.in", "README"]
        .iter()
        .map(|f| (format!("{pkg}/{f}"), read(&format!("{pkg}/{f}"))))
        .collect()
}

#[test]
fn no_package_that_changes_settings_claims_to_change_nothing() {
    for pkg in ["pikko-os", "pikko-system"] {
        for (name, text) in words(pkg) {
            let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                !flat.contains("changes nothing"),
                "{name} still says installing it changes nothing"
            );
        }
    }
}

#[test]
fn pikko_system_says_it_turns_on_the_watchdog() {
    assert!(read("pikko-system/install.list").contains("pikko-watchdog.conf"));
    for (name, text) in words("pikko-system") {
        assert!(
            text.contains("watchdog"),
            "{name} does not mention the watchdog"
        );
    }
}

#[test]
fn pikko_os_says_what_its_packages_change_before_the_switch() {
    for (name, text) in words("pikko-os") {
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        for needed in ["watchdog", "text is drawn", "system log", "pikko-convert"] {
            assert!(flat.contains(needed), "{name} does not mention {needed:?}");
        }
    }
}

#[test]
fn the_descriptions_keep_the_control_file_format() {
    for pkg in ["pikko-os", "pikko-system"] {
        let control = read(&format!("{pkg}/control.in"));
        let mut lines = control
            .lines()
            .skip_while(|l| !l.starts_with("Description:"));
        assert!(lines.next().is_some(), "{pkg}: no Description");
        for l in lines {
            assert!(
                l.starts_with(' ') && l.trim() != "",
                "{pkg}: description line {l:?} must start with a space (a blank line is \" .\")"
            );
            assert!(l.len() <= 80, "{pkg}: description line too long: {l:?}");
        }
    }
}
