# Plutos for Mac: design

Status: approved by the founder on 17 December 2026. Nothing is built yet.
Drawings: [screens.png](2026-12-17-plutos-for-mac/screens.png), numbered 1 to 8 below.

## Why

People who stay on their Mac can't see what Plutos is. Today the Mac has a background assistant and a terminal command. This app gives it a face: press a key, ask, see what will happen, say yes, undo. It should be useful by itself, and make people curious about Plutos OS.

**Decided by the founder**

- A Raycast-like app for the Mac, and later Windows (14 December 2026).
- One app in our own code with the Plutos look: approach A (17 December).
- Plutos is for everyone, not only students (17 December).
- The small first version: find and tidy files, and write documents. Looking at the screen comes in the next version (17 December).

The rest is my call, and the bigger calls are marked so.

## Goals

1. From any app, the bar opens and takes typing within 150 ms of the hotkey.
2. Three jobs work well from start to finish: **find** a file, **tidy** a folder, **write** a document.
3. No file that was already there changes without a list and a yes. Everything the app did can be undone, after a restart too.
4. Someone with no technical help goes from download to a tidy Downloads folder without the terminal, an account, or AI.

## Not in the first version

- Looking at the screen, and clicking or typing in other apps. Both need the Screen Recording and Accessibility permissions, and come together in the next version.
- Deleting anything, or moving it to the Bin. Tidying only moves files into folders.
- Free-form file jobs ("put my tax papers in one folder").
- Writing with a model on the Mac. Documents need a cloud model today.
- Sheets, slides and PDF. Word documents only.
- Clipboard history, snippets, window layouts, starting apps, plug-ins. Raycast does these well.
- Windows, until agentd runs there. The app's shell is written so it can move.
- The Mac App Store, whose sandbox gets in the way of tidying folders.

**It has failed if** it feels like a worse Raycast, if it nags about Plutos OS, or if it ever loses or sends something the person didn't agree to.

## Approaches considered

| | What | Trade-off |
|---|---|---|
| **A, picked** | A small Rust app (`tao` window, `wry` web view) showing our own Preact pages | Reuses the look, the components and the test tools, and moves to Windows. The Mac-only parts (floating panel, hotkey, menu bar) need native calls. |
| B | Native Swift | Most Mac-like; a second app for Windows, and nothing shared. |
| C | A Raycast extension | Fastest; only for people with Raycast, and not our own app. |

## What you see

1. **The bar (1).** The hotkey opens it on the screen in use, over full-screen apps too. Esc or a click outside closes it, and the app behind has the keyboard again. Empty, it offers the three jobs.
2. **Finding (2).** Files matching by name show as you type. This never leaves the Mac. Return opens the chosen file; Command+Return shows it in Finder. The "Ask Plutos" row says where the answer would come from before anything is sent. Nothing is sent before Return.
3. **Tidying asks first (3).** The list is grouped, and "See them" shows every file. The button says what it does ("Move 41 files").
4. **Writing (4).** The steps are real, with Stop. Closing the bar doesn't stop the work: the menu bar icon shows it is busy, and a notification says when it is done. The finished Word document opens in the app the Mac uses for Word files.
5. **Done (5).** What changed, and Undo.
6. **No key yet (6).** Asking for a document without a cloud key says so plainly and offers to add one. The request stays typed. It never hands over a blank template instead.
7. **The menu bar icon (7).** Status, Ask, History and Undo, "This Mac only", Settings, "Try Plutos OS…", Quit.
8. **First time (8).** One screen: the folders Plutos may use, an optional cloud key, and the hotkey. It says that files work without AI and that writing needs the key.

**Any other question** gets a short written answer and changes nothing on the Mac: from Ollama if it is there, otherwise from the cloud model if there is a key and "This Mac only" is off (my call). With neither, it says what is needed.

Every answer is labelled "on this Mac" or "cloud". Words are plain, short and in sentence case. Everything works from the keyboard and with VoiceOver, and follows Reduce Motion and Increase Contrast.

**Plutos OS** appears in one place, the menu item, which opens the website. No pop-ups and no reminders (my call).

## The rules for each job

**Find.** Names only, in the allowed folders among Downloads, Documents and Desktop. Hidden files and the insides of packages are skipped.

**Tidy**
- Works on one allowed folder at a time, and only on loose files at its top level. Folders, apps, links, hidden files and unfinished downloads stay where they are.
- Sorts by file type into folders inside it, such as `Downloads/PDFs`. It uses no AI.
- Moves at most 300 files at a time, the undo journal's limit for one run. With more, it takes the oldest 300 and says how many are left.
- Never replaces a file. A name already taken gets a number.
- Stop finishes the file it is on, keeps what is done, and reports it. That is still one change with one Undo.
- Undo moves every file back and removes folders it made if they are empty. A file that was moved or changed since is left alone and named.

