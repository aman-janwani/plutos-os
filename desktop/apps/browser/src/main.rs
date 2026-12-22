//! pikko-browser: the Plutos Browser window, or the sandbox check:
//!   pikko-browser [--private-window] [ADDRESS]
//!                                     the window, or a private one, on an
//!                                     http or https address (a second launch
//!                                     hands its words to the running one:
//!                                     `org.pikkoos.Browser`)
//!   pikko-browser --web-app ID        a ready-made web app's own window
//!                                     (`pikko_webapps::ready`), as a program
//!                                     of its own: `org.pikkoos.WebApp.<part>`
//!   pikko-browser --doctor [--json]   exits 0 when WebKit's sandbox is on, 3
//!                                     when it is off, 2 on a wrong argument.

use std::process::ExitCode;

use gtk4::prelude::*;
use pikko_browser::doctor::{self, EXIT_SANDBOX_OFF};
use pikko_browser::webapp;

const USAGE: &str =
    "usage: pikko-browser [--private-window] [ADDRESS] | --web-app ID | --doctor [--json]";

fn main() -> ExitCode {
    // SAFETY: first thing in main, before GTK, GStreamer, WebKit or any other thread.
    unsafe { pikko_browser::env::scrub_env() };
    // Test rig only: Task 45j's Open in Firefox path, driven alone.
    #[cfg(feature = "test-hooks")]
    if let Some(code) = pikko_browser::compat::hook_main(std::env::args().skip(1)) {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let json = match words.as_slice() {
        // The doctor's own child: the live check, which WebKit may abort.
        [doctor::PROBE_ARG] => return doctor::probe_child_main(),
        ["--doctor"] => false,
        ["--doctor", "--json"] | ["--json", "--doctor"] => true,
        [webapp::OPTION, id] => {
            let Some(app) = pikko_webapps::ready::by_id(id) else {
                eprintln!("pikko-browser: there's no web app by that name");
                return ExitCode::from(2);
            };
            let all = ["pikko-browser", webapp::OPTION, app.id];
            let code = pikko_browser::window::build(Some(app)).run_with_args(&all);
            return ExitCode::from(code.get());
        }
        _ if words
            .iter()
            .any(|w| w.starts_with("--") && *w != "--private-window") =>
        {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
        _ => {
            // The window: GApplication hands these words to the running
            // browser on a second launch (only `--private-window` and http or
            // https addresses are taken, `pikko_browser::parse_args`).
            let mut all = vec!["pikko-browser".to_owned()];
            all.extend(args.iter().cloned());
            let code = pikko_browser::window::build(None).run_with_args(&all);
            return ExitCode::from(code.get());
        }
    };
    let report = doctor::run_doctor();
    print!("{}", doctor::render(&report, json));
    if report.sandbox.safe() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_SANDBOX_OFF)
    }
}
