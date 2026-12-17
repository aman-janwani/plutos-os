//! agentd: serves the assistant over a Unix socket, one JSON line per message.

mod applog;
mod fake;

use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use clap::Parser;
use pikko_agent::app::{AppPart, Practice};
use pikko_agent::computer::consent::GsettingsAccess;
use pikko_agent::computer::pap::PapSettings;
use pikko_agent::computer::service::{
    ChooserVision, ComputerService, DEFAULT_IDLE_CLOSE, RemoteHelperFactory, VisionSource,
};
use pikko_agent::computer::{ChildLauncher, SystemClock};
use pikko_agent::genapp::Store;
use pikko_agent::generate::{LateChooser, ModelAppGenerator, ModelGenerator};
use pikko_agent::ipc::{AppRequest, Request, Response, wipe};
use pikko_agent::journal::Journal;
use pikko_agent::lock::{FileLock, LockWatch};
use pikko_agent::model::{
    DEFAULT_CLOUD_URL, DEFAULT_LOCAL_URL, ModelChooser, OpenAiCompatClient, SpendTracker,
};
use pikko_agent::paths::{SocketPathError, default_socket};
use pikko_agent::platform::Platform;
use pikko_agent::prefs::Prefs;
use pikko_agent::secrets::SecretStore;
use pikko_agent::selfrestart::{self, ExeWatch, InFlight, should_restart};
use pikko_agent::service::{Service, load_device_only};
use pikko_agent::spend_log::CloudLog;
use pikko_agent::tools::files_write;
use pikko_agent::tools::storage::{STAGING_KEEP_DAYS, purge_staging};
use pikko_agent::tools::{default_registry, registry_for};
use pikko_agent::undo::{
    CommandRunner, FallbackUndo, SystemRunner, detect_undo_store, load_file_snapshots,
};
use pikko_agent::updates::{self, GithubLatest, ProcessRunner, Updater, Version};
use pikko_agent::{Executor, Policy};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::{UnixListener, UnixStream};

#[derive(Parser)]
#[command(name = "agentd", about = "The Pikko assistant")]
struct Args {
    /// Socket to listen on. Defaults to $XDG_RUNTIME_DIR/pikko/agentd.sock.
    #[arg(long)]
    socket: Option<PathBuf>,
    /// Use pretend system tools and a pretend home folder (for tests).
    #[arg(long)]
    fake_system: bool,
    /// Never use the cloud.
    #[arg(long)]
    device_only: bool,
    /// Started by the Mac app, which holds the other end of stdin: when that
    /// closes, finish what is under way and exit.
    #[arg(long)]
    with_app: bool,
    /// Write what agentd says (its stdout and stderr) to FILE, which agentd
    /// keeps to 1 MB. The Mac app gives it ~/Library/Logs/Plutos/agentd.log.
    #[arg(long, value_name = "FILE")]
    log: Option<PathBuf>,
    /// With --fake-system: cloud requests get a canned answer from a pretend
    /// cloud in this process (test builds only; nothing goes over the network).
    #[arg(long, requires = "fake_system", hide = !cfg!(debug_assertions))]
    fake_cloud: bool,
    /// With --fake-system: a file whose text is the on-device model's answer
    /// to every window-grouping request (test builds only). There is no
    /// on-device model in this release, so without it grouping is refused.
    #[arg(long, requires = "fake_system", hide = !cfg!(debug_assertions))]
    fake_local_groups: Option<PathBuf>,
    /// With --fake-system: screen looks are answered by a pretend model in this
    /// process, which writes the picture it was given to DIR/last.png (the only
    /// way a screenshot reaches disk; test builds only).
    #[cfg(feature = "test-hooks")]
    #[arg(long, requires = "fake_system", value_name = "DIR")]
    fake_vision_dump: Option<PathBuf>,
    /// The pretend model's answer (test builds only).
    #[cfg(feature = "test-hooks")]
    #[arg(long, requires = "fake_system", value_name = "TEXT")]
    fake_vision_text: Option<String>,
    /// With --fake-system: `do` takes its actions from this JSON file, an array
    /// of `{"tool": ..., "args": {...}}`, one per model call (debug test builds only).
    #[cfg(all(feature = "test-hooks", debug_assertions))]
    #[arg(long, requires = "fake_system", value_name = "FILE")]
    fake_vision_script: Option<PathBuf>,
    /// The pretend model takes this long to answer (test builds only).
    #[cfg(feature = "test-hooks")]
    #[arg(long, requires = "fake_system", value_name = "MS")]
    fake_vision_delay_ms: Option<u64>,
    /// With --fake-vision-script: each action the script plays takes this long
    /// to arrive, a slow model (debug test builds only).
    #[cfg(all(feature = "test-hooks", debug_assertions))]
    #[arg(long, requires = "fake_vision_script", value_name = "MS")]
    fake_vision_step_delay_ms: Option<u64>,
}

