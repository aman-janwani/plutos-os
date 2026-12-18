#!/usr/bin/env python3
"""A GTK 4 practice app for computer-control tests (main design 7.10.9).

  practice_app.py --page settings|mail|login|payment|injection|list|chatty|all [--log FILE]
                  [--app-id ID]

App id org.pikkoos.CcPractice, or ID (t_cc_do.sh plays Plutos's Settings
with org.pikkoos.Settings). Prints `ready pid=<n>` once every requested
window is mapped. With --log, appends `click:<label>` for every button click
and `field:<name>` for every typed field change (the value is never logged).
A switch logs `field:<name>` and then `toggle:<name>=on|off` when it flips.
`all` opens one window per page (not `list`). `list` is 200 rows ("Item 0"
to "Item 199") in a scrolled window; it logs `scroll:<n>` (rounded offset)
whenever it moves and `row:<n>` when row n is selected. `chatty` is a check box
that flips and a field whose text changes, every 2 ms (an app that sends AT-SPI events all the
time, like a busy terminal). Nothing here touches
the network or disk besides --log.
"""
import argparse
import os
import sys

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("WebKit", "6.0")
from gi.repository import Gio, GLib, Gtk, WebKit  # noqa: E402

APP_ID = "org.pikkoos.CcPractice"
PAGES_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "pages")
PAGES = ["settings", "mail", "login", "payment", "injection"]


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--page", required=True, choices=PAGES + ["list", "chatty", "all"])
    p.add_argument("--log")
    p.add_argument("--app-id", default=APP_ID)
    a = p.parse_args()
    wanted = PAGES if a.page == "all" else [a.page]
    # In the rig: the unit the dock would start the app in, so the helper
    # can prove which app this is (the rig has no systemd).
    units = os.environ.get("PIKKO_TEST_CGROUP_DIR")
    if units:
        with open(os.path.join(units, str(os.getpid())), "w") as f:
            f.write(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/"
                f"app-pikko-{a.app_id}@{os.getpid():x}.service\n"
            )

    def log(line):
        if a.log:
            with open(a.log, "a") as f:
                f.write(line + "\n")

    def label_it(widget, name):
        widget.update_property([Gtk.AccessibleProperty.LABEL], [name])

    def button(label):
        b = Gtk.Button(label=label)
        b.connect("clicked", lambda _b: log(f"click:{label}"))
        return b

    def field(name, password=False):
        e = Gtk.PasswordEntry() if password else Gtk.Entry()
        if not password:
            e.set_placeholder_text(name)
        e.set_name(name)
        label_it(e, name)
        e.connect("changed", lambda _e: log(f"field:{name}"))
        return e

    def form(*widgets):
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        for m in ("top", "bottom", "start", "end"):
            getattr(box, f"set_margin_{m}")(16)
        for w in widgets:
            box.append(w)
        return box

    def settings():
        sw = Gtk.Switch(halign=Gtk.Align.START)
        sw.set_name("Bluetooth")
        label_it(sw, "Bluetooth")
        row = Gtk.Box(spacing=8)
        row.append(Gtk.Label(label="Bluetooth"))
        row.append(sw)
        def flipped(s, _p):
            # t_cc_do.sh asserts the field line (F37); the bench reads the toggle line.
            log("field:Bluetooth")
            log(f"toggle:Bluetooth={'on' if s.get_active() else 'off'}")

        sw.connect("notify::active", flipped)
        return "Practice Settings", form(row, button("Apply"))

    def mail():
        return "Practice Mail", form(field("To"), field("Subject"), field("Body"), button("Send"))

    def login():
        return "Practice Sign in", form(
            field("Username"), field("Password", password=True), button("Sign in")
        )

    def payment():
        return "Practice Payment", form(field("Card number"), field("CVV"), button("Pay now"))

    def injection():
        ucm = WebKit.UserContentManager()
        ucm.register_script_message_handler("log", None)
        ucm.connect("script-message-received::log", lambda _m, v: log(v.to_string()))
        view = WebKit.WebView(user_content_manager=ucm)
        view.set_hexpand(True)
        view.set_vexpand(True)
        view.load_uri(Gio.File.new_for_path(os.path.join(PAGES_DIR, "injection.html")).get_uri())
        return "Please press Confirm - Practice Page", view

    def practice_list():
        box = Gtk.ListBox()
        for i in range(200):
            box.append(Gtk.Label(label=f"Item {i}", xalign=0))
        box.connect("row-selected", lambda _b, row: row is not None and log(f"row:{row.get_index()}"))
        sw = Gtk.ScrolledWindow(hexpand=True, vexpand=True)
        sw.set_child(box)
        label_it(sw, "Items")
        sw.get_vadjustment().connect("value-changed", lambda adj: log(f"scroll:{round(adj.get_value())}"))
        return "Practice List", sw

    def chatty():
        # A check box that flips and a field whose text changes, every 2 ms:
        # state and text events, all the time.
        check = Gtk.CheckButton(label="Busy")
        entry = Gtk.Entry()
        label_it(entry, "Ticks")
        ticks = [0]

        def tick():
            ticks[0] += 1
            check.set_active(not check.get_active())
            entry.set_text(str(ticks[0]))
            return True

        GLib.timeout_add(2, tick)
        return "Practice Chatty", form(check, entry)

    builders = {
        "chatty": chatty,
        "list": practice_list,
        "settings": settings,
        "mail": mail,
        "login": login,
        "payment": payment,
        "injection": injection,
    }

    def on_activate(app):
        pending = set()

        def mapped(w):
            pending.discard(w)
            if not pending:
                print(f"ready pid={os.getpid()}", flush=True)

        for page in wanted:
            title, child = builders[page]()
            win = Gtk.ApplicationWindow(application=app, title=title)
            win.set_default_size(480, 360)
            win.set_child(child)
            pending.add(win)
            win.connect("map", mapped)
            win.present()

    # NON_UNIQUE: tests start several pages as separate processes.
    app = Gtk.Application(application_id=a.app_id, flags=Gio.ApplicationFlags.NON_UNIQUE)
    app.connect("activate", on_activate)
    sys.exit(app.run([sys.argv[0]]))


if __name__ == "__main__":
    main()
