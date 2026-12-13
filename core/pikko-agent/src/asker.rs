//! Who is asking: the name of the phone (or other remote client) a request
//! came from, so History can say "from Pixel 8".
//!
//! It is carried with the running request (a task-local), not in every
//! function's arguments, and only `Service` sets it, for an
//! `OnBehalf` request. It is a label for the person to read. It is never
//! used to decide what is allowed.

use std::future::Future;

/// The longest name kept.
pub const MAX_NAME_CHARS: usize = 40;

tokio::task_local! {
    static ASKER: Option<String>;
}

/// Makes a name safe to show: control characters and direction marks go,
/// spaces are trimmed, and it is cut to 40 characters. `None` if nothing
/// readable is left.
pub fn clean_name(raw: &str) -> Option<String> {
    let name: String = raw
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(MAX_NAME_CHARS)
        .collect();
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Runs `fut` as a request from `name`.
pub async fn scope<F: Future>(name: Option<String>, fut: F) -> F::Output {
    ASKER.scope(name, fut).await
}

/// The asker of the request being served, if it came from a remote client.
pub fn current() -> Option<String> {
    ASKER.try_with(|a| a.clone()).ok().flatten()
}
