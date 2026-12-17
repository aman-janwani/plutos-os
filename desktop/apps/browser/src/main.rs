//! Task 45j stub: Task 45a owns this file. 45j adds only the test-hooks line
//! at the top of `main`.

fn main() -> std::process::ExitCode {
    #[cfg(feature = "test-hooks")]
    if let Some(code) = pikko_browser::compat::hook_main(std::env::args().skip(1)) {
        return code;
    }
    std::process::ExitCode::from(2)
}
