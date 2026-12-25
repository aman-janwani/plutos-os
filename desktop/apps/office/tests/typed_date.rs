//! A date typed in a cell (or =TODAY()) shows as a date, not as its day number.
use std::path::PathBuf;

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
        (1, "25/12/2026"),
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
