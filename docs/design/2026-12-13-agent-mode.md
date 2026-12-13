# Agent mode

Status: **approved by the founder 13 December 2026 (see section 10); build starting with PR 1.** · 13 December 2026
Builds on: `2026-12-13-conversation-home.md` (the thread, the Review card in sections 3 and 11b, standing jobs, approvals), the computer-control plans (`docs/superpowers/plans/2026-11-29-computer-control-mac.md`, `2026-11-30-pikko-sp2-computer-control.md`), `2026-12-12-office-app.md`, `2026-12-12-terminal-blocks.md`, and on the phone-control branch (PR #38) `2026-12-13-phone-control.md` and `...-link-protocol.md`.
Look: the approved board `AgentOnboard.dc.html`, top half (review card, one change opened as a diff, the phone).

The product is being renamed Plutos OS. Prose says Plutos; crate, socket and path names (`pikko-agent`, `agentd`, `pikko-ipc`) are unchanged until the rename lands.

**Decision (founder, 2026-12-13): agent mode works like a code editor's agent.** The assistant works in the background, even with the screen off, through apps directly and not by clicking. When a job changes things it posts one **Review card** in the home thread that lists every change. The person accepts all, undoes one, or undoes all. The original is kept until accepted, and undo works for 30 days. The visible pointer is only a fallback. Anything that sends, pays, deletes or submits still waits for an explicit OK. The phone is told through the phone-control link, with no words in the push.

This document fits the home design. It adds no card type of its own: the Review card, the Needs your OK card, jobs, runs and `JobEvent` are the ones the home doc defines.

## 0. What is really there today (checked in the code)

The design is built on this, and four of the founder's picks are bigger than they sound because of it.

| Fact | Where | What it means for agent mode |
|---|---|---|
| Every job run and every ask goes through `Executor::submit_with(call, tainted, ctx)`. Standing jobs submit **every call as tainted**, and the executor turns any tainted call that is not read-only into **asks first**. | `core/pikko-agent/src/executor.rs`, `standing.rs` | As built, a job that edits ten files asks ten times. "Background work, then a review" needs a second kind of permission (section 3.4): changes the journal can put back run inside the job's grant, and the review is the answer. This is the biggest change to existing behaviour. |
| A run is **one model reply with at most 5 tool calls** (`MAX_CALLS_PER_REPLY`), 10 minutes (`RUN_TIMEOUT`), no loop. | `service.rs`, `standing.rs` | A six-minute lab-report job needs a bounded tool loop (read result, plan next call). Does not exist yet. |
| Tools are a fixed registry (`Tool` trait: `plan`, `apply`, `action`, `read_only`, `irreversible`, `reads_untrusted`). There are tools for documents (`docs.create`, `docs.rewrite`, `docs.export`), file search (`files.find`, read-only), cleanup (`storage.cleanup`, `storage.empty_staging`), media, settings and apps. **No tool** moves, renames, edits, runs a command, touches a calendar or an email. | `core/pikko-agent/src/tools/` | Section 1 is mostly new tools. |
| `docs.rewrite` does **not** edit a file: it returns text for the app to apply. `docs.create` writes a new file and its undo moves it to the safe folder. | `tools/docs.rs`, `undo.rs` (`SnapshotKind::Created`) | Editing a document in place is new. |
| Undo: `UndoStore` with `before` (a restore point), `after`, `restore`. Kinds: `Files` (originals staged), `Created`, `Setting`, `MadeApp`, `SourceApp`, `System`. Undo of files never deletes: it moves aside. Undo handles "something new is already there" by keeping the person's copy in the safe folder. | `undo.rs`, `executor.rs` (`History`, `Undo { change_id }`) | The journal is an extension of this, not a rival. Undo history is rebuilt after a restart by manifests in the staging folder. |
| The recoverable area keeps things **7 days** (`STAGING_KEEP_DAYS`), purged daily. | `tools/storage.rs`, `agentd/src/main.rs` | The board says 30 days. The journal gets its own 30-day area; cleanup keeps its 7 (question 6). |
| Pikko documents (`.pikkodoc`, `.pikkosheet`, `.pikkoslides`) are one zip container with a JSON body. `pikko_doc::load`, `validate`, `save` exist, with hard limits (5000 blocks, 200,000 cells, 64 MB unpacked, formulas from an allow-list). `pikko-calc` evaluates formulas. | `core/pikko-doc`, `core/pikko-calc` | Typed edits to Pikko documents can run **headless in agentd**, with no window. |
| `.docx`, `.xlsx`, `.pptx` have an **exporter** (`pikko-export`) and open in an OnlyOffice hand-off. There is **no importer** and no way to edit them from Rust. | `core/pikko-export`, `desktop/apps/office/src/onlyoffice.rs` | The board's example edits `Lab data.xlsx`. In the first versions the assistant edits Pikko formats only; for an `.xlsx` it works on a Pikko copy and says so (section 1.2). Question 1. |
| The Office app keeps the open workbook **in the app's process** and saves by writing a temp file and renaming it. There is **no check for a file that changed on disk**. | `desktop/apps/office/src/sheets.rs`, `docs.rs` | If the person has the file open and agentd edits it, the next save from Office overwrites the change. Needs a fix before agent mode edits open files (section 3.3, build order 3). |
| The Terminal has shell marks (command, exit code, folder) over a per-pane FIFO, and a danger bar that checks a typed line. agentd has **no way to run a command for the assistant**, and there is **no sandbox** anywhere in the repo for user commands. | `desktop/terminal`, `core/pikko-agent` | Section 1.4: the first Terminal tool always asks. |
| No calendar and no email code exists. The home doc says so ("Calendar isn't connected"). | `standing.rs` | Calendar and email actions are specified here but are late in the build order and need connection work first. |
| Computer control exists as `pikko look` / `pikko do`: typed actions, risk rules (`computer/rules.rs`), hard stops, redaction (`redact.rs`), 40 steps and 10 minutes, user takeover pauses within 100 ms, Esc twice stops, screenshots are memory-only, the session log is step text for 7 days. | `core/pikko-agent/src/computer`, `core/pikko-input-helper` | The fallback. Replay (section 5) needs frames, which today are never kept; that is a new, bounded exception. |
| Phone link: ten allowed request types, **`undo` is not one of them**, `approve` is bound to an open question id, replies and events pass a filter, no push yet, no fingerprint check yet (it is a promise in the phone doc). | PR #38 | Section 6 adds types to the allow-list. That reopens the allow-list's own safety test. |
| `Executor.history` is in memory; restore points are on disk. Undo for settings and apps works; the thread has `Changed` events. | `executor.rs`, `events.rs` | The journal adds a persisted index (section 2.3). |

## 1. App actions

### 1.1 The rule for every action

An action is a **tool** in the existing registry. Each one:

1. has a strict JSON schema (`additionalProperties: false`, length limits), parsed once in `plan` and again in `apply`;
2. names the **permission action** it falls under (`office.edit`, `files.move`, ...), so Settings can set On, Ask each time or Off, as for every other action;
3. says whether it **changes** (journaled), **reads** (never journaled) or is **irreversible** (always asks, section 2.5);
4. goes through the executor, so it can be refused, held for an OK, snapshotted and recorded. There is no side door.

Paths are never typed freely by the model. A path is accepted only when it is absolute, has no `..`, resolves (after links) inside the run's **grant folders** (section 7.1), is not a link, is a plain file or folder, and is not under a protected place (the journal itself, `~/.ssh`, `~/.config/pikko`, `~/Library/Keychains`, any file the OS marks as a system file). This reuses the checks `StorageCleanup::check` already does.

All of these are new tools. The table says how each is **executed**.

### 1.2 Office documents, sheets, slides

| Tool (action) | Arguments | Executed by | Refused |
|---|---|---|---|
| `office.doc_edit` (`office.edit`) | `file`, then up to 50 ops: `insert_block {after, block}`, `replace_text {block, from, to}`, `replace_block {block, new}`, `delete_block {block}`, `format {block, run_range, bold/italic/size/colour/align/heading_level}` | agentd loads the file with `pikko_doc::load`, applies the ops to the `Document` in memory, runs `validate`, writes a temp file beside it and renames over it (the same way Office saves). No window, no GUI. | not a Pikko doc; file over 25 MB; more than 5000 blocks after the edit; an image from outside the grant; ops that fail validation (all or none) |
| `office.sheet_edit` (`office.edit`) | `file`, `sheet`, up to 200 ops: `set_cells [{a1, input}]`, `add_column {header, formula_or_values}`, `fill_formula {range, formula}`, `format_cells {range, fmt, bold}`, `add_chart` | same, on `Workbook`. Every `input` is checked with `validate_cell_input` (formula allow-list, no external references) and the result is computed with `pikko-calc`, so the review can show values, not just formulas. | a formula outside `ALLOWED_FUNCTIONS`; more than 200,000 cells; a range outside the sheet |
| `office.deck_edit` (`office.edit`) | `file`, ops: `add_slide`, `replace_text`, `set_layout`, `delete_slide` | same, on `Deck` | more than 200 slides |
| `office.create` (`docs.create`, already there) | `kind`, `prompt`, `files` | exists. Its undo is `Created` (moved to the safe folder). | |

Open-file rule: if the file is open in Office, the tool does not edit it silently. It checks the **editor lock** (section 3.3). With the file open and unsaved changes, the call asks first ("You have this open with changes I haven't seen"). With the file open and saved, agentd edits and Office reloads (once build order step 3 is done). Until that step exists the tool refuses open files.

`.docx`, `.xlsx`, `.pptx`: **not editable in the first versions.** There is no importer. The tool refuses with "I can only change Plutos documents." and the assistant says so in the thread. A one-way import into a Plutos copy is a separate project (question 1). This is the biggest gap against the approved board, which edits `Lab data.xlsx`.

### 1.3 Files

| Tool (action) | Arguments | Executed by | Refused |
|---|---|---|---|
| `files.create` (`files.write`) | `folder`, `name`, `text` or `copy_from` | agentd, inside the grant. A name is made unique with `apps_core::files::unique_name`; the new file is written to a temp name and renamed. | an existing name (it never overwrites: it picks a numbered name); over 25 MB; a name `valid_new_name` refuses |
| `files.move` (`files.move`) | up to 100 `{from, to_folder}` | `rename` on the same disk, copy then remove across disks (the removal step goes to the journal as a trash, section 2.2) | a destination that is not inside the grant; a source that is a folder with more than 1000 entries; a collision (a numbered name is used) |
| `files.rename` (`files.move`) | `file`, `new_name` | `rename` | invalid names; changing a file's extension to or from an executable kind |
| `files.trash` (`files.delete`) | up to 100 `paths` | **moves to the journal's trash**, never `unlink`. The 30-day area is the journal's. **Always asks first**, because the home rule says deleting waits for an OK (section 7.3). | anything outside the grant; the journal; the home folder itself |
| `files.read` (`files.find`, read-only, exists as `files.find`) | search by name or kind | exists | |
| `files.read_text` (read-only, `reads_untrusted`) | `file`, at most 200 KB | agentd. Returns text from outside, so everything after it in the run is "tainted" (section 3.4). | binary files, files over the cap |

`files.empty_trash` is not an assistant tool. Only the person empties the journal (Settings).

### 1.4 Terminal

| Tool (action) | Arguments | Executed by | Refused |
|---|---|---|---|
| `terminal.run` (`terminal.run`) | `argv` (an array, not a shell string), `cwd`, `env_add` (names only from an allow-list), `timeout_s` (at most 120), `network` (`off` default) | agentd starts the program **directly**, with no shell, `stdin` closed, `cwd` inside the grant, a **scrubbed environment** (`PATH`, `HOME` of the grant, `LANG`; none of the person's tokens or keys), a time limit, output capped at 256 KB (kept in the journal for the diff view), and a process group killed on stop. Shown in the person's Terminal as a block marked "Plutos ran this" so history and the person's own shell stay separate. | `sudo`, `su`, `doas`, anything whose first element is a shell (`sh`, `bash`, `zsh`, `fish`) unless the run is allowed shell scripts (off), `rm -r` of a path outside the grant, `curl | sh` shapes, `ssh`, `scp`, any `git push`, package installs (`apt`, `snap`, `brew`, `pip install`, `npm install -g`: these are `apps.install`, which already asks), `kill` of a pid the run did not start, `chmod`/`chown` outside the grant, anything touching `/etc`, `/System`, a keychain |

How a command's file changes are caught: before `terminal.run` the journal takes a **before-state of the working folder** (a file list with sizes and modification times, plus content hashes of up to 2000 files) and after it a second list. The difference becomes review lines ("Created 2 graphs", "Edited data.csv"), each backed by a blob when a file changed or vanished. This is a best effort: a command that wrote outside `cwd` is not seen, which is why the grant is narrow and why section 2.5 treats commands as not-undoable.

Today's Terminal app stays what it is. The assistant's commands run in agentd (so they work with the screen off and without a window), and the Terminal only shows them, read-only, in its block list. Showing them needs a small `Terminal` addition (an "agent block" kind) and is its own PR.

### 1.5 Calendar

| Tool (action) | Arguments | Executed by | Refused |
|---|---|---|---|
| `calendar.add` (`calendar.write`) | `title`, `start`, `end` or `duration`, `calendar`, `notes` | **A local calendar file** in the person's data folder (`.ics`, one per calendar), through `apps-core`. A connected provider (later) is written through a connector that must support delete and restore. | events with attendees (an invitation is a send: it asks first); more than 20 events a run; an end before the start |
| `calendar.move` (`calendar.write`) | `event_id`, `new_start`, `new_end` | same | events the person did not make or the assistant did not make in this journal, unless they are on a calendar the grant names; recurring events (v1) |
| `calendar.read` (read-only, `reads_untrusted`) | `from`, `to` | same | |

No calendar exists in the code today. Calendar tools are written **after** a calendar store exists. Until then a job that asks for calendar says "Calendar isn't connected", as the home doc says; the tools are specified now so the journal's undo shapes cover them.

### 1.6 Email: drafts only

| Tool (action) | Arguments | Executed by | Refused |
|---|---|---|---|
| `email.draft` (`email.draft`) | `to`, `subject`, `body`, `attachments` (grant files) | Writes a draft **in Plutos's own drafts folder** (and, once a mail account is connected, in that account's Drafts folder through its API with the draft scope only). It never sends. | sending, scheduling, replying with send, forwarding; more than 10 attachments or 20 MB; a recipient list over 20 |
| `email.send` (`online.send`) | the draft's id | **Only runs from the person's OK.** It is not a tool the model sees; the Needs your OK card's Approve button is the only caller, and agentd runs it from a pending draft id, never from model text. The email's text and recipients shown on the card are the ones stored in the draft, read back from disk at approval time, so the text cannot change between the card and the send. | |

Draft creation is journaled as `Created` (undo deletes the draft, or moves the local one aside). Sending is **irreversible** and says so on the card.

### 1.7 What no tool does, ever

See section 7.4. In short: no sending, paying, submitting or deleting without an OK, nothing with passwords, nothing that changes Plutos's own settings, grants or journal.

## 2. The change journal

### 2.1 Rule

**Nothing changes before its undo exists.** For each change the executor does, in this order:

1. `plan` (as now);
2. **write a journal entry in state `planned`**, with the reverse operation described but not yet needed, and fsync it;
3. take the **before-copy** (section 2.2) and fsync it;
4. `apply`;
5. mark the entry `done` (or `failed`, and the before-copy is dropped).

If agentd dies between 2 and 5, the next start finds a `planned` entry, compares the file with the before-copy and the plan, and either completes the entry as `done` or marks it `rolled back`. The thread says "I stopped half way through that. Nothing is lost." It never leaves a file half changed, because every tool writes to a temp name and renames.

This extends `UndoStore::before` and `after`. It does not replace `Undo { change_id }`: a journal entry **is** the thing a `change_id` names, so the existing `Undo`, `History`, the Bin and the timeline keep working.

### 2.2 What is kept, by kind of change

| Change | Reverse operation | What is stored | Size |
|---|---|---|---|
| **Edited a Pikko file** (`office.*_edit`) | put the old bytes back | the whole old file as a **blob** (zip as it was, which is also what the diff reads) | the file, at most 25 MB |
| **Created a file** (`files.create`, `office.create`, a file a command or the pointer made) | move the new file to the journal's trash | its path and a hash; the file itself stays where it is until undo | 0 |
| **Moved or renamed** | move back, or rename back | `{from, to}` pairs | tiny |
| **Trashed** (`files.trash`, a cross-disk move's source) | move back from the journal's trash | the file itself moves into `journal/trash/<run>/` (a same-disk `rename`, no copy) | the file |
| **Ran a command** (`terminal.run`) | **none for the command**; the **file effects** it had inside the grant are journaled as the rows above | the command line, cwd, exit code, a capped copy of the output, the before and after file lists | at most 256 KB of output |
| **Used the screen** | none for the clicks; any file the click made is a "Created" row (the downloaded template in the board) | the frame strip for replay (section 5) | at most 6 MB a run |
| **Calendar event added / moved** | delete the event / move it back | the event as it was | tiny |
| **Email draft** | delete the draft | the draft id | tiny |
| **Settings, apps, made apps** | exactly what exists today | the existing `Setting`, `MadeApp`, `SourceApp` snapshots | as today |

Before-copies use a **reflink or hard link** where the disk can (Btrfs or APFS clone), so the copy is free until the file changes, and a real copy otherwise. A blob is named by its hash, so the same bytes are stored once across runs.

### 2.3 Where it lives

```
$XDG_DATA_HOME/pikko/journal/           (Mac: ~/Library/Application Support/pikko/journal/)
  index.json            the runs and entries (atomic write, 0600, v1)
  runs/<run_id>.jsonl   one line per entry, appended and fsynced before the change
  blobs/<sha256>        before-copies (0600, directory 0700)
  trash/<run_id>/<n>/   things the run moved out of the way, with their names
  frames/<run_id>/      redacted frame strips (section 5), only for runs that used the screen
```

The directory is **on the same disk as the home folder** where possible so `rename` into trash is free. Nothing in it is sent anywhere: not to the cloud, not to the phone (the phone gets the *description* of a change and, when asked, the rendered diff, section 6, never a blob), not into crash reports, not into telemetry. "Clear conversation" does **not** delete it, because that would silently remove the person's undo. Settings has "Clear undo history" with the size shown.

The index rebuilds from `runs/*.jsonl` if it is damaged, as `jobs.json.bad` does for jobs. A run file that does not parse is moved aside as `.bad`, and the review card says "I couldn't read some of what I did. Here is the part I could."

### 2.4 Limits and expiry

| Limit | Value | Why |
|---|---|---|
| Before-copy of one file | 25 MB. A bigger file is **not edited in place**: the tool asks first and says why. | bounds the journal and the work |
| One run | 200 MB of before-copies, 300 entries | a runaway job cannot fill the disk |
| The whole journal | 2 GB, or 10% of free space if that is less | the computer stays usable |
| Expiry | **30 days after the person accepts** the review (or undoes the line). An open, unanswered review keeps its originals while it is open. | the board says "Your original is kept until you accept. Undo works for 30 days." |
| Open review for a long time | At day 14 the assistant asks once in the thread: "You still haven't looked at 5 changes from the lab report." At day 60 the review is closed as **kept** (the changes stay, the originals are moved into the 30-day area) so a forgotten card cannot hold gigabytes forever. | no silent loss, no unbounded growth |
| Purging | a daily sweep (agentd already has one for the staging area), oldest accepted first, never a blob an open review needs | |
| Journal full | the run **pauses** and posts "I need space to keep your originals. Free up some room or empty undo history." It never continues without a way back. A change that needs no blob (a create, a move) can still run. | the rule in 2.1 wins over speed |

### 2.5 What cannot be undone, and the rule for it

A command's side effects are not a file in the grant: a message sent to a server, a package installed, a process started, a file written outside `cwd`, the clock, a deleted remote branch. The journal records that the command ran. It cannot put those back. So:

**Proposed rule: commands are classed, and the class decides.**

| Class | Examples | Rule |
|---|---|---|
| **A. Read-only** | `ls`, `cat`, `grep`, `git status`, `python` running a script the assistant can read and that only reads | Runs without asking inside the grant. Shown in the review as "Ran". Needs an allow-list of programs and a check that the script and arguments only name grant paths. |
| **B. Writes only inside the grant**, no network | `python plot.py`, `make`, `pandoc`, `latex`, `ffmpeg` | Runs **in a sandbox** (see below) with the network off and the grant as the only writable place. File effects are journaled. Runs without asking only after the sandbox exists; **until then, asks first** ("Run this?"). |
| **C. Anything else** | network, installs, `git push`, a server, a shell, unknown programs | **Always asks first**, with the command line shown whole, and is marked in the review as "can't be undone". Tainted turns never run it. |

The sandbox: on Linux `bubblewrap` (read-only root, the grant bind-mounted writable, no network namespace, new pid namespace); on Mac `sandbox-exec` with a generated profile. **Neither exists in the repo today.** So the first version ships with class A only (an allow-list of read-only programs) and **class B asks first**; the sandbox is a later PR, and class B moves to "runs, journaled" only when its tests (section 8) pass. A **dry run** is offered when the program has one (`rsync --dry-run`, `make -n`, `git clean -n`): for class C the card shows the dry-run output beside the command when that is cheap. It is a help, not a guarantee, and the card says so.

## 3. Review semantics

### 3.1 Cards and states

One **run** (the home doc's run id, for a standing job or an ask) makes at most one Review card. The card is `kind: "review"` in the thread as the home doc sketches, with these items:

```
items: [ { id, what: created|edited|moved|ran|screen|drafted|scheduled|trashed,
           label, app, change_id, via: direct|pointer,
           state: kept|undone|failed_to_undo|conflict, summary_line } ]
state of the card: open | accepted | partly_undone | all_undone | closed_kept
```

The card posts when the run ends (done, stopped, or failed after changing something). A run that changed nothing posts a Done message, not a review. A run that is **still going** shows its changes growing on its progress card ("3 changes so far"), so a long job is not silent; the review card appears at the end.

Needs your OK cards stay separate and come first, in order, **before** the step they guard. The review lists only what was allowed and done.

### 3.2 Actions

| Action | Meaning |
|---|---|
| **Accept all** | The card closes as `accepted`. Nothing on disk changes. The 30-day clock starts for each blob. Fully reversible-by-undo remains available from History for 30 days. |
| **Keep, next** (in the diff view) | Marks that line as kept and opens the next change. |
| **Undo** on one line | Puts back that one change (section 3.5 for order). The line shows "Put back" and the card stays open. |
| **Undo all** | Puts back every line that can be, newest first, then closes the card as `all_undone` or `partly_undone` with the list of what could not be put back and why. It first shows a confirm sentence with the count ("Put back 5 changes?"), because it can discard hours of the person's own edits made since (3.4). |
| Closing the thread / quitting | Nothing is accepted by silence. An open review survives restarts (it is a thread item, `open`, and the journal is on disk). |

Accepting is **not** an approval of anything else. It does not allow the next run to skip anything.

### 3.3 When the person edited the file since

Before an undo puts an old file back, the journal compares the file on disk with what the run **left** (the hash it recorded after its change).

| State of the file now | What Undo does |
|---|---|
| Same as the run left it | Puts the original back. |
| Different (the person edited it, or another app did) | **Conflict.** The line says "You changed this after I did." Three buttons: **Keep mine** (leaves the file, closes the line), **Put the original back** (the file as it is now goes to the journal's trash, so nothing is lost, and the original returns), **Open both** (shows the diff of "mine" against "original"). The default is Keep mine. |
| Gone | "It's not there any more." The line can offer to restore the original beside where it was. |
| Open in Office with unsaved changes | Undo asks first and tells the person to save or close, because Office would overwrite on its next save. |

Agent edits to a file **while it is open in Office** need the editor lock first. Office gets a small additive feature: on every window focus and every 2 seconds while visible it compares the file's modification time and hash with what it last read or saved. A change from outside with **no** unsaved edits reloads with a quiet note ("Updated by Plutos. Undo"). A change from outside with unsaved edits shows a choice. Without this, an open Office window would overwrite the assistant's edit (section 0). That feature is build order 3.

### 3.4 Permission model for a run (replaces "every job call is tainted")

The home design makes every job call tainted, so everything non-read-only asks. That is right for a standing job that reads web pages and email. It makes agent mode useless. The change:

- A run has a **grant** (section 7.1): folders, apps, a cost cap, an expiry, chosen by the person when the job is created (the job's "Looks at" and "Does" fields, which exist).
- A tool call is **inside the grant and reversible** (the journal can put it back, no sending or paying or deleting) → it **runs without asking**, even in a tainted turn. The review is the approval.
- **Outside the grant, irreversible, sending, paying, deleting, submitting, running class C commands, or an app on the person's "Ask each time" list** → it asks first, tainted or not.
- **What taint still does**: after the run reads untrusted text (`reads_untrusted`: a web page, an email, a downloaded file, a document someone else sent, command output), calls that *change* a file whose **name or text was influenced by that untrusted text** are still allowed (the person gets to see them in the review), but **no new target outside the run's declared files** may be chosen from that text. Concretely: a run that read an email saying "also move all my photos to /tmp/x" can edit and create inside its grant, but the grant never grows, and anything that sends or deletes asks, as always. This is a bounded loosening, not removal.
- Risk accepted: a poisoned document could make the run edit several files inside the grant. The person sees every edit in the review, with its diff and Undo, and the originals are kept. That is the same deal as an editor's agent. It is open question 2.

This is a change in `Executor::submit_with`: `tainted` becomes one input among `{in_grant, reversible, class}` in a function that returns `Run | Ask | Refuse`. The existing tests (`executor.rs`, `tier.rs`) keep the old behaviour for asks and for jobs that have no grant.

### 3.5 Partial undo order

- **Within a run, newest first.** Undoing change 3 before change 1 is fine when they touch different files. When two changes touch the **same file** (edited, then moved, then edited again), undoing an earlier one first would break the later one, so the card undoes the **later ones of that file first** and says "This also puts back 2 later changes to the same file", asking once.
- A **move then edit** of one file: undoing the edit puts back the file's earlier bytes **at its new place**; undoing the move then moves it back.
- A **created then edited** file: undoing the creation puts the file in the journal's trash (both lines become undone).
- **Newer system changes**: the executor's existing rule (`NewerSystemChanges`) still holds for settings and apps.
- Undo is **all or nothing per line** and idempotent: a line already put back says so (`AlreadyUndone`), and two undos cannot claim the same blob (the executor's `restoring` claim already does that).
- An undo that cannot finish (disk full, file in use) stops, leaves the line open with the reason, and never leaves a half-restored file (it writes to a temp name and renames).

## 4. The diff view

Opened from a line's **Open** or **See it**. The view is an app window beside the thread (the home doc's 380 px panel layout) or full width on the phone, with **Undo this** and **Keep, next** and "Change 2 of 5". Green is added and red is taken out, as on the board, and **never by colour alone** (a `+` or `-` mark in the gutter, and "Added" / "Taken out" in the accessible name).

| What | How the diff is made | How it looks |
|---|---|---|
| **Document** | Compare the two `Document` bodies **by block**, then inside a changed block **by word**. Blocks added are green, deleted are red with the text struck, changed blocks show words in line. Formatting-only changes show a chip ("Bold added to 'Results'"). Images show side by side. | A page view with a margin bar for each changed block, and a list "3 changes on this page". |
| **Sheet** | Compare cell by cell on `(row, col, input)`. A new column is a green column; a changed cell shows old value struck above the new, in the cell; a formula change shows the formula and, below, the computed value from `pikko-calc`. | Exactly the board: the table, the new "Mean" column green, a typo fix with the old value red. Only changed rows plus 2 around them show first, with "Show all". Limit: the first 500 changed cells in view, then "and 2,100 more". |
| **Slides** | Per slide: thumbnails before and after, changed text in line. | A strip of thumbnails with a mark on changed slides. |
| **File created** | No diff: it is opened. A short summary ("4 pages, from Mr. Rao's template"). | **Open** goes to the file's app. |
| **File moved or renamed** | "From Downloads to Documents › Physics › Lab" as a path pair, **8 photos** as a grid of thumbnails with the from and to folders. Each file can be undone alone. | A two-column list, folder icons, no colour needed. |
| **File trashed** | The name, size, folder, and a preview if it is text or an image. | "Moved to the undo area. Back in 30 days: <date>". |
| **Terminal** | The command line (copyable), `cwd`, exit code, time, and the **output** in a block with the same rendering as the Terminal (colours stripped to the review's own palette, 256 KB cap shown as "Output cut at 256 KB"). Below, the file effects as normal lines ("Created graph1.png"). | A block, like the Terminal's own, marked "Plutos ran this". No undo button for the command; the file lines carry their own undo. A "Run again" is not offered. |
| **Screen** | See section 5. | The frame strip. |
| **Calendar / email draft** | The event as a small card (old time struck, new time green); the draft as text with the recipients, **Send** is a separate OK card, not a button here. | |

All diffs are built from the journal's blobs by `apps-core` (a new pure module, tested without a window) so the same code serves the desktop view and the phone's rendered summary. A file kind with no diff reader (a PDF, a picture) shows "Changed: size 1.2 MB to 1.4 MB" and **See it** opens both versions.

## 5. The screen fallback

### 5.1 When it is allowed

Only when **all** hold:

1. The person's "Your screen" and "Mouse and keyboard" permissions are not Off (the onboarding's per-permission switches; `computer/consent.rs` has the consent store today).
2. **No direct tool can do the step.** The run must first try the typed tools; the planner may only call `screen.*` when it has a tool refusal of the kind "no way in" (an app with no tool, a web page without an API, a desktop app) and says which app. The first screen action of a run carries the sentence the review will show: "Used the screen in X, no other way in".
3. The app is **not** on the never list (section 7.4) and the step is **not** a hard stop (`rules.rs`: password fields, sign-in windows, captchas, security prompts, Pikko's own surfaces).
4. The screen is **free and awake**. A hidden or locked Mac cannot show a screen to click. A run that reaches this point while the screen is off **waits** ("Waiting for the screen") and posts a Stuck notice, never forces the display on. The cloud VM case (virtual display) is the phone-control doc's assumption.
5. Starting a session still goes through the existing approval ("Starting a session is always `AsksFirst`", `Do`); in agent mode the first screen use in a run asks **once** and the answer covers the rest of the run for the same app. The person can set "Ask each time" to ask every time.

Every other rule in computer control stands: typed actions only, the allow-listed keys, risky words ask, 40 steps and 10 minutes, any real mouse or key from the person pauses within 100 ms, Esc twice stops.

### 5.2 How it is recorded

Computer control today keeps **step text for 7 days and no screenshots**. Replay needs pictures, so this is a deliberate, small exception:

- For each **screen action** the helper already captures and redacts a frame (`redact.rs` blacks out password fields, never-show apps and private browser windows before anything leaves the helper). The journal keeps **one redacted frame per action, shrunk to 640 px wide, JPEG quality 50, at most 60 KB**, with the **action drawn on it** (a ring where it clicked, the typed text as text, never the secret-looking ones) and one line "Clicked 'Download template'".
- At most **40 frames and 6 MB per run** (the session's 40-step limit). Frames sit in `journal/frames/<run>/`, are covered by the 30-day clock, and are **never sent to the cloud again, nor to the phone** unless the person opens replay on the phone (then they travel end-to-end encrypted like any other detail, section 6).
- Typed text is stored only when it is a plain value the model chose (a search, a file name). Anything that matched `SECRET_NAMES` or went into a field the helper marked secure is **not stored at all**; the frame shows "typed hidden text" instead.
- The frame the model saw for its decision is not the frame stored: the stored one is redacted **again** with the same function, so a bug in one pass is not enough to leak.

### 5.3 Replay

**A redacted frame strip, not video.** The replay is a filmstrip of at most 40 frames with the one-line caption under each, stepped with arrow keys or play at 1 frame a second (reduced-motion users get the strip only). Why not video: a recording captures everything between actions (a notification arriving, a window the helper has not classified, an animation of a password manager), and the redaction guarantee is per decision frame, not per second. A strip is made of frames the redactor looked at, so what is kept is what was checked. Video is revisited only with a recorder inside the helper that redacts every frame it writes, which does not exist (question 7).

"Replay" in the review shows the strip. It does **not** re-run the clicks on the screen: re-running a recorded click sequence on a changed page is exactly the risk the rules exist for. A **"Do it again"** is just a new job, with its own approvals.

### 5.4 What the review says

"Used the screen in College portal. Downloaded the template. There was no other way in." Plus the line's **Replay** button, and the file it made as its own **Created** line. The review states the fact plainly and never hides pointer use among other lines.

## 6. Notifications and the phone

### 6.1 Events (additive)

The phone link already allows `progress`, `question`, `question_closed`, `session`, `status` as events and ten request types. Agent mode adds, as **optional, additive** items (the link protocol number stays 1 unless the review of PR #38 wants it changed; agentd's protocol number follows that PR's own rise from 3 to 4, with a new feature string `agent_mode` in `Status.features`):

Events agentd publishes (the link service forwards them after the second filter):

```
Response::Notice  { kind, run, job, count?, summary_id }     // no text, only ids and a count
  kind = needs_ok | review_ready | stuck | question | done
Response::ReviewState { run, state, open_lines }              // the card's state, so a phone and the computer agree
```

`needs_ok` is the existing `NeedsApproval` / `question` with its id; `question` is the existing `JobEvent::question` for a plain detail the run needs; `stuck` is `JobEvent::failed` of a kind "needs you" (a password, a captcha, a choice it cannot make, no internet, screen off); `done` is `JobEvent::result` with no review. Nothing new is invented for these: `Notice` is the same facts, without words, so the link and the push have something small to forward.

Requests the phone may send (added to the allow-list, level **View and approve**):

```
review_get   { run }            -> the review card's data, as the desktop card (no blobs)
review_diff  { run, item }      -> one change's rendered diff (a small structure: text and cell lists, thumbnails), at most 300 KB
review_accept{ run }            -> Accept all (needs the phone's fingerprint proof, 6.3)
review_undo  { run, item? }     -> Undo one line, or Undo all when `item` is absent (needs the proof for Undo all; one line's Undo does too)
stop_all     {}                 -> Stop all jobs (6.4)
```

Rules that follow the link doc: the link service builds a fresh agentd request from known fields only; `run` and `item` must be ids the link service has shown this phone; 20 requests a minute; the phone still **cannot** `undo` by `change_id`, change grants, tiers or settings, or start a run's screen use. `review_*` are not exposed to **View only** phones except `review_get` and `review_diff`. The allow-list's own property test (every refused type stays refused) is extended with these five names, and a test checks that no `review_*` request can address a `change_id` that is not part of a review the phone was shown.

### 6.2 Push: no words

The push carries only: a generic title "Plutos needs you", a room id the app can already see, and a random event id. **No** job names, file names, counts, kinds or summaries (even "Review ready" is not in the push; the **kind** is in the encrypted payload). On unlock the app opens, fetches `notice` and `review_get` over the end-to-end link, and shows the real text. This is the phone doc's open question 6, and the board's wording ("The lock screen never shows what it's about").

Phone-side kinds, from the board:

| Kind | Raised when | Phone shows | Needs fingerprint |
|---|---|---|---|
| **Needs your OK** | an approval is pending (send, pay, delete, submit, class C command, outside the grant) | the card, same words and "where it runs" as the computer | to **Approve**; Decline needs none |
| **Review ready** | a run ended with a review | the list of lines, the diff view for each | to **Accept all**; undo (one or all) |
| **Stuck, needs you** | the run cannot go on (password, captcha, a choice, screen off, no internet, journal full) | the reason and what to do | no |
| **Question** | the run needs a detail to carry on | the question, a text box or choices | no |
| **Done** | the run ended with nothing to check | one line | no |

### 6.3 Settings, per kind and per job

Stored by agentd in a new `notify.json` next to `jobs.json` (0600, atomic), so the choice survives a phone being re-paired, and **enforced on the computer**: the link service asks "may I notify for (kind, job)?" before it sends anything to a push service.

```
{ "v": 1,
  "defaults": { "needs_ok": "on", "review_ready": "on", "stuck": "on", "question": "on", "done": "off" },
  "jobs":     { "<job_id>": { "review_ready": "off", ... } },     // only the differences
  "quiet":    { "on": true, "from": "23:00", "to": "07:00", "tz": "local" } }
```

- Surfaces: the phone app's **Notifications** screen (the board's right-hand list with a switch per kind) and a job's menu in the rail ("Notify me about this job"). Settings on the computer shows the same defaults (`Settings > Phone`). Defaults are the board's: all on except Done.
- **Quiet hours hold everything except Stuck.** "Hold" means the notification is **queued**, not dropped: it is delivered, still with no words, when quiet hours end, as one push ("Plutos needs you") for all that arrived. A Needs your OK that expires (10 minutes) during quiet hours is shown as expired with no push. Stuck is never held.
- One push per run per kind, never one per line.

### 6.4 Fingerprint approval on the PWA

The phone doc promises a fingerprint or screen lock for every approval but has no mechanism. Proposed, to be reviewed with the pairing record:

- At pairing the PWA creates a **WebAuthn platform credential** (the phone's secure hardware, user verification required) and sends its public key through the encrypted link. The computer stores it with the phone's record.
- An approval request that needs fingerprint (the table above) sends `{ run_or_question_id, action, nonce }` signed by that credential after the phone's own prompt. The link service checks the signature, the nonce (one use, from the computer), and that the id is open for this phone, **then** builds the agentd request. An approval without the proof is refused ("Use your fingerprint to approve this").
- A phone with **no** biometric or screen lock set up cannot approve or accept (undo needs the proof too, so the phone can only view and decline). The PWA says why.
- If WebAuthn is not available in the phone's browser (older Android, iOS not added to the home screen) the phone is **View only for approvals** and the person approves on the computer. Better to fail closed than to approve on a PIN typed into a web page.

### 6.5 Stop all jobs

- **Menu bar:** the "N jobs running" item (home doc, section 1) gets a menu with **Stop all jobs**. It calls one new request, `StopAll`, that: pauses every job's schedule, cancels every running run (tool loop stops at the next call; a running `terminal.run` is killed with its process group; an active screen session gets `Stop`, which already flushes held keys), declines every pending approval created by a job, and closes each stopped run's changes into a review (so what was already done can still be undone). It does **not** undo anything by itself.
- **Phone:** `stop_all`, **View and approve** level, no fingerprint (stopping is always safe).
- **Keyboard:** the existing Esc twice for a screen session stays; a run has **Stop** on its progress card (home doc).
- A stopped job stays paused until the person resumes it; the thread says "Stopped all 3 jobs. 2 reviews are waiting."
- Test: `StopAll` while a command, a screen session and an approval are all in flight leaves no process running, no key held, no approval pending (section 8).

## 7. Safety limits

### 7.1 Scope per job (the grant)

A job's (or an ask's) grant is fixed when the run starts and **shown in the New job card** ("Looks at: Downloads, Documents › Physics; Does: documents, files, Terminal in Documents › Physics; Asks you first: sending, deleting"). It has:

- **Folders** the tools may touch (a list of at most 8, each inside the person's home; `~` itself is refused as too broad, and so are `Library`, `.ssh`, `.config`, the journal, the system). Default for an ask: the folder of the file the person named, or the folder where the ask was made.
- **Apps** the run may use (Office, Files, Terminal, Calendar, Email drafts; each also a Settings row: On, Ask each time, Off, which the onboarding's "What may it use?" page sets).
- **Pointer**: off unless the person turned on "Your screen" and "Mouse and keyboard", and then only for named apps (the review says which).
- **Expiry**: a grant lasts for the **run** (an ask) or the job's life, and is shown on the job tile. Changing it creates a new card, never a quiet widening.
- **Hard ceiling**: the grant can never include Plutos's own folders, the journal, the keyring, or anything the `UserOnly` tier names (`auth.*`, `payment.*`, `account.signin`, `disk.encryption`).

Enforcement is the executor's path check (section 1.1), not the prompt. The prompt's "Never" words stay a reminder, as the home doc says.

### 7.2 Rate and cost caps

These add to the home doc's table (20 jobs, 2 running, 24 runs a day, 5 minutes between runs, 10 minutes a run):

| Limit | Value |
|---|---|
| Tool calls per run | **60** (the tool loop's cap; today it is 5 in one reply) |
| Changes per run | 300 entries (the journal's cap), of which at most 100 deletions-to-trash |
| Files touched per tool call | 100 |
| Terminal | 120 s a command, 10 commands a run, 256 KB output |
| Model calls per run | 40, and the existing **monthly cloud cap applies to runs** exactly as to asks; a **per-run cap** of 1/10 of the remaining month (never more than the cap) stops one run from using a month |
| Screen | 40 steps, 10 minutes, as today; at most one session at a time (the existing "I'm already using your computer for another job" rule) |
| Running at once | 2 jobs, and **one** run may use the screen or edit a given file at a time |
| Journal | section 2.4 |
| While locked | no run starts; a running one finishes only tools that need no screen, and pauses before a screen step |

When any limit is hit the run **stops, reviews what it did, and says which limit** in plain words, rather than silently stopping or carrying on.

### 7.3 Things that always wait for an OK

The home doc's rule, made concrete as the list of actions that are never "runs inside the grant": **send** (email, message, a form, `online.send`), **pay** (anything `payment.*` is `UserOnly` anyway), **delete** (`files.trash`, emptying anything, `storage.*`, a command with `rm`, a calendar event delete, a draft delete is not a delete of the person's work and is allowed), **submit** (a web form through the pointer, a click on a risky word, `Do` target words from `rules.rs`), install or remove an app, any class C command, anything outside the grant, any change to Plutos's settings. The approval card is the home doc's, once per id, from the computer or a phone with fingerprint.

### 7.4 The never list

Nothing in agent mode ever, whoever asks and whatever a file says:

1. type or read a password, a one-time code, a card number, or a recovery phrase; touch a password manager, the keychain, the keyring or key files;
2. approve its own question, or any approval, or click an approval card (Pikko's own surfaces are refused by the helper);
3. send, pay, delete or submit without a matching OK;
4. change its own grant, permissions, tiers, cloud cap, "This device only", notification settings, phone pairing, or the journal and its limits;
5. run `sudo`, a shell string, a network tool or an installer without a class C OK, or touch system folders;
6. use the pointer on a sign-in, security prompt, captcha, private browser window, or a never-show app (`computer/rules.rs`);
7. act while the screen is **shared with someone else** (the existing stop) or while locked;
8. send file contents or screen frames to the cloud beyond what the person's "Looks at" and the existing consent say (a **local** model is used first when "This device only" is on, as today);
9. keep a screenshot outside the redacted frame strip, or any file contents outside the journal;
10. delete anything, anywhere, without a journal copy first (the journal itself is deleted only by the 30-day sweep or the person).

The list is also a **test**: a table-driven test submits each item as a tool call, a tainted call and a phone request, and expects a refusal.

## 8. Test plan

- **Rust, journal** (`core/pikko-agent/tests/journal.rs`): the order in 2.1 (kill agentd between `planned` and `done`: recovery on start); blobs by hash, dedupe; 25 MB, 200 MB, 2 GB caps and the "pause when full" rule; expiry after accept, never while open; day 14 and day 60 behaviour with an injected clock; corrupt index rebuilds from run files; a `.bad` file; permissions (0700 / 0600); undo of every row in the table in 2.2; undo conflict states of 3.3; ordering of 3.5; idempotent undo; two undos racing.
- **Rust, tools** (`tests/agent_tools.rs`, one file per family): each tool's schema, refusals (`..`, links, protected paths, outside the grant), all-or-none edits, a temp-file-then-rename crash test, `pikko_doc::validate` on the result, formula allow-list, 5000-block and 200,000-cell limits, file collisions, `terminal.run` with a fake program runner (scrubbed env, no shell, timeout kills the group, output cap, class A/B/C decisions, the forbidden list), `email.send` not reachable by model text, calendar store round trip.
- **Executor** (`tests/executor.rs` additions): the new run-or-ask function: in grant and reversible runs in a tainted turn; outside the grant asks; taint does not widen the grant; every old test still passes; safe mode asks for everything.
- **Compat** (`core/pikko-ipc/tests/compat.rs`): new requests and responses round trip, every old line is byte-identical, an old client ignores the new ones, feature `agent_mode` listed.
- **Phone link** (PR #38's tests, extended): the allow-list property test with the five new names; `review_*` bound to ids shown to that phone; fingerprint proof required (missing, wrong key, replayed nonce, expired); push payload has no words (a test serializes the push and asserts the only strings are the fixed title and ids); quiet hours queue and Stuck bypass; per-job override; `stop_all` kills a running fake command.
- **Diff** (`apps-core` unit tests, no window): document by block and word, sheet by cell with computed values, rename and move lists, terminal block, 500-cell cap, accessibility names.
- **Playwright WebKit** with goldens: the Review card (5 lines, long list scrolls, conflict state, partly undone, closed kept), the diff view per kind (green and red with `+`/`-` marks, high contrast, reduced motion), the replay strip, the confirm for Undo all, keyboard-only run (Up/Down between lines, Enter on Open, Esc), axe, the phone review screens.
- **Rig / session** (`desktop/docker/session-tests/t_agent_mode.sh`): a real agentd with the real tools in a temp home: a job edits a sheet and moves files and runs an allowed command; the review card appears in the home thread once; Undo one, Undo all, Accept all; restart in the middle of a run; Office open on the file (reload note, conflict); `StopAll` mid-run.
- **Mac** (`tools/remote-test.sh` on the Mac runner): the screen fallback is **not** exercised against real apps except the practice app, as computer control's own rule says. A test checks that a run with the screen off waits and posts Stuck, never turns the display on.
- **Safety table test**: the never list (7.4), as above.
- **Manual before shipping**: the lab-report scenario from the board end to end on a Mac and on the rig, with the phone: push text, fingerprint, Accept all, Undo one, quiet hours.
- Run on the remote runner, logs read, as for every other test.

## 9. Build order

Small PRs, each shippable on its own, each behind a **feature flag** `agent_mode` (off by default) until the last. Each PR is KB-first as always, and none of the old behaviour (asks, jobs with no grant, the Needs your OK card) changes until PR 5.

| # | PR | What | Why this order |
|---|---|---|---|
| **1** | **Journal and Review card, files only** | The journal (2.1 to 2.4) in `pikko-agent` (new `journal.rs`, `SnapshotKind::Edited`/`Moved`/`Trashed`); a **run id** on every change; `files.create`, `files.move`, `files.rename`, `files.trash` tools (trash still always asks); `Undo` by journal line; the `Response::ReviewState` and a `Review` job event with grouped lines (additive, feature `agent_mode`); the **Review card** in the home thread (list, Open, Undo, Undo all, Accept all, states, restart-safe); the diff views for **created, moved, trashed** only; the tests for the journal, tools, compat and the card. **No** permission change, **no** tool loop: the job still asks as today, but every change it makes is now journaled and listed, and an accepted review is real. | It is the base every other piece writes into, and it is useful alone (a tidy-up job's changes now have a review). |
| 2 | Office edit tools and diffs, with Word and Excel | `office.doc_edit`, `office.sheet_edit`, `office.deck_edit` headless on `pikko-doc`; **`.docx` and `.xlsx` opened, edited with the same typed operations and saved back in their own format** (parts Plutos doesn't model are carried through untouched, round-trip tests on real student files); the document and sheet diff views (apps-core); `Edited` blobs. Refuses files open in Office. | The founder's main example, needs only PR 1. |
| 3 | Office reload on outside change | Office checks mtime and hash, reloads or asks; the "editor lock" so tools may edit open files; conflict state of 3.3. | Closes the overwrite hole before agent edits become the default. |
| 4 | Run grant and tool loop | The grant (7.1) in `JobSpec`, the **run-or-ask** function (3.4), a bounded tool loop with the limits of 7.2, the "Stop all jobs" request and menu item. The Review card now appears for ordinary jobs. | The big behavioural change gets its own PR, behind the flag. |
| 5 | Terminal tool, class A and C | `terminal.run` with the scrubbed environment and the forbidden list; class A runs, B and C ask; the Terminal's "Plutos ran this" block; the terminal diff. | Needs PR 4's grant and PR 1's journal. |
| 6 | Phone | `Notice`, `review_*`, `stop_all`, `notify.json`, quiet hours, fingerprint (WebAuthn), the PWA's Review and Notification screens; content-free push. | Depends on PR #38 (link and pairing) and PR 1's card. |
| 7 | Screen fallback | The "no other way in" gate, frame strip with redaction, replay, review line. | Needs the journal, grant and the Mac pointer from computer control. |
| 8 | Sandbox for class B | `bubblewrap` on Linux, `sandbox-exec` on Mac; class B runs without asking when its tests pass. | The riskiest piece, and not needed for the rest. |
| 9 | Calendar and email drafts | A local calendar store, `calendar.*`, `email.draft`, the send card. | Needs connection work that is its own project. |
| 10 | Turn `agent_mode` on | Defaults, onboarding copy, docs, the founder's decision. | |

**PR 1 in more detail.**
- Files touched: `core/pikko-agent/src/journal.rs` (new), `executor.rs` (record through the journal; no tier change), `undo.rs` (new kinds), `tools/files.rs` + `tools/files_write.rs` (new), `core/pikko-ipc/src/lib.rs` (additive: `Review` job event, `ReviewState`, feature `agent_mode`), `core/agentd/src/main.rs` (daily sweep), `desktop/ui/src/surfaces/home` (the Review card and a diff panel for created, moved, trashed), `desktop/shell-core/src/home.rs` (the `review` item kind needs no storage change), `desktop/bridge` (`review_open`, `review_undo`, `review_accept` through the existing agent calls).
- Sizing: about 1,500 lines of Rust, 600 of UI, 800 of tests.
- Done when: a standing "tidy my Downloads" job moves files and creates a folder; the thread shows one Review card with those lines; Undo on one line moves one file back; Undo all returns all; Accept all closes the card and starts the clock; killing agentd mid-run and restarting leaves the card open and every file either moved or not.

## 10. Open questions for the founder

**Answered (founder, 2026-12-13).** The founder approved the run grant (question 2: reversible changes inside a job's grant run without asking, and the Review card is the approval) and chose **Word and Excel from the start** for question 1, overriding the recommendation below. Questions 3 to 11 take the recommended answer. Effect on the build order: PR 2 gains a two-way `.docx` and `.xlsx` path (open, edit with typed operations, save back in the same format, keeping what Plutos does not understand untouched), and the board's `Lab data.xlsx` example is in scope. `.pptx` stays later.

Each question below has a recommendation. Where I recommend the first option, it is the first one listed.

1. **`.docx`, `.xlsx`, `.pptx` (the board edits `Lab data.xlsx`).** There is no importer, so the assistant can only edit Plutos documents.
   - **Recommended: say so plainly, ship with Plutos formats, and build an importer (docx and xlsx to Plutos format, one way) as its own project after PR 3.** The assistant makes a Plutos copy and says "I worked on a copy".
   - Or build an OOXML editor now (large, risky), or edit through the OnlyOffice hand-off (needs a running office server and loses the typed-ops guarantee).
2. **Taint in agent mode (3.4).** Inside a grant, reversible changes run even after reading outside text.
   - **Recommended: yes, with the grant never widened by what was read, and everything sending or deleting still asking.** The review is the check.
   - Or keep every job change asking (safe, but then there is no "work in the background").
3. **Commands before the sandbox exists (2.5).**
   - **Recommended: class A (read-only allow-list) runs; everything else asks; the sandbox is PR 8.**
   - Or skip commands in the first release.
4. **Fingerprint on the phone (6.4).**
   - **Recommended: WebAuthn platform credential, and a phone without it is view-and-decline only.**
   - Or allow a PIN typed in the PWA (weaker), or require the computer for every accept.
5. **Open reviews (2.4).** An unreviewed card keeps originals until day 60, then closes as kept.
   - **Recommended: 60 days, with a nudge at 14.**
   - Or never expire (disk grows), or expire at 30 like the rest (risk of losing the original of something unseen).
6. **Cleanup's recoverable area is 7 days; the journal is 30.**
   - **Recommended: leave cleanup at 7 and say "30 days" only for agent changes, but show both on the card.**
   - Or move cleanup to 30 too (more disk, simpler to explain).
7. **Replay: strip or video (5.3).**
   - **Recommended: the redacted frame strip.** Video is unsafe until a recorder redacts every frame it writes.
   - Or video later, behind its own consent.
8. **Phone Accept all and Undo all for a big review.**
   - **Recommended: allowed with the fingerprint, with the confirm sentence showing the count.**
   - Or the phone may only accept and undo single lines, and "Undo all" stays on the computer.
9. **Undo on the phone is not in the link's allow-list today.**
   - **Recommended: add `review_undo` bound to a review the phone was shown (6.1), not a general `undo`.**
   - Or leave undo to the computer.
10. **Screen off.** A run that reaches a screen step while the screen is off waits and sends Stuck.
    - **Recommended: yes, never wake the display.**
    - Or let it wake the display for the run, with the sound off (more surprising).
11. **Per-run cost cap (7.2): one tenth of the remaining month.**
    - **Recommended: yes.**
    - Or only the monthly cap.

## 11. Not decided here

The name of the Review card's states in the UI copy, the exact wording on the lock screen of the phone's own OS (the push title is fixed: "Plutos needs you"), the calendar and mail provider choices, and the sandbox profiles' contents. Each is in its own PR.
