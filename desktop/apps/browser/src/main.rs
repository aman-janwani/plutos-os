//! Stub for the failing run.
fn main() -> std::process::ExitCode {
    let d = pikko_browser::doctor::run_doctor();
    print!("{}", pikko_browser::doctor::render(&d, true));
    std::process::ExitCode::from(1)
}
