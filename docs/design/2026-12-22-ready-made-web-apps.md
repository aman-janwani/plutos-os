# Ready-made web apps

Date: 2026-12-22. Status: started on Arun's yes (22 Dec).

Well-known websites that are in Apps from the first start, each as an app of
its own: its own window, icon, place in the dock and sign-in. They run in
Plutos Browser's engine (`pikko-browser --web-app <id>`).

## The first set

GitHub, Gmail, Google Calendar, Google Drive, Wikipedia and YouTube. The list
is `desktop/apps/webapps/src/ready.rs`; nothing is fetched.

| Left out | Why |
| --- | --- |
| Google Meet, Teams, Zoom | WebKitGTK can't do their video calls yet |
| Netflix, Spotify | They need copy protection (DRM), which WebKitGTK doesn't have |

A site on the browser's own known-sites list can't be added here; a test
checks it.

## Rules

- **Say whose it is.** The window, the App store and the Apps panel name who
  runs the website and that Plutos didn't make it and isn't a partner. The
  entries are "From the web", never "Built in".
- **The name, never the logo.** GitHub and Google both ask others not to use
  their logos as an app's icon without permission. We draw our own, with
  nothing of the site's mark in them.
- **No disguise.** The browser tells every site what it is. If Google turns
  its sign-in away, the window says so and offers Firefox. We don't pretend to
  be another browser.
- **One app, one sign-in.** Each app has its own folder of cookies
  (`~/.local/share/pikko/webapps/<id>`), so signing in to Gmail doesn't sign in
  to YouTube.
- **Links out go out.** A link to another site opens in the person's own web
  browser.
- **The person decides.** Any of them can be removed in Apps or in the App
  store's Websites, and added back there. Removing one keeps its sign-in.
- **The assistant** treats each one as a browser: every page needs its own yes.

## Not yet

- Notifications arrive only while the app is open (WebKitGTK has no web push).
- Nothing works offline beyond what the site itself keeps.
- Websites people add themselves still open in Firefox.

## Adding one

1. Add it to `READY`, by name, with every host it needs to sign in.
2. Add its desktop entry in `desktop/apps/data` and its icon in
   `desktop/ui/src/lib/appicons` (then `node scripts/gen-appicons.mjs`), and
   both to `desktop/app-host/Cargo.toml`.
3. Add it to Internet in `desktop/ui/src/surfaces/appsgrid/side.tsx`.
4. `cargo test -p pikko-webapps` says what is missing.
5. Open it on a real laptop, sign in, close it and open it again.
