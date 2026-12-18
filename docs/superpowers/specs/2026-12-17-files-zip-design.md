# Files: open and make zip files: design

Status: approved by the founder on 17 December 2026 (zip files as drawn). All of it is built: looking inside a zip, extracting it and making one. Issue [#78](https://github.com/plutos-operating-system/plutos-os/issues/78).
Drawings: [click a zip](2026-12-17-files-zip/zip-look.png), [double-click it](2026-12-17-files-zip/zip-extracting.png), [done](2026-12-17-files-zip/zip-done.png).

## Why

Downloads and email attachments often come as zip files, and Files can't open or make them.

**Decided by the founder, 17 December 2026:** zip files are built alongside Clock, with a short design first. What they must do comes from issue #78. The rest is my call, and the calls most worth a second look are listed at the end.

**The first version was turned down.** A double-click opened a sheet with a table over a dark window, and the founder said it isn't good. This one has no sheet at all: a double-click gives you the files, and what is inside a zip shows in the side panel. The rules that keep a bad zip from doing harm are the same.

The drawings show Files as on the founder's canvas "Plutos colour options", page "Every flow" (17 December 2026). It gets that look in step 2 of the blue design, which has a design of its own. Until then the same panel, line and words appear in Files as it looks today.

## What there is today

Checked in the code on `main` (f468d3e3).

- Files never replaces anything: a taken name gets a number. A copy is written as `name.pikko-part` and renamed once it is whole. Undo moves the copy to the Bin (`desktop/app-host/src/apps/files/ops.rs`). Zip files follow the same rules.
- No job in Files shows progress or can be cancelled. This is the first, and it is made so that big copies can use it later.
- Files has no right-click menu. Actions are in the menu bar, the toolbar and the keyboard. The preview panel has none yet.
- Files only shows places in your home folder and on your drives. Anything else shows Home with a notice.
- Undo is one list, newest first, and it ends when Files closes.
- The library for zip files that Office uses (`zip` 2.6) doesn't fit here. For reading strangers' zips it doesn't, because it reads the whole list before any limit applies, drops a file whose name comes twice, and searches the entire file for a list when the last one is broken. For making them it doesn't either, as it turned out: it keeps every path three times until the zip is done, which is more than the 50 MB a job may use.

## Goals

1. Someone who gets a zip has its files with one double-click, and can put everything back with one press.
2. Whatever the zip holds, nothing is written outside the new folder, nothing is replaced, and nothing is left half done.
3. The window stays usable during a long job, and Cancel works within a second.

**It has failed if** a zip can put a file where the person didn't choose, fill the disk, or lose something that was there.

## Not included

- Passwords, other formats (`.7z`, `.rar`, `.tar.gz`), changing a zip after it is made, and opening a file straight from inside one.
- Extracting or compressing by asking the assistant. An assistant action in an app has two seconds to answer, and its undo can't follow a job that takes longer. The assistant can already open a file in Files. Opening a zip that way only shows what is inside and never extracts it.

## What people see

**Click a zip** and the side panel shows what is inside: "120 files, 486 MB", the first names, "and 113 more", and two buttons, **Extract** and **Extract to…**. Nothing has been written yet.

**Double-click it,** or press Enter, and the files come out beside it. There is no question and no extra window.

**A zip opened from another program,** such as Firefox or the assistant, isn't extracted by itself. Files shows its folder with the zip chosen and the side panel open, also when the panel was switched off, so a file from outside is looked at first. Enter extracts it. A zip in a place Files can't show, such as a mail program's temporary folder, gets the same panel, and its first button is "Extract to Downloads".

Only real zip files work this way. Word files and e-books are zips inside too, and they keep opening as they do today. Both buttons are also in the File menu.

**Where the files land.** In one new folder named after the zip, beside it. If everything in the zip is already in one folder, that folder is used as it is, so there is never a folder inside a folder of the same name. A single file gets a folder too, and so does a folder whose name starts with a dot: those names can change how programs start, so they never land straight in someone's home. For the same reason a folder called `bin` or `snap` gets a number there. "Extract to…" asks for the folder with the system's own dialog, and takes any place Files can show.

**Making a zip.** With files or folders selected, "Compress" is in the File menu and the preview panel. One item gives `Report.zip`, several give `Archive.zip`, beside the first one. The new zip is selected with its name ready to change.

**While it runs,** one line at the bottom, where messages already show: "Extracting Goa trip.zip", a thin line for how far it is, "42 of 120 files" and Cancel. A second job waits its turn and says so. If the window is closed, the job finishes and a notification says "Goa trip is ready."

**After,** the same line says "Goa trip is ready." with Open and Undo. The new folder is chosen, if you are still looking at the same place. Undo moves the new folder to the Bin with whatever was put in it since. Undo after Compress moves the new zip to the Bin. The Undo in a message takes back its own job, even if something else was done after it, and never a folder that another job made under the same name. Undo, and Ctrl+Z too, takes only the zip or folder that was made: if that went away and something else has its name now, it says "Report.zip isn't the zip that was made, so it was left as it is." Closing Files ends Undo, as it does today. Taking a drive out ends it for what was done on that drive.

## Zips that want to do harm

Each row has a test that uses a zip made for it.

| What is in the zip | What Plutos does |
|---|---|
| A path that climbs out with `..` | Nothing is extracted. "This zip tries to put files outside its own folder, so Plutos won't extract it." |
| A path from the root (`/etc/…`, `C:\…`) or with `\` between folders | It becomes an ordinary path inside the new folder |
| Links, devices and other special files | They are left out, and the message says so: "2 links were left out." |
| A small zip that grows huge | The panel shows the real size. If it doesn't fit, it can't start, and the line at the bottom says why. If it is over 1 GB and over 100 times the zip's own size, that line asks first: "This 2 MB zip holds 40 GB. Extract it anyway?", with "Don't extract" as the blue button |
| Sizes made up so that their sum comes out small | The sum is checked as it is added, and a sum too large to count doesn't fit either |
| A file that turns out longer than the zip said | It stops, and what it wrote is removed |
| A small zip whose files all share the same bytes, or a file that gives nothing out, to keep the computer busy for hours | The first is damaged: "This zip is damaged, so nothing was extracted." Cancel stops the second as quickly as any other |
| More than 100,000 files and folders together, counting the folders that only appear in paths, or a list over 64 MB | "This zip has too many files for Plutos to open." It is refused before the list is kept in memory |
| Folders more than 64 deep | Refused the same way: "The folders in this zip go too deep for Plutos to open." |
| The same name twice, also when only big and small letters differ on a stick | The second gets a number |
| A name the disk can't hold (too long, or with control characters) | It is shortened or cleaned |
| A program | It stays runnable, but loses any right to run as someone else |
| The notes a Mac adds (`__MACOSX`, `.DS_Store`) | They are left out. They mean nothing here, and would put a folder in a folder |
| A password | "This zip has a password. Plutos can't open those yet." |
| Damage, or a file that only says it is a zip | "This zip is damaged, so nothing was extracted." Plutos looks for the list only where it belongs, in the last 64 KB, so a 50 GB file with the wrong name costs nothing |

Only the list is read when a zip is selected or opened. Nothing inside is unpacked until the person double-clicks it, presses Enter or presses a button. A zip that is only selected is looked at after a short pause, and moving on stops the look.

**Other programs in the same folder.** A program that may write to Downloads could put a link in the place of the new folder, or of one in it, while the files come out, and they would land wherever it leads. So Files opens the folder they go to once, and writes everything from there and through no link. If that folder gets another name meanwhile, or goes to the Bin, nothing is extracted, and what was half-made is removed from where the folder is now.

**Enough room.** The files have to fit on the disk they go to. On the computer's own disk, anything over 100 MB also has to leave 1 GB free, since a full disk stops the desktop. The room is checked again while writing, as other programs use it too.

## Rules for both directions

- Work is written to a `.pikko-part` folder or file beside the result and renamed when whole, never over something that is there. Cancel or a full disk removes it.
- A crash, a power cut or a pulled stick can leave one behind. Files keeps a short list of its running jobs on the computer, and removes what they left the next time it starts with that disk present. It removes only what is on that list.
- Dates are kept. Names are written as UTF-8.
- **Compress** leaves out links and says so, and includes hidden files. It reads from a folder it holds open and through no link, also when another program puts one there meanwhile: nothing private from elsewhere gets into a zip that is sent to someone. If one file can't be read, or changes while it is read, it stops, says which one, and leaves no zip: a zip with something silently missing is worse than none. Nobody may read the zip who may not read all that is in it. One zip is of at most 1,800 chosen things (a folder is one), as many as one message from the page holds, and the page says so before it asks.
- Zips over 4 GB work in both directions. Windows packs very large files in a variant called Deflate64; reading it takes one more small library (MIT licence).
- A job uses under 50 MB of memory whatever the zip's size, because data is streamed.

## How it is built

| Part | What it does |
|---|---|
| `desktop/apps-core/src/zips.rs` | Look, extract and compress, with the limits above. It is given an open zip, a folder, a way to report progress, a way to stop, the free space, and ways to write that follow no link and never replace anything (Files has them; Rust's own library doesn't). So every rule is tested without a window |
| Its reader and its writer | Our own, about 300 lines each, for the zip's list and what stands before each file, so the limits hold while it reads and the memory it needs is known. Packing and unpacking use the same compression library as today |
| `desktop/app-host/src/apps/files/zip.rs` | Runs one job at a time on a worker thread, keeps the app alive until it ends, sends progress to the page at most five times a second, keeps the list of running jobs, and adds the undo step |
| `desktop/app-bridge` | Calls to look, extract, extract to, compress, cancel, undo one job, and list running jobs, and one progress event. The page still only holds tokens, never paths |
| `desktop/ui/src/apps/files` | What the side panel shows for a zip, its buttons, and the progress line. A page that comes back after Files was hidden asks which jobs are running |
| `desktop/apps/data` | Files becomes the program that opens `.zip`, and only that |

## Approaches considered

What a double-click does:

| | What | Trade-off |
|---|---|---|
| **A, picked by the founder** | Extract at once, as a Mac does. One click shows what is inside in the side panel | The fewest steps and nothing new on the screen. A huge or hostile zip starts before anyone has looked, so the limits above have to hold by themselves |
| B | Open the zip like a folder, as Windows does | People change a file in there and lose the change. Nearly every action in Files would have to be switched off inside a zip |
| C | The first version: a sheet with the list and the buttons | Everyone looks first, but it is one more thing on the screen every single time |

How it is unpacked:

| | What | Trade-off |
|---|---|---|
| **A, recommended** | Our own small reader for the list, and the decompression library already in Plutos, on a worker thread in Files | The safety rules are our own code, so they need the tests above |
| B | All of it with the `zip` library | Less code. But its limits come too late, and a repeated name is lost without a word |
| C | The `unzip` and `zip` programs | Two more packages, and their rules and messages instead of ours |
| D | A separate locked-down program | The strongest wall, for code that is already memory-safe. Worth it later if more formats come |

## Two pull requests

1. **Look and extract:** the reader, the side panel, the progress line, Cancel and Undo.
2. **Compress.**

Each is merged on its own once CI is green.

## Testing

- **Every row of the table above,** plus a check with thousands of random names and lists: the folder beside the destination is the same before and after.
- **Cancel, a full disk and a pulled stick** in the middle of both directions. After a crash, the next start removes what the job left and nothing else, also when a person's own file has a name ending in `.pikko-part`.
- **There and back:** a folder is compressed, extracted and compared, with hidden files, empty folders, names in Tamil and emoji, and a file over 4 GB.
- **Zips made elsewhere:** by Windows, a Mac and `zip` on Linux.
- **Undo:** two jobs, then the first one's own Undo.
- **Page tests** with the keyboard alone and the accessibility checks, and `t_files_zip.sh` in the real app: look, extract, undo, compress, and close the window halfway.
- **Nobody else extracts:** a zip opened by Firefox or by the assistant is shown, and nothing is written until a person says so.

## Calls worth a second look

1. A double-click extracts at once. Only a zip from another program is shown first.
2. The files always arrive in a folder, even a single one.
3. A zip with a `..` path is refused as a whole, rather than extracted without that file.

## Left to the builder

Exact sizes and spacing, the names of calls, which files are stored without squeezing them again, and small wording within the lines above.
