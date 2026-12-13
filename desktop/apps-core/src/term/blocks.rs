//! Commands as blocks: one block per command, built from the shell's marks.
//!
//! A block runs from its prompt line to the next block's prompt. The marks
//! (prompt = FinalTerm A, command = C, done with the exit code = D) come from the
//! shell integration's FIFO; the typed command's text, the folder and the
//! branch are read when the command starts. Pure logic: no widget, no shell.

use super::marks::MAX_MARKS;

/// A command that ends this way was stopped by the person (Ctrl+C and friends), not broken.
const INTERRUPTED: [i32; 4] = [130, 131, 141, 143];
pub const MAX_COMMAND_CHARS: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub id: u64,
    /// The line the prompt starts on, and the column typing starts at (mark B).
    pub prompt: i64,
    pub prompt_col: i64,
    /// The first output line (mark C), once the command has started.
    pub cmd_line: Option<i64>,
    /// The exit code (mark D), once it has finished.
    pub exit: Option<i32>,
    pub millis: u64,
    pub done_line: Option<i64>,
    pub done_col: i64,
    /// What was typed, read off the screen (the shell never sends command text).
    pub command: String,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// The output is folded away (a finished command with output only).
    pub collapsed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// No command was run at this prompt (empty Enter, Ctrl+C, the live prompt).
    Empty,
    Running,
    Ok,
    Failed(i32),
}

impl Block {
    pub fn status(&self) -> Status {
        match (self.cmd_line, self.exit) {
            (_, Some(0)) => Status::Ok,
            (_, Some(c)) => Status::Failed(c),
            (Some(_), None) => Status::Running,
            (None, None) => Status::Empty,
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self.status(), Status::Failed(_))
    }

    /// True for a block that really ran a command (header, actions and edge belong to these).
    pub fn is_command(&self) -> bool {
        self.cmd_line.is_some()
    }

    pub fn first_word(&self) -> &str {
        self.command.split_whitespace().next().unwrap_or("")
    }

    /// Worth offering a fix for: failed, and not stopped by the person.
    pub fn wants_fix(&self) -> bool {
        matches!(self.status(), Status::Failed(c) if !INTERRUPTED.contains(&c))
    }
}

/// `1.2s`, `45s`, `3m 4s`, `1h 5m`.
pub fn duration_text(ms: u64) -> String {
    let s = ms / 1000;
    if s < 10 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    }
}

/// The words in the status chip. The mark is never the only sign: a failure says "exit N".
pub fn status_text(s: Status) -> String {
    match s {
        Status::Empty => String::new(),
        Status::Running => "Running".into(),
        Status::Ok => "\u{2713} Done".into(),
        Status::Failed(c) => format!("\u{2715} Failed, exit {c}"),
    }
}

/// A folder as a short chip: `~` for home, `~/a/b`, and only the last two parts when deeper.
pub fn folder_label(cwd: &str, home: Option<&str>) -> String {
    let rel = match home {
        Some(h) if !h.is_empty() && h != "/" => {
            if cwd == h {
                return "~".into();
            }
            cwd.strip_prefix(h)
                .filter(|r| r.starts_with('/'))
                .map(|r| format!("~{r}"))
        }
        _ => None,
    };
    let full = rel.unwrap_or_else(|| cwd.to_string());
    let parts: Vec<&str> = full.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 3 {
        return full;
    }
    format!(
        "\u{2026}/{}/{}",
        parts[parts.len() - 2],
        parts[parts.len() - 1]
    )
}

/// The one-line name a block has for a screen reader.
pub fn accessible_name(b: &Block) -> String {
    let what = if b.command.is_empty() {
        "Command".to_string()
    } else {
        b.command.chars().take(80).collect()
    };
    match b.status() {
        Status::Failed(c) => format!("{what}, failed with exit code {c}"),
        Status::Ok => format!("{what}, done"),
        Status::Running => format!("{what}, running"),
        Status::Empty => what,
    }
}

