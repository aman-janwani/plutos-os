//! pikko-browser: the Plutos Browser window, or the sandbox check:
//!   pikko-browser                     the window (a second launch brings the
//!                                     running one forward: `org.pikkoos.Browser`)
//!   pikko-browser --doctor [--json]   exits 0 when WebKit's sandbox is on, 3
//!                                     when it is off, 2 on a wrong argument.

use std::process::ExitCode;

use gtk4::prelude::*;
use pikko_browser::doctor::{self, EXIT_SANDBOX_OFF};

const USAGE: &str = "usage: pikko-browser [--doctor [--json]]";

fn main() -> ExitCode {
    // SAFETY: first thing in main, before GTK, GStreamer, WebKit or any other thread.
    unsafe { pikko_browser::env::scrub_env() };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let json = match args.as_slice() {
        [] => {
            // GApplication sees no arguments: the browser takes none.
            let code = pikko_browser::window::build().run_with_args::<&str>(&[]);
            return ExitCode::from(code.get());
        }
        // The doctor's own child: the live check, which WebKit may abort.
        [doctor::PROBE_ARG] => return doctor::probe_child_main(),
        ["--doctor"] => false,
        ["--doctor", "--json"] | ["--json", "--doctor"] => true,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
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
