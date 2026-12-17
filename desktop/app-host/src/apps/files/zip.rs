//! Zip files: what is in one, and taking its files out in the background.
//!
//! What may come out of a zip is decided in `pikko_apps_core::zips`. Here is
//! the part that needs Files: which file a token means and where its folder
//! goes, one job at a time on a worker thread, how far it is, its undo step,
//! and a list of the folders that aren't whole yet, so that what a crash
//! leaves behind is removed at the next start.
//!
//! Opening a zip only shows it, whoever opens it. Files are taken out when
//! the page asks for it, and the page asks when a person double-clicks the
//! zip, presses Enter or presses a button.
//!
//! Other programs may write to the same folders, also ones that are locked in
//! and may write nowhere else. So a job reaches everything it makes from a
//! folder it holds open, and through no link ([`Place`]).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, File, FileTimes};
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use futures_util::future::{Either, select};
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use pikko_app_bridge::roots::Roots;
use pikko_app_bridge::{ExtractReply, FilesDone, JobEnd, JobState, JobView, JobsView, ZipView};
use pikko_apps_common::notify::banner;
use pikko_apps_core::files::{UNDO_CAPACITY, UndoStack, UndoStep, display_name};
use pikko_apps_core::zips::{self, Disk, LocalTime, PART, Plan, Progress, ZipError};
use rustix::fs::{
    AtFlags, CWD, FileType, Mode, OFlags, RenameFlags, ResolveFlags, StatVfs, fstat, openat2,
    statat,
};
use rustix::io::Errno;
use uuid::Uuid;

use super::drives::Hub;
use super::ops::{self, entry_at, exists, io_words};
use super::{Files, NOT_A_FOLDER, Via, check, list, path_of, resolve};
use crate::apps::calculator::{state_file, write_private};
use crate::apps::viewer::REFUSED;
use crate::backend::{AppCtx, TokenTarget};
use crate::pick::pick_folder;
use crate::window::WindowHandle;

/// What the system calls a zip. Word files, e-books and the like are zips
/// inside too, but have names of their own.
pub const ZIP: &str = "application/zip";

pub async fn is_zip(file: &Path) -> bool {
    ops::content_type(file).await.as_deref() == Some(ZIP)
}

/// How many names the side panel shows.
const NAMES: usize = 7;
/// How often the page hears how far a job is. One that is over sooner shows
/// only its result.
const TICK: Duration = Duration::from_millis(200);
/// How many zips may wait for their turn.
const MAX_WAITING: usize = 20;
/// How many folders that aren't whole are remembered.
const MAX_PARTS: usize = 50;
/// The list of them is ours and short: a larger file isn't read.
const MAX_LIST_BYTES: u64 = 256 * 1024;

const STOPPED: &str = "Stopped. Nothing was extracted.";
const DRIVE_GONE: &str = "The drive was removed, so nothing was extracted.";
const FULL_LINE: &str = "A lot of zips are waiting already. Try again when some are done.";

fn words(e: &ZipError) -> String {
    match e {
        ZipError::Stopped => STOPPED.to_owned(),
        ZipError::Io(e) => match e.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
                "There wasn't enough room, so nothing was extracted.".to_owned()
            }
            io::ErrorKind::FileTooLarge => {
                "That disk can't hold a file this big, so nothing was extracted.".to_owned()
            }
            io::ErrorKind::NotFound => {
                "The zip or its folder isn't there any more, so nothing was extracted.".to_owned()
            }
            _ => io_words(e),
        },
        e => e.words().unwrap_or_default(),
    }
}

/// What a worker thread that ended badly counts as.
fn broken<T>(_: T) -> ZipError {
    ZipError::Io(io::Error::other("the worker thread stopped"))
}

// ------------------------------------------------------------- which zip

/// A zip, and where its files go when nobody says otherwise.
struct Source {
    file: PathBuf,
    /// Its name, as text to show.
    name: String,
    into: PathBuf,
}