/// Settings that could redirect where requests go are honoured in debug builds only.
fn debug_env_or(name: &str, default: &str) -> String {
    if cfg!(debug_assertions) {
        env_or(name, default)
    } else {
        default.to_string()
    }
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn base_dir(var: &str, fallback: &str) -> PathBuf {
    if let Some(d) = std::env::var_os(var).filter(|d| !d.is_empty()) {
        return PathBuf::from(d).join("pikko");
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(fallback).join("pikko")
}

/// The person's keyring. On a Mac, a practice copy keeps its key under a
/// name of its own.
fn secret_store(
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))] practice: &Practice,
) -> Arc<dyn SecretStore> {
    #[cfg(target_os = "linux")]
    {
        Arc::new(pikko_agent::secrets::KeyringStore)
    }
    #[cfg(target_os = "macos")]
    {
        match &practice.keychain_service {
            Some(name) => Arc::new(pikko_agent::secrets::KeychainService::new(name)),
            None => Arc::new(pikko_agent::secrets::MacKeychainStore),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Arc::new(pikko_agent::secrets::MemoryStore::default())
    }
}

/// The session lock: logind on Linux. The Mac's lock isn't watched.
fn system_lock() -> Arc<dyn LockWatch> {
    #[cfg(target_os = "linux")]
    {
        pikko_agent::lock::LogindLock::spawn()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Arc::new(pikko_agent::lock::NeverLocked)
    }
}

/// Screen looking for this service. The switch is always read through
/// `gsettings`, in the rig too (R9). The helper is `pikko-input-helper` beside
/// agentd, started with the trusted display from `trusted.env` (R8), and
/// with what `[pap]` in `config_file` asks of it (read once, at start).
fn with_computer(service: Service, args: &Args, config_file: &Path) -> std::io::Result<Service> {
    let _ = args;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/nonexistent"));
    #[allow(unused_mut)]
    let mut idle = DEFAULT_IDLE_CLOSE;
    #[cfg(feature = "test-hooks")]
    if let Some(ms) = std::env::var("PIKKO_CC_IDLE_CLOSE_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        idle = Duration::from_millis(ms);
    }
    #[allow(unused_mut)]
    let mut vision: Arc<dyn VisionSource> =
        Arc::new(ChooserVision(service.chooser.vision_handle()));
    #[cfg(feature = "test-hooks")]
    {
        #[cfg(debug_assertions)]
        let script = args.fake_vision_script.clone();
        #[cfg(not(debug_assertions))]
        let script: Option<PathBuf> = None;
        if args.fake_vision_dump.is_some()
            || args.fake_vision_text.is_some()
            || args.fake_vision_delay_ms.is_some()
            || script.is_some()
        {
            let looks = fake::FakeVision {
                dump: args.fake_vision_dump.clone(),
                text: args
                    .fake_vision_text
                    .clone()
                    .unwrap_or_else(|| "(pretend screen description)".into()),
                delay: Duration::from_millis(args.fake_vision_delay_ms.unwrap_or(0)),
            };
            let model: Arc<dyn pikko_agent::computer::VisionModel> = match script {
                #[cfg(debug_assertions)]
                Some(file) => match fake::ScriptedVision::load(&file, looks) {
                    Ok(m) => Arc::new(m.with_step_delay(Duration::from_millis(
                        args.fake_vision_step_delay_ms.unwrap_or(0),
                    ))),
                    Err(words) => return Err(std::io::Error::other(words)),
                },
                _ => Arc::new(looks),
            };
            vision = Arc::new(fake::FakeVisionSource {
                handle: service.chooser.vision_handle(),
                model,
            });
        }
    }
    let computer = ComputerService::new(
        Arc::new(GsettingsAccess::system()),
        service.lock.clone(),
        service.events.clone(),
        vision,
        Arc::new(RemoteHelperFactory::new(
            ChildLauncher::beside_this_program()?.with_pap(&PapSettings::load(config_file)),
            runtime,
        )),
        Arc::new(SystemClock),
        idle,
    );
    // Each session reads `[pap]` again at its start (the text loop, settle,
    // the outline caps); the tiers come from the executor (`with_computer`).
    computer.set_pap_config(config_file.to_path_buf());
    Ok(service.with_computer(computer))
}

/// Agent mode is off unless asked for: `PIKKO_AGENT_MODE=1`, or a file named
/// `agent_mode` in agentd's config folder.
fn agent_mode_on(config: &Path) -> bool {
    std::env::var("PIKKO_AGENT_MODE").as_deref() == Ok("1") || config.join("agent_mode").exists()
}

/// Opens the change journal under `dir`, with the notes it made reported.
fn open_journal(dir: PathBuf, home: &Path) -> Option<Arc<Journal>> {
    match Journal::open(dir) {
        Ok(j) => {
            for note in j.open_notes.lock().unwrap().iter() {
                eprintln!("{note}");
            }
            Some(Arc::new(j.with_home(home.to_path_buf())))
        }
        Err(e) => {
            eprintln!("I couldn't open the undo journal, so agent mode stays off: {e}");
            None
        }
    }
}

/// The service, and the staging folder to tidy (if any).
fn build_service(args: &Args, socket: &Path) -> std::io::Result<(Service, Option<PathBuf>)> {
    let cap: f64 = env_or("PIKKO_MONTHLY_CAP_USD", "5").parse().unwrap_or(5.0);
    let local = Arc::new(OpenAiCompatClient::local(
        env_or("PIKKO_LOCAL_URL", DEFAULT_LOCAL_URL),
        &env_or("PIKKO_LOCAL_MODEL", "llama3.2:3b"),
    ));
    let cloud_url = debug_env_or("PIKKO_CLOUD_URL", DEFAULT_CLOUD_URL);
    let cloud_model = env_or("PIKKO_CLOUD_MODEL", pikko_agent::model::DEFAULT_CLOUD_MODEL);
    let fallback_price: f64 = env_or("PIKKO_FALLBACK_USD_PER_TOKEN", "0.00001")
        .parse()
        .unwrap_or(pikko_agent::model::DEFAULT_FALLBACK_USD_PER_TOKEN);

    let practice = Practice::read(cfg!(debug_assertions), &|name| std::env::var_os(name));

    if args.fake_system {
        let base = socket
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let home = base.join("fake-home");
        let staging = base.join("staging");
        fake::seed_home(&home)?;
        let files_home = practice.files_home.unwrap_or_else(|| home.clone());
        let runner: Arc<dyn CommandRunner> = Arc::new(fake::FakeSystem);
        let fake_home = home.clone();
        let home_for_files = home.clone();
        let mut registry = registry_for(
            Platform::Linux,
            runner.clone(),
            staging.clone(),
            Some(home.clone()),
        );
        let late = LateChooser::new();
        let journal = if agent_mode_on(&base) {
            open_journal(base.join("journal"), &home)
        } else {
            None
        };
        if let Some(j) = &journal {
            files_write::register(
                &mut registry,
                j.clone(),
                files_write::Grant::for_home(&home, j.dir()),
            );
        }
        pikko_agent::tools::docs::register(
            &mut registry,
            Arc::new(ModelGenerator::new(late.clone())),
            files_home.clone(),
            runner.clone(),
        );
        pikko_agent::tools::media::register(&mut registry, Arc::new(fake::FakeMedia));
        let made = Arc::new(
            Store::new(base.join("fake-home/.local/share/pikko/apps"))
                .with_launchers(base.join("fake-home/.local/share/applications")),
        );
        pikko_agent::tools::apps_made::register(
            &mut registry,
            Arc::new(ModelAppGenerator::new(late.clone())),
            made.clone(),
            staging.clone(),
        );
        let staging_for_history = staging.clone();
        // The pretend system answers in the Linux formats on every machine.
        let mut undo = FallbackUndo::new(staging)
            .with_platform(Platform::Linux)
            .with_runner(runner)
            .with_made_apps(made.clone())
            .with_file_roots_fn(Arc::new(move || {
                pikko_agent::tools::storage::cleanup_roots_for(Platform::Linux, &fake_home)
            }));
        if let Some(j) = &journal {
            undo = undo.with_journal(j.clone());
        }
        let prefs_path = base.join("prefs.toml");
        let (saved, _) = Prefs::load(&prefs_path);
        let chooser = ModelChooser::new(
            Arc::new(fake::FakeLocal),
            cloud_url,
            saved.cloud_model.clone(),
            Arc::new(fake::FakeKeys::default()),
            Arc::new(SpendTracker::new(saved.spend_cap_usd)),
        );
        let chooser = if args.fake_cloud && cfg!(debug_assertions) {
            chooser.with_cloud_client(Arc::new(fake::FakeCloud))
        } else {
            chooser.set_device_only(true);
            chooser
        };
        let chooser = chooser.with_config_file(base.join("config.toml"));
        let app_undo = Arc::new(pikko_agent::undo::AppUndoSlot::default());
        let undo =
            pikko_agent::undo::RoutedUndo::staging(Box::new(undo)).with_app_undo(app_undo.clone());
        let executor =
            Executor::new(Policy::defaults(), registry, Box::new(undo)).with_app_undo(app_undo);
        executor.load_history(load_file_snapshots(&staging_for_history));
        // The pretend lock screen: locked while this file exists.
        let lock = Arc::new(FileLock::new(base.join("fake-locked")));
        let mut service = Service::new(executor, chooser, lock)
            .with_made_apps(made)
            .with_jobs(pikko_agent::standing::JobManager::open(
                base.join("jobs.json"),
                Arc::new(pikko_agent::standing::SystemClock),
            ))
            .with_prefs_file(prefs_path)
            .with_cloud_log(CloudLog::load(&base.join("cloud-log.json")))
            .with_app(AppPart::new(files_home, base.clone()));
        service.files_home = Some(home_for_files);
        if let Some(j) = journal {
            service = service.with_journal(j);
        }
        late.set(service.chooser.clone());
        if let Some(file) = args
            .fake_local_groups
            .as_ref()
            .filter(|_| cfg!(debug_assertions))
        {
            service = service.with_group_model(Arc::new(fake::ScriptedLocal(
                std::fs::read_to_string(file)?,
            )));
        }
        return Ok((
            with_computer(service, args, &base.join("config.toml"))?,
            None,
        ));
    }

    let config = base_dir("XDG_CONFIG_HOME", ".config");
    let data = base_dir("XDG_DATA_HOME", ".local/share");
    let policy_path = config.join("policy.toml");
    let (policy, notice) = pikko_agent::tier::load_policy(&policy_path);
    if let Some(n) = notice {
        eprintln!("{n}");
    }
    let staging = data.join("staging");
    let mut registry = default_registry(Arc::new(SystemRunner), staging.clone());
    let home_dir = std::env::var_os("HOME").map(PathBuf::from);
    let files_home = practice.files_home.clone().or_else(|| home_dir.clone());
    let late = LateChooser::new();
    let journal = match (agent_mode_on(&config), home_dir.clone()) {
        (true, Some(home)) => {
            // Mac: under Application Support, as the design says.
            let dir = if cfg!(target_os = "macos") && std::env::var_os("XDG_DATA_HOME").is_none() {
                home.join("Library/Application Support/pikko/journal")
            } else {
                data.join("journal")
            };
            open_journal(dir, &home)
        }
        _ => None,
    };
    if let (Some(j), Some(home)) = (&journal, home_dir.as_deref()) {
        files_write::register(
            &mut registry,
            j.clone(),
            files_write::Grant::for_home(home, j.dir()),
        );
    }
    // ~/.local/share/pikko/apps, with launchers in ~/.local/share/applications.
    let made = Arc::new(
        Store::new(data.join("apps")).with_launchers(
            data.parent()
                .map(|d| d.join("applications"))
                .unwrap_or_else(|| data.join("applications")),
        ),
    );
    pikko_agent::tools::apps_made::register(
        &mut registry,
        Arc::new(ModelAppGenerator::new(late.clone())),
        made.clone(),
        staging.clone(),
    );
    // Apps from Ubuntu, the Snap Store and Flathub, through the helper process.
    let app_sources: Arc<dyn pikko_agent::appsrc_runner::AppSourceRunner> =
        Arc::new(pikko_agent::appsrc_runner::HelperRunner::new());
    pikko_agent::tools::apps_install::register(&mut registry, app_sources.clone());
    if let Some(home) = files_home.clone() {
        pikko_agent::tools::docs::register(
            &mut registry,
            Arc::new(ModelGenerator::new(late.clone())),
            home,
            Arc::new(SystemRunner),
        );
    }
    let roots: pikko_agent::undo::RootsFn = Arc::new(move || {
        home_dir
            .as_deref()
            .map(pikko_agent::tools::storage::cleanup_roots)
            .unwrap_or_default()
    });
    let app_undo = Arc::new(pikko_agent::undo::AppUndoSlot::default());
    let undo = detect_undo_store(
        staging.clone(),
        roots,
        Some(made.clone()),
        Some(app_sources),
        journal.clone(),
        app_undo.clone(),
    );
    // The saved choices win. Before any are saved, the environment's cap and
    // model (or the usual ones) are what the daemon starts with.
    let prefs_path = config.join("prefs.toml");
    let (mut prefs, note) = Prefs::load(&prefs_path);
    if let Some(n) = note {
        eprintln!("{n}");
    }
    if !prefs_path.exists() {
        prefs.spend_cap_usd = cap;
        prefs.cloud_model = cloud_model.clone();
    }
    let chooser = ModelChooser::new(
        local,
        cloud_url,
        prefs.cloud_model.clone(),
        secret_store(&practice),
        Arc::new(SpendTracker::with_file(
            prefs.spend_cap_usd,
            data.join("spend.json"),
        )),
    );
    let chooser = chooser
        .with_fallback_price(fallback_price)
        .with_config_file(config.join("config.toml"));
    // A saved cap beats the PIKKO_MONTHLY_CAP_USD default.
    let cap_path = data.join("cap_usd");
    if !prefs_path.exists()
        && let Some(saved) = pikko_agent::service::load_cap(&cap_path)
    {
        chooser.spend().set_cap(saved);
    }
    let device_only_path = data.join("device_only");
    chooser.set_device_only(args.device_only || load_device_only(&device_only_path));
    let executor = Executor::new(policy, registry, undo).with_app_undo(app_undo);
    executor.load_history(load_file_snapshots(&staging));
    let service = Service {
        policy_path: Some(policy_path),
        device_only_path: Some(device_only_path),
        files_home: std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from),
        cap_path: Some(cap_path),
        jobs: pikko_agent::standing::JobManager::open(
            data.join("jobs.json"),
            Arc::new(pikko_agent::standing::SystemClock),
        ),
        ..Service::new(executor, chooser, system_lock()).with_made_apps(made)
    }
    .with_prefs(prefs, Some(prefs_path))
    .with_cloud_log(CloudLog::load(&data.join("cloud-log.json")));
    let service = match journal {
        Some(j) => service.with_journal(j),
        None => service,
    };
    let service = match files_home.filter(|h| !h.as_os_str().is_empty()) {
        Some(home) if Platform::current() == Platform::Mac => {
            service.with_app(AppPart::new(home, config.clone()))
        }
        _ => service,
    };
    late.set(service.chooser.clone());
    Ok((
        with_computer(service, args, &config.join("config.toml"))?,
        Some(staging),
    ))
}

