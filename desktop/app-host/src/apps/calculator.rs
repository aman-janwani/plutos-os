//! The Calculator's backend. The page never evaluates anything: it sends the
//! text and gets the answer. Everything is worked out by `pikko_apps_core::calc`.
//!
//! The history lives here (newest first, at most 30). What the page keeps
//! (tab, angle, history, the Convert tab) is written to
//! `~/.local/state/pikko/apps/calculator.json` on every `CalcSaveState` and
//! handed back by `CalcLoadState`, at start and after the app was hidden (the
//! page was gone meanwhile). Numbers are grouped as `LC_NUMERIC` says.
//!
//! `CalculatorCore` has no toolkit in it, so its tests need no display.

use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use pikko_app_bridge::{
    Angle, AppCall, AppId, CalcEvalReply, CalcGroupingReply, CalcLoadReply, CalcState,
    ConvCategory, EvalMode, GroupingView, HistoryRow, MAX_CALC_EXPR_CHARS, MAX_CALC_HISTORY,
    UnitGroup, UnitView,
};
use pikko_apps_core::calc::{
    self, AngleMode, CalcError, CalcMode, Category, Grouping, History, convert_text, eval_text,
    grouping_for_locale,
};
use serde_json::Value;

use crate::backend::{AppBackend, AppCtx};

/// A state file bigger than this is not read (it is ours; a page can keep far
/// less, see `MAX_STATE`).
const MAX_FILE_BYTES: u64 = 64 * 1024;
const SAVE_FAILED: &str = "I couldn't keep that.";

const CATEGORIES: [(ConvCategory, Category); 7] = [
    (ConvCategory::Length, Category::Length),
    (ConvCategory::Mass, Category::Mass),
    (ConvCategory::Temperature, Category::Temperature),
    (ConvCategory::Volume, Category::Volume),
    (ConvCategory::Area, Category::Area),
    (ConvCategory::Speed, Category::Speed),
    (ConvCategory::Data, Category::Data),
];

fn category(c: ConvCategory) -> Category {
    CATEGORIES
        .iter()
        .find(|(v, _)| *v == c)
        .map_or(Category::Length, |(_, e)| *e)
}

