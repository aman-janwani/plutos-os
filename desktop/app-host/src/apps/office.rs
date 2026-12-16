//! The Office backend: one app for documents, spreadsheets and presentations.
//!
//! The window's page (Home and the tab bar) hosts each open file's editor,
//! the existing Docs, Sheets or Slides page, in its own frame. This backend
//! holds the three editors' backends and hands each call to the right one by
//! its namespace, so none of them changed. A tab is told apart by the number
//! the page puts on the call (`AppEnvelope::tab`); the window turns it into a
//! session number of its own (`session_id`), which is all the editors' modules
//! key their one-document-per-window state by.
//!
//! What lives here besides routing: which kind a file is (by name only), the
//! Home page's recent files, the window's open-file requests (a second launch
//! of `pikko-app office`, or of the `docs`, `sheets`, `slides` aliases, reaches
//! the first), and the rules for what a tab may call.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use async_trait::async_trait;
use pikko_app_bridge::token::TokenTable;
use pikko_app_bridge::{AppCall, AppId, AppNs};
use pikko_apps_common::dialogs::{GtkChooser, open_token};
use pikko_apps_common::tokens::{issue_existing, resolve_path};
use pikko_web_host::scheme::Dynamic;
use serde_json::{Value, json};

use crate::apps::docs::DocsApp;
use crate::apps::sheets::SheetsApp;
use crate::apps::slides::SlidesApp;
use crate::backend::{AppBackend, AppCtx, TokenTarget};
use crate::window::Launch;

const NOT_ALLOWED: &str = "This app can't do that.";
const WRONG_TAB: &str = "This tab can't do that.";

/// What a file is, by its name and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Doc,
    Sheet,
    Slides,
}

impl Kind {
    /// The word the page uses.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Doc => "doc",
            Kind::Sheet => "sheet",
            Kind::Slides => "slides",
        }
    }
}

/// Pikko's own formats first, then what each editor hands off to OnlyOffice.
const DOC_EXT: &[&str] = &["pikkodoc", "docx", "doc", "odt", "rtf"];
const SHEET_EXT: &[&str] = &["pikkosheet", "xlsx", "xls", "ods", "csv"];
const SLIDES_EXT: &[&str] = &["pikkoslides", "pptx", "ppt", "odp"];

/// Every extension the Office open dialog offers.
pub fn open_extensions() -> Vec<&'static str> {
    DOC_EXT
        .iter()
        .chain(SHEET_EXT)
        .chain(SLIDES_EXT)
        .copied()
        .collect()
}

/// The kind of a file name (its extension, in any case), if it is one Office opens.
pub fn kind_of_path(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    [
        (Kind::Doc, DOC_EXT),
        (Kind::Sheet, SHEET_EXT),
        (Kind::Slides, SLIDES_EXT),
    ]
    .into_iter()
    .find(|(_, list)| list.contains(&ext.as_str()))
    .map(|(k, _)| k)
}

/// What a command-line word of the old apps means: the kind of the blank file
/// to start when no file was given. `office` itself starts on Home.
pub fn alias_kind(word: &str) -> Option<Kind> {
    match word {
        "docs" => Some(Kind::Doc),
        "sheets" => Some(Kind::Sheet),
        "slides" => Some(Kind::Slides),
        _ => None,
    }
}

/// What a window does with a launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// No window yet: make one.
    NewWindow,
    /// A window is up and nothing was asked for: bring it forward.
    Present,
    /// A window is up and files (or a new file) were asked for: send them to
    /// it as new tabs, or to the tab that already has them, and bring it forward.
    Forward,
}

/// Single-instance routing. There is only ever one Office window; a second
/// launch, from Files' double-click, `xdg-open` or an old shortcut, joins it.
pub fn route(has_window: bool, launch: &Launch) -> Route {
    if !has_window {
        Route::NewWindow
    } else if launch.targets.is_empty() && launch.new_kind.is_none() {
        Route::Present
    } else {
        Route::Forward
    }
}

/// The tokens and kinds of a launch's files: what the page opens as tabs.
/// A file that is not a path, or not a kind Office opens, comes with no kind
/// (the page says it can't open it).
pub fn open_items(targets: &[TokenTarget], tokens: &mut TokenTable<TokenTarget>) -> Vec<Value> {
    targets
        .iter()
        .filter_map(|t| match t {
            TokenTarget::Path(p) => Some((t, p)),
            _ => None,
        })
        .take(8)
        .map(|(t, p)| {
            json!({
                "token": tokens.issue(t.clone()),
                "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                "kind": kind_of_path(p).map(Kind::word),
            })
        })
        .collect()
}

