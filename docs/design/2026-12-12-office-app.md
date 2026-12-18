# Office: one app for documents, spreadsheets and presentations

Status: approved boards (Home, document, spreadsheet, presentation, tabs) · built 12 December 2026

**Builds on:** the sub-project 7 apps (Docs, Sheets, Slides), the app host (`pikko-app`) and the app bridge. The product will be renamed Plutos later; every name here is the current one.

**Decision:** one app id, `org.pikkoos.Office`, one window. Its page is a tab bar and a Home page; each open file's editor is the existing Docs, Sheets or Slides page, unchanged, in a frame of its own. Docs, Sheets and Slides stay as hidden aliases that run Office.

## 1. What a person sees

- One window with tabs across the top: **Home**, then one tab per open file. A tab has a colour mark: documents blue, spreadsheets green, presentations orange. A dot shows unsaved changes. "+" shows Home.
- **Home** has "What are you making?", the Ask field ("Make a …"), "Start something new" (Document, Spreadsheet, Presentation), **From a template** (Letter, CV, Invoice, Budget, Presentation, Essay: made by `desktop/apps/office/data/make_templates.py`), "Open a file", and **Recent** across all three types with filters (All, Documents, Spreadsheets, Presentations).
- **Opening a file** of any of the three types, from Files (double-click), `xdg-open` or the command line, opens it in the running Office window as a new tab, or shows the tab that already has it. There is never a second Office window.
- **Inside a tab** is the editor as it was: its own toolbar, its own Ask, its own Save and Export. Nothing in the three editors was rewritten.
- Keys: Ctrl+Tab and Ctrl+Shift+Tab (also Ctrl+PageDown and Ctrl+PageUp) go round Home and the tabs; Ctrl+W closes the shown tab (Home stays); Delete closes a focused tab; middle-click closes a tab. The keys work while an editor has the keyboard.

## 2. Architecture

```
GTK window  (one per process: GApplication org.pikkoos.Office)
└─ one web view  pikko://app/office/
   ├─ Office page: tab bar, Home, the question before something unsaved is lost
   └─ one frame per open tab, loaded when first shown
        pikko://app/docs/  |  pikko://app/sheets/  |  pikko://app/slides/   (unchanged pages)
```

### 2.1 Frames, not components, and not a web view per tab

The editors are three finished pages, each a whole-document program (`startApp`, document-level key handlers, module-level state, their own CSS). Mounting them as components in one page would mean rewriting them (shared globals, one `#root`, clashing CSS and key handlers) and would put a document and a spreadsheet in one JavaScript heap with no way to drop one. Options considered:

| Option | Verdict |
|---|---|
| Mount the editors as components in the Office page | Rejected: rewrites all three, shared state and CSS, one tab's crash takes all. |
| One web view per tab (GTK stack of views) | Rejected for now: the host's window, bridge and event code assume one view per window; each view is another WebKit page for 4 GB machines, and the page would need a native tab bar or a view-switching protocol. |
| **One web view, one frame per tab** | **Chosen.** The editors run as they are. Frames of one origin share the web process of the app, so a tab costs one page, not one process. A tab that has not been shown has no frame at all, and a hidden frame draws nothing (its animation frames are paused). |

### 2.2 The bridge: the Office page relays, the host binds

A frame cannot call the host itself, because the host can only tell windows apart, not frames. So:

1. In a frame, `appCall` (in `lib/appbridge.ts`) posts the call to its parent instead of the host. Nothing else in the editors changed.
2. The Office page answers the calls that are about the window (`app_ready` with the tab's file token, `app_set_title` → tab label and unsaved dot, `app_request_close` → close the tab, `app_save_state`) and sends every other call to the host with the tab's number: `{ id, tab, body }`. Only Office may send `tab` (0 to 23); any other app's message with a `tab` is refused by the decoder.
3. The host gives a tab its own **session number** (`window id << 8 | tab`). The three modules key their one-open-document state by that number, so two documents, or a document and a spreadsheet, never meet.
4. Events for a tab (`made`, a menu item) carry `"tab": n`; the Office page hands them to that frame. Events with no tab are Home's.
5. Keys that switch or close tabs are caught in the frame (capture phase) and posted up, so they work wherever the keyboard is.

### 2.3 Permissions and namespaces

Office's row in the permission table is **App + Office + Docs + Sheets + Slides**: the union of the three editors' rows and its own two calls. It does not include `Agent`, `Files` or anything else, so nothing widens beyond what the three apps could already do, in one window instead of three.

Two further limits, in the host and checked by tests:
- **A tab is bound to the one editor it first calls.** A tab that began as a spreadsheet can't then make Docs calls (a compromised or buggy page can't reach the other modules through a tab it doesn't own).
- **Home (no tab)** may make Office's own calls and `docs_make_from_prompt` (the Ask field) and nothing else. `office_dirty` and `office_tab_closed` are Home's only.

New calls: `office_recent` (the recent files as tokens with kind and time), `office_pick_open` (one dialog for any file Office opens), `office_dirty` (how many tabs have unsaved changes) and `office_tab_closed` (a tab is closed for good: see 2.6). No call takes a path; files are tokens as everywhere.

### 2.4 CSP

Unchanged: `default-src pikko:; connect-src 'none'`. Frames are covered by `default-src`, the editors' pages are the same ones served today, and the Office page loads no script, style or font from anywhere else. There is no inline script or style, and no `frame-ancestors` is needed (only Office frames them).

### 2.5 Memory on a 4 GB computer

- One app process and one web process for all of Office (it was three apps, each with their own).
- At most **12 files** open at once (the host allows 24 session numbers); the 13th says "Close one to open another".
- A tab's frame is made when it is first shown. When the window is away (hidden), every frame goes with the web view; coming back, the tab list returns from `app_save_state` and each frame is made when its tab is shown, and the editor recovers its own unsaved text from its draft.
- Hidden tabs keep their page (undo history, scroll, selection). Dropping idle frames is deferred (section 6).

### 2.6 Autosave and unsaved changes

- **Autosave is the editors'**: Docs keeps a draft as you type, Sheets and Slides keep theirs, per session number, so every tab has its own draft and a draft is found again by the same tab after the window was away.
- **Closing a tab** with unsaved changes asks "Save changes to …?": Save (Ctrl+S in that editor, the tab closes when it says it is saved; if the person cancels Save As, it stays), Don't save, Cancel.
- **Closing the window** with unsaved tabs: the page tells the host how many tabs are unsaved (`office_dirty`); the host does not close the window but asks the page (`close_requested`), which asks "Close Office?": Review (shows the first unsaved tab) or Close without saving. If the page does not answer in 4 seconds the window closes as any would, so a stuck page can't hold it.
- **A closed tab is forgotten.** The page goes round its 24 tab numbers, so a closed tab's number is another file's later. `office_tab_closed` makes the host let go of the tab: the editor it was bound to, what that editor had open, and its draft. Each opening has a session number that is never used again, so a call still under way for a closed tab can't bring anything back or reach the next file. A draft the person was never asked about (the tab came back after a crash or after the window was away, and was closed before its editor had started) is kept for a later run, and so is one whose window closed without an answer. A page that only starts again keeps its tabs' sessions and drafts.

## 3. The host

- `AppId::Office` (`org.pikkoos.Office`, command word `office`). `docs`, `sheets` and `slides` are command-line **aliases** that run Office: `pikko-app docs` is `pikko-app office` that starts a new blank document when no file is named (and `sheets`, `slides` alike). A file named decides the tab, whichever word was used.
- `OfficeApp` is the backend: it holds the three editors' own backends and gives each call to the one for its namespace. The editors' backends are unchanged.
- **Single instance**: the GApplication id is `org.pikkoos.Office`, so a second launch reaches the first by D-Bus. `route()` decides: no window → make one; a window and nothing asked → present it; a window and files (or a blank file) asked → `office_open` event to the page (or held and sent when the page starts listening, so nothing is lost while it starts), which opens each file as a tab or shows the tab that has it (a file's token is the same each time, so the token is the file's identity).
- What kind a file is comes from its name only (`pikkodoc`, `docx`, `doc`, `odt`, `rtf`; `pikkosheet`, `xlsx`, `xls`, `ods`, `csv`; `pikkoslides`, `pptx`, `ppt`, `odp`). Office files that aren't Pikko's open through the editors' existing OnlyOffice hand-off, as they did.
- Home's recent list is a bounded look under the home folder (three folders deep, 4000 entries, 250 ms, no dot-folders, no links) for Pikko's own three extensions, newest first, 24 at most.

## 4. Compatibility

- `org.pikkoos.Docs.desktop`, `.Sheets.desktop`, `.Slides.desktop` stay installed with `NoDisplay=true`, their MIME types, `Exec=pikko-app docs|sheets|slides %U` and `StartupWMClass=org.pikkoos.Office`. Existing shortcuts, `xdg-open` and per-user MIME defaults that name them keep working and open Office; the Apps grid (which lists entries that are shown and `X-Pikko-Builtin=true`) lists only Office.
- `org.pikkoos.Office.desktop` carries the three MIME types and `X-Pikko-Builtin=true`; `pikko-mimeapps.list` makes it the default for them.
- The dock's `DEFAULT_PINNED` has Office (after Notes). A pin of Docs, Sheets or Slides is shown and launched as Office (`canonical_pin`), once, in the person's own order; the stored list is not rewritten.
- The `AppId::{Docs, Sheets, Slides}` variants and their permission rows stay (the editors' pages are still served as `pikko://app/docs/` and so on, and old tests and bindings name them); `pikko-app` no longer starts them as apps of their own.

## 5. Tests

- **Playwright** (`tests/office.spec.ts`, with the real editor pages in frames and the mock host): Home, filters, new document/spreadsheet/presentation, a file opened from outside, the same file again (focus, no second open), unsaved close (Cancel, Don't save), window close with unsaved tabs, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+W, the keys while an editor has the keyboard, arrow keys on the tab bar, start-up launch, coming back from hidden, Ask routing, axe.
- **Rust**: command line and aliases (`cli.rs`), single-instance routing, kinds by name, launch tokens (never paths), tab session numbers, per-tab binding, Home's limits, the recent list (`apps/office.rs`); the permission table, `tab` only for Office, call counts and generated bindings (`app-bridge`); pins (`shell-core`).
- **Package** (`apps-package-test.sh`): Office entry validates and is built in, the three aliases validate and are hidden, MIME defaults, default pins.

## 6. Deferred

- **Ask on Home** makes a document by words (`docs_make_from_prompt`, as Docs' own Ask does). For a spreadsheet or a presentation it opens a blank one and says to ask in its own Ask field (Sheets and Slides have no make-from-a-sentence call yet).
- Dropping the frames of tabs idle for a long time, to save memory with many files open.
- Releasing a closed tab's session in the three modules (a few kilobytes each until the process ends).
- An Office icon (`org.pikkoos.Office`) in the drawn icon set (PR "ui-app-icons"); until it lands the entry falls back to a plain icon.
- Dragging a tab out into its own window, reordering tabs.
- Retiring the `Docs`, `Sheets` and `Slides` variants of `AppId` once nothing names them.