impl Source {
    fn of(ctx: &AppCtx, token: &str) -> Result<Source, String> {
        let (file, item, into) = match resolve(ctx, token, Via::Target) {
            Ok(file) => {
                // What is in a link to a zip goes beside the link, under its
                // name.
                let item = resolve(ctx, token, Via::Item).unwrap_or_else(|_| file.clone());
                let beside = item.parent().unwrap_or(&ctx.roots.home).to_path_buf();
                (file, item, beside)
            }
            // Not in home or on a drive. Only what the person opened this
            // window with is read then: no page can name such a file.
            Err(why) => {
                let target = ctx.tokens.borrow().get(token).cloned();
                let item = target
                    .filter(|t| ctx.launch.contains(t))
                    .and_then(|t| path_of(&t))
                    .ok_or_else(|| why.clone())?;
                let file = outside(&item).ok_or(why)?;
                (file, item, landing(&ctx.roots).0)
            }
        };
        let name = item.file_name().map(display_name).unwrap_or_default();
        Ok(Source { file, name, into })
    }
}

/// The file `raw` leads to, in a place Files can't show; none for what isn't
/// a person's file at all.
pub fn outside(raw: &Path) -> Option<PathBuf> {
    let file = fs::canonicalize(raw).ok()?;
    let refused = REFUSED.iter().any(|p| file.starts_with(p));
    (!refused && file.is_file()).then_some(file)
}

/// Where the files of such a zip go, and what that place is called.
pub fn landing(roots: &Roots) -> (PathBuf, &'static str) {
    match list::special(roots, glib::UserDirectory::Downloads) {
        Some(dir) => (dir, "Downloads"),
        None => (roots.home.clone(), "Home"),
    }
}

/// The zip, open for reading. A pipe that was put in its place doesn't hang
/// anything, and is refused.
fn open(file: &Path) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(rustix::fs::open(file, flags, Mode::empty())?);
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::ErrorKind::InvalidInput.into())
    }
}

// ------------------------------------------------------------ what is inside

/// Reads the zip's list on a worker thread, and how big the zip is. Nothing
/// is taken out.
async fn read_list(zip: &Source, stop: Arc<AtomicBool>) -> Result<(Plan, u64), String> {
    let (file, name) = (zip.file.clone(), zip.name.clone());
    gio::spawn_blocking(move || {
        let mut zip = open(&file).map_err(ZipError::Io)?;
        let bytes = zip.metadata().map_err(ZipError::Io)?.len();
        let plan = zips::look(&mut zip, zips::stem(&name), &|| !stop.load(Relaxed))?;
        Ok((plan, bytes))
    })
    .await
    .unwrap_or_else(|e| Err(broken(e)))
    .map_err(|e| words(&e))
}

/// What the side panel shows. A window looks at one zip at a time: a new
/// look ends the one before.
pub async fn look(files: &Files, ctx: &AppCtx, token: &str) -> Result<ZipView, String> {
    let zip = Source::of(ctx, token)?;
    let (plan, _) = read_list(&zip, files.jobs.new_look(ctx.win_id)).await?;
    Ok(ZipView {
        files: plan.files(),
        folders: plan.folders(),
        size: plan.size(),
        names: plan.first_names(NAMES),
    })
}

// ----------------------------------------------------------------- the jobs

/// Where the files go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    /// Beside the zip, or in Downloads for one in a place Files can't show.
    Beside,
    /// The folder the person picks in the system's dialog.
    Picked,
}

/// Starts taking the files out, or says why not, or what to ask first.
pub async fn extract(
    files: &Files,
    ctx: &AppCtx,
    token: &str,
    to: To,
    anyway: bool,
) -> Result<ExtractReply, String> {
    // The window can close before its zip is read.
    let _stay = stay();
    let zip = Source::of(ctx, token)?;
    let (plan, bytes) = read_list(&zip, Arc::default()).await?;
    let ask = plan
        .question(bytes)
        .filter(|_| !anyway)
        .map(|message| ExtractReply::Ask { message });
    let into = match (to, &ask) {
        (To::Beside, _) => zip.into,
        // Asked first, so that nobody picks a folder twice.
        (To::Picked, Some(ask)) => return Ok(ask.clone()),
        (To::Picked, None) => match pick_folder().await {
            Some(folder) => picked(ctx, &folder)?,
            None => return Ok(ExtractReply::Cancelled),
        },
    };
    let on_drive = |p: &Path| ctx.shared.drives.borrow().iter().any(|d| p.starts_with(d));
    let task = Task {
        own_disk: !on_drive(&into),
        on_drive: on_drive(&zip.file) || on_drive(&into),
        home: into == ctx.roots.home,
        anyway,
        file: zip.file,
        name: zip.name,
        into,
    };
    plan.fits(free(&task.into), task.own_disk)
        .map_err(|e| words(&e))?;
    if let Some(ask) = ask {
        return Ok(ask);
    }
    files.jobs.add(files.hub(ctx), ctx, task, &plan)?;
    Ok(ExtractReply::Started)
}