/// The page's view of a launch: `{ open: [...], new: kind or null }`.
pub fn launch_view(launch: &Launch, tokens: &mut TokenTable<TokenTarget>) -> Value {
    json!({
        "open": open_items(&launch.targets, tokens),
        "new": launch.new_kind.map(Kind::word),
    })
}

/// The editor session number of a tab. The editors' modules know one document
/// per number, and the window numbers are small, so tabs of different windows
/// (there is one window, but the rule needs no such luck) never meet. The
/// Home page, which is no tab, has `tab` 255.
pub fn session_id(win_id: u32, tab: Option<u8>) -> u32 {
    (win_id << 8) | u32::from(tab.unwrap_or(0xff))
}

/// The PAP source a page's calls belong to: Office's own page (Home's side)
/// is source 0 and tab `t`'s editor is source `t + 1`, so each has its own
/// part of the window's tree (see `pikko_web_host::pap::Layout`).
pub fn pap_source(tab: Option<u8>) -> u16 {
    tab.map_or(0, |t| u16::from(t) + 1)
}

/// The tab whose editor is PAP source `source` (`None`: Office's own page).
pub fn tab_of_pap_source(source: u16) -> Option<u8> {
    source.checked_sub(1).and_then(|t| u8::try_from(t).ok())
}

/// Whether a call from a tab may go ahead, and which editor the tab is bound to.
/// A tab is the editor of the first kind it calls and no other; the Home page
/// (no tab) may make Office's own calls and the one Docs call that makes a
/// document from a sentence. `bound` is what the tab was bound to before.
pub fn tab_allows(
    tab: Option<u8>,
    ns: AppNs,
    bound: Option<AppNs>,
    call: &AppCall,
) -> Result<Option<AppNs>, &'static str> {
    let editor = matches!(ns, AppNs::Docs | AppNs::Sheets | AppNs::Slides);
    match (tab, ns) {
        (_, AppNs::App) => Ok(bound),
        (None, AppNs::Office) => Ok(None),
        (None, AppNs::Docs) if matches!(call, AppCall::DocsMakeFromPrompt { .. }) => Ok(None),
        (None, _) => Err(WRONG_TAB),
        (Some(_), AppNs::Office) => Err(WRONG_TAB),
        (Some(_), _) if editor => match bound {
            None => Ok(Some(ns)),
            Some(b) if b == ns => Ok(Some(b)),
            Some(_) => Err(WRONG_TAB),
        },
        _ => Err(NOT_ALLOWED),
    }
}

// ---- Home's recent files --------------------------------------------------

/// How many recent files Home lists.
pub const RECENT_MAX: usize = 24;
const SCAN_DEPTH: usize = 3;
const SCAN_ENTRIES: usize = 4000;
const SCAN_TIME: Duration = Duration::from_millis(250);

/// A file Home may list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    pub path: PathBuf,
    pub kind: Kind,
    /// Unix seconds.
    pub modified: i64,
}

/// The newest Pikko documents, spreadsheets and presentations under `home`:
/// a bounded look (three folders deep, 4000 entries, a quarter of a second),
/// no dot-folders, no links followed. Office files from elsewhere (an Excel
/// file) are not listed: Home is for what Pikko made.
pub fn scan_recent(home: &Path, max: usize) -> Vec<Recent> {
    let start = Instant::now();
    let mut seen = 0usize;
    let mut out: Vec<Recent> = Vec::new();
    let mut queue = std::collections::VecDeque::from([(home.to_path_buf(), 0usize)]);
    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            seen += 1;
            if seen > SCAN_ENTRIES || start.elapsed() > SCAN_TIME {
                queue.clear();
                break;
            }
            let name = e.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() {
                if depth + 1 < SCAN_DEPTH {
                    queue.push_back((path, depth + 1));
                }
            } else if ft.is_file()
                && let Some(kind) = pikko_kind_of(&path)
            {
                let modified = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs() as i64);
                out.push(Recent {
                    path,
                    kind,
                    modified,
                });
            }
        }
    }
    out.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    out.truncate(max);
    out
}