/// The bytes one request line may take.
const LINE_LIMIT: usize = 64 * 1024;

/// The connection's reader under its `BufReader`: the socket, with each
/// request's byte budget. Asked to ([`wipe_buffered`]), it gives zeros
/// once, then the bytes that were waiting behind the wiped line, then the
/// socket again: that is how the `BufReader`'s own buffer, which a cloud
/// key passed through, is overwritten.
struct Wipeable<R> {
    inner: R,
    zeros: bool,
    replay: Vec<u8>,
}

impl<R: AsyncRead + Unpin> AsyncRead for Wipeable<R> {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let me = self.get_mut();
        if std::mem::take(&mut me.zeros) {
            let n = buf.remaining();
            buf.initialize_unfilled().fill(0);
            buf.advance(n);
            return std::task::Poll::Ready(Ok(()));
        }
        if !me.replay.is_empty() {
            let n = me.replay.len().min(buf.remaining());
            buf.put_slice(&me.replay[..n]);
            me.replay.drain(..n);
            return std::task::Poll::Ready(Ok(()));
        }
        std::pin::Pin::new(&mut me.inner).poll_read(cx, buf)
    }
}

/// Overwrites everything `reader` buffered (a line that carried a cloud
/// key went through it) with zeros. Bytes already waiting behind that line
/// (a client that sent its next request at once) are kept and read next.
async fn wipe_buffered<R: AsyncRead + Unpin>(reader: &mut BufReader<Wipeable<R>>) {
    let waiting = reader.buffer().to_vec();
    reader.consume(waiting.len());
    reader.get_mut().zeros = true;
    if let Ok(zeros) = reader.fill_buf().await {
        let n = zeros.len();
        reader.consume(n);
    }
    reader.get_mut().zeros = false;
    reader.get_mut().replay = waiting;
}

