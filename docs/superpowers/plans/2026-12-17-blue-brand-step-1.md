# Clean Blue Look, Step 1: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn the Plutos desktop from rust to the clean blue look, with the simpler logo and the clean home screen, in one merge.

**Architecture:** Colours are named by role in `desktop/ui/src/lib/tokens.css`, and every stylesheet uses them. Parts that can't read CSS (GTK, GRUB, Plymouth, Calamares, the browser theme) repeat the values. A repository check lists every old colour still in use and reaches zero before merge.

**Tech Stack:** Preact and CSS, Playwright, Rust with GTK CSS strings, Node 24 scripts, `rsvg-convert`.

**Spec:** [2026-12-17-blue-brand-design.md](../specs/2026-12-17-blue-brand-design.md), with its six drawings

## Global Constraints

- **Values** are the spec's Colours table, exactly. No others, except hover, tint and tile shades made from them.
- **Documents don't change.** Leave alone `desktop/ui/src/apps/slides/types.ts` (`PALETTE`), `desktop/ui/src/apps/sheets/Charts.tsx` (`PALETTE`) and everything in `desktop/apps/office`.
- **`mobile/` is not touched** (pull request #86 removes it). Settings' ten accents stay.
- **Nothing people can do goes missing**, and no accessible name changes unless a task says so.
- Contrast is at least 4.5:1, or 7:1 under `[data-hc]`. Only `--fs-*`, `--dur-*` and `--ease-*` tokens are used, as `npm run lint` requires.
- **No attribution** lines in commits or files. Never `--no-verify`.
- **No full builds on this Mac** (about 21 GB free). Tests run through `tools/remote-test.sh`, whose logs are public.
- **Nothing is released**, sent to Mozilla or put on the website without the founder's yes.

Short forms: `UI <spec>` = `tools/remote-test.sh --label blue -- "chmod -R a+rwX desktop/ui && desktop/docker/ui-run.sh npm ci && desktop/docker/ui-run.sh npm run lint && desktop/docker/ui-run.sh npm run typecheck && desktop/docker/ui-run.sh npx playwright test <spec>"`. "Commit" = the files listed, with a plain message.

## Review Focus

1. Large text (scale 2) and a 60-character job name on the home screen: the text wraps, and nothing is cut off or overlaps. (Task 4)
2. An answered or expired question must not look as if it still waits: no coral dot, no blue button. (Task 4)
3. High contrast on the home panels: quiet text must reach 7:1, not only the dark surfaces. (Task 2)
4. Arabic and Hebrew: dots, the hairline and the send button mirror. (Task 4)
5. A deck and a chart saved by 0.4.1 look the same after the update. (Task 3)
6. The greeting on a person's own photo, very light or very busy: the text can still be read. (Task 4)

## Files

| File | Job |
|---|---|
| `tools/old-colours.mjs`, `tools/old-colours.allow` (new) | Find old colours; the exceptions, each with a reason |
| `desktop/ui/src/lib/tokens.css`, `hc.css` | The roles and their values |
| `desktop/ui/src/lib/components/Logo.tsx`, `logo.css`, `brand/` | The mark |
| `desktop/ui/src/surfaces/home/*` | The floating home |
| Other stylesheets in `desktop/ui/src` | Use roles, with no fixed brand colours |
| `desktop/shell`, `greeter`, `lock`, `terminal`, `apps/store`, `browser`, `session/data`, `os/` | The same values, by hand |

---

### Task 1: The check for old colours

**Files:** Create `tools/old-colours.mjs`, `tools/old-colours.allow`, `tools/old-colours.test.mjs`.

**Interfaces:** Produces `findOld(text: string): {line: number, colour: string}[]` and `node tools/old-colours.mjs [--list]`. It exits 1 if a tracked text file outside `docs/`, `mobile/` and the allow list has an old colour. `--list` prints counts per file and exits 0. A line in the allow file is `path: reason`.

- [ ] **Step 1: Failing tests** (`node --test tools/old-colours.test.mjs`)

```js
assert.deepEqual(findOld("a\ncolor: #8e3b22;"), [{ line: 2, colour: "#8E3B22" }]);
assert.equal(findOld("rgba(201,142,98,.2) rgb(140 203 234)").length, 2);
assert.equal(findOld("#1F4FC4 rgba(1, 142, 98, 1)").length, 0);
```

- [ ] **Step 2:** Run. Expected: fails, module not found.
- [ ] **Step 3:** Implement. Old colours: `8E3B22 C98E62 6B2A17 F4E6D2 8CCBEA 2E2B33 16141A FBF5EC E9DECF 245A73 A8532E D3A27B 3A3640 6E6775 A8A2AF`, as hex in any case and as `rgb()`/`rgba()` with commas or spaces. Files come from `git ls-files`. Allow `slides/types.ts`, `Charts.tsx`, `desktop/apps/office/`, and the check's own files.
- [ ] **Step 4:** Run the tests: pass. Run `--list` and keep the output for Task 8.
- [ ] **Step 5:** Commit. CI starts running it in Task 8, when the list is empty.

### Task 2: Colour roles

**Files:** Modify `desktop/ui/src/lib/tokens.css`, `hc.css`, and every stylesheet and component that uses an old token (about 600 uses). Create `desktop/ui/tests/colours.spec.ts`.

**Interfaces:** Produces these tokens. The old names (`rust*`, `coral`, `sky`, `peach`, `mist`, `haze`, `moon`, `heart-ice`, `boot-black`, `grey`) are gone.

```css
--page:#FFFFFF; --ink:#12151C; --quiet:#666D7C; --soft-fill:#F5F6F8; --hairline:#E8EAEF;
--brand:#1F4FC4; --brand-on-dark:#8FB0FF;
--ground:#0E1116; --surface-dark:#181C24; --hairline-dark:#262C37;
--on-dark:#F2F4F8; --quiet-on-dark:#9AA3B2;
--working:#178A6C; --working-on-dark:#7BDCC0;
--needs-you:#E5484D; --needs-you-on-dark:#FF8E88;
```

- [ ] **Step 1: Failing test** `colours.spec.ts`: "every text pair is readable". Read the tokens from the file and assert at least 4.5 for `ink`, `quiet` and `brand` on `page`; `quiet` on `soft-fill`; white on `brand`; `ink` on `brand-on-dark`; and `on-dark`, `quiet-on-dark`, `brand-on-dark`, `working-on-dark` and `needs-you-on-dark` on both `ground` and `surface-dark`. Assert at least 3 for `working` and `needs-you` on `page`. A second test asserts no stylesheet uses a removed name.
- [ ] **Step 2:** `UI tests/colours.spec.ts`. Expected: fails.
- [ ] **Step 3:** Implement. Sort each use by what it does, not by its old name:

| Old | Becomes |
|---|---|
| `coral`, `rust-light` | `brand-on-dark` for a button, selection or highlight; `needs-you-on-dark` for "cloud" or waiting |
| `sky`, `haze` | `working-on-dark` for the assistant, "this device" or progress; `brand-on-dark` for focus, selection or links |
| `rust` | `brand`, or `needs-you` for waiting |
| `mist`, `peach`, `heart-ice` | `on-dark`, or `soft-fill` as a light fill |
| `ink`, `boot-black` | `ground` as a background; `ink` as text |
| `moon` | `surface-dark` as a background; `ink` as text |
| `grey` | `quiet-on-dark`, or `quiet` on light |

  `--focus-ring` is `2px solid var(--brand-on-dark)`; light pages set `var(--brand)`. In `hc.css`, remove the `--coral` lift and set `--quiet: #4A5060`. `--font-heading` and `--font-clock` become Inter. `rgba()` tints of old colours become `color-mix(in srgb, var(--role) N%, transparent)`. Rewrite the comment at the top of `tokens.css` to describe the roles.
- [ ] **Step 4:** `UI "tests/colours.spec.ts tests/a11y.spec.ts tests/type.spec.ts"`. Update `type.spec.ts` where it expects Unbounded headings. Expected: pass, with high contrast at 7:1 on the home too.
- [ ] **Step 5:** Commit.

### Task 3: Documents stay the same

**Files:** Create `desktop/ui/tests/documents-colours.spec.ts`. Modify `apps/office/model.ts` (`KIND_COLOUR`), `apps/docs/docs.css`, `tests/office.spec.ts:130-132`.

- [ ] **Step 1: Tests** that pin today's document colours. For the "Pikko" theme, the slide's computed background is `rgb(255, 255, 255)` and `--accent` is `#8e3b22`. For "Dark", they are `rgb(22, 20, 26)` and `#8ccbea`. The first three pie slices are `#8ccbea`, `#c98e62` and `#debea5`. These pass at once; they guard the other tasks.
- [ ] **Step 2:** The file kinds in Office's list are part of the app, not a document: doc `#8FB0FF`, sheet `#9AA3B2`, slides `#FF8E88`. Change the assertions first and see them fail, then change `model.ts`. `docs.css:220` becomes `var(--brand)` if it styles the app, and goes on the allow list if it styles the page.
- [ ] **Step 3:** `UI "tests/documents-colours.spec.ts tests/office.spec.ts"`. Expected: pass. Commit.

### Task 4: The floating home

**Files:** Modify `desktop/ui/src/surfaces/home/{index.tsx,home.css,review.tsx,model.ts}`, `desktop/ui/src/lib/components/Button.tsx` (only if it lacks a quiet style). Test `home.spec.ts`, `review.spec.ts`, `rtl.spec.ts`.

**Find out first:** the wallpaper is its own background-layer window (`desktop/shell/src/native/wallpaper.rs`) and the home page is an opaque web page above it. Web pages already get a see-through background (`desktop/web-host/src/view.rs:330`). Check that this covers the home page, and that its window lets the wallpaper show. If so, the page draws no wallpaper. If it can't, stop and tell the founder before choosing another way. The shell must also tell the page which wallpaper is showing, so this task adds the host and bridge files that carry it.

**Interfaces:** Produces `statusLine(running: number, waiting: number): string` in `model.ts`.

- [ ] **Step 1: Failing tests**

```ts
expect(statusLine(0, 0)).toBe("Nothing is running.");
expect(statusLine(1, 0)).toBe("One job is running.");
expect(statusLine(1, 1)).toBe("Two jobs are running. One needs your OK.");
expect(statusLine(0, 1)).toBe("One job needs your OK.");
expect(statusLine(3, 2)).toBe("Five jobs are running. Two need your OK.");
```

  A waiting job counts as running, as the side panel counts it today. Words up to ten, then digits. In `home.spec.ts`:
  - the line under the greeting is the status line. The date and "Your brief, made at…" move into the brief, and the two assertions on them move with it
  - the side panel keeps its label "Working for you", and the new job button is named "New job"
  - "Open a file or app", "Clear conversation", the assistant's name, the microphone, the plus button, "Terminal" and "Show in Files" are still there and still work
  - a question shows "Needs your OK, on this device" (or "in the cloud") and one filled button
  - after "Not now" and after expiring, the card has no `.dot` and no buttons
  - at text scale 2 with a 60-character job name, `scrollWidth <= clientWidth` for the side panel and the page
  - with `dir="rtl"`, the side panel is on the right, 16 px from that edge
  - the side panel lists Files, Office, Notes, Photos, Music, Browser, Calculator, Settings and "All apps", each opens its app, and "All apps" opens the apps grid
  - the greeting is `#12151C` on Dawn and `#FFFFFF` on Sunrise, Monsoon and Night
  - on a person's own photo there is a shade behind the greeting. With a white photo and a black photo, the text has at least 4.5:1
  - with Reduce motion on, the wallpaper does not move
- [ ] **Step 2:** `UI "tests/home.spec.ts tests/review.spec.ts tests/rtl.spec.ts"`. Expected: fails.
- [ ] **Step 3:** Implement to `home.png`: the page is see-through; side panel 248 px wide, 16 px from the edges, 24 px padding; conversation 640 px wide, 400 px from the left on a 1,440 px screen, so the tree stays clear; each panel white with an 18 px radius and the shadow `0 24px 60px rgba(9, 20, 55, 0.32)`; greeting at `--fs-large-title`, weight 600, on the wallpaper; hairlines between items inside a panel; the drift is 18 px over 36 s in the wallpaper window, and stops with Reduce motion, on battery saver and while a window covers it; your message on `--soft-fill` with an 18 px radius; main button 44 px tall with a 10 px radius; message box 56 px tall and fully round. Keep every class the tests and PAP use, `data-pikko-protected`, `data-pap-*`, the live regions and the side-panel mode.
- [ ] **Step 4:** Rerun: pass. Remake the `home-*` pictures and compare each with the drawing. Commit.

### Task 5: The logo

**Files:** Modify `desktop/ui/src/lib/components/Logo.tsx`, `logo.css`, `brand/README.md`, all of `brand/*.svg`, `desktop/ui/src/apps/files/index.tsx`, `os/plymouth/render-frames.mjs`. Create `brand/render-png.sh`. Test `logo.spec.ts`.

**Interfaces:** `LogoMark` and `Logo` keep their props. `brand/render-png.sh` makes every `brand/png/*.png`, the GRUB and Calamares `logo.png`, and `docs/images/logo-on-*.png`, with `rsvg-convert` and the bundled Unbounded font.

Geometry, in a 100 by 100 box:

| Part | Value |
|---|---|
| Stem (`.st`) | `M26 10H38V88A10 10 0 0 1 18 88V18A8 8 0 0 1 26 10Z` |
| Bowl (`.bw`) | `M30 10H54A34 34 0 1 1 38 74H30Z` |
| Heart (`.ht`), cut out | today's `HEART` path, `translate(55 46.5) scale(1.5)`; `scale(1.8)` when `size <= 32` |
| Stroke, only with `thinking` and `play` | the stem and bowl as one line, 20 wide, round ends, drawn with `stroke-dashoffset`; at rest the filled shapes show |
| Full logo | the mark, then "lutos" in Unbounded 500: size 1.2 × the box, baseline at 78, starting at x 97, tracking −0.035em |

- [ ] **Step 1: Failing tests** in `logo.spec.ts`: there is never a `.mn`; with `thinking` the stroke writes itself in 2.2 s (`--dur-logo-write`), forever; the letters are `["l","u","t","o","s"]`; the full logo's accessible name is still "Plutos"; with reduced motion the finished logo shows, and the words beside it say that Plutos is working.
- [ ] **Step 2:** `UI tests/logo.spec.ts`. Expected: fails.
- [ ] **Step 3:** Implement. The build uses the same stroke and lasts 1.5 s. Make the same change in `render-frames.mjs`, with `#F2F4F8` in place of ice. Redraw the SVGs: blue on light, `#F2F4F8` on dark, ink, white, and a white mark on a blue app icon. `brand/README.md` gets the new colours, rules and name ("Clean"). Run `brand/render-png.sh`.
- [ ] **Step 4:** Rerun: pass. Look at the mark at 16, 24, 32 and 512 px. Commit.

### Task 6: Wallpapers, app icons and window frames

**Files:** Modify `desktop/session/data/wallpapers/*.svg`, `desktop/session/data/themes/Pikko/labwc/themerc`, `desktop/ui/src/lib/appicons/*.svg` (then run `scripts/gen-appicons.mjs`), `desktop/apps/store/src/icons.rs`, `desktop/apps/madeapp/data/pikko-made-app.svg`, `desktop/apps/webapps`. Test `t_theme.sh`, `t_wallpaper.sh`, `appicons.spec.ts`, `wallpaper.spec.ts`, `webapps.rs`.

- [ ] **Step 1:** Change the tests' expected colours (`t_theme.sh` ink is `#0E1116`; `webapps.rs:254` expects `#8fb0ff` and `#0e1116`). Run. Expected: fails.
- [ ] **Step 2:** The four wallpapers become Heart Hill: `dawn`, `sunrise` (the day), `monsoon` and `night` as `.jpg`, 3,840 by 2,160, sRGB, under 2.5 MB each. Names and order stay, so a person's choice survives. Everything that says `.svg` changes with them: `shell/src/native/wallpaper.rs` (decode outside the main thread, and use less than 60 MB for one screen), `shell/Cargo.toml`, `greeter/src/main.rs:129`, `firstrun.css`, the thumbnails (a 480 px copy, not the full picture), `package-test.sh`, `t_wallpaper.sh` and the page tests. The tree stays visible when a screen is wider or narrower: crop around 78% across and 45% down. `NOTICE` says how the pictures were made. **BLOCKED ON FOUNDER for release only:** Canva's current terms read in full.

- [ ] **Step 3:** App icons keep their shapes: rust fills become `#1F4FC4`, light rust `#8FB0FF`, ice `#F2F4F8`, haze `#7BDCC0`, dark `#181C24`.
- [ ] **Step 4:** Check that the menu bar's text is readable on all four wallpapers (`menubar-background.spec.ts`; Dawn is now very light). Run the tests: pass. Commit.

### Task 7: Parts drawn without web pages

**Files:** Modify `desktop/shell/src/bin/{pikko-safe,pikko-share-picker}.rs`, `desktop/shell/src/native/{icons,prompt,secret_prompt}.rs`, `desktop/{greeter,lock,lock-probe,rig-probe}/src/main.rs`, `desktop/terminal/src/scheme.rs`, `desktop/browser/theme/manifest.json`, `desktop/browser/extension/popup.css`, `os/grub/pikko/*`, `os/plymouth/pikko/*`, `os/calamares/branding/pikko/*`. Test `rig/selftest.sh`, `t_lock.sh`, `t_lockprobe.sh`, `t_noload.sh`, `t_power.sh`, `t_skeleton.sh`, `t_slots.sh`, `t_wiring.sh`, `os/plymouth/test/{run,shot}.sh`.

- [ ] **Step 1:** Move the tests to the new values first: ground `#0E1116`, main button `#8FB0FF`, text `#F2F4F8`. In `os/plymouth/test/run.sh`, `moon_is_haze` becomes `logo_has_no_moon`: fewer than 10 pixels near `#7BDCC0`.
- [ ] **Step 2:** Run them with `tools/remote-test.sh`. Expected: fails.
- [ ] **Step 3:** Change the values. In the prompts, an app's name is `#F2F4F8` in bold and a note is `#9AA3B2`; only a real warning uses coral. The terminal's dark scheme swaps its background, text and the two brand entries; the light scheme swaps only its ink. GRUB's chosen entry is `#181C24` with `#F2F4F8` text. Calamares's main button is `#1F4FC4` with white text; `gen-palette.py` makes the rest.
- [ ] **Step 4:** Run the tests: pass. Check boot and installer screenshots from `os/image/boot-screenshot.sh` and `install-screenshot.sh`. Commit.
- [ ] **Step 5:** The browser add-on is signed by Mozilla. Raise its version above whatever `privacy-languages` uses, and stop there. **BLOCKED ON FOUNDER:** sending it for signing.

### Task 8: Nothing brown left, and the whole test run

**Files:** Modify `tools/old-colours.allow`, `.github/workflows/ci.yml` (a step in `packaging-scripts`), `desktop/ui/tests/goldens/*`, `README.md`, `docs/images/{home,review,signin}.png`.

- [ ] **Step 1:** `node tools/old-colours.mjs`. Fix what it lists until it exits 0. Every allowed file has a reason.
- [ ] **Step 2:** Add it and its tests to CI.
- [ ] **Step 3:** Remake all 63 reference pictures on Linux with `npx playwright test --update-snapshots`. Look at each one beside the old one; a change other than colour, the logo or the heading font is a bug.
- [ ] **Step 4:** Merge `main` in. Office files also change on `pap-stage3` and `office-templates`: keep their content and our colours.
- [ ] **Step 5:** Run `tools/full-test.sh`. Expected: all pass.
- [ ] **Step 6:** Put before and after pictures of home, sign-in, lock, Files, Office, Settings, the installer and start-up on the founder's canvas. Commit, then open the pull request. Merge when CI is green.

### Task 9: Plutos for Mac follows the Clean drawings

**Files:** after pull request #85 merges, modify `docs/superpowers/specs/2026-12-17-plutos-for-mac-design.md`, its `screens.png`, and `docs/superpowers/plans/2026-12-17-plutos-for-mac.md`.

- [ ] **Step 1:** Redraw all eight Mac screens in the Clean look, since `mac.png` shows four. Keep every word the Mac design requires: where an answer comes from before anything is sent, the "See them" lists, Stop, Undo, and "Nothing is sent until you press Return".
- [ ] **Step 2:** In the Mac plan, Task 6 uses this plan's tokens and mark, and the menu bar icon uses the new `plutos-mark-ink.svg`. Leave every behaviour as it is.
- [ ] **Step 3:** Show the founder the eight screens, then merge. Whoever builds `macbar` starts from there.

### Task 10: The website, prepared and held

**Files:** in `plutos-operating-system.github.io`: `assets/site.css`, `assets/brand/*`, `assets/shots/*`, `index.html`.

- [ ] **Step 1:** On a branch, build the new landing page from the canvas (`Landing` and `LandingPhone`), with the new colours, logo and pictures. The founder approves the drawing first. The install steps and the roadmap from today's page move to their own pages, and old links still work. The four steps and the two screens work without a mouse, and stand still with Reduce motion on.
- [ ] **Step 2:** Check at 390 px and 1440 px wide, and that contrast is at least 4.5:1. Open a draft pull request.
- [ ] **Step 3: BLOCKED ON FOUNDER:** the visitor test in the spec, the trademark check, and the yes to publish with the release.

## Order

1, then 2. Tasks 3 to 7 can then run side by side, except that 5 goes before 6 and 7's logo pictures. Then 8. Tasks 9 and 10 follow 5 and can wait for their own moment.
