//! pikko-linkd: the phone link, started from the user session.
//!
//! It does nothing unless phone control is switched on: the file
//! `$XDG_CONFIG_HOME/pikko/phone-control-on` (or `~/.config/pikko/...`) must
//! exist, and it stops when that file goes. The relay's address comes from
//! `--relay`, `PIKKO_LINK_RELAY`, or the file `link-relay` beside the switch.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use pikko_agent::paths::default_socket;
use pikko_agent::secrets::SecretStore;
use pikko_link::control;
use pikko_link::link::{Config, Link};
use pikko_link::store::Store;

#[derive(Parser)]
#[command(name = "pikko-linkd", about = "The Pikko phone link")]
struct Args {
    /// The relay, like wss://relay.example. There is no default.
    #[arg(long)]
    relay: Option<String>,
    /// agentd's socket. Defaults to the usual place.
    #[arg(long)]
    agentd_socket: Option<PathBuf>,
    /// This service's control socket. Defaults beside agentd's socket.
    #[arg(long)]
    control_socket: Option<PathBuf>,
    /// The name phones see for this computer.
    #[arg(long)]
    name: Option<String>,
}

fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(d).join("pikko");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("pikko")
}

fn secret_store() -> Arc<dyn SecretStore> {
    #[cfg(feature = "test-hooks")]
    if let Some(f) = std::env::var_os("PIKKO_LINK_SECRET_FILE") {
        return Arc::new(pikko_link::store::FileSecrets(PathBuf::from(f)));
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(pikko_agent::secrets::KeyringStore)
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(pikko_agent::secrets::MacKeychainStore)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Arc::new(pikko_agent::secrets::MemoryStore::default())
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args = Args::parse();
    let cfg_dir = config_dir();
    let switch = cfg_dir.join("phone-control-on");
    if !switch.exists() {
        eprintln!("Phone control is off, so there is nothing to start.");
        return std::process::ExitCode::SUCCESS;
    }
    let relay = args
        .relay
        .or_else(|| std::env::var("PIKKO_LINK_RELAY").ok())
        .or_else(|| std::fs::read_to_string(cfg_dir.join("link-relay")).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let Some(relay) = relay else {
        eprintln!("No relay is set. Give --relay, PIKKO_LINK_RELAY or the link-relay file.");
        return std::process::ExitCode::from(2);
    };
    let agentd = match args.agentd_socket.map(Ok).unwrap_or_else(default_socket) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::from(2);
        }
    };
    let control_path = args
        .control_socket
        .unwrap_or_else(|| agentd.with_file_name("link.sock"));
    let store = match Store::open(secret_store()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("I couldn't open the saved phones: {e}");
            return std::process::ExitCode::from(1);
        }
    };
    let mut cfg = Config::new(relay, agentd);
    if let Some(n) = args.name {
        cfg.computer_name = n;
    }
    let listener = match control::bind(&control_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("I couldn't open the control socket: {e}");
            return std::process::ExitCode::from(1);
        }
    };
    let link = Link::start(cfg, store);
    let ctl = tokio::spawn(control::serve(listener, link.clone()));
    // Phone control switched off, or asked to stop: close every room and go.
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("signal handler");
    loop {
        tokio::select! {
            _ = tick.tick() => if !switch.exists() { break },
            _ = tokio::signal::ctrl_c() => break,
            _ = term.recv() => break,
        }
    }
    link.shutdown();
    ctl.abort();
    let _ = std::fs::remove_file(&control_path);
    std::process::ExitCode::SUCCESS
}
