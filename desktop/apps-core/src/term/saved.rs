//! Saved commands: a block's command kept under a name. They live in the Terminal's own
//! config file (`profiles::Config`, `~/.config/pikko/terminal.json`), the same place as the
//! profiles, and never leave this device. Pure logic: nothing here runs a command.

use serde::{Deserialize, Serialize};

use super::ask::validate_suggestion;
use super::profiles::Config;

pub const MAX_SAVED: usize = 100;
pub const MAX_NAME_CHARS: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedCommand {
    pub id: u64,
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedError {
    NameEmpty,
    NameTooLong,
    NameTaken,
    /// The command is empty, has more than one line, hidden control characters, or is too long.
    BadCommand,
    TooMany,
    NotFound,
}

impl SavedError {
    pub fn words(&self) -> &'static str {
        match self {
            Self::NameEmpty => "Give it a name.",
            Self::NameTooLong => "That name is too long (60 characters at most).",
            Self::NameTaken => "Another saved command already has that name.",
            Self::BadCommand => "A saved command must be one plain line of text.",
            Self::TooMany => "You can keep up to 100 saved commands. Delete one first.",
            Self::NotFound => "That saved command is gone.",
        }
    }
}

fn clean_name(name: &str) -> Result<String, SavedError> {
    let n: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let n = n.trim().to_string();
    if n.is_empty() {
        return Err(SavedError::NameEmpty);
    }
    if n.chars().count() > MAX_NAME_CHARS {
        return Err(SavedError::NameTooLong);
    }
    Ok(n)
}

fn clean_command(cmd: &str) -> Result<String, SavedError> {
    validate_suggestion(cmd)
        .map(|c| c.trim().to_string())
        .map_err(|_| SavedError::BadCommand)
}

/// A name to start from: the command's first words.
pub fn suggested_name(command: &str) -> String {
    let words: Vec<&str> = command.split_whitespace().take(3).collect();
    let n: String = words.join(" ");
    n.chars().take(MAX_NAME_CHARS).collect()
}

impl Config {
    pub fn saved_list(&self) -> &[SavedCommand] {
        &self.saved
    }

    fn name_taken(&self, name: &str, except: Option<u64>) -> bool {
        let low = name.to_lowercase();
        self.saved
            .iter()
            .any(|s| Some(s.id) != except && s.name.to_lowercase() == low)
    }

    /// Saves a command under a name; returns its id.
    pub fn add_saved(&mut self, name: &str, command: &str) -> Result<u64, SavedError> {
        let name = clean_name(name)?;
        let command = clean_command(command)?;
        if self.saved.len() >= MAX_SAVED {
            return Err(SavedError::TooMany);
        }
        if self.name_taken(&name, None) {
            return Err(SavedError::NameTaken);
        }
        let id = self.saved.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.saved.push(SavedCommand { id, name, command });
        Ok(id)
    }

    pub fn update_saved(&mut self, id: u64, name: &str, command: &str) -> Result<(), SavedError> {
        let name = clean_name(name)?;
        let command = clean_command(command)?;
        if !self.saved.iter().any(|s| s.id == id) {
            return Err(SavedError::NotFound);
        }
        if self.name_taken(&name, Some(id)) {
            return Err(SavedError::NameTaken);
        }
        if let Some(s) = self.saved.iter_mut().find(|s| s.id == id) {
            s.name = name;
            s.command = command;
        }
        Ok(())
    }

    pub fn delete_saved(&mut self, id: u64) -> Result<(), SavedError> {
        let before = self.saved.len();
        self.saved.retain(|s| s.id != id);
        if self.saved.len() == before {
            Err(SavedError::NotFound)
        } else {
            Ok(())
        }
    }

    pub fn find_saved(&self, id: u64) -> Option<&SavedCommand> {
        self.saved.iter().find(|s| s.id == id)
    }

    /// Saved commands whose name or command contains `query` (any case); all when it is blank.
    pub fn saved_matching(&self, query: &str) -> Vec<&SavedCommand> {
        let q = query.trim().to_lowercase();
        self.saved
            .iter()
            .filter(|s| {
                q.is_empty()
                    || s.name.to_lowercase().contains(&q)
                    || s.command.to_lowercase().contains(&q)
            })
            .collect()
    }

