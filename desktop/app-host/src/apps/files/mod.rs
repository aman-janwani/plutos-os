//! Files' Rust side: listing, operations, the Bin, undo, preview, search and
//! "Ask Files". The page holds tokens only; every token is resolved here, the
//! path is made canonical and checked with `Roots::contains` before anything
//! is read, written or opened (design 8: symlinks that leave home and drives
//! are listed with a mark and refused).
//!
//! Nothing blocks the main loop: listing, copying, moving, trashing and
//! opening use GIO's async calls; the bounded search and the image decode run
//! on a worker thread; agentd's client runs on its own small runtime.

use std::cell::{OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use async_trait::async_trait;
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use pikko_app_bridge::roots::Roots;
use pikko_app_bridge::token::TokenTable;
use pikko_app_bridge::{AppAgentReply, AppCall, AppId, FileResultView, FilesDone};
use pikko_apps_core::files::UndoStack;
use pikko_ipc::{Request, Response};
use pikko_shell_core::dock::{MAX_CARD_MESSAGE, card_text};
use pikko_web_host::scheme::Dynamic;
use serde_json::Value;
use tokio::runtime::Runtime;

use crate::agentcard::card_from_response;
use crate::backend::{AppBackend, AppCtx, AppShared, TokenTarget};

mod bin;
pub mod drives;
mod list;
pub mod network;
mod ops;
pub mod passwd;
mod preview;
pub mod trash;
mod zip;

use drives::{DriveSource, GioDrives, Hub, MediaDirs};
use trash::{GioTrash, TrashStore};

/// The words for each way a token can fail.
pub const NOT_THERE: &str = "That item isn't there any more.";
pub const LINK_OUTSIDE: &str = "That link leads outside your files.";
pub const OUTSIDE: &str = "That isn't in your files or drives.";
pub const NOT_A_FOLDER: &str = "That isn't a folder.";

/// How a token's path is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// The thing the path leads to (listing, opening, previewing, a
    /// destination): links are followed, and the end must be inside.
    Target,
    /// The item itself (copy, cut, move, drag): the folder it is in must be
    /// inside, and a link must lead inside.
    Item,
    /// The item itself, even a link that leads outside (only Trash and
    /// Rename of the link itself).
    Link,
}

/// The most results `FilesAsk` turns into tokens.
const MAX_ASK_RESULTS: usize = 200;

pub struct Files {
    trash: Rc<dyn TrashStore>,
    undo: Rc<RefCell<UndoStack>>,
    list: list::Cursor,
    /// The items the last "Empty Bin" question was about.
    empty_ask: RefCell<Option<Vec<String>>>,
    thumbs: Rc<RefCell<preview::Thumbs>>,
    /// agentd's client runs here; made at the first use.
    runtime: OnceCell<Runtime>,
    drive_source: Rc<dyn DriveSource>,
    media_dirs: MediaDirs,
    /// Drives and network folders; made at the first call, when the
    /// process's shared state is at hand.
    hub: OnceCell<Rc<Hub>>,
    /// What runs in the background, for every window.
    jobs: Rc<zip::Jobs>,
}

impl Files {
    pub fn new() -> Files {
        Files::with_trash(Rc::new(GioTrash))
    }

    pub fn with_trash(trash: Rc<dyn TrashStore>) -> Files {
        let user = glib::user_name().to_string_lossy().into_owned();
        Files::with_parts(trash, Rc::new(GioDrives), MediaDirs::for_user(&user))
    }

    /// Another source of drives and another place they are mounted (tests).
    pub fn with_parts(
        trash: Rc<dyn TrashStore>,
        drive_source: Rc<dyn DriveSource>,
        media_dirs: MediaDirs,
    ) -> Files {
        let undo = Rc::<RefCell<UndoStack>>::default();
        Files {
            trash,
            jobs: Rc::new(zip::Jobs::new(undo.clone(), zip::Jobs::file())),
            undo,
            list: list::Cursor::default(),
            empty_ask: RefCell::new(None),
            thumbs: Rc::new(RefCell::new(preview::Thumbs::default())),
            runtime: OnceCell::new(),
            drive_source,
            media_dirs,
            hub: OnceCell::new(),
        }
    }