/// The folder someone picked, if Files can show it.
fn picked(ctx: &AppCtx, folder: &Path) -> Result<PathBuf, String> {
    // A stick may have been plugged in while the dialog was open.
    let roots = ctx.roots.with_drives(ctx.shared.drives.borrow().clone());
    let folder = check(&roots, folder, Via::Target)?;
    if folder.is_dir() {
        Ok(folder)
    } else {
        Err(NOT_A_FOLDER.to_owned())
    }
}

/// What a worker thread has to do.
#[derive(Debug, Clone)]
struct Task {
    file: PathBuf,
    /// The zip's name, as text to show.
    name: String,
    into: PathBuf,
    /// `into` is on the computer's own disk.
    own_disk: bool,
    /// `into` is the home folder itself.
    home: bool,
    /// The person was asked about a zip that grows huge, and said yes.
    anyway: bool,
    /// The zip or `into` is on a drive that can be pulled out.
    on_drive: bool,
}

/// What the worker thread and the window share: how far the job is, and
/// whether it has to stop.
#[derive(Default)]
struct Far {
    stop: AtomicBool,
    files: AtomicU32,
    bytes: AtomicU64,
    /// Tests do something here while the job is at work.
    #[cfg(test)]
    meanwhile: Mutex<Option<tests::Meanwhile>>,
}

/// A job that runs or waits.
struct Job {
    id: u32,
    /// The window that shows it: the last one that asked for it.
    win_id: u32,
    window: WindowHandle,
    task: Task,
    files: u32,
    size: u64,
    far: Arc<Far>,
}

impl Job {
    fn view(&self, first: bool) -> JobView {
        let files = self.far.files.load(Relaxed);
        let (done, all) = match self.size {
            0 => (u64::from(files), u64::from(self.files)),
            size => (self.far.bytes.load(Relaxed), size),
        };
        let percent = u128::from(done) * 100 / u128::from(all.max(1));
        JobView {
            job: self.id,
            state: match first {
                _ if self.far.stop.load(Relaxed) => JobState::Stopping,
                true => JobState::Running,
                false => JobState::Waiting,
            },
            title: format!("Extracting {}", self.task.name),
            files: files.min(self.files),
            of: self.files,
            percent: percent.min(100) as u32,
        }
    }
}

/// A job that is over, until its window asks.
struct Ended {
    win_id: u32,
    job: u32,
    message: String,
    made: Option<PathBuf>,
}

impl Ended {
    fn view(self, ctx: &AppCtx) -> JobEnd {
        let made = self.made.filter(|m| exists(m));
        let place = made.as_deref().and_then(Path::parent).map(|dir| {
            // The same token as the folder's own listing has.
            let target = if dir == ctx.roots.home {
                TokenTarget::Place("home".into())
            } else {
                TokenTarget::Path(dir.to_path_buf())
            };
            ctx.tokens.borrow_mut().issue(target)
        });
        JobEnd {
            job: self.job,
            message: self.message,
            undoable: made.is_some(),
            made: made.map(|m| entry_at(&ctx.tokens, &m)),
            place,
        }
    }
}

/// The jobs of this process, whichever window they are for.
pub struct Jobs {
    undo: Rc<RefCell<UndoStack>>,
    parts: Arc<Parts>,
    /// What the last run left behind, until it is being removed.
    left: RefCell<Vec<String>>,
    last_id: Cell<u32>,
    /// In their order. The first one runs.
    line: RefCell<VecDeque<Job>>,
    ended: RefCell<Vec<Ended>>,
    /// What each job made, the newest first: a message's Undo takes back its
    /// own job.
    made: RefCell<VecDeque<(u32, UndoStep)>>,
    /// Each window's look at a zip. True ends it.
    looks: RefCell<HashMap<u32, Arc<AtomicBool>>>,
    /// Tells a window's page that its jobs changed. The page then asks.
    tell: Box<dyn Fn(&WindowHandle)>,
    /// Says it in a notification, for someone who has no page to see.
    notify: Box<dyn Fn(String)>,
    /// Tests hold the worker thread here.
    #[cfg(test)]
    gate: Arc<Mutex<()>>,
}