    /// After reading the file: entries that would not pass `add_saved` are dropped, and the
    /// list is cut at the limit, so a hand-edited file can never put a bad line at a prompt.
    pub fn sanitize_saved(&mut self) {
        let mut seen: Vec<String> = Vec::new();
        let mut out: Vec<SavedCommand> = Vec::new();
        for s in std::mem::take(&mut self.saved) {
            let (Ok(name), Ok(command)) = (clean_name(&s.name), clean_command(&s.command)) else {
                continue;
            };
            let low = name.to_lowercase();
            if seen.contains(&low) || out.iter().any(|o| o.id == s.id) {
                continue;
            }
            seen.push(low);
            out.push(SavedCommand {
                id: s.id,
                name,
                command,
            });
            if out.len() >= MAX_SAVED {
                break;
            }
        }
        self.saved = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_list_edit_delete() {
        let mut c = Config::default();
        let a = c.add_saved("  Start server ", "node server.js").unwrap();
        let b = c.add_saved("Tests", "npm test").unwrap();
        assert_ne!(a, b);
        assert_eq!(c.saved_list().len(), 2);
        assert_eq!(c.find_saved(a).unwrap().name, "Start server");
        c.update_saved(a, "Serve", "node server.js --port 80")
            .unwrap();
        assert_eq!(c.find_saved(a).unwrap().command, "node server.js --port 80");
        c.delete_saved(a).unwrap();
        assert_eq!(c.saved_list().len(), 1);
        assert_eq!(c.delete_saved(a), Err(SavedError::NotFound));
        assert_eq!(c.update_saved(a, "x", "y"), Err(SavedError::NotFound));
        // Ids are not reused while a larger one is there.
        let d = c.add_saved("More", "ls").unwrap();
        assert!(d > b);
    }

    #[test]
    fn names_and_commands_are_checked() {
        let mut c = Config::default();
        assert_eq!(c.add_saved("  ", "ls"), Err(SavedError::NameEmpty));
        assert_eq!(
            c.add_saved(&"n".repeat(61), "ls"),
            Err(SavedError::NameTooLong)
        );
        assert_eq!(c.add_saved("a", ""), Err(SavedError::BadCommand));
        assert_eq!(
            c.add_saved("a", "ls\nrm -rf x"),
            Err(SavedError::BadCommand)
        );
        assert_eq!(c.add_saved("a", "ls\u{1b}[2J"), Err(SavedError::BadCommand));
        c.add_saved("Build", "make").unwrap();
        assert_eq!(c.add_saved("build", "make all"), Err(SavedError::NameTaken));
        // Renaming to its own name is fine.
        let id = c.saved_list()[0].id;
        assert!(c.update_saved(id, "BUILD", "make").is_ok());
    }

    #[test]
    fn the_list_is_capped() {
        let mut c = Config::default();
        for i in 0..MAX_SAVED {
            c.add_saved(&format!("n{i}"), "ls").unwrap();
        }
        assert_eq!(c.add_saved("one more", "ls"), Err(SavedError::TooMany));
    }

    #[test]
    fn search_looks_at_name_and_command() {
        let mut c = Config::default();
        c.add_saved("Start server", "node server.js").unwrap();
        c.add_saved("Tests", "npm test").unwrap();
        assert_eq!(c.saved_matching("").len(), 2);
        assert_eq!(c.saved_matching("SERVER").len(), 1);
        assert_eq!(c.saved_matching("npm")[0].name, "Tests");
        assert!(c.saved_matching("zzz").is_empty());
    }

    #[test]
    fn saved_commands_round_trip_through_the_config_file() {
        let mut c = Config::default();
        c.add_saved("Tests", "npm test").unwrap();
        let back = Config::parse(&c.to_json()).unwrap();
        assert_eq!(back.saved_list(), c.saved_list());
        // An old file with no saved commands still reads.
        let old = Config::parse(r#"{"profiles": []}"#).unwrap();
        assert!(old.saved_list().is_empty());
    }

    #[test]
    fn a_hand_edited_file_cannot_smuggle_a_bad_line() {
        let json = r#"{"saved": [
            {"id": 1, "name": "ok", "command": "ls -l"},
            {"id": 2, "name": "bad", "command": "ls\nrm -rf /"},
            {"id": 3, "name": "OK", "command": "pwd"},
            {"id": 1, "name": "dup id", "command": "pwd"},
            {"id": 4, "name": "", "command": "pwd"}
        ]}"#;
        let c = Config::parse(json).unwrap();
        assert_eq!(c.saved_list().len(), 1);
        assert_eq!(c.saved_list()[0].name, "ok");
    }

    #[test]
    fn a_name_to_start_from() {
        assert_eq!(suggested_name("git commit -m \"x y z\""), "git commit -m");
        assert_eq!(suggested_name("ls"), "ls");
    }
}
