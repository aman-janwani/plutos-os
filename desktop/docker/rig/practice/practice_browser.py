#!/usr/bin/env python3
"""A pretend browser for the rig (PAP Task 44a): one GTK 4 window whose
accessibility tree this script serves itself on the AT-SPI bus, as a real
browser does, so the helper reads a page's address the way it reads
Firefox's (`Document.GetAttributes`, `DocURL`).

  practice_browser.py --url URL [--title TITLE] [--app-id ID] [--log FILE]

The window is titled "<TITLE> - Practice Browser". Its tree: a frame with an
address bar (an editable entry holding URL without "https://") and the page:
a `document web` named TITLE (or, with no TITLE, after its address, as
Firefox names an untitled page) whose address is URL, holding a "Compose"
button and an untitled frame of the same site, named after its address
(`<origin>/frame/7?token=SECRET`). Pressing it (`Action.DoAction`) appends `pressed:Compose` to FILE.
The page's own words never name its site: only its address does.

The app id is ID (default "firefox", a browser to the helper); its unit is
written to $PIKKO_TEST_CGROUP_DIR as the dock would start it. GTK's own
accessibility is off (GTK_A11Y=none), so this tree is the window's only one.
Prints `ready pid=<n>` once the window is mapped and the tree is on the bus.
Nothing here touches the network.
"""
import argparse
import os
import sys

os.environ["GTK_A11Y"] = "none"

import dbus  # noqa: E402
import dbus.mainloop.glib  # noqa: E402
import dbus.service  # noqa: E402
import gi  # noqa: E402

gi.require_version("Gtk", "4.0")
from gi.repository import Gio, GLib, Gtk  # noqa: E402

ACC = "org.a11y.atspi.Accessible"
COMP = "org.a11y.atspi.Component"
ACTION = "org.a11y.atspi.Action"
DOC = "org.a11y.atspi.Document"
TEXT = "org.a11y.atspi.Text"
APP = "org.a11y.atspi.Application"
PROPS = "org.freedesktop.DBus.Properties"
ROOT = "/org/a11y/atspi/accessible/root"
NULL = "/org/a11y/atspi/null"

# AtspiRole numbers, as libatspi names them.
ROLE = {"application": 75, "frame": 23, "entry": 79, "document web": 95, "button": 43}
# AtspiStateType bits.
STATE = {"editable": 7, "enabled": 8, "focusable": 11, "sensitive": 24, "showing": 25, "visible": 30}


