#!/usr/bin/env python3
"""An opaque layer-shell surface that covers one whole output, for rig tests.

  LD_PRELOAD=<libgtk4-layer-shell.so> ccshade.py --output NAME [--layer overlay|top]

Prints `ready pid=<n>` once the surface is mapped. The colour is opaque, so
the compositor's scene counts what is under it as hidden.
"""
import argparse
import os
import sys

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("Gtk4LayerShell", "1.0")
from gi.repository import Gdk, Gtk  # noqa: E402
from gi.repository import Gtk4LayerShell as LayerShell  # noqa: E402


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--output", required=True)
    p.add_argument("--layer", choices=["overlay", "top"], default="overlay")
    a = p.parse_args()

    def on_activate(app):
        monitors = Gdk.Display.get_default().get_monitors()
        monitor = None
        for i in range(monitors.get_n_items()):
            m = monitors.get_item(i)
            if m.get_connector() == a.output:
                monitor = m
        if monitor is None:
            print(f"ccshade: no output {a.output}", file=sys.stderr, flush=True)
            app.quit()
            return
        win = Gtk.Window(application=app)
        LayerShell.init_for_window(win)
        LayerShell.set_namespace(win, "ccshade")
        LayerShell.set_layer(
            win, LayerShell.Layer.OVERLAY if a.layer == "overlay" else LayerShell.Layer.TOP
        )
        LayerShell.set_monitor(win, monitor)
        for edge in (LayerShell.Edge.LEFT, LayerShell.Edge.RIGHT, LayerShell.Edge.TOP, LayerShell.Edge.BOTTOM):
            LayerShell.set_anchor(win, edge, True)
        LayerShell.set_exclusive_zone(win, -1)
        css = Gtk.CssProvider()
        css.load_from_string("window.ccshade { background: #202020; }")
        Gtk.StyleContext.add_provider_for_display(
            Gdk.Display.get_default(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )
        win.add_css_class("ccshade")
        win.connect("map", lambda _w: print(f"ready pid={os.getpid()}", flush=True))
        win.present()

    app = Gtk.Application(application_id="org.pikkoos.CcShade")
    app.connect("activate", on_activate)
    # Its output going is the point of the test: the app may then end.
    app.run([])


if __name__ == "__main__":
    main()
