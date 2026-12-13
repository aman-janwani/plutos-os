//! The commands this person has run, per folder, for the ghost suggestion at the prompt.
//!
//! Purely local. The list is kept in a file on this device and is read only by the
//! suggestion; nothing here, and nothing that calls it, sends history anywhere. A command
//! that looks like it carries a secret is never recorded.

use serde::{Deserialize, Serialize};

pub const MAX_HISTORY: usize = 2000;
const MIN_CHARS: usize = 2;
const MAX_CHARS: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(rename = "c")]
    pub command: String,
    #[serde(rename = "d")]
    pub cwd: String,
}

#[derive(Debug, Default, Clone)]
pub struct History {
    /// Oldest first.
    entries: Vec<Entry>,
}

/// Words that mean the line probably holds a password or a key.
const SECRET_WORDS: [&str; 14] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "authorization",
    "bearer ",
    "private_key",
    "sshpass",
    "credential",
    "--pass",
    "-p=",
];

pub fn looks_secret(cmd: &str) -> bool {
    let low = cmd.to_lowercase();
    SECRET_WORDS.iter().any(|w| low.contains(w))
}

/// Worth suggesting again: one plain line of a sensible length, not a `#` note or question,
/// and nothing secret-looking.
pub fn worth_keeping(cmd: &str) -> bool {
    let n = cmd.chars().count();
    (MIN_CHARS..=MAX_CHARS).contains(&n)
        && !cmd.starts_with('#')
        && !cmd.chars().any(|c| c.is_control())
        && !looks_secret(cmd)
}

impl History {
    pub fn new() -> History {
        History::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Notes a command that ran in `cwd`. Returns true when the list changed.
    pub fn record(&mut self, command: &str, cwd: &str) -> bool {
        let command = command.trim();
        if cwd.is_empty() || !worth_keeping(command) {
            return false;
        }
        // The newest use of a line moves it to the end.
        self.entries
            .retain(|e| !(e.command == command && e.cwd == cwd));
        self.entries.push(Entry {
            command: command.to_string(),
            cwd: cwd.to_string(),
        });
        if self.entries.len() > MAX_HISTORY {
            let extra = self.entries.len() - MAX_HISTORY;
            self.entries.drain(..extra);
        }
        true
    }

    /// The rest of the newest command run in `cwd` that starts with `typed`. None when
    /// nothing was typed, nothing matches, or the match is exactly what is typed.
    pub fn suggest(&self, typed: &str, cwd: &str) -> Option<String> {
        if typed.trim().is_empty() || typed.chars().count() > MAX_CHARS {
            return None;
        }
        self.entries
            .iter()
            .rev()
            .filter(|e| e.cwd == cwd)
            .find_map(|e| {
                e.command
                    .strip_prefix(typed)
                    .filter(|rest| !rest.is_empty())
                    .map(str::to_string)
            })
    }

    /// One JSON object per line.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for e in &self.entries {
            if let Ok(l) = serde_json::to_string(e) {
                out.push_str(&l);
                out.push('\n');
            }
        }
        out
    }

    /// Reads the file back; a bad line, or one that would not be kept now, is skipped.
    pub fn from_text(text: &str) -> History {
        let mut h = History::new();
        for l in text.lines() {
            if let Ok(e) = serde_json::from_str::<Entry>(l) {
                h.record(&e.command, &e.cwd);
            }
        }
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_the_newest_match_in_the_same_folder() {
        let mut h = History::new();
        h.record("git commit -m old", "/a");
        h.record("git status", "/a");
        h.record("git checkout main", "/b");
        assert_eq!(h.suggest("git ", "/a").as_deref(), Some("status"));
        assert_eq!(h.suggest("git c", "/b").as_deref(), Some("heckout main"));
        // Another folder's history is not offered here.
        assert_eq!(h.suggest("git c", "/a").as_deref(), Some("ommit -m old"));
        assert_eq!(h.suggest("git ch", "/a"), None);
        assert_eq!(h.suggest("git status", "/a"), None);
        assert_eq!(h.suggest("", "/a"), None);
        assert_eq!(h.suggest("  ", "/a"), None);
        assert_eq!(h.suggest("git ", "/nowhere"), None);
    }

    #[test]
    fn a_repeat_moves_to_the_end() {
        let mut h = History::new();
        h.record("make test", "/a");
        h.record("make build", "/a");
        h.record("make test", "/a");
        assert_eq!(h.len(), 2);
        assert_eq!(h.suggest("make ", "/a").as_deref(), Some("test"));
    }

    #[test]
    fn secrets_notes_and_junk_are_not_kept() {
        let mut h = History::new();
        assert!(!h.record("export API_KEY=abc", "/a"));
        assert!(!h.record("curl -H 'Authorization: Bearer x' u", "/a"));
        assert!(!h.record("mysql --password=x", "/a"));
        assert!(!h.record("# what is this", "/a"));
        assert!(!h.record("x", "/a"));
        assert!(!h.record("ls\u{1b}[2J", "/a"));
        assert!(!h.record(&"a".repeat(301), "/a"));
        assert!(!h.record("ls", ""));
        assert!(h.is_empty());
        assert!(h.record("ls -la", "/a"));
    }

    #[test]
    fn the_list_is_capped_keeping_the_newest() {
        let mut h = History::new();
        for i in 0..(MAX_HISTORY + 10) {
            h.record(&format!("cmd {i}"), "/a");
        }
        assert_eq!(h.len(), MAX_HISTORY);
        assert!(h.suggest("cmd 0", "/a").is_none());
        assert!(h.suggest("cmd 2009", "/a").is_none());
        assert_eq!(h.suggest("cmd 200", "/a").as_deref(), Some("9"));
    }

    #[test]
    fn it_round_trips_and_skips_bad_lines() {
        let mut h = History::new();
        h.record("ls -la", "/a");
        h.record("git status", "/b");
        let text = format!(
            "{}not json\n{{\"c\":\"export TOKEN=1\",\"d\":\"/a\"}}\n",
            h.to_text()
        );
        let back = History::from_text(&text);
        assert_eq!(back.len(), 2);
        assert_eq!(back.suggest("git", "/b").as_deref(), Some(" status"));
    }
}
