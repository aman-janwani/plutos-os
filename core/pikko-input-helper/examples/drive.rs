//! Test driver: starts the helper the way agentd does (a child with a socket
//! pair, through `RemoteHelper`), sends each request in order, prints each
//! response as one JSON line, then closes the pair.
//!
//!   cargo run -p pikko-input-helper --example drive -- [--fake-guard FILE] REQUEST_JSON...
//!   cargo run -p pikko-input-helper --example drive -- [--fake-guard FILE] pap-dump [SCOPE [WAIT_MS]]
//!
//! A REQUEST_JSON of the form `{"PapInvoke": {"app_id": ID, "verb": VERB,
//! "params": {...}, "timeout_ms": MS, "key": KEY}}` (`params`, `timeout_ms`
//! and `key` may be left out) is one named action (Task 17): the helper is
//! started, its tree read until the app's window (and the node keyed KEY,
//! or the window's verb VERB) is there, for at most 5 s, then the action
//! is invoked on that node (on the window without a key) and its answer
//! printed as one JSON line (`{"kind":"pap_invoked","value":...}`).
//!
//! `pap-dump` sends one `PapRead` (a snapshot; SCOPE is `focused`, `all`,
//! the default, or `app:<app id>`) and prints each frame of the answer as
//! one line of `pap_schema::frame_to_json`, its string refs resolved
//! through the answer's own string table. With WAIT_MS the helper is
//! started first (a `PapConfig`) and the read waits that long (so apps can
//! reach the helper's PAP socket meanwhile, `t_pap_interim.sh`).
//!
//! Needs the helper binary built (`cargo build -p pikko-input-helper`), found
//! beside this example's folder, or at `$PIKKO_INPUT_HELPER`.

use std::path::PathBuf;

use pikko_agent::computer::helper_protocol::handle;
use pikko_agent::computer::pap::{PapInvoke, PapRead, PapScope, PapUpdate};
use pikko_agent::computer::{ChildLauncher, InputHelper, RemoteHelper, Request};

fn helper_binary() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("PIKKO_INPUT_HELPER") {
        return Ok(p.into());
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    // target/<profile>/examples/drive -> target/<profile>/pikko-input-helper
    let beside = me
        .parent()
        .and_then(|d| d.parent())
        .map(|d| d.join("pikko-input-helper"));
    match beside {
        Some(p) if p.exists() => Ok(p),
        _ => Err("Build the helper first: cargo build -p pikko-input-helper".into()),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut helper_args = vec!["--fd".to_string(), "3".to_string()];
    if args.first().map(String::as_str) == Some("--fake-guard") {
        if args.len() < 2 {
            eprintln!("--fake-guard needs a file");
            return std::process::ExitCode::from(2);
        }
        helper_args.push(args.remove(0));
        helper_args.push(args.remove(0));
    }
    let pap_dump = args.first().map(String::as_str) == Some("pap-dump");
    let wait = match args.get(2).filter(|_| pap_dump).map(|w| w.parse::<u64>()) {
        Some(Ok(ms)) => Some(ms),
        None => None,
        Some(Err(_)) => {
            eprintln!("pap-dump's wait is a number of ms");
            return std::process::ExitCode::from(2);
        }
    };
    let dump = match args.first().map(String::as_str) {
        Some("pap-dump") => match scope(args.get(1).map(String::as_str)) {
            Some(s) if args.len() <= 3 => Some(s),
            _ => {
                eprintln!("pap-dump takes one scope: focused, all or app:<app id>");
                return std::process::ExitCode::from(2);
            }
        },
        _ => None,
    };
    let mut requests = Vec::new();
    for text in args.iter().filter(|_| dump.is_none()) {
        if let Some(named) = named_action(text) {
            match named {
                Ok(n) => {
                    requests.push(Req::Named(n));
                    continue;
                }
                Err(e) => {
                    eprintln!("Not a named action: {text} ({e})");
                    return std::process::ExitCode::from(2);
                }
            }
        }
        match serde_json::from_str::<Request>(text) {
            Ok(r) => requests.push(Req::Plain(r)),
            Err(e) => {
                eprintln!("Not a request: {text} ({e})");
                return std::process::ExitCode::from(2);
            }
        }
    }
    let program = match helper_binary() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::from(2);
        }
    };
    let remote = RemoteHelper::new(Box::new(ChildLauncher::new(program).with_args(helper_args)));
    if let Some(scope) = dump {
        if let Some(ms) = wait {
            if let Err(e) = remote.pap_config(Default::default()).await {
                eprintln!("The helper didn't start: {e}");
                return std::process::ExitCode::from(1);
            }
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
        let read = PapRead {
            keep: true,
            since: None,
            scope,
            shape: pap_tree::Shape::default(),
        };
        return match remote.pap_read(read).await {
            Ok(update) => print_frames(&update),
            Err(e) => {
                eprintln!("The helper couldn't read the trees: {e}");
                std::process::ExitCode::from(1)
            }
        };
    }
    for request in requests {
        let request = match request {
            Req::Plain(r) => r,
            Req::Named(n) => match n.on(&remote).await {
                Ok(invoke) => Request::PapInvoke { invoke },
                Err(e) => {
                    eprintln!("{e}");
                    return std::process::ExitCode::from(1);
                }
            },
        };
        let response = handle(&remote, request).await;
        match serde_json::to_string(&response) {
            Ok(line) => println!("{line}"),
            Err(e) => {
                eprintln!("Couldn't print an answer: {e}");
                return std::process::ExitCode::from(1);
            }
        }
    }
    // Dropping the helper closes the pair; the child exits.
    drop(remote);
    std::process::ExitCode::SUCCESS
}