/// What a block's header row says, as plain words (the same text is the header's
/// accessible description, so nothing is shown by colour or position alone).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub command: String,
    pub folder: Option<String>,
    pub branch: Option<String>,
    pub duration: Option<String>,
    pub status: String,
}

pub fn header(b: &Block, home: Option<&str>) -> Header {
    Header {
        command: if b.command.is_empty() {
            "Command".into()
        } else {
            b.command.chars().take(80).collect()
        },
        folder: b.cwd.as_deref().map(|c| folder_label(c, home)),
        branch: b.branch.clone(),
        duration: b.exit.map(|_| duration_text(b.millis)),
        status: status_text(b.status()),
    }
}

impl Header {
    /// One sentence for a screen reader: command, folder, branch, time, then how it went.
    pub fn spoken(&self) -> String {
        let mut parts = vec![self.command.clone()];
        if let Some(f) = &self.folder {
            parts.push(format!("in {f}"));
        }
        if let Some(b) = &self.branch {
            parts.push(format!("on branch {b}"));
        }
        if let Some(d) = &self.duration {
            parts.push(format!("took {d}"));
        }
        let status = self
            .status
            .trim_start_matches(['\u{2713}', '\u{2715}', ' ']);
        if !status.is_empty() {
            parts.push(status.to_string());
        }
        parts.join(", ")
    }
}

#[derive(Debug, Default)]
pub struct BlockBook {
    blocks: Vec<Block>,
    next_id: u64,
    selected: Option<u64>,
}

impl BlockBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn last(&self) -> Option<&Block> {
        self.blocks.last()
    }

    /// A prompt is shown at `line`, typing starts at column `col`.
    pub fn on_prompt(&mut self, line: i64, col: i64) {
        // A prompt redrawn on the same line (a resize, a clear) is one block.
        if let Some(l) = self.blocks.last_mut()
            && !l.is_command()
            && l.exit.is_none()
            && l.prompt == line
        {
            l.prompt_col = col;
            return;
        }
        self.next_id += 1;
        self.blocks.push(Block {
            id: self.next_id,
            prompt: line,
            prompt_col: col,
            cmd_line: None,
            exit: None,
            millis: 0,
            done_line: None,
            done_col: 0,
            command: String::new(),
            cwd: None,
            branch: None,
            collapsed: false,
        });
        if self.blocks.len() > MAX_MARKS {
            let gone = self.blocks.remove(0);
            if self.selected == Some(gone.id) {
                self.selected = None;
            }
        }
    }

    /// The command starts running; its output begins at `line`.
    pub fn on_command(
        &mut self,
        line: i64,
        command: String,
        cwd: Option<String>,
        branch: Option<String>,
    ) {
        if let Some(b) = self.blocks.last_mut()
            && b.cmd_line.is_none()
            && b.exit.is_none()
        {
            b.cmd_line = Some(line.max(b.prompt + 1));
            b.command = clean_command(&command);
            b.cwd = cwd;
            b.branch = branch;
        }
    }

    /// The command finished. Returns the block it closed.
    pub fn on_done(&mut self, line: i64, col: i64, exit: i32, millis: u64) -> Option<&Block> {
        let b = self.blocks.last_mut()?;
        if b.exit.is_some() {
            return None;
        }
        b.exit = Some(exit);
        b.millis = millis;
        b.done_line = Some(line);
        b.done_col = col;
        Some(&*b)
    }

    /// Index of the block a line belongs to: the last block starting at or above it.
    pub fn index_at(&self, line: i64) -> Option<usize> {
        let n = self.blocks.partition_point(|b| b.prompt <= line);
        n.checked_sub(1)
    }

    /// Where a block ends (exclusive): the next block's prompt, or `open_end` for the last.
    pub fn end_of(&self, i: usize, open_end: i64) -> i64 {
        self.blocks.get(i + 1).map_or(open_end, |b| b.prompt)
    }

    /// The output of a finished block as whole lines, first to last. It ends on the line
    /// above where the command was reported done: that line holds the next prompt, which is
    /// not output. (Text printed with no final newline shares the prompt's line and is left out.)
    pub fn output_range(&self, i: usize) -> Option<(i64, i64)> {
        let b = self.blocks.get(i)?;
        let (start, last) = (b.cmd_line?, b.done_line? - 1);
        (last >= start).then_some((start, last))
    }

    /// How many output lines a finished block has (what a fold hides).
    pub fn output_lines(&self, i: usize) -> i64 {
        self.output_range(i).map_or(0, |(a, b)| b - a + 1)
    }

    /// Folds or unfolds block `i`. Only a finished command with output can fold; returns the
    /// new state (false when nothing changed because there is nothing to fold).
    pub fn toggle_collapsed(&mut self, i: usize) -> bool {
        if self.output_lines(i) == 0 {
            if let Some(b) = self.blocks.get_mut(i) {
                b.collapsed = false;
            }
            return false;
        }
        let Some(b) = self.blocks.get_mut(i) else {
            return false;
        };
        b.collapsed = !b.collapsed;
        b.collapsed
    }

    pub fn selected(&self) -> Option<&Block> {
        let id = self.selected?;
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn selected_index(&self) -> Option<usize> {
        let id = self.selected?;
        self.blocks.iter().position(|b| b.id == id)
    }

    pub fn select(&mut self, i: Option<usize>) {
        self.selected = i.and_then(|i| self.blocks.get(i)).map(|b| b.id);
    }

    pub fn clear_selection(&mut self) {
        self.selected = None;
    }

    /// The block before `from` (or before the one selected, or the newest finished
    /// command's when nothing is selected and `from` is `None`) that ran a command.
    pub fn prev_command(&self, from: Option<usize>) -> Option<usize> {
        let end = from.unwrap_or(self.blocks.len());
        (0..end).rev().find(|&i| self.blocks[i].is_command())
    }

    pub fn next_command(&self, from: usize) -> Option<usize> {
        (from + 1..self.blocks.len()).find(|&i| self.blocks[i].is_command())
    }

    /// The block selected, or else the last finished command: what an action on "this block" means.
    pub fn target(&self) -> Option<usize> {
        self.selected_index().or_else(|| {
            self.blocks
                .iter()
                .rposition(|b| b.is_command() && b.exit.is_some())
        })
    }
}