/// Keeps the app running, also when its last window closes.
fn stay() -> Option<gio::ApplicationHoldGuard> {
    gio::Application::default().map(|app| app.hold())
}

impl Jobs {
    /// `file`: where the list of folders that aren't whole is kept.
    pub fn new(undo: Rc<RefCell<UndoStack>>, file: PathBuf) -> Jobs {
        let left = read_parts(&file);
        Jobs {
            undo,
            parts: Arc::new(Parts {
                file,
                uris: Mutex::new(left.clone()),
            }),
            left: RefCell::new(left),
            last_id: Cell::new(0),
            line: RefCell::default(),
            ended: RefCell::default(),
            made: RefCell::default(),
            looks: RefCell::default(),
            tell: Box::new(|window| window.emit(r#"{"event":"files_jobs","data":null}"#)),
            notify: Box::new(|text| {
                let stay = stay();
                glib::spawn_future_local(async move {
                    let _ = banner("Files", &text).await;
                    drop(stay);
                });
            }),
            #[cfg(test)]
            gate: Arc::default(),
        }
    }

    /// Where Files keeps that list.
    pub fn file() -> PathBuf {
        let xdg = std::env::var("XDG_STATE_HOME").ok();
        state_file(xdg.as_deref(), &glib::home_dir()).with_file_name("files-jobs.json")
    }

    /// Removes what the last run left behind, once.
    pub fn tidy(&self) {
        let left = self.left.take();
        if !left.is_empty() {
            let parts = self.parts.clone();
            drop(gio::spawn_blocking(move || parts.clean(&left)));
        }
    }

    /// The window `win_id` looks at another zip.
    fn new_look(&self, win_id: u32) -> Arc<AtomicBool> {
        self.stop_look(win_id);
        let stop = Arc::<AtomicBool>::default();
        self.looks.borrow_mut().insert(win_id, stop.clone());
        stop
    }

    pub fn stop_look(&self, win_id: u32) {
        if let Some(stop) = self.looks.borrow_mut().remove(&win_id) {
            stop.store(true, Relaxed);
        }
    }

    fn add(
        self: &Rc<Self>,
        hub: &Rc<Hub>,
        ctx: &AppCtx,
        task: Task,
        plan: &Plan,
    ) -> Result<(), String> {
        let mut line = self.line.borrow_mut();
        // A second double-click while the first is still at work.
        let same = line.iter().position(|j| {
            j.task.file == task.file && j.task.into == task.into && !j.far.stop.load(Relaxed)
        });
        if let Some(at) = same {
            let job = &mut line[at];
            job.win_id = ctx.win_id;
            let before = std::mem::replace(&mut job.window, ctx.window.clone());
            drop(line);
            (self.tell)(&before);
        } else if line.len() > MAX_WAITING {
            return Err(FULL_LINE.to_owned());
        } else {
            let id = self.last_id.get().wrapping_add(1);
            self.last_id.set(id);
            line.push_back(Job {
                id,
                win_id: ctx.win_id,
                window: ctx.window.clone(),
                files: plan.files(),
                size: plan.size(),
                task,
                far: Arc::default(),
            });
            if line.len() == 1 {
                // It tells the page itself, when it takes a while. Its window
                // can close before it gets to its first step.
                glib::spawn_future_local(self.clone().run(hub.clone(), stay()));
                return Ok(());
            }
            drop(line);
        }
        (self.tell)(&ctx.window);
        Ok(())
    }

    /// One job after the other, until there are none.
    async fn run(self: Rc<Self>, hub: Rc<Hub>, _stay: Option<gio::ApplicationHoldGuard>) {
        // No drive is ejected meanwhile.
        let _busy = hub.begin();
        loop {
            let first = self
                .line
                .borrow()
                .front()
                .map(|j| (j.task.clone(), j.far.clone()));
            let Some((task, far)) = first else {
                return;
            };
            let outcome = match self.worked(task.clone(), far).await {
                Ok(done) => Ok(done),
                Err(e) => {
                    let gone = matches!(e, ZipError::Io(_)) && pulled_out(&hub, &task).await;
                    Err(if gone { DRIVE_GONE.into() } else { words(&e) })
                }
            };
            let job = self.line.borrow_mut().pop_front();
            if let Some(job) = job {
                self.end(job, outcome);
            }
        }
    }

    /// The first job, on a worker thread. Its window hears how far it is.
    async fn worked(&self, task: Task, far: Arc<Far>) -> Result<Done, ZipError> {
        let parts = self.parts.clone();
        let on_thread = far.clone();
        #[cfg(test)]
        let gate = self.gate.clone();
        let mut at_work = gio::spawn_blocking(move || {
            #[cfg(test)]
            drop(gate.lock());
            work(&task, &on_thread, &parts)
        });
        let mut told = None;
        loop {
            match select(at_work, glib::timeout_future(TICK)).await {
                Either::Left((done, _)) => return done.unwrap_or_else(|e| Err(broken(e))),
                Either::Right((_, rest)) => at_work = rest,
            }
            let now = Some((far.files.load(Relaxed), far.bytes.load(Relaxed)));
            if told != now {
                told = now;
                let window = self.line.borrow().front().map(|j| j.window.clone());
                if let Some(window) = window {
                    (self.tell)(&window);
                }
            }
        }
    }

    fn end(&self, job: Job, outcome: Result<Done, String>) {
        let (message, made) = match outcome {
            Ok(Done { folder, left_out }) => {
                let name = folder.file_name().map(display_name).unwrap_or_default();
                let left_out = left_out.map(|l| format!(" {l}")).unwrap_or_default();
                (format!("{name} is ready.{left_out}"), Some(folder))
            }
            Err(words) => (words, None),
        };
        if !job.window.has_page() {
            (self.notify)(match made {
                Some(_) => message.clone(),
                None => format!("{}: {message}", job.task.name),
            });
        }
        if let Some(folder) = &made {
            let step = UndoStep::TrashCopies {
                paths: vec![folder.clone()],
            };
            // Its name was free, so what an earlier job made there is gone: that
            // job's Undo would take this folder for it.
            self.taken_back(&step);
            self.undo.borrow_mut().push(step.clone());
            let mut all = self.made.borrow_mut();
            all.push_front((job.id, step));
            all.truncate(UNDO_CAPACITY);
        }
        self.ended.borrow_mut().push(Ended {
            win_id: job.win_id,
            job: job.id,
            message,
            made,
        });
        (self.tell)(&job.window);
    }

    /// The jobs of the window that asks, and those of windows that are
    /// closed: from now on they are this one's. A result is given once.
    pub fn view(&self, ctx: &AppCtx) -> JobsView {
        let mut line = self.line.borrow_mut();
        for job in line.iter_mut().filter(|j| !j.window.is_open()) {
            job.win_id = ctx.win_id;
            job.window = ctx.window.clone();
        }
        let jobs = line
            .iter()
            .enumerate()
            .filter(|(_, j)| j.win_id == ctx.win_id)
            .map(|(i, j)| j.view(i == 0))
            .collect();
        let ended = self
            .ended
            .borrow_mut()
            .extract_if(.., |e| e.win_id == ctx.win_id)
            .map(|e| e.view(ctx))
            .collect();
        JobsView { jobs, ended }
    }

    /// Stops a job. One that runs says itself when it has stopped.
    pub fn cancel(&self, id: u32) {
        let mut line = self.line.borrow_mut();
        // None: it ended just now.
        let Some(at) = line.iter().position(|j| j.id == id) else {
            return;
        };
        line[at].far.stop.store(true, Relaxed);
        if at == 0 {
            let window = line[at].window.clone();
            drop(line);
            (self.tell)(&window);
        } else if let Some(job) = line.remove(at) {
            drop(line);
            self.end(job, Err(STOPPED.to_owned()));
        }
    }

    /// `step` was taken back, or is about something that is gone: no message
    /// takes it back again.
    pub fn taken_back(&self, step: &UndoStep) {
        self.made.borrow_mut().retain(|(_, made)| made != step);
    }

    /// The drive at `drive` went away. What was done on it can't be taken back
    /// any more, also not on another one that comes to the same place.
    pub fn drive_gone(&self, drive: &Path) {
        self.undo.borrow_mut().drive_gone(drive);
        self.made.borrow_mut().retain_mut(|(_, step)| {
            step.drive_gone(drive);
            *step != UndoStep::DriveGone
        });
    }
}

/// Takes back what one job made, whatever was done since.
pub async fn undo(files: &Files, ctx: &AppCtx, id: u32) -> Result<FilesDone, String> {
    let step = {
        let mut made = files.jobs.made.borrow_mut();
        let at = made.iter().position(|(job, _)| *job == id);
        at.and_then(|at| made.remove(at)).map(|(_, step)| step)
    };
    if let Some(step) = &step {
        files.undo.borrow_mut().remove(step);
    }
    ops::undo_step(files, ctx, step).await
}

/// Whether a drive the job needs is gone. The news may come a little after
/// the first error.
async fn pulled_out(hub: &Hub, task: &Task) -> bool {
    for _ in 0..5 {
        hub.refresh();
        if hub.is_gone(&task.file) || hub.is_gone(&task.into) {
            return true;
        }
        if !task.on_drive {
            return false;
        }
        glib::timeout_future(TICK).await;
    }
    false
}

// ------------------------------------------------------ on the worker thread

struct Done {
    folder: PathBuf,
    left_out: Option<String>,
}

/// All of one job.
fn work(task: &Task, far: &Far, parts: &Parts) -> Result<Done, ZipError> {
    // It may have waited a while: the zip is read again, and the folder has
    // to be where it was.
    let mut zip = open(&task.file).map_err(ZipError::Io)?;
    let bytes = zip.metadata().map_err(ZipError::Io)?.len();
    let disk = Place::open(&task.into).map_err(ZipError::Io)?;
    let go_on = || !far.stop.load(Relaxed);
    let plan = zips::look(&mut zip, zips::stem(&task.name), &go_on)?;
    if !task.anyway && plan.question(bytes).is_some() {
        // Another zip is in its place, and nobody was asked about that one.
        return Err(ZipError::Io(io::ErrorKind::NotFound.into()));
    }
    plan.fits(disk.free(&task.into), task.own_disk)?;

    let id = Uuid::new_v4().simple().to_string();
    let part = task.into.join(zips::part_name(plan.folder_name(), &id));
    parts.add(&part);
    let mut tick = |p: Progress| {
        far.files.store(p.files, Relaxed);
        far.bytes.store(p.bytes, Relaxed);
        #[cfg(test)]
        tests::meanwhile(far, p);
        go_on()
    };
    let done =
        zips::extract(&mut zip, &plan, &part, task.own_disk, &disk, &mut tick).and_then(|()| {
            let named = name_it(task, &plan, &part, &disk, &go_on);
            if named.is_err() {
                disk.remove_folder(&part);
            }
            named
        });
    match &done {
        // The stick may be gone, with a part of the folder on it: the next
        // start looks.
        Err(ZipError::Io(_)) if !task.own_disk => {}
        _ => parts.forget(&part),
    }
    done.map(|folder| Done {
        folder,
        left_out: plan.left_out(),
    })
}

/// Gives the whole folder its name.
fn name_it(
    task: &Task,
    plan: &Plan,
    part: &Path,
    disk: &Place,
    go_on: &dyn Fn() -> bool,
) -> Result<PathBuf, ZipError> {
    if task.own_disk {
        // Or a power cut could leave a folder that looks whole and is full of
        // empty files. (A stick is written out when it is ejected.)
        let folder = disk.folder.try_clone().map_err(ZipError::Io)?;
        let written = or_stop(move || rustix::fs::syncfs(folder), go_on)?;
        written.map_err(|e| ZipError::Io(e.into()))?;
    }
    if !go_on() {
        return Err(ZipError::Stopped);
    }
    disk.still_there().map_err(ZipError::Io)?;
    // Ubuntu runs programs from a folder called bin in the home folder, and
    // programs from its store keep what they know in one called snap.
    let taken = |name: &str| task.home && matches!(name, "bin" | "snap");
    zips::finish(part, plan.folder_name(), disk, &taken).map_err(ZipError::Io)
}

/// What `slow` gives, or `Stopped` as soon as `go_on` says no: a slow disk can
/// take many seconds to write everything out, and nobody who said Cancel waits
/// for that.
fn or_stop<T: Send + 'static>(
    slow: impl FnOnce() -> T + Send + 'static,
    go_on: &dyn Fn() -> bool,
) -> Result<T, ZipError> {
    let slow = std::thread::spawn(slow);
    while !slow.is_finished() {
        if !go_on() {
            return Err(ZipError::Stopped);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    slow.join().map_err(broken)
}

fn free(at: &Path) -> Option<u64> {
    room(rustix::fs::statvfs(at))
}

fn room(disk: rustix::io::Result<StatVfs>) -> Option<u64> {
    let disk = disk.ok()?;
    // A network folder that can't say has no blocks at all.
    (disk.f_blocks > 0).then(|| disk.f_bavail.saturating_mul(disk.f_frsize))
}

/// Through no link, wherever on the way it is.
const NO_LINKS: ResolveFlags = ResolveFlags::NO_SYMLINKS.union(ResolveFlags::NO_MAGICLINKS);
/// And only down from the folder it starts in.
const BELOW: ResolveFlags = NO_LINKS.union(ResolveFlags::BENEATH);

/// Opens a folder. Where a link or a file is in the place of it, or of one on
/// the way, or it was moved out of the one it was in, it isn't there any more.
fn open_folder(from: impl AsFd, at: &Path, how: OFlags, by: ResolveFlags) -> io::Result<OwnedFd> {
    let how = how | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match openat2(from, at, how, Mode::empty(), by) {
        Err(Errno::LOOP | Errno::NOTDIR | Errno::XDEV) => Err(io::ErrorKind::NotFound.into()),
        opened => Ok(opened?),
    }
}

/// The folder the new one goes to, held open for as long as the job takes.
/// All the job makes is reached from here and never by a whole path: another
/// program that may write there can put a link in the place of any folder at
/// any moment, and the files would land wherever that leads.
struct Place {
    folder: OwnedFd,
    at: PathBuf,
    zone: glib::TimeZone,
}

impl Place {
    /// `at` had no links in it when it was checked.
    fn open(at: &Path) -> io::Result<Place> {
        Ok(Place {
            folder: open_folder(CWD, at, OFlags::RDONLY, NO_LINKS)?,
            at: at.to_path_buf(),
            zone: glib::TimeZone::local(),
        })
    }

    /// Fails when the folder isn't where it was: someone renamed it meanwhile,
    /// or put it in the Bin, and wouldn't find the new one in it.
    fn still_there(&self) -> io::Result<()> {
        let now = fstat(open_folder(CWD, &self.at, OFlags::PATH, NO_LINKS)?)?;
        let then = fstat(&self.folder)?;
        if (now.st_dev, now.st_ino) == (then.st_dev, then.st_ino) {
            Ok(())
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }

    /// The folder that `at` is in, and the name `at` has there.
    fn around<'a>(&self, at: &'a Path) -> io::Result<(OwnedFd, &'a OsStr)> {
        let below = at.strip_prefix(&self.at).ok();
        let (folder, name) = below
            .and_then(|at| Some((at.parent()?, at.file_name()?)))
            .ok_or(io::ErrorKind::NotFound)?;
        // The folder itself has no name of its own here.
        let folder = Path::new(".").join(folder);
        Ok((
            open_folder(&self.folder, &folder, OFlags::PATH, BELOW)?,
            name,
        ))
    }
}

impl Disk for Place {
    fn free(&self, _: &Path) -> Option<u64> {
        room(rustix::fs::fstatvfs(&self.folder))
    }

    fn make_file(&self, at: &Path, mode: u32) -> io::Result<File> {
        let (folder, name) = self.around(at)?;
        let new = OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mode = Mode::from_raw_mode(mode);
        let file = rustix::fs::openat(folder, name, OFlags::WRONLY | new, mode)?;
        Ok(file.into())
    }

    fn make_folder(&self, at: &Path, mode: u32) -> io::Result<()> {
        let (folder, name) = self.around(at)?;
        Ok(rustix::fs::mkdirat(
            folder,
            name,
            Mode::from_raw_mode(mode),
        )?)
    }

    fn date_folder(&self, at: &Path, when: SystemTime) -> io::Result<()> {
        let below = at
            .strip_prefix(&self.at)
            .map_err(|_| io::ErrorKind::NotFound)?;
        // A pipe in the folder's place isn't waited for.
        let how = OFlags::RDONLY | OFlags::NONBLOCK;
        let folder = open_folder(&self.folder, below, how, BELOW)?;
        File::from(folder).set_times(FileTimes::new().set_modified(when))
    }

    fn remove_folder(&self, at: &Path) {
        if let Ok((folder, name)) = self.around(at) {
            // The system's own way to what is open here. From there on, std
            // goes down from folder to folder and follows no link.
            let open = PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd()));
            let _ = fs::remove_dir_all(open.join(name));
        }
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let ((from, old), (to, new)) = (self.around(from)?, self.around(to)?);
        let kind = |folder: &OwnedFd, name: &OsStr| {
            let it = statat(folder, name, AtFlags::SYMLINK_NOFOLLOW);
            it.map(|it| FileType::from_raw_mode(it.st_mode))
        };
        match rustix::fs::renameat_with(&from, old, &to, new, RenameFlags::NOREPLACE) {
            // Network folders can't be told not to replace. What gets its
            // name here is a folder, and a folder takes the place of nothing
            // but an empty one.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP)
                if kind(&from, old) == Ok(FileType::Directory) =>
            {
                if kind(&to, new).is_ok() {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                Ok(rustix::fs::renameat(&from, old, &to, new)?)
            }
            done => Ok(done?),
        }
    }

    fn local_time(&self, t: LocalTime) -> Option<i64> {
        glib::DateTime::new(
            &self.zone,
            t.year.into(),
            t.month.into(),
            t.day.into(),
            t.hour.into(),
            t.minute.into(),
            t.second.into(),
        )
        .ok()
        .map(|d| d.to_unix())
    }
}

// ------------------------------------------------------ what isn't whole yet

/// The folders that aren't whole yet, in a file: what is in it at the next
/// start was left by a crash, a power cut or a stick that was pulled out.
/// Nothing but what is on this list is ever removed.
struct Parts {
    file: PathBuf,
    /// As `file://` addresses, which can hold any name.
    uris: Mutex<Vec<String>>,
}

fn read_parts(file: &Path) -> Vec<String> {
    let short = fs::symlink_metadata(file).is_ok_and(|m| m.is_file() && m.len() <= MAX_LIST_BYTES);
    short
        .then(|| fs::read(file).ok())
        .flatten()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The folder `uri` names, when it is one a job made.
fn part_at(uri: &str) -> Option<PathBuf> {
    let (path, _) = glib::filename_from_uri(uri).ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    (name.starts_with('.') && name.ends_with(PART)).then_some(path)
}

/// Whether the disk `part` was on is there, and says that `part` isn't.
fn is_gone(part: &Path) -> bool {
    let no = |e: io::Error| e.kind() == io::ErrorKind::NotFound;
    part.parent().is_some_and(Path::is_dir) && fs::symlink_metadata(part).is_err_and(no)
}

impl Parts {
    /// Changes the list and writes it. A disk that is full keeps nobody from
    /// using a stick: without the list, only the cleaning up is lost.
    fn change(&self, how: impl FnOnce(&mut Vec<String>)) {
        let mut uris = self.uris.lock().unwrap_or_else(PoisonError::into_inner);
        how(&mut uris);
        if uris.is_empty() {
            let _ = fs::remove_file(&self.file);
        } else if let Ok(text) = serde_json::to_vec(&*uris) {
            let _ = write_private(&self.file, &text);
        }
    }

    fn add(&self, part: &Path) {
        let Ok(uri) = glib::filename_to_uri(part, None) else {
            return;
        };
        self.change(|uris| {
            uris.push(uri.into());
            let over = uris.len().saturating_sub(MAX_PARTS);
            uris.drain(..over);
        });
    }

    /// Takes `part` off the list, when it has its real name or is removed. On
    /// a stick that was pulled out meanwhile, nobody can say.
    fn forget(&self, part: &Path) {
        if is_gone(part) {
            self.change(|uris| uris.retain(|u| part_at(u).as_deref() != Some(part)));
        }
    }

    /// Removes what the last run left.
    fn clean(&self, left: &[String]) {
        let done = |uri: &String| {
            let Some(part) = part_at(uri) else {
                return true;
            };
            if fs::symlink_metadata(&part).is_ok_and(|m| m.is_dir()) {
                let _ = fs::remove_dir_all(&part);
            }
            // Or its disk isn't there now, and the next start looks again.
            is_gone(&part)
        };
        let gone: Vec<&String> = left.iter().filter(|uri| done(uri)).collect();
        self.change(|uris| uris.retain(|u| !gone.contains(&u)));
    }
}

#[cfg(test)]
mod tests;
