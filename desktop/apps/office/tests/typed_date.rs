//! A date typed in a cell (or =TODAY()) shows as a date, not as its day number.
use std::path::PathBuf;

use pikko_app_bridge::roots::Roots;
use pikko_office::SheetsModule;
use serde_json::Value;

fn module(tag: &str) -> std::sync::Arc<SheetsModule> {
    let dir = std::fs::canonicalize(std::env::temp_dir())
        .expect("temp dir")
        .join(format!(
            "pikko-office-typed-date-{tag}-{}",
            std::process::id()
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    SheetsModule::new_with_agent_mode(
        dir.join("drafts"),
        std::process::id(),
        0,
        PathBuf::from("/nonexistent"),
        false,
    )
}

fn typed(m: &SheetsModule, book: u32, col: u32, input: &str) -> Value {
    m.set_cell(1, book, 0, 0, col, input).unwrap()["cells"][0].clone()
}

#[test]
fn a_typed_date_shows_as_a_date() {
    let m = module("iso");
    let book = m.new_book(1).unwrap()["book"].as_u64().unwrap() as u32;
    let c = typed(&m, book, 0, "2026-12-25");
    assert_eq!(c["shown"], "2026-12-25");
    assert_eq!(c["fmt"], "date");
    assert_eq!(c["input"], "2026-12-25");
    let c = typed(&m, book, 1, "12/25/2026");
    assert_eq!(c["fmt"], "date", "{c}");
    assert!(c["shown"].as_str().unwrap().contains("2026"), "{c}");
    let c = typed(&m, book, 2, "=TODAY()");
    assert_eq!(c["fmt"], "date", "{c}");
    assert!(c["shown"].as_str().unwrap().starts_with("20"), "{c}");
}

#[test]
fn other_input_keeps_its_format() {
    let m = module("other");
    let book = m.new_book(1).unwrap()["book"].as_u64().unwrap() as u32;
    for (col, input) in [
        (0, "46381"),
        (1, "25/13/2026"),
        (2, "hello"),
        (3, "=1+1"),
        (4, "1-2"),
    ] {
        let c = typed(&m, book, col, input);
        assert_eq!(c["fmt"], "general", "{input}: {c}");
    }
    // A format the person chose stays: a date typed into a percent cell is not changed to a date.
    m.set_format(
        1,
        book,
        0,
        0,
        5,
        serde_json::from_value("percent".into()).unwrap(),
    )
    .unwrap();
    let c = typed(&m, book, 5, "2026-12-25");
    assert_eq!(c["fmt"], "percent", "{c}");
}

/// A new workbook in a module whose region is `region`.
fn book_in(tag: &str, region: &str) -> (std::sync::Arc<SheetsModule>, u32) {
    let m = module(tag);
    m.set_region(region);
    let book = m.new_book(1).unwrap()["book"].as_u64().unwrap() as u32;
    (m, book)
}

#[test]
fn a_day_first_region_reads_5_1_2026_as_5_january() {
    let (m, book) = book_in("day-first", "en_IN.UTF-8");
    let c = typed(&m, book, 0, "5/1/2026");
    assert_eq!(c["shown"], "2026-01-05", "{c}");
    assert_eq!(c["fmt"], "date", "{c}");
    // What the formula bar shows is the date, written so it reads the same everywhere.
    assert_eq!(c["input"], "2026-01-05", "{c}");
    let c = typed(&m, book, 1, "25/12/2026");
    assert_eq!(c["shown"], "2026-12-25", "{c}");
    assert_eq!(c["fmt"], "date", "{c}");
    assert_eq!(c["kind"], "num", "{c}");
}

#[test]
fn a_month_first_region_reads_5_1_2026_as_1_may() {
    let (m, book) = book_in("month-first", "en_US.UTF-8");
    let c = typed(&m, book, 0, "5/1/2026");
    assert_eq!(c["shown"], "2026-05-01", "{c}");
    assert_eq!(c["input"], "2026-05-01", "{c}");
    assert_eq!(c["fmt"], "date", "{c}");
}

#[test]
fn a_date_with_one_reading_is_that_date_in_either_region() {
    for (tag, region) in [("one-in", "en_IN.UTF-8"), ("one-us", "en_US.UTF-8")] {
        let (m, book) = book_in(tag, region);
        for (col, input) in [(0, "25/1/2026"), (1, "1/25/2026")] {
            let c = typed(&m, book, col, input);
            assert_eq!(c["shown"], "2026-01-25", "{region} {input}: {c}");
            assert_eq!(c["fmt"], "date", "{region} {input}: {c}");
        }
    }
}

#[test]
fn what_the_formula_bar_shows_reads_back_as_the_same_date() {
    let (m, book) = book_in("read-back", "en_IN.UTF-8");
    let first = typed(&m, book, 0, "5/1/2026");
    let again = typed(&m, book, 1, first["input"].as_str().unwrap());
    assert_eq!(again["shown"], first["shown"], "{again}");
    assert_eq!(again["input"], first["input"], "{again}");
    // In a month-first region too: the kept text has no day-or-month question left in it.
    let (us, book2) = book_in("read-back-us", "en_US.UTF-8");
    let there = typed(&us, book2, 0, first["input"].as_str().unwrap());
    assert_eq!(there["shown"], "2026-01-05", "{there}");
}

#[test]
fn a_saved_date_opens_as_the_same_day_in_another_region() {
    let (m, book) = book_in("saved", "en_GB.UTF-8");
    typed(&m, book, 0, "5/1/2026");
    let dir = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!(
            "pikko-office-typed-date-home-{}",
            std::process::id()
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let roots = Roots {
        home: dir.clone(),
        drives: vec![],
    };
    let file = dir.join("dates.pikkosheet");
    m.choose_target(1, book, file.clone()).unwrap();
    m.save(1, book, &roots).unwrap();
    let us = module("saved-us");
    us.set_region("en_US.UTF-8");
    us.open(2, &file, &roots).unwrap();
    let w = us.window(2, 0, 0, 1, 0, 1).unwrap();
    assert_eq!(w["cells"][0]["shown"], "2026-01-05", "{w}");
}

#[test]
fn a_two_digit_year_shows_as_a_date() {
    let (m, book) = book_in("short-year", "en_US.UTF-8");
    let c = typed(&m, book, 0, "12/25/26");
    assert_eq!(c["shown"], "2026-12-25", "{c}");
    assert_eq!(c["fmt"], "date", "{c}");
    let (m, book) = book_in("short-year-in", "en_IN.UTF-8");
    let c = typed(&m, book, 0, "25/12/26");
    assert_eq!(c["shown"], "2026-12-25", "{c}");
    assert_eq!(c["fmt"], "date", "{c}");
}

#[test]
fn the_region_chosen_in_settings_comes_before_the_locale() {
    use pikko_office::sheets::region_locale;
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        }
    };
    let us = env(&[("LANG", "en_US.UTF-8")]);
    assert_eq!(region_locale(Some("en_IN.UTF-8"), us), "en_IN.UTF-8");
    let time = env(&[("LC_TIME", "en_GB.UTF-8"), ("LANG", "en_US.UTF-8")]);
    assert_eq!(region_locale(Some(""), time), "en_GB.UTF-8");
    let all = env(&[("LC_ALL", "de_DE.UTF-8"), ("LC_TIME", "en_GB.UTF-8")]);
    assert_eq!(region_locale(None, all), "de_DE.UTF-8");
    let empty = env(&[("LC_ALL", ""), ("LANG", "en_US.UTF-8")]);
    assert_eq!(region_locale(None, empty), "en_US.UTF-8");
    assert_eq!(region_locale(None, env(&[])), "");
}