/// Only Pikko's own extensions.
fn pikko_kind_of(path: &Path) -> Option<Kind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "pikkodoc" => Some(Kind::Doc),
        "pikkosheet" => Some(Kind::Sheet),
        "pikkoslides" => Some(Kind::Slides),
        _ => None,
    }
}

// ---- the backend ------------------------------------------------------------

/// A hosted editor's backend, or why it could not start.
type Editor = Result<Rc<dyn AppBackend>, String>;

pub struct OfficeApp {
    docs: Editor,
    sheets: Editor,
    slides: Editor,
}

fn editor<T: AppBackend + 'static>(made: Result<T, String>) -> Editor {
    made.map(|b| Rc::new(b) as Rc<dyn AppBackend>)
}

impl Default for OfficeApp {
    fn default() -> Self {
        OfficeApp::new()
    }
}

impl OfficeApp {
    pub fn new() -> OfficeApp {
        OfficeApp {
            docs: editor(DocsApp::new()),
            sheets: editor(SheetsApp::new()),
            slides: editor(SlidesApp::new()),
        }
    }

    fn editors(&self) -> [&Editor; 3] {
        [&self.docs, &self.sheets, &self.slides]
    }

    fn editor_for(&self, ns: AppNs) -> Result<&Rc<dyn AppBackend>, String> {
        let e = match ns {
            AppNs::Docs => &self.docs,
            AppNs::Sheets => &self.sheets,
            AppNs::Slides => &self.slides,
            _ => return Err(NOT_ALLOWED.to_owned()),
        };
        e.as_ref().map_err(Clone::clone)
    }

    async fn pick_open(&self, ctx: &AppCtx) -> Result<Value, String> {
        let chooser = GtkChooser {
            parent: ctx.window.parent(),
        };
        match open_token(&chooser, ctx, "Open a file", &open_extensions()).await? {
            None => Ok(json!({ "cancelled": true })),
            Some(token) => {
                let path = resolve_path(ctx, &token)?;
                Ok(json!({
                    "token": token,
                    "name": path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    "kind": kind_of_path(&path).map(Kind::word),
                }))
            }
        }
    }

    fn recent(&self, ctx: &AppCtx) -> Value {
        let home = ctx.roots.home.clone();
        let files: Vec<Value> = scan_recent(&home, RECENT_MAX)
            .into_iter()
            .filter_map(|r| {
                let token = issue_existing(ctx, &r.path).ok()?;
                Some(json!({
                    "token": token,
                    "name": r.path.file_name()?.to_string_lossy(),
                    "kind": r.kind.word(),
                    "modified": r.modified,
                }))
            })
            .collect();
        json!({ "files": files })
    }
}

#[async_trait(?Send)]
impl AppBackend for OfficeApp {
    fn app(&self) -> AppId {
        AppId::Office
    }

    async fn handle(&self, call: AppCall, ctx: &AppCtx) -> Result<Value, String> {
        match call.namespace() {
            AppNs::Office => match call {
                AppCall::OfficeRecent => Ok(self.recent(ctx)),
                AppCall::OfficePickOpen => self.pick_open(ctx).await,
                // The window counts these itself (it must know before the
                // backend is asked); nothing is left to do here.
                AppCall::OfficeDirty { .. } => Ok(Value::Null),
                _ => Err(NOT_ALLOWED.to_owned()),
            },
            ns @ (AppNs::Docs | AppNs::Sheets | AppNs::Slides) => {
                self.editor_for(ns)?.handle(call, ctx).await
            }
            _ => Err(NOT_ALLOWED.to_owned()),
        }
    }

    /// The editors' own pages (`docs`, `sheets`, `slides`) load in frames, and
    /// they and Office's page fetch nothing: one policy for all.
    fn dynamic(&self) -> Option<Dynamic> {
        let served: Vec<Dynamic> = self
            .editors()
            .into_iter()
            .filter_map(|e| e.as_ref().ok().and_then(|b| b.dynamic()))
            .collect();
        Some(Rc::new(move |key: &str| served.iter().find_map(|d| d(key))))
    }

