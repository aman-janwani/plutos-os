//! The templates Office's Home offers: every file in `data/templates` loads and
//! validates through the real loader, is the kind its editor expects, opens in
//! its editor's module, is packaged, and (a workbook) calculates the right
//! numbers, before and after a person changes one.
use std::collections::BTreeSet;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use pikko_app_bridge::OfficeTemplate;
use pikko_apps_core::drafts::current_pid_start;
use pikko_calc::{Engine, Value};
use pikko_doc::{Block, Body, Kind, NumFmt, Run, Workbook, load, validate};
use pikko_office::slides::PresentingHold;
use pikko_office::{DocsModule, SheetsModule, SlidesModule};

fn file(t: OfficeTemplate) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("data/templates")
        .join(t.file_name())
}

fn expected(t: OfficeTemplate) -> Kind {
    match t {
        OfficeTemplate::Letter | OfficeTemplate::Cv | OfficeTemplate::Essay => Kind::Doc,
        OfficeTemplate::Invoice | OfficeTemplate::Budget => Kind::Sheet,
        OfficeTemplate::Presentation => Kind::Deck,
    }
}

fn workbook(t: OfficeTemplate) -> Workbook {
    let c = load(&std::fs::read(file(t)).unwrap()).unwrap();
    match c.body {
        Body::Sheet(wb) => wb,
        _ => panic!("{} is not a workbook", t.file_name()),
    }
}

fn line(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

/// Every word a template shows (a cell's own input, a slide's notes too).
fn words(t: OfficeTemplate) -> Vec<String> {
    let c = load(&std::fs::read(file(t)).unwrap()).unwrap();
    let mut out = vec![];
    match c.body {
        Body::Doc(d) => {
            out.push(d.title);
            for b in &d.blocks {
                match b {
                    Block::Heading { runs, .. } | Block::Paragraph { runs, .. } => {
                        out.push(line(runs))
                    }
                    Block::List { items, .. } => out.extend(items.iter().map(|i| line(i))),
                    Block::Table { rows, .. } => out.extend(rows.iter().flatten().map(|c| line(c))),
                    Block::Image { .. } | Block::PageBreak => {}
                }
            }
        }
        Body::Sheet(w) => {
            out.push(w.title);
            for s in w.sheets {
                out.push(s.name);
                out.extend(s.cells.into_iter().map(|c| c.input));
                out.extend(s.charts.into_iter().map(|c| c.title));
            }
        }
        Body::Deck(d) => {
            out.push(d.title);
            for s in d.slides {
                out.push(line(&s.title));
                out.extend(s.body.iter().chain(&s.right).map(|r| line(r)));
                out.push(s.notes);
            }
        }
    }
    out
}

/// The row of the one cell that says `label`: tests name a line of the sheet
/// by what a person reads there.
fn row_of(wb: &Workbook, label: &str) -> u32 {
    let mut rows = wb.sheets[0].cells.iter().filter(|c| c.input == label);
    let row = rows
        .next()
        .unwrap_or_else(|| panic!("no cell says {label}"))
        .row;
    assert!(rows.next().is_none(), "two cells say {label}");
    row
}

#[test]
fn templates_load_and_validate() {
    for t in OfficeTemplate::ALL {
        let bytes = std::fs::read(file(t)).unwrap_or_else(|e| panic!("{}: {e}", t.file_name()));
        let c = load(&bytes).unwrap_or_else(|e| panic!("{}: {e}", t.file_name()));
        validate(&c).unwrap_or_else(|e| panic!("{}: {e}", t.file_name()));
        assert_eq!(c.kind, expected(t), "{}", t.file_name());
        assert!(
            t.file_name().ends_with(c.kind.extension()),
            "{} has the wrong extension",
            t.file_name()
        );
        assert!(!t.title().is_empty());
    }
}

#[test]
fn the_name_on_the_file_is_the_extension_of_its_kind() {
    let names: Vec<_> = OfficeTemplate::ALL.iter().map(|t| t.file_name()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len(), "two templates share a file");
}

#[test]
fn home_offers_the_six_everyday_templates() {
    let names: Vec<_> = OfficeTemplate::ALL.iter().map(|t| t.title()).collect();
    assert_eq!(
        names,
        ["Letter", "CV", "Invoice", "Budget", "Presentation", "Essay"]
    );
}

#[test]
fn the_folder_and_the_package_hold_those_files_and_no_others() {
    let want: BTreeSet<String> = OfficeTemplate::ALL
        .iter()
        .map(|t| t.file_name().to_owned())
        .collect();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/templates");
    let there: BTreeSet<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(there, want);
    let manifest = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app-host/Cargo.toml"),
    )
    .unwrap();
    let packaged: BTreeSet<String> = manifest
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("[\"../apps/office/data/templates/")?;
            let (name, dest) = rest.split_once('"')?;
            assert!(dest.contains("\"usr/share/pikko/templates/\""), "{l}");
            Some(name.to_owned())
        })
        .collect();
    assert_eq!(packaged, want);
}

