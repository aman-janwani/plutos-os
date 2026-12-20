//! Turns EasyPrivacy (Adblock Plus's syntax) into the WebKit rules Plutos
//! Browser reads, for the package build and the tests
//! (desktop/apps/browser/data/easyprivacy/easyprivacy.sh):
//!   tracker-list IN.txt OUT.json
//! The result must pass the browser's own check, or nothing is written.

use std::process::ExitCode;

use pikko_browser_core::easylist::convert;
use pikko_browser_core::filters::validate_filter;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("usage: tracker-list IN.txt OUT.json");
        return ExitCode::from(2);
    };
    let text = match std::fs::read_to_string(input) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("tracker-list: {input}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let list = convert(&text);
    let json = list.to_json();
    let rules = match validate_filter(&json) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("tracker-list: the browser would refuse the result: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = std::fs::write(output, json) {
        eprintln!("tracker-list: {output}: {e}");
        return ExitCode::FAILURE;
    }
    println!(
        "tracker-list: {rules} rules; {} lines WebKit can't say were left out",
        list.skipped
    );
    ExitCode::SUCCESS
}