**Write**
- The request is the yes, because it only adds a new file. The label already said "cloud".
- One Word document appears in Documents. The Plutos original is kept in the app's own data.
- Stop saves nothing. One Undo removes both files, unless the person has edited the Word file; then it stays, and Undo says so.

## How it is built

**One app, `Plutos.app`,** holding four programs: the app itself (new, `mac/app`), `agentd`, `pikko` and `pikko-export`, which makes the Word file. All are signed with the founder's Developer ID and notarized together. The screen helper is not included in this version.

- **The app** owns the window, hotkey and menu bar icon, and passes messages between the pages and agentd. It makes no decisions about what is allowed.
- **agentd** stays the only place that plans, asks, acts, records and undoes, through the messages in `core/pikko-ipc`.
- **The pages** are a new surface, `desktop/ui/src/surfaces/macbar`, using the existing tokens and components. They never see a cloud key after it is typed, and they name files by tokens the app hands out, never by path.

### What has to change in the assistant

| Today | Needed |
|---|---|
| An `Ask` can't be stopped, and reports only "working". `Stop` stops screen sessions only | A request id, a cancel message and step messages, through `pikko-ipc`, agentd and the tools. **This comes before tidying** |
| File search goes through `Ask` and covers the whole home folder | A search message limited to the allowed folders, quick enough for every key press |
| No tidy tool. The undo journal opens only in agent mode | A tidy tool on the journal, which opens for this app without turning agent mode on |
| Plans list 10 names, then "and N more" | The whole list, grouped, on request |
| After a restart, History loads only the older staging area | History also lists, and can undo, what the journal holds |
| Without a cloud model, or when it fails, documents silently become a template | For this app, a clear refusal instead, with the reason |
| "Write one page about our street party" isn't recognised as writing | The app says which job it is asking for, and the word rules are widened |
| Other questions go only to a local model | The cloud fallback described above |
| Document export runs `pikko-export` by bare name, and the Mac download lacks it | It ships in the app and is started by its full path there |
| One set of tools for everyone | Requests from this app can reach only find, tidy and write. `pikko` in the terminal keeps the rest |

Older copies of `pikko` and agentd must still understand each other, as the message rules already require.

### Beside the Homebrew version

The app always runs its own signed agentd, because the Homebrew one lacks the new parts. If `brew services` is running agentd, the app explains this and offers to stop it; until then it doesn't start. Both use the same socket, settings and history, so `pikko` in the terminal keeps working. Reading a key saved by the Homebrew version may make macOS ask once; this has to be tested.

### Starting, updating, removing

- It starts at login only if the person turns that on in Settings.
- **Updates are new work.** agentd today only knows how to run `brew upgrade`. The app checks our GitHub releases, downloads, checks the signature and notarization, and installs at the next quit. A Homebrew cask install is left to Homebrew.
- Removing the app leaves the person's files alone. Settings has "Remove Plutos's data", which first says that Undo will no longer work for past changes.

### Getting it

A `.dmg` on the GitHub release and the website, and `brew install --cask`. macOS 14 or newer, Apple chips and Intel (my call).

## Hotkey

Option+Space, shown and changeable at first run. If Raycast is installed, Option+Shift+Space is filled in instead, because Raycast uses Option+Space by default (my call).

## When something goes wrong

| What | What the person sees |
|---|---|
| agentd isn't running | The app starts it. After three tries: "Plutos couldn't start", with "Try again" and "Save a report" |
| macOS refused a folder | Which folder, and a button to the right page in System Settings |
| A file changed between the list and the yes | That file is left alone and named in the result |
| Undo can't put a file back | Which file and why; everything else goes back |
| The cloud is offline, refuses the key, or the monthly limit is reached | Which of these it is. The request stays typed and no document is made |

## Testing

- The pages: Playwright with a pretend assistant, as the other surfaces.
- Tidy, search, Stop and Undo: Rust tests with awkward cases (same names, links, a full disk, files changed midway, a crash midway, iCloud files not downloaded, Tamil and emoji names).
- The app: built on GitHub's Mac machines for both chips. A smoke test starts the real app with a pretend assistant, opens the bar and sends one request. It also measures the 150 ms.
- By hand before release, on the founder's Mac: the hotkey over a full-screen app, two screens, VoiceOver, first run on a clean account, and replacing a Homebrew install. Tidying is tried on a practice folder first.

## Order of work

1. The bar, hotkey, menu bar icon, the app's own agentd, and finding files.
2. Stop and real steps, then tidying with Undo.
3. Writing a document, the cloud key and other questions.
4. First run, signing, the `.dmg`, updates.

The founder can try it on this Mac after step 1. Nothing is published without the founder's yes.

## Needed from the founder

- Approval of this design and the drawings.
- Before step 4: the Developer ID certificate and notarization credentials, put into GitHub's secrets by the founder.

## Left to the builder

Crate names, how the panel is made in native code, animation details, the exact file types in each folder, and how the pages are split.