    /// The drive code, started at the first call. Every call also tells it
    /// about its window's tokens, so an unplugged drive's can be dropped.
    pub(crate) fn hub(&self, ctx: &AppCtx) -> &Rc<Hub> {
        let hub = self.start_hub(&ctx.shared);
        hub.register(&ctx.tokens);
        hub
    }

    fn start_hub(&self, shared: &Rc<AppShared>) -> &Rc<Hub> {
        self.hub.get_or_init(|| {
            let jobs = self.jobs.clone();
            Hub::new(
                self.drive_source.clone(),
                self.media_dirs.clone(),
                shared.clone(),
                Box::new(move |drive| jobs.drive_gone(drive)),
            )
        })
    }

    fn rt(&self) -> Result<&Runtime, String> {
        if self.runtime.get().is_none() {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("pikko-agent")
                .enable_all()
                .build()
                .map_err(|_| "I couldn't reach Plutos's assistant.".to_owned())?;
            let _ = self.runtime.set(rt);
        }
        self.runtime
            .get()
            .ok_or_else(|| "I couldn't reach Plutos's assistant.".to_owned())
    }

    /// Asks agentd for files and turns its answer into what Files shows.
    async fn ask(&self, text: String, ctx: &AppCtx) -> Result<AppAgentReply, String> {
        let client = ctx.agent.clone();
        let asked = self
            .rt()?
            .spawn(async move {
                client
                    .ask_accepting(&text, vec!["file_results".to_owned()], |_| {})
                    .await
            })
            .await
            .unwrap_or(Err(pikko_shell_core::agent::AgentDown));
        Ok(match asked {
            Err(_) => card_from_response(
                &Response::Error {
                    message: String::new(),
                },
                true,
            ),
            Ok(Response::FileResults {
                message,
                files,
                place,
            }) => {
                let (results, hidden) = file_results(&files, ctx);
                AppAgentReply::Files {
                    message: card_text(&message, MAX_CARD_MESSAGE),
                    place,
                    results,
                    hidden,
                }
            }
            Ok(other) => card_from_response(&other, false),
        })
    }

    /// Ejects a drive, or disconnects a network folder.
    async fn eject(&self, hub: &Rc<Hub>, ctx: &AppCtx, token: &str) -> Result<FilesDone, String> {
        let target = ctx.tokens.borrow().get(token).cloned();
        let message = match target {
            Some(TokenTarget::Uri(uri)) => {
                network::disconnect(self, ctx, &uri).await?;
                "Disconnected."
            }
            _ => {
                hub.eject(ctx, token).await?;
                "You can unplug it now."
            }
        };
        Ok(FilesDone {
            message: message.to_owned(),
            count: 1,
            failed: 0,
            undoable: false,
        })
    }

    /// Approve, decline or undo one thing agentd asked about or did.
    async fn agent_request(&self, req: Request, ctx: &AppCtx) -> Result<AppAgentReply, String> {
        let client = ctx.agent.clone();
        let answered = self
            .rt()?
            .spawn(async move {
                match req {
                    // By id: agentd (protocol 2+) undoes exactly this change.
                    Request::Undo {
                        change_id: Some(id),
                    } => client.undo(id, false).await,
                    other => client.call(other).await,
                }
            })
            .await
            .unwrap_or(Err(pikko_shell_core::agent::AgentDown));
        Ok(match answered {
            Err(_) => card_from_response(
                &Response::Error {
                    message: String::new(),
                },
                true,
            ),
            Ok(r) => card_from_response(&r, false),
        })
    }
}

impl Default for Files {
    fn default() -> Self {
        Files::new()
    }
}