    /// A tab is its editor's own page in a frame.
    fn framed_pages(&self) -> &'static [&'static str] {
        &["docs", "sheets", "slides"]
    }

    fn window_title(&self) -> Option<String> {
        Some("Office".to_owned())
    }

    fn flush(&self, closing_last: bool) {
        for e in self.editors().into_iter().flatten() {
            e.flush(closing_last);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn launch(targets: Vec<TokenTarget>, new_kind: Option<Kind>) -> Launch {
        Launch {
            targets,
            new_kind,
            ..Launch::default()
        }
    }

    #[test]
    fn a_file_is_a_kind_by_its_extension_in_any_case() {
        for (name, kind) in [
            ("a.pikkodoc", Kind::Doc),
            ("b.DOCX", Kind::Doc),
            ("c.pikkosheet", Kind::Sheet),
            ("d.CSV", Kind::Sheet),
            ("e.pikkoslides", Kind::Slides),
            ("f.odp", Kind::Slides),
        ] {
            assert_eq!(kind_of_path(Path::new(name)), Some(kind), "{name}");
        }
        for name in ["g.txt", "h", "pikkodoc", ".pikkodoc.bak", "i.pdf"] {
            assert_eq!(kind_of_path(Path::new(name)), None, "{name}");
        }
    }

    #[test]
    fn the_old_command_words_are_aliases_for_a_blank_file_of_their_kind() {
        assert_eq!(alias_kind("docs"), Some(Kind::Doc));
        assert_eq!(alias_kind("sheets"), Some(Kind::Sheet));
        assert_eq!(alias_kind("slides"), Some(Kind::Slides));
        assert_eq!(alias_kind("office"), None);
        assert_eq!(alias_kind("Docs"), None);
    }

    #[test]
    fn one_window_a_second_launch_joins_it() {
        let nothing = launch(vec![], None);
        let a_file = launch(vec![TokenTarget::Path("/home/u/a.pikkodoc".into())], None);
        let blank = launch(vec![], Some(Kind::Sheet));
        assert_eq!(route(false, &nothing), Route::NewWindow);
        assert_eq!(route(false, &a_file), Route::NewWindow);
        assert_eq!(route(true, &nothing), Route::Present);
        assert_eq!(route(true, &a_file), Route::Forward);
        assert_eq!(route(true, &blank), Route::Forward);
    }

    #[test]
    fn a_launch_becomes_tokens_and_kinds_never_paths() {
        let mut tokens = TokenTable::new();
        let l = launch(
            vec![
                TokenTarget::Path("/home/u/Budget.pikkosheet".into()),
                TokenTarget::Path("/home/u/notes.txt".into()),
                TokenTarget::Uri("https://example.org/x.pikkodoc".into()),
            ],
            None,
        );
        let v = launch_view(&l, &mut tokens);
        let open = v["open"].as_array().unwrap();
        // The address is not a file the host may open: it is left out.
        assert_eq!(open.len(), 2);
        assert_eq!(open[0]["kind"], "sheet");
        assert_eq!(open[0]["name"], "Budget.pikkosheet");
        assert_eq!(open[1]["kind"], Value::Null);
        assert!(v["new"].is_null());
        let text = v.to_string();
        assert!(!text.contains("/home/u"), "{text}");
        let token = open[0]["token"].as_str().unwrap();
        assert!(tokens.get(token).is_some());
        let v = launch_view(&launch(vec![], Some(Kind::Slides)), &mut tokens);
        assert_eq!(v["new"], "slides");
    }

    #[test]
    fn pap_sources_are_home_then_one_per_tab() {
        assert_eq!(pap_source(None), 0);
        for tab in 0..pikko_app_bridge::MAX_OFFICE_TABS {
            let source = pap_source(Some(tab));
            assert_eq!(source, u16::from(tab) + 1);
            assert_eq!(tab_of_pap_source(source), Some(tab));
        }
        assert_eq!(tab_of_pap_source(0), None);
    }

    #[test]
    fn sessions_of_two_tabs_never_meet() {
        let mut seen = std::collections::HashSet::new();
        for win in [1, 2, 300] {
            for tab in (0..24).map(Some).chain([None]) {
                assert!(seen.insert(session_id(win, tab)), "{win} {tab:?}");
            }
        }
    }

    #[test]
    fn a_tab_is_the_one_editor_it_first_called() {
        let docs = AppCall::DocsNew;
        let sheets = AppCall::SheetsNew;
        // First call binds.
        assert_eq!(
            tab_allows(Some(0), AppNs::Docs, None, &docs),
            Ok(Some(AppNs::Docs))
        );
        // The same editor again is fine; another editor is not.
        assert_eq!(
            tab_allows(Some(0), AppNs::Docs, Some(AppNs::Docs), &docs),
            Ok(Some(AppNs::Docs))
        );
        assert!(tab_allows(Some(0), AppNs::Sheets, Some(AppNs::Docs), &sheets).is_err());
        // A tab may not make Office's own calls (Home's), nor any other namespace.
        assert!(tab_allows(Some(0), AppNs::Office, None, &AppCall::OfficeRecent).is_err());
        assert!(tab_allows(Some(0), AppNs::Files, None, &AppCall::StoreRefresh).is_err());
        // The host's own calls need no binding.
        assert_eq!(
            tab_allows(Some(3), AppNs::App, Some(AppNs::Sheets), &AppCall::AppReady),
            Ok(Some(AppNs::Sheets))
        );
    }

    #[test]
    fn a_tab_may_start_from_a_template_and_home_may_not() {
        use pikko_app_bridge::OfficeTemplate;
        let docs = AppCall::DocsNewFromTemplate {
            template: OfficeTemplate::Essay,
        };
        let sheets = AppCall::SheetsNewFromTemplate {
            template: OfficeTemplate::Budget,
        };
        let slides = AppCall::SlidesNewFromTemplate {
            template: OfficeTemplate::ClassPresentation,
        };
        // Each is its editor's own call: the tab binds to it, and no other editor's.
        assert_eq!(docs.namespace(), AppNs::Docs);
        assert_eq!(sheets.namespace(), AppNs::Sheets);
        assert_eq!(slides.namespace(), AppNs::Slides);
        assert_eq!(
            tab_allows(Some(2), AppNs::Docs, None, &docs),
            Ok(Some(AppNs::Docs))
        );
        assert!(tab_allows(Some(2), AppNs::Sheets, Some(AppNs::Docs), &sheets).is_err());
        // Home itself makes no file, from a template or not.
        assert!(tab_allows(None, AppNs::Docs, None, &docs).is_err());
        assert!(tab_allows(None, AppNs::Sheets, None, &sheets).is_err());
        assert!(tab_allows(None, AppNs::Slides, None, &slides).is_err());
    }

    #[test]
    fn home_may_make_office_calls_and_make_a_document_and_nothing_else() {
        assert!(tab_allows(None, AppNs::Office, None, &AppCall::OfficeRecent).is_ok());
        let make = AppCall::DocsMakeFromPrompt {
            prompt: "a letter".into(),
            sources: vec![],
        };
        assert!(tab_allows(None, AppNs::Docs, None, &make).is_ok());
        assert!(tab_allows(None, AppNs::Docs, None, &AppCall::DocsNew).is_err());
        assert!(tab_allows(None, AppNs::Sheets, None, &AppCall::SheetsNew).is_err());
        assert!(tab_allows(None, AppNs::Slides, None, &AppCall::SlidesNew).is_err());
    }

    #[test]
    fn recent_lists_pikko_files_newest_first_and_skips_the_rest() {
        let dir = std::env::temp_dir().join(format!("pikko-office-recent-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Work/deep/deeper/deepest")).unwrap();
        fs::create_dir_all(dir.join(".hidden")).unwrap();
        let mk = |rel: &str, secs: u64| {
            let p = dir.join(rel);
            fs::write(&p, b"x").unwrap();
            let t = UNIX_EPOCH + Duration::from_secs(secs);
            fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        };
        mk("old.pikkodoc", 1_000);
        mk("Work/new.pikkosheet", 3_000);
        mk("Work/deep/mid.pikkoslides", 2_000);
        mk("Work/deep/deeper/deepest/too-deep.pikkodoc", 9_000);
        mk(".hidden/secret.pikkodoc", 9_000);
        mk("budget.xlsx", 9_000);
        mk("readme.txt", 9_000);
        let got = scan_recent(&dir, RECENT_MAX);
        let names: Vec<String> = got
            .iter()
            .map(|r| r.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["new.pikkosheet", "mid.pikkoslides", "old.pikkodoc"]);
        assert_eq!(got[0].kind, Kind::Sheet);
        assert_eq!(got[0].modified, 3_000);
        assert_eq!(scan_recent(&dir, 2).len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
