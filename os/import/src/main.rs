use pikko_import::{Dirs, ImportCall, ImportReply, System, handle_call, run_import, wifi};
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "pikko-import run --bundle <dir> [--json-progress]\npikko-import call    (reads one JSON call from standard input: \"Find\", \"FindAsking\", {\"Run\":{\"token\":\"..\"}} or \"Status\")";

fn user_name() -> Option<String> {
    let u = std::env::var("USER")
        .ok()
        .or_else(|| std::env::var("LOGNAME").ok())?;
    (!u.is_empty() && !u.contains(':') && !u.contains('\0')).then_some(u)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dirs = match Dirs::from_env() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match args.first().map(String::as_str) {
        Some("run") => {
            let mut bundle = None;
            let mut json = false;
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--bundle" => bundle = it.next().map(PathBuf::from),
                    "--json-progress" => json = true,
                    _ => {
                        eprintln!("{HELP}");
                        return ExitCode::from(2);
                    }
                }
            }
            let Some(bundle) = bundle else {
                eprintln!("{HELP}");
                return ExitCode::from(2);
            };
            let Some(user) = user_name() else {
                eprintln!("could not tell which user this is");
                return ExitCode::from(2);
            };
            let mut emit = |v: serde_json::Value| {
                if json {
                    println!("{v}");
                } else if let Some(e) = v.get("event").and_then(|e| e.as_str()) {
                    match e {
                        "file" => println!("copied {}", v["name"].as_str().unwrap_or("")),
                        "skipped" => println!(
                            "left out {}: {}",
                            v["what"].as_str().unwrap_or(""),
                            v["reason"].as_str().unwrap_or("")
                        ),
                        "done" => println!("done"),
                        _ => {}
                    }
                }
            };
            let mut add = |s: &wifi::Settings| wifi::add_connection(s);
            match run_import(&bundle, &dirs, &user, &mut add, &mut emit) {
                Ok(_) => ExitCode::SUCCESS,
                Err(e) => {
                    if json {
                        println!("{}", serde_json::json!({ "event": "failed", "message": e }));
                    } else {
                        eprintln!("{e}");
                    }
                    ExitCode::from(1)
                }
            }
        }
        Some("call") => {
            let mut text = String::new();
            if std::io::stdin()
                .take(1 << 16)
                .read_to_string(&mut text)
                .is_err()
            {
                return ExitCode::from(2);
            }
            let reply = match serde_json::from_str::<ImportCall>(&text) {
                Ok(call) => {
                    let exe = std::env::current_exe().unwrap_or_else(|_| "pikko-import".into());
                    handle_call(call, &dirs, &System, &exe)
                }
                Err(_) => ImportReply::Failed {
                    message: "that request is not one the import understands".into(),
                },
            };
            println!("{}", serde_json::to_string(&reply).unwrap_or_default());
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{HELP}");
            ExitCode::from(2)
        }
    }
}