/// agentd's paths as tokens: each is made canonical and kept only when it is
/// inside home or a drive. The count of the others is `hidden`.
fn file_results(files: &[pikko_ipc::FileHit], ctx: &AppCtx) -> (Vec<FileResultView>, u32) {
    let mut out = Vec::new();
    let mut hidden = 0u32;
    for hit in files {
        // agentd's paths are absolute; a relative one is not trusted.
        let canon = Path::new(&hit.path)
            .is_absolute()
            .then(|| std::fs::canonicalize(&hit.path).ok())
            .flatten();
        let Some(canon) = canon else {
            hidden = hidden.saturating_add(1);
            continue;
        };
        if !ctx.roots.contains(&canon) {
            hidden = hidden.saturating_add(1);
            continue;
        }
        if out.len() >= MAX_ASK_RESULTS {
            continue;
        }
        let name = canon
            .file_name()
            .map(pikko_apps_core::files::display_name)
            .unwrap_or_default();
        let folder = canon
            .parent()
            .map(|p| list::folder_text(&ctx.roots, p))
            .unwrap_or_default();
        let token = ctx.tokens.borrow_mut().issue(TokenTarget::Path(canon));
        out.push(FileResultView {
            token,
            name,
            folder,
            size: hit.size,
            modified: hit.modified,
        });
    }
    (out, hidden)
}

/// The path a token stands for, checked as `via` says. Errors are the words
/// for the person.
pub fn resolve(ctx: &AppCtx, token: &str, via: Via) -> Result<PathBuf, String> {
    let target = ctx
        .tokens
        .borrow()
        .get(token)
        .cloned()
        .ok_or_else(|| NOT_THERE.to_owned())?;
    let raw = match target {
        TokenTarget::Path(p) => p,
        TokenTarget::Place(name) => place_path(&ctx.roots, &name)?,
        // A network folder: gvfs shows it as a folder of its own, and the
        // person asked for it, so it is not held to home and drives by
        // path (it is a root once connected, `Hub::add_remote`).
        TokenTarget::Uri(u) => gio::File::for_uri(&u)
            .path()
            .ok_or_else(|| NOT_THERE.to_owned())?,
    };
    check(&ctx.roots, &raw, via)
}

/// The file a launch argument names.
fn path_of(target: &TokenTarget) -> Option<PathBuf> {
    match target {
        TokenTarget::Path(p) => Some(p.clone()),
        TokenTarget::Uri(u) => gio::File::for_uri(u).path(),
        TokenTarget::Place(_) => None,
    }
}

/// What the page is told about how its window was asked for (`app_ready`):
/// the place (`--place`), the folder a launch argument names (as a token) and
/// a notice when that argument is outside home and drives (ruling 8: Files
/// then shows Home). Only the first argument is used.
///
/// A zip is chosen in its folder and its contents shown, and nothing more: a
/// file from another program is looked at first. One that Files can't show
/// the folder of comes with the name of the place its files would go
/// (`into`), and no notice.
pub async fn launch_view(
    launch: &crate::window::Launch,
    roots: &Roots,
    tokens: &RefCell<TokenTable<TokenTarget>>,
) -> Value {
    let mut folder: Option<String> = None;
    let mut notice: Option<&str> = None;
    let mut chosen = Value::Null;
    if let Some(first) = launch.targets.first() {
        let raw = path_of(first);
        match raw.as_deref().map(|p| check(roots, p, Via::Target)) {
            Some(Ok(canon)) => {
                // A file opens its folder.
                let dir = if canon.is_dir() {
                    Some(canon.clone())
                } else {
                    canon.parent().map(Path::to_path_buf)
                };
                match dir.filter(|d| roots.contains(d)) {
                    Some(d) => {
                        folder = Some(tokens.borrow_mut().issue(TokenTarget::Path(d)));
                        if zip::is_zip(&canon).await {
                            let entry = ops::entry_at(tokens, &canon);
                            chosen = serde_json::json!({ "entry": entry, "into": null });
                        }
                    }
                    None => notice = Some(NOT_A_FOLDER_HERE),
                }
            }
            _ => {
                let file = raw.as_deref().and_then(zip::outside);
                if let (Some(raw), Some(file)) = (raw, file)
                    && zip::is_zip(&file).await
                {
                    let mut entry = ops::entry_at(tokens, &raw);
                    // The launch argument's own token: `Source` takes no other.
                    entry.token = tokens.borrow_mut().issue(first.clone());
                    let into = zip::landing(roots).1;
                    chosen = serde_json::json!({ "entry": entry, "into": into });
                } else {
                    notice = Some(NOT_A_FOLDER_HERE);
                }
            }
        }
    }
    serde_json::json!({
        "place": launch.place.map(|p| p.name()),
        "folder": folder,
        "notice": notice,
        "zip": chosen,
    })
}