/// Words only a student would meet.
const STUDENT_ONLY: [&str; 10] = [
    "student",
    "teacher",
    "class",
    "school",
    "homework",
    "assignment",
    "exam",
    "revision",
    "scholarship",
    "lab",
];

#[test]
fn templates_are_for_everyone_and_name_no_currency() {
    for t in OfficeTemplate::ALL {
        for text in words(t) {
            let low = text.to_lowercase();
            for word in low.split(|c: char| !c.is_alphabetic()) {
                assert!(!STUDENT_ONLY.contains(&word), "{}: {text:?}", t.file_name());
            }
            for sign in ['$', '\u{20ac}', '\u{a3}', '\u{20b9}', '\u{a5}'] {
                assert!(!text.contains(sign), "{}: {text:?}", t.file_name());
            }
        }
    }
    for t in [OfficeTemplate::Invoice, OfficeTemplate::Budget] {
        for c in &workbook(t).sheets[0].cells {
            assert!(
                !matches!(c.fmt, NumFmt::Rupee | NumFmt::RupeeLakh),
                "{}: {:?} names a currency",
                t.file_name(),
                c.input
            );
        }
    }
}

/// The grid's columns are all 96 px wide (desktop/ui/src/apps/sheets/types.ts),
/// about 12 letters: anything longer is cut off with dots.
#[test]
fn what_a_workbook_says_fits_its_cells() {
    for t in [OfficeTemplate::Invoice, OfficeTemplate::Budget] {
        for c in &workbook(t).sheets[0].cells {
            assert!(
                c.input.starts_with('=') || c.input.chars().count() <= 12,
                "{}: {:?} is cut off",
                t.file_name(),
                c.input
            );
        }
    }
}

#[test]
fn workbook_templates_calculate_without_an_error() {
    for t in [OfficeTemplate::Invoice, OfficeTemplate::Budget] {
        let wb = workbook(t);
        let engine = Engine::new(&wb, 20_000);
        for (si, sheet) in wb.sheets.iter().enumerate() {
            for cell in &sheet.cells {
                if let Value::Error(e) = engine.value(si, cell.row, cell.col) {
                    panic!(
                        "{}: {} r{} c{} is {e}",
                        t.file_name(),
                        sheet.name,
                        cell.row,
                        cell.col
                    );
                }
            }
        }
    }
}

struct NoHold;
impl PresentingHold for NoHold {
    fn set_presenting(
        &self,
        _on: bool,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }
}

/// Each one through the module its editor's page calls: a new file with the
/// template's name and no file behind it, and a workbook's cells as they show.
#[test]
fn each_template_opens_in_its_own_editor_and_in_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let (drafts, export) = (dir.path().join("drafts"), dir.path().join("export"));
    let (pid, start) = (std::process::id(), current_pid_start());
    let docs = DocsModule::new_with_agent_mode(drafts.clone(), pid, start, export.clone(), false);
    let sheets = SheetsModule::new_with_agent_mode(drafts, pid, start, export.clone(), false);
    let slides = SlidesModule::new(docs.clone(), export, Arc::new(NoHold));
    for (win, t) in (1..).zip(OfficeTemplate::ALL) {
        let path = file(t);
        let opened = [
            (Kind::Doc, docs.new_from_template(win, &path, t.title())),
            (Kind::Sheet, sheets.new_from_template(win, &path, t.title())),
            (Kind::Deck, slides.new_from_template(win, &path, t.title())),
        ];
        for (kind, r) in opened {
            if kind == expected(t) {
                let r = r.unwrap_or_else(|e| panic!("{}: {e}", t.file_name()));
                assert_eq!(r["name"], t.title());
                assert_eq!(r["saved"], false);
            } else {
                assert!(r.is_err(), "{} opened as {kind:?}", t.file_name());
            }
        }
        if t == OfficeTemplate::Invoice {
            let total = row_of(&workbook(t), "Total");
            let cells = sheets.window(win, 0, total, 1, 2, 2).unwrap();
            assert_eq!(cells["cells"][0]["shown"], "Total");
            assert_eq!(cells["cells"][1]["shown"], "291.50");
        }
    }
}