def states(*names):
    words = [0, 0]
    for n in names:
        bit = STATE[n]
        words[bit // 32] |= 1 << (bit % 32)
    return dbus.Array([dbus.UInt32(w) for w in words], signature="u")


class Node(dbus.service.Object):
    """One accessible object: its role, name, states, place in the window
    (window coordinates), children, and the interfaces it has."""

    def __init__(self, bus, path, tree, role, name, st, extents, parent=None):
        super().__init__(bus, path)
        self.path, self.tree, self.role, self.name = path, tree, role, name
        self.st, self.extents, self.parent = st, extents, parent
        self.kids = []
        self.ifaces = [ACC, COMP]
        self.doc_url = None
        self.text = None
        self.actions = []
        self.on_action = None

    def ref(self, node=None):
        if node is None:
            return dbus.Struct((self.tree.name, dbus.ObjectPath(NULL)), signature="so")
        return dbus.Struct((self.tree.name, dbus.ObjectPath(node.path)), signature="so")

    # -- Accessible
    @dbus.service.method(ACC, in_signature="", out_signature="a(so)")
    def GetChildren(self):
        return dbus.Array([self.ref(k) for k in self.kids], signature="(so)")

    @dbus.service.method(ACC, in_signature="i", out_signature="(so)")
    def GetChildAtIndex(self, i):
        return self.ref(self.kids[i]) if 0 <= i < len(self.kids) else self.ref()

    @dbus.service.method(ACC, in_signature="", out_signature="i")
    def GetIndexInParent(self):
        return self.parent.kids.index(self) if self.parent else -1

    @dbus.service.method(ACC, in_signature="", out_signature="u")
    def GetRole(self):
        return dbus.UInt32(ROLE[self.role])

    @dbus.service.method(ACC, in_signature="", out_signature="s")
    def GetRoleName(self):
        return self.role

    @dbus.service.method(ACC, in_signature="", out_signature="au")
    def GetState(self):
        return states(*self.st)

    @dbus.service.method(ACC, in_signature="", out_signature="as")
    def GetInterfaces(self):
        return dbus.Array(self.ifaces, signature="s")

    @dbus.service.method(ACC, in_signature="", out_signature="a{ss}")
    def GetAttributes(self):
        return dbus.Dictionary({}, signature="ss")

    @dbus.service.method(ACC, in_signature="", out_signature="(so)")
    def GetApplication(self):
        return dbus.Struct((self.tree.name, dbus.ObjectPath(ROOT)), signature="so")

    @dbus.service.method(ACC, in_signature="", out_signature="a(ua(so))")
    def GetRelationSet(self):
        return dbus.Array([], signature="(ua(so))")

    # -- Component (window coordinates whatever is asked: Wayland has no others)
    @dbus.service.method(COMP, in_signature="u", out_signature="(iiii)")
    def GetExtents(self, _coords):
        x, y, w, h = self.extents()
        return dbus.Struct((x, y, w, h), signature="iiii")

    @dbus.service.method(COMP, in_signature="", out_signature="b")
    def GrabFocus(self):
        return False

    # -- Action
    @dbus.service.method(ACTION, in_signature="", out_signature="a(sss)")
    def GetActions(self):
        return dbus.Array([(a, "", "") for a in self.actions], signature="(sss)")

    @dbus.service.method(ACTION, in_signature="i", out_signature="b")
    def DoAction(self, i):
        if 0 <= i < len(self.actions) and self.on_action:
            self.on_action()
            return True
        return False

    # -- Text
    @dbus.service.method(TEXT, in_signature="ii", out_signature="s")
    def GetText(self, start, end):
        t = self.text or ""
        return t[start:end if end >= 0 else len(t)]

    # -- Properties
    @dbus.service.method(PROPS, in_signature="ss", out_signature="v")
    def Get(self, iface, prop):
        return self.GetAll(iface)[prop]

    @dbus.service.method(PROPS, in_signature="s", out_signature="a{sv}")
    def GetAll(self, iface):
        if iface == ACC:
            return {
                "Name": dbus.String(self.name),
                "Description": dbus.String(""),
                "Parent": self.ref(self.parent) if self.parent else dbus.Struct(
                    ("org.a11y.atspi.Registry", dbus.ObjectPath(ROOT)), signature="so"),
                "ChildCount": dbus.Int32(len(self.kids)),
                "Locale": dbus.String("en_US"),
                "AccessibleId": dbus.String(""),
            }
        if iface == APP:
            return {
                "ToolkitName": dbus.String("Practice Browser"),
                "Version": dbus.String("1.0"),
                "AtspiVersion": dbus.String("2.1"),
                "Id": dbus.Int32(0),
            }
        if iface == ACTION:
            return {"NActions": dbus.Int32(len(self.actions))}
        if iface == TEXT and self.text is not None:
            return {"CharacterCount": dbus.Int32(len(self.text)), "CaretOffset": dbus.Int32(0)}
        raise dbus.exceptions.DBusException(
            f"no properties on {iface}", name="org.freedesktop.DBus.Error.UnknownInterface")


class Page(Node):
    """The page: a document, whose `Document.GetAttributes` gives its
    address (dbus-python finds a method by its name and interface along the
    classes, so the two GetAttributes live on two classes)."""

    @dbus.service.method(DOC, in_signature="", out_signature="a{ss}")
    def GetAttributes(self):
        return dbus.Dictionary({"DocURL": self.doc_url or "", "MimeType": "text/html"}, signature="ss")

    @dbus.service.method(DOC, in_signature="s", out_signature="s")
    def GetAttributeValue(self, name):
        return {"DocURL": self.doc_url or "", "MimeType": "text/html"}.get(name, "")


class Tree:
    def __init__(self, bus, url, title, size, log):
        self.bus = bus
        self.name = bus.get_unique_name()
        whole = lambda: (0, 0) + size()  # noqa: E731
        self.root = Node(bus, ROOT, self, "application", "Practice Browser", [], lambda: (0, 0, 0, 0))
        self.root.ifaces = [ACC, APP]
        frame = Node(bus, "/frame", self, "frame", f"{title} - Practice Browser",
                     ["enabled", "sensitive", "showing", "visible"], whole, self.root)
        bar = Node(bus, "/frame/address", self, "entry", "Address",
                   ["enabled", "sensitive", "showing", "visible", "editable", "focusable"],
                   lambda: (10, 6, size()[0] - 20, 28), frame)
        bar.ifaces = [ACC, COMP, TEXT]
        bar.text = url.split("://", 1)[-1]
        # An untitled page is named after its address, as Firefox names one.
        page = Page(bus, "/frame/page", self, "document web", title or url,
                    ["enabled", "sensitive", "showing", "visible"],
                    lambda: (0, 40, size()[0], size()[1] - 40), frame)
        page.ifaces = [ACC, COMP, DOC]
        page.doc_url = url
        compose = Node(bus, "/frame/page/compose", self, "button", "Compose",
                       ["enabled", "sensitive", "showing", "visible", "focusable"],
                       lambda: (20, 60, 120, 32), page)
        compose.ifaces = [ACC, COMP, ACTION]
        compose.actions = ["click"]

        def pressed():
            if log:
                with open(log, "a") as f:
                    f.write("pressed:Compose\n")
        compose.on_action = pressed
        # A frame of the page's own site, untitled: named after its address.
        origin = "/".join(url.split("/", 3)[:3])
        inner_url = f"{origin}/frame/7?token=SECRET"
        inner = Page(bus, "/frame/page/inner", self, "document web", inner_url,
                     ["enabled", "sensitive", "showing", "visible"],
                     lambda: (20, 120, 200, 80), page)
        inner.ifaces = [ACC, COMP, DOC]
        inner.doc_url = inner_url
        # Something in it: an empty web area is web content nobody can read,
        # and hides its window whole (the walker's rule).
        statement = Node(bus, "/frame/page/inner/statement", self, "button", "Statement",
                         ["enabled", "sensitive", "showing", "visible"],
                         lambda: (30, 130, 100, 30), inner)
        inner.kids = [statement]
        self.root.kids = [frame]
        frame.kids = [bar, page]
        page.kids = [compose, inner]


def a11y_bus():
    session = dbus.SessionBus()
    address = session.get_object("org.a11y.Bus", "/org/a11y/bus").GetAddress(
        dbus_interface="org.a11y.Bus")
    return dbus.bus.BusConnection(str(address))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--url", required=True)
    p.add_argument("--title", default="Inbox - Mail")
    p.add_argument("--app-id", default="firefox")
    p.add_argument("--log")
    a = p.parse_args()
    units = os.environ.get("PIKKO_TEST_CGROUP_DIR")
    if units:
        with open(os.path.join(units, str(os.getpid())), "w") as f:
            f.write(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/"
                f"app-pikko-{a.app_id}@{os.getpid():x}.service\n"
            )
    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    # The window's Wayland app id: GTK gives the program's name when the
    # application has no id (a browser's id has no dots, which GApplication
    # wouldn't take).
    GLib.set_prgname(a.app_id)
    held = {}

    def on_activate(app):
        win = Gtk.ApplicationWindow(application=app, title=f"{a.title} - Practice Browser")
        win.set_default_size(480, 360)
        win.set_child(Gtk.Label(label=""))
        size = lambda: (max(win.get_width(), 1), max(win.get_height(), 1))  # noqa: E731

        def mapped(_w):
            bus = a11y_bus()
            tree = Tree(bus, a.url, a.title, size, a.log)
            registry = bus.get_object("org.a11y.atspi.Registry", ROOT)
            registry.Embed(dbus.Struct((tree.name, dbus.ObjectPath(ROOT)), signature="so"),
                           dbus_interface="org.a11y.atspi.Socket")
            held["tree"] = tree
            print(f"ready pid={os.getpid()}", flush=True)

        win.connect("map", mapped)
        win.present()

    app = Gtk.Application(application_id=None, flags=Gio.ApplicationFlags.NON_UNIQUE)
    app.connect("activate", on_activate)
    sys.exit(app.run([sys.argv[0]]))


if __name__ == "__main__":
    main()