/// A typed command, made into one plain line: control characters become spaces, ends trimmed,
/// and a very long one is cut (never in the middle of a character).
pub fn clean_command(raw: &str) -> String {
    let one: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    one.trim().chars().take(MAX_COMMAND_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(book: &mut BlockBook, prompt: i64, cmd: &str, exit: i32, out_lines: i64) {
        book.on_prompt(prompt, 2);
        book.on_command(
            prompt + 1,
            cmd.into(),
            Some("/home/u/shop".into()),
            Some("main".into()),
        );
        book.on_done(prompt + 1 + out_lines, 0, exit, 400);
    }

    #[test]
    fn a_command_becomes_one_block() {
        let mut b = BlockBook::new();
        b.on_prompt(0, 2);
        assert_eq!(b.blocks()[0].status(), Status::Empty);
        b.on_command(
            1,
            "node server.js".into(),
            Some("/home/u/shop".into()),
            Some("main".into()),
        );
        assert_eq!(b.blocks()[0].status(), Status::Running);
        b.on_done(3, 0, 1, 410);
        let blk = &b.blocks()[0];
        assert_eq!(blk.status(), Status::Failed(1));
        assert_eq!(blk.command, "node server.js");
        assert_eq!(blk.branch.as_deref(), Some("main"));
        assert_eq!(blk.cmd_line, Some(1));
        assert_eq!(b.output_range(0), Some((1, 2)));
        // A command with no output has no range.
        b.on_prompt(4, 2);
        b.on_command(5, "true".into(), None, None);
        b.on_done(5, 0, 0, 3);
        assert_eq!(b.output_range(1), None);
    }

    #[test]
    fn done_is_taken_once_and_a_second_command_event_is_ignored() {
        let mut b = BlockBook::new();
        b.on_prompt(0, 2);
        b.on_command(1, "ls".into(), None, None);
        assert!(b.on_done(2, 0, 0, 5).is_some());
        assert!(b.on_done(9, 0, 7, 5).is_none());
        b.on_command(5, "forged".into(), None, None);
        assert_eq!(b.blocks()[0].command, "ls");
        assert_eq!(b.blocks()[0].status(), Status::Ok);
    }

    #[test]
    fn an_empty_prompt_is_not_a_command() {
        let mut b = BlockBook::new();
        b.on_prompt(0, 2);
        b.on_prompt(1, 2);
        run(&mut b, 2, "ls", 0, 1);
        assert_eq!(b.prev_command(None), Some(2));
        assert_eq!(b.prev_command(Some(2)), None);
        assert!(!b.blocks()[0].is_command());
    }

    #[test]
    fn the_same_prompt_redrawn_is_one_block() {
        let mut b = BlockBook::new();
        b.on_prompt(4, 2);
        b.on_prompt(4, 3);
        assert_eq!(b.blocks().len(), 1);
        assert_eq!(b.blocks()[0].prompt_col, 3);
    }

    #[test]
    fn lines_belong_to_the_block_that_started_above_them() {
        let mut b = BlockBook::new();
        run(&mut b, 0, "a", 0, 2);
        run(&mut b, 4, "b", 1, 3);
        assert_eq!(b.index_at(0), Some(0));
        assert_eq!(b.index_at(3), Some(0));
        assert_eq!(b.index_at(4), Some(1));
        assert_eq!(b.index_at(99), Some(1));
        assert_eq!(b.end_of(0, 50), 4);
        assert_eq!(b.end_of(1, 50), 50);
        let e = BlockBook::new();
        assert_eq!(e.index_at(3), None);
    }

    #[test]
    fn moving_between_blocks_skips_empty_prompts() {
        let mut b = BlockBook::new();
        run(&mut b, 0, "a", 0, 1);
        b.on_prompt(3, 2); // Enter on nothing
        run(&mut b, 4, "b", 0, 1);
        b.on_prompt(7, 2); // the live prompt
        assert_eq!(b.prev_command(None), Some(2));
        assert_eq!(b.prev_command(Some(2)), Some(0));
        assert_eq!(b.prev_command(Some(0)), None);
        assert_eq!(b.next_command(0), Some(2));
        assert_eq!(b.next_command(2), None);
    }

    #[test]
    fn target_is_the_selection_or_the_last_finished_command() {
        let mut b = BlockBook::new();
        run(&mut b, 0, "a", 0, 1);
        run(&mut b, 3, "b", 2, 1);
        b.on_prompt(6, 2);
        assert_eq!(b.target(), Some(1));
        b.select(Some(0));
        assert_eq!(b.target(), Some(0));
        assert_eq!(b.selected().map(|x| x.command.as_str()), Some("a"));
        b.clear_selection();
        assert_eq!(b.target(), Some(1));
        b.select(Some(99));
        assert_eq!(b.selected_index(), None);
    }

    #[test]
    fn the_book_is_capped_and_drops_a_selection_that_fell_off() {
        let mut b = BlockBook::new();
        b.on_prompt(0, 0);
        b.select(Some(0));
        for i in 1..=(MAX_MARKS as i64) {
            b.on_prompt(i, 0);
        }
        assert_eq!(b.blocks().len(), MAX_MARKS);
        assert_eq!(b.selected_index(), None);
    }

    #[test]
    fn a_failure_is_worth_a_fix_unless_the_person_stopped_it() {
        let mut b = BlockBook::new();
        run(&mut b, 0, "x", 1, 1);
        run(&mut b, 3, "y", 130, 1);
        run(&mut b, 6, "z", 0, 1);
        run(&mut b, 9, "w", 127, 1);
        let w: Vec<bool> = b.blocks().iter().map(|k| k.wants_fix()).collect();
        assert_eq!(w, vec![true, false, false, true]);
    }

    #[test]
    fn command_text_is_one_plain_line() {
        assert_eq!(clean_command("  ls -l\t/tmp \n"), "ls -l /tmp");
        assert_eq!(clean_command("a\u{1b}[31mb"), "a [31mb");
        assert_eq!(
            clean_command(&"x".repeat(5000)).chars().count(),
            MAX_COMMAND_CHARS
        );
        assert_eq!(clean_command("caf\u{e9}"), "caf\u{e9}");
    }

    #[test]
    fn words_for_the_chips() {
        assert_eq!(duration_text(200), "0.2s");
        assert_eq!(duration_text(12_000), "12s");
        assert_eq!(duration_text(185_000), "3m 5s");
        assert_eq!(duration_text(3_900_000), "1h 5m");
        assert_eq!(status_text(Status::Ok), "\u{2713} Done");
        assert_eq!(status_text(Status::Failed(2)), "\u{2715} Failed, exit 2");
        assert_eq!(status_text(Status::Empty), "");
    }

    #[test]
    fn folders_are_short() {
        assert_eq!(folder_label("/home/u", Some("/home/u")), "~");
        assert_eq!(folder_label("/home/u/shop", Some("/home/u")), "~/shop");
        assert_eq!(
            folder_label("/home/user2/shop", Some("/home/u")),
            "/home/user2/shop"
        );
        assert_eq!(folder_label("/etc", None), "/etc");
        assert_eq!(
            folder_label("/home/u/a/b/c/d", Some("/home/u")),
            "\u{2026}/c/d"
        );
        assert_eq!(folder_label("/", Some("/")), "/");
    }

    #[test]
    fn the_header_has_command_folder_time_and_status() {
        let mut b = BlockBook::new();
        run(&mut b, 0, "node server.js", 1, 2);
        let h = header(&b.blocks()[0], Some("/home/u"));
        assert_eq!(h.folder.as_deref(), Some("~/shop"));
        assert_eq!(h.branch.as_deref(), Some("main"));
        assert_eq!(h.duration.as_deref(), Some("0.4s"));
        assert_eq!(h.status, "\u{2715} Failed, exit 1");
        assert_eq!(
            h.spoken(),
            "node server.js, in ~/shop, on branch main, took 0.4s, Failed, exit 1"
        );
        // A block still running has no time yet.
        b.on_prompt(5, 2);
        b.on_command(6, "sleep 9".into(), None, None);
        let h = header(&b.blocks()[1], None);
        assert_eq!(h.duration, None);
        assert_eq!(h.spoken(), "sleep 9, Running");
    }

    #[test]
    fn only_a_finished_block_with_output_folds() {
        let mut b = BlockBook::new();
        run(&mut b, 0, "ls", 0, 3);
        assert_eq!(b.output_lines(0), 3);
        assert!(b.toggle_collapsed(0));
        assert!(b.blocks()[0].collapsed);
        assert!(!b.toggle_collapsed(0));
        // No output: nothing to fold.
        run(&mut b, 6, "true", 0, 0);
        assert_eq!(b.output_lines(1), 0);
        assert!(!b.toggle_collapsed(1));
        assert!(!b.blocks()[1].collapsed);
        // Still running: nothing to fold.
        b.on_prompt(8, 2);
        b.on_command(9, "sleep 5".into(), None, None);
        assert!(!b.toggle_collapsed(2));
        assert!(!b.toggle_collapsed(99));
    }

    #[test]
    fn a_screen_reader_hears_the_command_and_how_it_went() {
        let mut b = BlockBook::new();
        run(&mut b, 0, "node server.js", 1, 1);
        assert_eq!(
            accessible_name(&b.blocks()[0]),
            "node server.js, failed with exit code 1"
        );
        run(&mut b, 3, "ls", 0, 1);
        assert_eq!(accessible_name(&b.blocks()[1]), "ls, done");
    }
}