/// The locale that decides grouping: `LC_ALL`, else `LC_NUMERIC`, else `LANG`
/// (the usual order), first one that is not empty.
pub fn numeric_locale() -> String {
    ["LC_ALL", "LC_NUMERIC", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default()
}

/// `$XDG_STATE_HOME` (when it is an absolute path) or `$HOME/.local/state`,
/// then `pikko/apps/calculator.json`.
pub fn state_file(xdg_state_home: Option<&str>, home: &Path) -> PathBuf {
    let base = match xdg_state_home {
        Some(p) if Path::new(p).is_absolute() => PathBuf::from(p),
        _ => home.join(".local/state"),
    };
    base.join("pikko/apps/calculator.json")
}

pub struct CalculatorCore {
    file: PathBuf,
    grouping: Grouping,
    inner: RefCell<Inner>,
}

struct Inner {
    loaded: bool,
    history: History,
    /// The last state the page kept (history in it is out of date; `history` is current).
    last: Option<CalcState>,
}

impl CalculatorCore {
    pub fn new(file: PathBuf, locale: &str) -> Self {
        CalculatorCore {
            file,
            grouping: grouping_for_locale(locale),
            inner: RefCell::new(Inner {
                loaded: false,
                history: History::new(),
                last: None,
            }),
        }
    }

    /// One call of the Calculator's namespace. Anything else is refused in
    /// plain words (the permission check has let only `calc_*` through).
    pub fn call(&self, call: AppCall) -> Result<Value, String> {
        match call {
            AppCall::CalcEval { expr, mode, angle } => Ok(self.eval(&expr, mode, angle)),
            AppCall::CalcConvert {
                category: c,
                from,
                to,
                value,
            } => Ok(self.convert(c, &from, &to, &value)),
            AppCall::CalcLoadState => Ok(self.load()),
            AppCall::CalcSaveState { state } => self.save(state).map(|()| Value::Null),
            AppCall::CalcGrouping => Ok(to_value(&CalcGroupingReply {
                grouping: match self.grouping {
                    Grouping::Western => GroupingView::Western,
                    Grouping::Indian => GroupingView::Indian,
                },
            })),
            _ => Err("That isn't something the Calculator does.".into()),
        }
    }

    fn rows(&self) -> Vec<HistoryRow> {
        view_rows(&self.inner.borrow().history)
    }

    fn eval(&self, expr: &str, mode: EvalMode, angle: Angle) -> Value {
        let m = match mode {
            EvalMode::Standard => CalcMode::Standard,
            EvalMode::Scientific => CalcMode::Scientific,
        };
        let a = match angle {
            Angle::Degrees => AngleMode::Degrees,
            Angle::Radians => AngleMode::Radians,
        };
        let reply = match eval_text(expr, m, a, self.grouping) {
            Ok(text) => {
                self.inner.borrow_mut().history.push(expr, &text);
                CalcEvalReply {
                    text,
                    error: None,
                    history: self.rows(),
                }
            }
            Err(e) => failed(e, self.rows()),
        };
        to_value(&reply)
    }

    fn convert(&self, c: ConvCategory, from: &str, to: &str, value: &str) -> Value {
        let reply = match convert_text(category(c), from, to, value, self.grouping) {
            Ok(text) => CalcEvalReply {
                text,
                error: None,
                history: self.rows(),
            },
            Err(e) => failed(e, self.rows()),
        };
        to_value(&reply)
    }

    fn load(&self) -> Value {
        if !self.inner.borrow().loaded {
            let from_file = read_state(&self.file);
            let mut inner = self.inner.borrow_mut();
            inner.loaded = true;
            if let Some(s) = from_file {
                inner.history = History::from_rows(core_rows(&s.history));
                inner.last = Some(s);
            }
        }
        let state = {
            let inner = self.inner.borrow();
            inner.last.clone().map(|mut s| {
                s.history = view_rows(&inner.history);
                s
            })
        };
        to_value(&CalcLoadReply {
            state,
            units: unit_groups(),
        })
    }

    fn save(&self, mut state: CalcState) -> Result<(), String> {
        // `decode` has bounded the page's rows; the cap is the engine's.
        state.history.truncate(MAX_CALC_HISTORY);
        let text = serde_json::to_string(&state).map_err(|_| SAVE_FAILED.to_owned())?;
        {
            let mut inner = self.inner.borrow_mut();
            inner.loaded = true;
            inner.history = History::from_rows(core_rows(&state.history));
            inner.last = Some(state);
        }
        write_private(&self.file, text.as_bytes()).map_err(|_| SAVE_FAILED.to_owned())
    }
}

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn failed(e: CalcError, history: Vec<HistoryRow>) -> CalcEvalReply {
    CalcEvalReply {
        text: String::new(),
        error: Some(e.words().to_owned()),
        history,
    }
}

fn view_rows(h: &History) -> Vec<HistoryRow> {
    h.rows()
        .iter()
        .map(|r| HistoryRow {
            expr: r.expr.clone(),
            result: r.result.clone(),
        })
        .collect()
}

fn core_rows(rows: &[HistoryRow]) -> Vec<calc::HistoryRow> {
    rows.iter()
        .map(|r| calc::HistoryRow {
            expr: r.expr.clone(),
            result: r.result.clone(),
        })
        .collect()
}

fn unit_groups() -> Vec<UnitGroup> {
    CATEGORIES
        .iter()
        .map(|(view, engine)| UnitGroup {
            category: *view,
            units: calc::units(*engine)
                .iter()
                .map(|u| UnitView {
                    id: u.id.to_owned(),
                    label: u.label.to_owned(),
                })
                .collect(),
        })
        .collect()
}

/// The saved state, if there is one we can trust: a regular file of sensible
/// size that parses, with every limit `decode` holds a page to.
fn read_state(file: &Path) -> Option<CalcState> {
    let meta = fs::symlink_metadata(file).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let s: CalcState = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    let long = |t: &str| t.chars().count() > MAX_CALC_EXPR_CHARS;
    if s.history.len() > MAX_CALC_HISTORY
        || s.history.iter().any(|r| long(&r.expr) || long(&r.result))
    {
        return None;
    }
    if let Some(c) = &s.convert
        && [&c.from, &c.to, &c.value]
            .iter()
            .any(|t| t.chars().count() > 64)
    {
        return None;
    }
    Some(s)
}

/// Writes `bytes` to `file` through a temporary file in the same folder, so a
/// cut at any moment leaves the old file or the new one. Folders 0700, file 0600.
pub(crate) fn write_private(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = file
        .parent()
        .ok_or_else(|| std::io::Error::other("no folder"))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let tmp = file.with_extension("json.tmp");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(&tmp, file)
}

/// The backend `pikko-app calculator` runs.
pub struct Calculator {
    core: CalculatorCore,
}

impl Default for Calculator {
    fn default() -> Self {
        Self::new()
    }
}

impl Calculator {
    pub fn new() -> Self {
        let home = gtk4::glib::home_dir();
        let xdg = std::env::var("XDG_STATE_HOME").ok();
        Calculator {
            core: CalculatorCore::new(state_file(xdg.as_deref(), &home), &numeric_locale()),
        }
    }
}

#[async_trait(?Send)]
impl AppBackend for Calculator {
    fn app(&self) -> AppId {
        AppId::Calculator
    }

    async fn handle(&self, call: AppCall, _ctx: &AppCtx) -> Result<Value, String> {
        self.core.call(call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pikko_app_bridge::{CalcTab, ConvertState};

    fn core(locale: &str) -> (tempfile::TempDir, CalculatorCore) {
        let dir = tempfile::tempdir().unwrap();
        let file = state_file(
            Some(dir.path().to_str().unwrap()),
            Path::new("/nonexistent"),
        );
        (dir, CalculatorCore::new(file, locale))
    }

    fn eval(c: &CalculatorCore, expr: &str) -> Value {
        c.call(AppCall::CalcEval {
            expr: expr.into(),
            mode: EvalMode::Standard,
            angle: Angle::Degrees,
        })
        .unwrap()
    }

    fn state(history: Vec<HistoryRow>) -> CalcState {
        CalcState {
            mode: CalcTab::Scientific,
            angle: Angle::Radians,
            history,
            convert: Some(ConvertState {
                category: ConvCategory::Length,
                from: "km".into(),
                to: "mi".into(),
                value: "10".into(),
            }),
        }
    }

    #[test]
    fn eval_answers_in_text_with_the_locale_grouping() {
        let (_d, indian) = core("en_IN.UTF-8");
        let r = eval(&indian, "18500÷4");
        assert_eq!(r["text"], "4,625");
        assert_eq!(r["error"], Value::Null);
        assert_eq!(eval(&indian, "12345678+0")["text"], "1,23,45,678");
        let (_d, western) = core("en_US.UTF-8");
        assert_eq!(eval(&western, "12345678+0")["text"], "12,345,678");
        let g = western.call(AppCall::CalcGrouping).unwrap();
        assert_eq!(g["grouping"], "western");
        let g = indian.call(AppCall::CalcGrouping).unwrap();
        assert_eq!(g["grouping"], "indian");
    }

    #[test]
    fn errors_are_words_and_not_history() {
        let (_d, c) = core("");
        let r = eval(&c, "1÷0");
        assert_eq!(r["text"], "");
        assert_eq!(r["error"], "Cannot divide by zero");
        assert_eq!(r["history"].as_array().unwrap().len(), 0);
        let r = eval(&c, "rm -rf /");
        assert_eq!(r["error"], "That isn't a sum I can read");
    }

    #[test]
    fn history_is_kept_here_newest_first_and_capped_at_30() {
        let (_d, c) = core("");
        for i in 0..35 {
            eval(&c, &format!("{i}+1"));
        }
        let r = eval(&c, "1+1");
        let rows = r["history"].as_array().unwrap();
        assert_eq!(rows.len(), 30);
        assert_eq!(rows[0]["expr"], "1+1");
        assert_eq!(rows[0]["result"], "2");
        assert_eq!(rows[1]["expr"], "34+1");
    }

    #[test]
    fn convert_answers_both_ways() {
        let (_d, c) = core("");
        let km_to_mi = c
            .call(AppCall::CalcConvert {
                category: ConvCategory::Length,
                from: "km".into(),
                to: "mi".into(),
                value: "10".into(),
            })
            .unwrap();
        assert_eq!(km_to_mi["text"], "6.21371192237");
        let bad = c
            .call(AppCall::CalcConvert {
                category: ConvCategory::Length,
                from: "km".into(),
                to: "furlong".into(),
                value: "10".into(),
            })
            .unwrap();
        assert!(bad["error"].is_string());
    }

    #[test]
    fn state_is_saved_and_comes_back_after_a_restart() {
        let (d, c) = core("");
        eval(&c, "6×7");
        let rows = c.rows();
        c.call(AppCall::CalcSaveState {
            state: state(rows.clone()),
        })
        .unwrap();
        let file = state_file(Some(d.path().to_str().unwrap()), Path::new("/x"));
        assert!(file.is_file());
        // A new process: a new core on the same file.
        let again = CalculatorCore::new(file.clone(), "");
        let loaded = again.call(AppCall::CalcLoadState).unwrap();
        let reply: CalcLoadReply = serde_json::from_value(loaded).unwrap();
        let s = reply.state.expect("the state came back");
        assert_eq!(s.mode, CalcTab::Scientific);
        assert_eq!(s.angle, Angle::Radians);
        assert_eq!(s.history, rows);
        assert_eq!(s.history[0].result, "42");
        assert_eq!(s.convert.unwrap().to, "mi");
        // ... and its history is the one new sums are added to.
        let r = eval(&again, "1+1");
        assert_eq!(r["history"].as_array().unwrap().len(), 2);
        assert_eq!(reply.units.len(), 7);
        assert!(reply.units[0].units.iter().any(|u| u.id == "km"));
    }

    #[test]
    fn first_start_has_no_state() {
        let (_d, c) = core("");
        let reply: CalcLoadReply =
            serde_json::from_value(c.call(AppCall::CalcLoadState).unwrap()).unwrap();
        assert!(reply.state.is_none());
    }

    #[test]
    fn a_reload_in_the_same_process_keeps_new_history() {
        let (_d, c) = core("");
        c.call(AppCall::CalcSaveState {
            state: state(vec![]),
        })
        .unwrap();
        eval(&c, "2+2");
        let reply: CalcLoadReply =
            serde_json::from_value(c.call(AppCall::CalcLoadState).unwrap()).unwrap();
        assert_eq!(reply.state.unwrap().history[0].result, "4");
    }

    #[test]
    fn clearing_is_one_save() {
        let (_d, c) = core("");
        eval(&c, "2+2");
        c.call(AppCall::CalcSaveState {
            state: state(vec![]),
        })
        .unwrap();
        let r = eval(&c, "3+3");
        assert_eq!(r["history"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_bad_or_hostile_state_file_is_ignored() {
        for text in [
            "not json".to_owned(),
            r#"{"mode":"currency","angle":"degrees","history":[]}"#.to_owned(),
            r#"{"mode":"standard","angle":"degrees","history":[],"extra":1}"#.to_owned(),
            format!(
                r#"{{"mode":"standard","angle":"degrees","history":[{{"expr":"{}","result":"1"}}]}}"#,
                "1".repeat(401)
            ),
            " ".repeat(70_000),
        ] {
            let (d, c) = core("");
            let file = state_file(Some(d.path().to_str().unwrap()), Path::new("/x"));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, &text).unwrap();
            let reply: CalcLoadReply =
                serde_json::from_value(c.call(AppCall::CalcLoadState).unwrap()).unwrap();
            assert!(reply.state.is_none(), "{}", &text[..text.len().min(60)]);
        }
    }

    #[test]
    fn a_state_file_that_is_a_symlink_is_not_followed() {
        let (d, c) = core("");
        let file = state_file(Some(d.path().to_str().unwrap()), Path::new("/x"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let real = d.path().join("elsewhere.json");
        fs::write(
            &real,
            r#"{"mode":"scientific","angle":"degrees","history":[]}"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(&real, &file).unwrap();
        let reply: CalcLoadReply =
            serde_json::from_value(c.call(AppCall::CalcLoadState).unwrap()).unwrap();
        assert!(reply.state.is_none());
    }

    #[test]
    fn the_file_is_private_and_written_whole() {
        use std::os::unix::fs::PermissionsExt;
        let (d, c) = core("");
        c.call(AppCall::CalcSaveState {
            state: state(vec![]),
        })
        .unwrap();
        let file = state_file(Some(d.path().to_str().unwrap()), Path::new("/x"));
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        assert!(!file.with_extension("json.tmp").exists());
        assert!(serde_json::from_str::<CalcState>(&fs::read_to_string(&file).unwrap()).is_ok());
    }

    #[test]
    fn the_state_path_follows_xdg_state_home_or_home() {
        let home = Path::new("/home/ann");
        assert_eq!(
            state_file(None, home),
            Path::new("/home/ann/.local/state/pikko/apps/calculator.json")
        );
        assert_eq!(
            state_file(Some("/data/state"), home),
            Path::new("/data/state/pikko/apps/calculator.json")
        );
        // A relative XDG_STATE_HOME is not honoured (the spec says so).
        assert_eq!(
            state_file(Some("state"), home),
            Path::new("/home/ann/.local/state/pikko/apps/calculator.json")
        );
    }

    #[test]
    fn other_namespaces_are_not_this_backends_business() {
        let (_d, c) = core("");
        assert!(c.call(AppCall::AppReady).is_err());
    }
}