#[test]
fn the_invoice_adds_up_its_lines_the_tax_and_the_total() {
    let wb = workbook(OfficeTemplate::Invoice);
    let mut e = Engine::new(&wb, 20_000);
    let (qty, price, amount) = (1, 2, 3);
    let first = row_of(&wb, "Description") + 1;
    let (sub, rate, tax, total) = (
        row_of(&wb, "Subtotal"),
        row_of(&wb, "Tax rate"),
        row_of(&wb, "Tax"),
        row_of(&wb, "Total"),
    );
    let at = |e: &Engine, row: u32| e.value(0, row, amount);

    // As it opens: 2 × 50, 1 × 120 and 3 × 15, with 10% tax.
    assert_eq!(at(&e, first), Value::Number(100.0));
    assert_eq!(at(&e, first + 1), Value::Number(120.0));
    assert_eq!(at(&e, first + 2), Value::Number(45.0));
    assert_eq!(at(&e, sub), Value::Number(265.0));
    assert_eq!(e.shown(0, rate, amount, NumFmt::Percent), "10.00%");
    assert_eq!(at(&e, tax), Value::Number(26.5));
    assert_eq!(at(&e, total), Value::Number(291.5));
    // A line nobody has filled in shows nothing.
    for r in first + 3..first + 6 {
        assert_eq!(e.shown(0, r, amount, NumFmt::Number2), "", "row {r}");
    }

    // A price with no quantity yet, or a quantity with no price, shows nothing.
    e.set(0, first + 3, price, "9").unwrap();
    assert_eq!(e.shown(0, first + 3, amount, NumFmt::Number2), "");
    e.set(0, first + 3, price, "").unwrap();
    e.set(0, first + 4, qty, "2").unwrap();
    assert_eq!(e.shown(0, first + 4, amount, NumFmt::Number2), "");
    e.set(0, first + 4, qty, "").unwrap();
    assert_eq!(at(&e, sub), Value::Number(265.0));

    // A line added on the last free row counts; so does another tax rate.
    e.set(0, first + 5, qty, "4").unwrap();
    e.set(0, first + 5, price, "2.5").unwrap();
    assert_eq!(at(&e, first + 5), Value::Number(10.0));
    assert_eq!(at(&e, sub), Value::Number(275.0));
    e.set(0, rate, amount, "0.2").unwrap();
    assert_eq!(at(&e, tax), Value::Number(55.0));
    assert_eq!(at(&e, total), Value::Number(330.0));
    // No tax at all.
    e.set(0, rate, amount, "0").unwrap();
    assert_eq!(at(&e, total), Value::Number(275.0));
}

#[test]
fn the_budget_says_what_is_left() {
    let wb = workbook(OfficeTemplate::Budget);
    let mut e = Engine::new(&wb, 20_000);
    let (planned, actual, difference) = (1, 2, 3);
    let (total_in, total_out, left, over) = (
        row_of(&wb, "Total in"),
        row_of(&wb, "Total out"),
        row_of(&wb, "What is left"),
        row_of(&wb, "Overspent?"),
    );
    let (pay, food) = (row_of(&wb, "Pay"), row_of(&wb, "Food"));

    // A line says how to read Difference: above zero is good, in and out.
    let tip = row_of(&wb, "Difference:");
    let words: Vec<_> = (0..4)
        .map(|c| e.shown(0, tip, c, NumFmt::General))
        .collect();
    assert_eq!(
        words.join(" "),
        "Difference: above zero is good, in and out."
    );

    // As it opens: the plan is filled in, and nothing is spent yet.
    assert_eq!(e.value(0, total_in, planned), Value::Number(3200.0));
    assert_eq!(e.value(0, total_out, planned), Value::Number(2500.0));
    assert_eq!(e.value(0, left, planned), Value::Number(700.0));
    assert_eq!(e.value(0, total_out, actual), Value::Number(0.0));
    assert_eq!(e.value(0, left, actual), Value::Number(3200.0));
    assert_eq!(e.value(0, over, actual), Value::Text("No".into()));

    // Food: 500 spent of the 450 planned.
    e.set(0, food, actual, "500").unwrap();
    assert_eq!(e.value(0, food, difference), Value::Number(-50.0));
    assert_eq!(e.value(0, total_out, actual), Value::Number(500.0));
    assert_eq!(e.value(0, left, actual), Value::Number(2700.0));
    // Spent exactly what came in: nothing left, and not overspent.
    e.set(0, food, actual, "3200").unwrap();
    assert_eq!(e.value(0, left, actual), Value::Number(0.0));
    assert_eq!(e.value(0, over, actual), Value::Text("No".into()));
    e.set(0, food, actual, "500").unwrap();
    // Less came in than was spent.
    e.set(0, pay, actual, "100").unwrap();
    assert_eq!(e.value(0, pay, difference), Value::Number(-2900.0));
    assert_eq!(e.value(0, left, actual), Value::Number(-200.0));
    assert_eq!(e.value(0, over, actual), Value::Text("Yes".into()));
}

#[test]
fn a_template_name_resolves_inside_the_templates_folder() {
    for t in OfficeTemplate::ALL {
        let p = pikko_office::template_path(t);
        assert!(p.is_absolute());
        assert_eq!(p.file_name().unwrap().to_str().unwrap(), t.file_name());
    }
}