/// Shown when a launch argument is not a folder Files can show.
pub const NOT_A_FOLDER_HERE: &str = "That folder isn't in your files or drives.";

/// The folder a named place is, when it is one.
fn place_path(roots: &Roots, name: &str) -> Result<PathBuf, String> {
    match name {
        "home" => Ok(roots.home.clone()),
        _ => Err(NOT_A_FOLDER.to_owned()),
    }
}

fn is_link(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// `raw` made canonical (for `Via::Target`) or its folder made canonical (for
/// the item itself), and checked against the roots.
pub fn check(roots: &Roots, raw: &Path, via: Via) -> Result<PathBuf, String> {
    match via {
        Via::Target => {
            let canon = std::fs::canonicalize(raw).map_err(|_| NOT_THERE.to_owned())?;
            if roots.contains(&canon) {
                Ok(canon)
            } else if is_link(raw) {
                Err(LINK_OUTSIDE.to_owned())
            } else {
                Err(OUTSIDE.to_owned())
            }
        }
        Via::Item | Via::Link => {
            let name = raw.file_name().ok_or_else(|| OUTSIDE.to_owned())?;
            let parent = raw.parent().ok_or_else(|| OUTSIDE.to_owned())?;
            let parent = std::fs::canonicalize(parent).map_err(|_| NOT_THERE.to_owned())?;
            if !roots.contains(&parent) {
                return Err(OUTSIDE.to_owned());
            }
            let item = parent.join(name);
            let meta = std::fs::symlink_metadata(&item).map_err(|_| NOT_THERE.to_owned())?;
            if via == Via::Item && meta.file_type().is_symlink() {
                // A dangling link points at nothing outside; one that leads
                // out of the roots is refused.
                if let Ok(end) = std::fs::canonicalize(&item)
                    && !roots.contains(&end)
                {
                    return Err(LINK_OUTSIDE.to_owned());
                }
            }
            Ok(item)
        }
    }
}

fn to_value<T: serde::Serialize>(v: &T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

#[async_trait(?Send)]
impl AppBackend for Files {
    fn app(&self) -> AppId {
        AppId::Files
    }

    fn dynamic(&self) -> Option<Dynamic> {
        Some(preview::dynamic(self.thumbs.clone()))
    }

    fn starting(&self, shared: &Rc<AppShared>) {
        // Without the drives, a file on a stick would count as outside.
        self.start_hub(shared);
    }

    async fn handle(&self, call: AppCall, ctx: &AppCtx) -> Result<Value, String> {
        // Looks at the drives first (the first call starts the watch).
        let hub = self.hub(ctx).clone();
        self.jobs.tidy();
        match call {
            AppCall::FilesDrives => to_value(&hub.views(ctx)),
            AppCall::FilesMount { token } => to_value(&hub.mount(ctx, &token).await?),
            AppCall::FilesEject { token } => to_value(&self.eject(&hub, ctx, &token).await?),
            AppCall::FilesConnect { address } => {
                to_value(&network::connect(self, ctx, &address).await?)
            }
            AppCall::AgentAsk { text } => to_value(&self.ask(text, ctx).await?),
            AppCall::AgentApprove { id } => {
                to_value(&self.agent_request(Request::Approve { id }, ctx).await?)
            }
            AppCall::AgentDecline { id } => {
                to_value(&self.agent_request(Request::Decline { id }, ctx).await?)
            }
            AppCall::AgentUndo { change_id } => to_value(
                &self
                    .agent_request(
                        Request::Undo {
                            change_id: Some(change_id),
                        },
                        ctx,
                    )
                    .await?,
            ),
            AppCall::FilesPlaces => to_value(&list::places(ctx)),
            AppCall::FilesList { token, offset } => {
                to_value(&list::list(self, ctx, &token, offset).await?)
            }
            AppCall::FilesSearch { token, text } => {
                to_value(&list::search(ctx, &token, &text).await?)
            }
            AppCall::FilesSmart { which } => to_value(&list::smart(ctx, which).await?),
            AppCall::FilesOpen { token } => to_value(&ops::open(ctx, &token).await?),
            AppCall::FilesOpenWithList { token } => {
                to_value(&ops::open_with_list(ctx, &token).await?)
            }
            AppCall::FilesOpenWith { token, desktop_id } => {
                to_value(&ops::open_with(ctx, &token, &desktop_id).await?)
            }
            AppCall::FilesNewFolder { parent, name } => {
                to_value(&ops::new_folder(self, ctx, &parent, &name)?)
            }
            AppCall::FilesRename { token, name } => {
                to_value(&ops::rename(self, ctx, &token, &name).await?)
            }
            AppCall::FilesClipboardSet { items, mode } => {
                ops::hold(ctx, &items, mode, ops::Slot::Clipboard)?;
                Ok(Value::Null)
            }
            AppCall::FilesPaste { dest } => to_value(&ops::paste(self, ctx, &dest).await?),
            AppCall::FilesDragStart { items, mode } => {
                ops::hold(ctx, &items, mode, ops::Slot::Drag)?;
                Ok(Value::Null)
            }
            AppCall::FilesDrop { dest, copy } => {
                to_value(&ops::drop_on(self, ctx, &dest, copy).await?)
            }
            AppCall::FilesDragEnd => {
                ctx.shared.drag.borrow_mut().take();
                Ok(Value::Null)
            }
            AppCall::FilesTrash { tokens } => to_value(&ops::trash(self, ctx, &tokens).await?),
            AppCall::FilesDeleteForever { tokens } => {
                to_value(&bin::delete_forever(self, ctx, &tokens).await?)
            }
            AppCall::FilesUndo => to_value(&ops::undo(self, ctx).await?),
            AppCall::FilesBinList => to_value(&bin::list(self, ctx).await?),
            AppCall::FilesBinRestore { token } => to_value(&bin::restore(self, ctx, &token).await?),
            AppCall::FilesBinEmptyRequest => to_value(&bin::empty_request(self).await?),
            AppCall::FilesBinEmptyConfirm => to_value(&bin::empty_confirm(self).await?),
            AppCall::FilesPreview { token } => {
                to_value(&preview::preview(self, ctx, &token).await?)
            }
            AppCall::FilesZipLook { token } => to_value(&zip::look(self, ctx, &token).await?),
            AppCall::FilesZipLookStop => {
                self.jobs.stop_look(ctx.win_id);
                Ok(Value::Null)
            }
            AppCall::FilesZipExtract { token, anyway } => {
                to_value(&zip::extract(self, ctx, &token, zip::To::Beside, anyway).await?)
            }
            AppCall::FilesZipExtractTo { token, anyway } => {
                to_value(&zip::extract(self, ctx, &token, zip::To::Picked, anyway).await?)
            }
            AppCall::FilesCompress { tokens } => to_value(&zip::compress(self, ctx, &tokens)?),
            AppCall::FilesJobs => to_value(&self.jobs.view(ctx)),
            AppCall::FilesJobCancel { job } => {
                self.jobs.cancel(job);
                Ok(Value::Null)
            }
            AppCall::FilesJobUndo { job } => to_value(&zip::undo(self, ctx, job).await?),
            _ => Err("This app can't do that.".to_owned()),
        }
    }
}