async fn serve_connection(service: Arc<Service>, in_flight: Arc<AtomicUsize>, stream: UnixStream) {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(Wipeable {
        inner: read.take(LINE_LIMIT as u64),
        zeros: false,
        replay: Vec::new(),
    });
    loop {
        // Room for the longest line up front, so the line is never moved
        // (a move would leave a copy of a cloud key behind, unwiped).
        let mut line = String::with_capacity(LINE_LIMIT);
        match reader.read_line(&mut line).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let request = serde_json::from_str::<Request>(line.trim());
        // The line a cloud key arrived in is wiped at once, and so is the
        // reader's buffer it passed through; the key itself is wiped when
        // the request is done with it.
        if let Ok(Request::SetCloudKey { .. }) = request {
            wipe(std::mem::take(&mut line));
            wipe_buffered(&mut reader).await;
        }
        if let Ok(Request::Subscribe) = request {
            // From here on the connection only carries events. It never
            // counts as in flight: an open subscriber must not hold back a
            // restart, and the client reconnects after one.
            reader.get_mut().inner.set_limit(LINE_LIMIT as u64);
            serve_subscriber(&service, &mut reader, &mut write).await;
            return;
        }
        // In flight from the moment a full line arrives until the answer is
        // written, so a restart never cuts a reply short.
        let busy = InFlight::enter(&in_flight);
        let response = match request {
            Ok(req) if streams(&req) => {
                match handle_streaming(&service, req, &mut write).await {
                    Some(r) => r,
                    None => return, // the client went away
                }
            }
            Ok(req) => service.handle(req).await,
            Err(_) => Response::Error {
                message: "I didn't understand that request.".into(),
            },
        };
        if write_line(&mut write, &response).await.is_err() {
            return;
        }
        drop(busy);
        // Allow the next request on this connection its own byte budget.
        reader.get_mut().inner.set_limit(LINE_LIMIT as u64);
    }
}