enum Req {
    Plain(Request),
    Named(Named),
}

/// One named action, as `t_pap_office.sh` writes it.
struct Named {
    app_id: String,
    verb: String,
    params: serde_json::Value,
    timeout_ms: u32,
    key: Option<String>,
}

/// `{"PapInvoke": {...}}`, if `text` is one (see the module docs).
fn named_action(text: &str) -> Option<Result<Named, String>> {
    use serde_json::Value;
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?.get("PapInvoke")?;
    let str_of = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
    Some((|| {
        Ok(Named {
            app_id: str_of("app_id").ok_or("it needs an app_id")?,
            verb: str_of("verb").ok_or("it needs a verb")?,
            params: o.get("params").cloned().unwrap_or(Value::Null),
            timeout_ms: match o.get("timeout_ms") {
                None => 2000,
                Some(t) => t
                    .as_u64()
                    .and_then(|t| u32::try_from(t).ok())
                    .ok_or("timeout_ms is a number of ms")?,
            },
            key: str_of("key"),
        })
    })())
}

impl Named {
    /// The invoke, on the node it names in the helper's tree now: read
    /// again every 200 ms, for at most 5 s, until it is there (an app
    /// reaches a new helper's PAP socket a moment after it starts).
    async fn on(self, remote: &RemoteHelper) -> Result<PapInvoke, String> {
        remote
            .pap_config(Default::default())
            .await
            .map_err(|e| format!("The helper didn't start: {e}"))?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let read = PapRead {
                keep: true,
                since: None,
                scope: PapScope::All,
                shape: pap_tree::Shape::default(),
            };
            let update = remote
                .pap_read(read)
                .await
                .map_err(|e| format!("The helper couldn't read the trees: {e}"))?;
            let m = mirror_of(&update)?;
            if let Some(node) = self.node_in(&m) {
                // Judged as agentd judges it: the same node, verb and risk.
                let act = pikko_agent::computer::ComputerAction::Act {
                    node: format!("#{node}"),
                    action: self.verb.clone(),
                    params: self.params.clone(),
                };
                let refs = pap_tree::Refs::new(&m);
                let never_show = pikko_agent::computer::NeverShow::default();
                let plan = pikko_agent::computer::rules::plan_pap(&act, &m, &refs, &never_show)
                    .map_err(|v| format!("Not done: {v:?}"))?;
                return Ok(PapInvoke {
                    node: plan.node,
                    action: plan.verb,
                    params: plan.params,
                    change_id: uuid::Uuid::new_v4(),
                    pap_seq: m.seq(),
                    risk: plan.risk,
                    wait_for: None,
                    timeout_ms: self.timeout_ms,
                });
            }
            if std::time::Instant::now() >= until {
                return Err(format!(
                    "No {} window with {} in the tree",
                    self.app_id,
                    self.key.as_deref().unwrap_or(&self.verb)
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    /// The node keyed `key` in the app's window, or the window when it
    /// offers `verb`.
    fn node_in(&self, m: &pap_tree::Mirror) -> Option<u64> {
        let window_key = format!("window.{}", self.app_id);
        let window = m.iter().find(|n| n.key.as_deref() == Some(&window_key))?;
        match &self.key {
            Some(k) => {
                // Under that window only.
                let mut stack = window.children.clone();
                let mut seen = std::collections::HashSet::new();
                while let Some(id) = stack.pop() {
                    let Some(n) = m.node(id).filter(|_| seen.insert(id)) else {
                        continue;
                    };
                    if n.key.as_deref() == Some(k.as_str()) {
                        return Some(id);
                    }
                    stack.extend(n.children.iter().copied());
                }
                None
            }
            None => window
                .actions
                .iter()
                .filter_map(|i| m.action(*i))
                .any(|a| a.id == self.verb)
                .then_some(window.id),
        }
    }
}

/// One answer's tree.
fn mirror_of(update: &PapUpdate) -> Result<pap_tree::Mirror, String> {
    let mut m = pap_tree::Mirror::new();
    m.clear_strings();
    for bytes in &update.frames {
        let f = pap_schema::decode_frame(bytes, usize::MAX)
            .map_err(|e| format!("The helper sent a frame I can't read: {e}"))?;
        m.apply(&f)
            .map_err(|e| format!("The helper sent a tree I can't read: {e:?}"))?;
    }
    Ok(m)
}

fn scope(arg: Option<&str>) -> Option<PapScope> {
    match arg {
        None | Some("all") => Some(PapScope::All),
        Some("focused") => Some(PapScope::Focused),
        Some(a) => a
            .strip_prefix("app:")
            .filter(|id| !id.is_empty())
            .map(|id| PapScope::App(id.to_string())),
    }
}

/// Each frame as one JSON line. The answer is self-contained: its table
/// starts empty and each frame's new strings are added as it is read.
fn print_frames(update: &PapUpdate) -> std::process::ExitCode {
    use pap_schema::{Body, StringTable, decode_frame, frame_to_json};
    let mut strings = StringTable::default();
    for bytes in &update.frames {
        let frame = match decode_frame(bytes, usize::MAX) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("The helper sent a frame I can't read: {e}");
                return std::process::ExitCode::from(1);
            }
        };
        let new = match &frame.body {
            Body::Snapshot(s) => s.new_strings.as_slice(),
            Body::Diff(d) => d.new_strings.as_slice(),
            _ => &[],
        };
        if let Err(e) = strings.extend(new) {
            eprintln!("The helper sent strings I can't read: {e}");
            return std::process::ExitCode::from(1);
        }
        println!("{}", frame_to_json(&frame, &strings));
    }
    std::process::ExitCode::SUCCESS
}