/// Writes the current `Status`, then every event as it happens, until the
/// client hangs up or a write fails. A subscriber that fell behind gets a
/// fresh `Status` in place of the events it missed. Anything the client sends
/// meanwhile is read only to notice when it goes away.
async fn serve_subscriber<R, W>(service: &Service, reader: &mut R, write: &mut W)
where
    R: AsyncReadExt + Unpin,
    W: AsyncWriteExt + Unpin,
{
    // Subscribe before reading the state, so nothing that happens in between is missed.
    let mut rx = service.events.subscribe();
    let first = Response::Status(service.status().await);
    if write_line(write, &first).await.is_err() {
        return;
    }
    let mut scratch = [0u8; 1024];
    loop {
        // Both branches are cancel-safe; the slower work happens after the select.
        let next = tokio::select! {
            next = rx.recv() => next,
            read = reader.read(&mut scratch) => match read {
                Ok(0) | Err(_) => return, // the client went away
                Ok(_) => continue,
            },
        };
        let Some(line) = service.event_line(next).await else {
            return;
        };
        if write_line(write, &line).await.is_err() {
            return;
        }
    }
}

async fn write_line<W: AsyncWriteExt + Unpin>(
    write: &mut W,
    resp: &Response,
) -> std::io::Result<()> {
    let mut out = serde_json::to_string(resp).map_err(std::io::Error::other)?;
    out.push('\n');
    write.write_all(out.as_bytes()).await
}

/// Whether `req` is answered with lines before its reply: a streamed ask,
/// and the app's runs with their steps.
fn streams(req: &Request) -> bool {
    matches!(
        req,
        Request::Ask { stream: true, .. } | Request::App(AppRequest::Ask { .. })
    )
}

/// Handles a streamed ask: progress lines are written as they happen, always
/// before the final reply, which is returned for the caller to write. The ask
/// always runs to the end, even if the client stops reading, so a change is
/// never cut off half way; `None` means the client went away.
async fn handle_streaming<W: AsyncWriteExt + Unpin>(
    service: &Service,
    req: Request,
    write: &mut W,
) -> Option<Response> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Response>();
    let progress = move |r: Response| {
        let _ = tx.send(r);
    };
    let handling = service.handle_with(req, &progress);
    tokio::pin!(handling);
    let mut gone = false;
    let response = loop {
        tokio::select! {
            biased;
            Some(event) = rx.recv() => {
                if !gone && write_line(write, &event).await.is_err() {
                    gone = true;
                }
            }
            response = &mut handling => break response,
        }
    };
    while let Ok(event) = rx.try_recv() {
        if !gone && write_line(write, &event).await.is_err() {
            gone = true;
        }
    }
    (!gone).then_some(response)
}

fn bind(socket: &Path) -> std::io::Result<UnixListener> {
    if let Some(dir) = socket.parent().filter(|d| !d.as_os_str().is_empty()) {
        // Only a folder this daemon creates is locked down; an existing one
        // (like /tmp) is never touched.
        let created = !dir.exists();
        std::fs::create_dir_all(dir)?;
        if created {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    if let Ok(meta) = std::fs::symlink_metadata(socket) {
        // Only clear out an old socket, never some other kind of file.
        if !meta.file_type().is_socket() {
            return Err(std::io::Error::other(
                "something else is already at the socket path",
            ));
        }
        if std::os::unix::net::UnixStream::connect(socket).is_ok() {
            return Err(std::io::Error::other(
                "the assistant is already running, so I won't take over its socket",
            ));
        }
        std::fs::remove_file(socket)?;
    }
    let listener = bind_private(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Binds with a umask that leaves no group or other access, so the socket is
/// never even briefly wider than 0600.
fn bind_private(socket: &Path) -> std::io::Result<UnixListener> {
    // SAFETY: umask only changes this process's file creation mask.
    let old = unsafe { libc::umask(0o177) };
    let result = UnixListener::bind(socket);
    unsafe { libc::umask(old) };
    result
}

/// Ready once the app's end of stdin is closed, which macOS does even when
/// the app crashes. What arrives before that is ignored. Reading blocks, so
/// it has a thread of its own; that one ends with the process.
fn app_gone() -> tokio::sync::oneshot::Receiver<()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = tx.send(());
    });
    rx
}

/// How long work under way may go on after the app has gone: first the
/// requests, then the blocking calls they leave behind.
const FINISH_WITHIN: Duration = Duration::from_secs(10);

/// What blocking calls get even when the requests took all of that, so a file
/// being written is finished. One that still isn't (a Keychain dialog nobody
/// answers) ends with the process.
const BLOCKING_AT_LEAST: Duration = Duration::from_secs(2);

fn app_gone_limit() -> Duration {
    debug_env_or("PIKKO_APP_GONE_MS", "")
        .parse()
        .map_or(FINISH_WITHIN, Duration::from_millis)
}

/// Waits until no request is being answered, at most `limit`, so a change
/// isn't cut off between two files.
async fn finish_requests(in_flight: &AtomicUsize, limit: Duration) {
    let idle = async {
        while in_flight.load(SeqCst) > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let _ = tokio::time::timeout(limit, idle).await;
}

/// How the daemon stopped, and what is left to do before the process ends.
struct Ending {
    code: std::process::ExitCode,
    /// Set when the app has gone: blocking calls may go on until then.
    until: Option<Instant>,
    /// Still listening, so a second agentd finds this one and doesn't start.
    /// While it waits (up to 10 s, then 2 s more), the kernel still accepts
    /// connections on this socket that nobody will ever answer: a client
    /// that connects then sees its request go unanswered until the process
    /// ends and the connection closes.
    /// The file is `None` when it couldn't be noted: then it is left there.
    socket: Option<(Option<SocketFile>, std::os::unix::net::UnixListener)>,
}

/// The socket file this agentd made, known by its device and inode, so it
/// is removed only while it is still that file.
struct SocketFile {
    path: PathBuf,
    id: (u64, u64),
}

impl SocketFile {
    fn identity(path: &Path) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path)
            .ok()
            .map(|m| (m.dev(), m.ino()))
    }

    /// The file at `path` now. Taken just after binding.
    fn of(path: &Path) -> Option<SocketFile> {
        Self::identity(path).map(|id| SocketFile {
            path: path.to_path_buf(),
            id,
        })
    }

    /// Removes the file, unless another agentd has put its own socket at the
    /// path since (it may have, after a long wait to stop).
    fn remove(self) {
        if Self::identity(&self.path) == Some(self.id) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl From<u8> for Ending {
    /// It never got to serve.
    fn from(code: u8) -> Ending {
        Ending {
            code: code.into(),
            until: None,
            socket: None,
        }
    }
}

fn main() -> std::process::ExitCode {
    // Note the program file before the socket exists: anything that sees the
    // socket may already be replacing the file (an upgrade, or the restart
    // test), and a stamp taken after that would never see a change.
    let exe_watch = ExeWatch::current();
    let args = Args::parse();
    let log = match &args.log {
        Some(file) => match applog::redirect(file) {
            Ok(r) => Some(r),
            Err(e) => {
                eprintln!("I couldn't write to the log, so I'm writing here instead: {e}");
                None
            }
        },
        None => None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("the runtime starts");
    let ending = runtime.block_on(run(args, exe_watch));
    match ending.until {
        Some(until) => {
            let left = until.saturating_duration_since(Instant::now());
            runtime.shutdown_timeout(left.max(BLOCKING_AT_LEAST));
        }
        // Waits for every blocking call, however long it takes.
        None => drop(runtime),
    }
    if let Some((file, listener)) = ending.socket {
        release(file, listener);
    }
    if let Some(log) = log {
        log.finish();
    }
    ending.code
}

/// Stops listening. In this order: once nobody listens, another agentd may
/// put its own socket at this path. Before that, one may already have (it
/// found the file gone, or replaced it), so only this agentd's own file goes,
/// and nothing when it couldn't be noted.
fn release(file: Option<SocketFile>, listener: std::os::unix::net::UnixListener) {
    if let Some(file) = file {
        file.remove();
    }
    drop(listener);
}

async fn run(args: Args, mut exe_watch: Option<ExeWatch>) -> Ending {
    if args.fake_cloud && !cfg!(debug_assertions) {
        eprintln!("--fake-cloud is only available in test builds.");
        return Ending::from(2);
    }
    if args.fake_local_groups.is_some() && !cfg!(debug_assertions) {
        eprintln!("--fake-local-groups is only available in test builds.");
        return Ending::from(2);
    }
    let socket = match args.socket.clone().map(Ok).unwrap_or_else(default_socket) {
        Ok(s) => s,
        Err(SocketPathError::NotFound) => {
            eprintln!("I couldn't find where to listen. Use --socket to tell me.");
            return Ending::from(1);
        }
        Err(e) => {
            eprintln!("{e}");
            return Ending::from(1);
        }
    };
    let listener = match bind(&socket) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("I couldn't start listening: {e}");
            return Ending::from(1);
        }
    };
    let socket_file = SocketFile::of(&socket);

    let (service, staging) = match build_service(&args, &socket) {
        Ok((s, staging)) => (Arc::new(s), staging),
        Err(e) => {
            eprintln!("I couldn't get ready: {e}");
            return Ending::from(1);
        }
    };
    // Standing jobs run on their clock. The pretend system (tests) starts
    // no scheduler unless a test build is told to, so the event streams the
    // tests count stay as they were.
    let schedule_jobs = !args.fake_system
        || (cfg!(feature = "test-hooks") && std::env::var("PIKKO_TEST_JOBS").as_deref() == Ok("1"))
        || (cfg!(debug_assertions) && std::env::var("PIKKO_TEST_AGENT_JOBS").as_deref() == Ok("1"));
    if schedule_jobs {
        pikko_agent::standing::spawn_scheduler(service.clone());
    }
    // Mac: agentd keeps the Homebrew install up to date (Ubuntu uses
    // unattended-upgrades instead).
    let upgrading = Arc::new(AtomicBool::new(false));
    if Platform::current() == Platform::Mac && !args.fake_system {
        start_mac_updater(upgrading.clone());
    }
    let in_flight = Arc::new(AtomicUsize::new(0));
    let check_ms: u64 = debug_env_or("PIKKO_RESTART_CHECK_MS", "")
        .parse()
        .unwrap_or(selfrestart::CHECK_EVERY.as_millis() as u64);
    let mut restart_check = tokio::time::interval(Duration::from_millis(check_ms.max(1)));
    let mut terminate =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
    // Removes moved-aside items older than a week, at start and then daily.
    let mut daily = tokio::time::interval(std::time::Duration::from_secs(24 * 3600));
    // Approvals nobody answered are announced as expired once their time is up.
    let mut expiry = tokio::time::interval(Duration::from_secs(30));
    let mut exit = std::process::ExitCode::SUCCESS;
    let mut gone = args.with_app.then(app_gone);
    let mut finish = false;
    loop {
        tokio::select! {
            _ = expiry.tick() => {
                service.executor.sweep_expired();
                if let Some(computer) = &service.computer {
                    computer.sweep_expired();
                }
            }
            _ = daily.tick() => {
                if service.journal.is_some() {
                    let svc = service.clone();
                    tokio::task::spawn_blocking(move || svc.sweep_journal());
                }
                if let Some(dir) = staging.clone() {
                    tokio::task::spawn_blocking(move || {
                        let week = std::time::Duration::from_secs(STAGING_KEEP_DAYS * 86_400);
                        if let Err(e) = purge_staging(&dir, week) {
                            eprintln!("I couldn't tidy the recoverable area: {e}");
                        }
                    });
                }
            }
            accepted = listener.accept() => {
                if let Ok((stream, _)) = accepted {
                    tokio::spawn(serve_connection(service.clone(), in_flight.clone(), stream));
                }
            }
            _ = restart_check.tick() => {
                let Some(watch) = exe_watch.as_mut() else { continue };
                let Some(replaced_for) = watch.replaced_for(Instant::now()) else { continue };
                if should_restart(
                    replaced_for,
                    in_flight.load(SeqCst),
                    service.executor.pending_count(),
                    upgrading.load(SeqCst),
                ) {
                    eprintln!("A new version of agentd was installed; restarting to use it.");
                    // Not 0, so even a unit with Restart=on-failure starts it again.
                    exit = std::process::ExitCode::from(selfrestart::RESTART_EXIT_CODE);
                    break;
                }
            }
            _ = async {
                match &mut gone {
                    Some(closed) => drop(closed.await),
                    None => std::future::pending().await,
                }
            } => {
                // Its runs stop after what they are doing, and are waited for.
                if let Some(app) = &service.app {
                    app.stop_all();
                }
                finish = true;
                break;
            }
            _ = tokio::signal::ctrl_c() => break,
            _ = terminate.recv() => break,
        }
    }
    let until = finish.then(|| Instant::now() + app_gone_limit());
    if let Some(until) = until {
        // Being told to stop ends this wait, as it does the loop above.
        tokio::select! {
            _ = finish_requests(&in_flight, until.saturating_duration_since(Instant::now())) => {}
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    Ending {
        code: exit,
        until,
        socket: listener.into_std().ok().map(|l| (socket_file, l)),
    }
}

fn start_mac_updater(upgrading: Arc<AtomicBool>) {
    let (Some(settings), Some(status)) = (updates::settings_path(), updates::status_path()) else {
        eprintln!("Automatic updates are unavailable: I couldn't find the home folder.");
        return;
    };
    // Only an agentd that Homebrew installed updates itself, and through the
    // Homebrew that installed it (a Mac can have both /opt/homebrew and
    // /usr/local): the canonical path (Cellar) first, then the path as run.
    let exe = std::env::current_exe().ok();
    let candidates = exe
        .iter()
        .flat_map(|e| [std::fs::canonicalize(e).ok(), Some(e.clone())])
        .flatten();
    let Some(brew) = candidates
        .filter_map(|e| updates::brew_for_exe(&e))
        .find(|b| b.exists())
    else {
        eprintln!("Automatic updates are off: this agentd wasn't installed by Homebrew.");
        return;
    };
    let current = Version::current();
    let url = debug_env_or("PIKKO_RELEASES_URL", updates::LATEST_RELEASE_URL);
    let source = match GithubLatest::new(url, &current.to_string()) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("Automatic updates are unavailable: {e}");
            return;
        }
    };
    let updater = Updater {
        current,
        settings,
        status,
        source,
        runner: Arc::new(ProcessRunner),
        brew: Some(brew),
        upgrading,
    };
    tokio::spawn(updater.run_forever());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Final review (core m3): after a cloud key's line the reader's own
    /// buffer is overwritten, and a request already waiting behind it is
    /// still read whole, then the socket again.
    #[tokio::test]
    async fn the_buffer_a_cloud_key_passed_through_is_wiped() {
        let (a, mut b) = tokio::io::duplex(4096);
        let mut reader = BufReader::with_capacity(
            256,
            Wipeable {
                inner: a.take(LINE_LIMIT as u64),
                zeros: false,
                replay: Vec::new(),
            },
        );
        b.write_all(b"{\"type\":\"set_cloud_key\",\"key\":\"sk-secret\"}\n{\"type\":\"status\"}\n")
            .await
            .unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert!(line.contains("sk-secret"));
        wipe_buffered(&mut reader).await;
        // What the BufReader holds now: zeros, then (once read) the next line.
        let mut next = String::new();
        reader.read_line(&mut next).await.unwrap();
        assert_eq!(next, "{\"type\":\"status\"}\n");
        b.write_all(b"{\"type\":\"history\"}\n").await.unwrap();
        let mut last = String::new();
        reader.read_line(&mut last).await.unwrap();
        assert_eq!(last, "{\"type\":\"history\"}\n");
    }

    #[tokio::test]
    async fn wiping_fills_the_whole_buffer_with_zeros() {
        let (a, mut b) = tokio::io::duplex(4096);
        let mut reader = BufReader::with_capacity(
            64,
            Wipeable {
                inner: a.take(LINE_LIMIT as u64),
                zeros: false,
                replay: Vec::new(),
            },
        );
        b.write_all(b"secret\n").await.unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        // The wipe's own read: a whole buffer of zeros.
        reader.get_mut().zeros = true;
        let got = reader.fill_buf().await.unwrap().to_vec();
        assert_eq!(got, vec![0u8; 64]);
    }

    #[tokio::test]
    async fn the_app_going_lets_a_request_finish_but_not_for_ever() {
        let in_flight = Arc::new(AtomicUsize::new(0));
        let long = Duration::from_secs(30);
        let started = Instant::now();
        finish_requests(&in_flight, long).await;
        assert!(started.elapsed() < Duration::from_secs(5), "nothing to do");

        let busy = InFlight::enter(&in_flight);
        let done = Arc::new(AtomicBool::new(false));
        let says = done.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            says.store(true, SeqCst);
            drop(busy);
        });
        finish_requests(&in_flight, long).await;
        assert!(done.load(SeqCst), "the request was cut off");

        let _stuck = InFlight::enter(&in_flight);
        finish_requests(&in_flight, Duration::from_millis(100)).await;
    }

    /// Task 3 review: after a long wait to stop, a second agentd may have put
    /// its own socket at the path. The first one must leave that one alone.
    #[tokio::test]
    async fn the_socket_file_is_removed_only_while_it_is_still_this_ones() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s.sock");

        let first = bind_private(&socket).unwrap();
        let mine = SocketFile::of(&socket).expect("the socket was just made");
        drop(first);
        std::fs::remove_file(&socket).unwrap();
        let _second = bind_private(&socket).unwrap();
        mine.remove();
        assert!(socket.exists(), "the newer agentd's socket was removed");

        let theirs = SocketFile::of(&socket).unwrap();
        theirs.remove();
        assert!(!socket.exists(), "its own socket stays behind");
    }

    /// Task 5 review: when the socket file couldn't be noted, the listener
    /// is still kept to the end and nothing at the path is removed.
    #[test]
    fn without_a_noted_file_the_socket_is_kept_and_not_removed() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        release(None, listener);
        assert!(
            socket.exists(),
            "a file this agentd can't vouch for was removed"
        );

        std::fs::remove_file(&socket).unwrap();
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        release(SocketFile::of(&socket), listener);
        assert!(!socket.exists());
    }

    #[tokio::test]
    async fn the_socket_is_born_private_even_with_a_wide_open_umask() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s.sock");
        let before = unsafe { libc::umask(0) };
        let listener = bind_private(&socket).unwrap();
        let after = unsafe { libc::umask(before) };
        assert_eq!(after, 0, "the old umask is put back");
        let mode = std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        drop(listener);
    }
}
