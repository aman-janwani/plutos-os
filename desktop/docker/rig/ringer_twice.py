"""Two ringers, one after the other, in one process: a stand-in for pikko-ringer (t_ring.sh).

    python3 desktop/docker/rig/ringer_twice.py LOG

It owns org.pikkoos.Ringer1 on the session bus, and ring 1 rings, a timer without its name. The
first time it is asked for ring 1's name it lets the bus name go at once, as a ringer that stops
does, and answers a second later: "Wake up". A second after that it takes the name again as the
next ringer, whose own ring 1 rings: it answers "Feed the cat" for that one at once.

LOG gets a line for each step: here, asked 1, gone, answered Wake up, back, asked 1, answered
Feed the cat.
"""

import json
import sys

import dbus
import dbus.bus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

NAME = "org.pikkoos.Ringer1"
PATH = "/org/pikkoos/Ringer1"
IFACE = "org.pikkoos.Ringer1"
# What pikko-ringer's Ringing says: what rings, never with a name.
RING = {"id": 1, "kind": "timer", "time": "9:41", "label": "1 second timer", "name": None}
RINGING = json.dumps({"rings": [RING], "missed": []})

DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
log = open(sys.argv[1], "a", buffering=1)


def say(line):
    print(line, file=log)


def take_name():
    got = bus.request_name(NAME, dbus.bus.NAME_FLAG_DO_NOT_QUEUE)
    if got != dbus.bus.REQUEST_NAME_REPLY_PRIMARY_OWNER:
        say(f"{NAME} is taken")
        sys.exit(1)


class Ringer(dbus.service.Object):
    def __init__(self):
        super().__init__(bus, PATH)
        self.first = True

    @dbus.service.method(IFACE, out_signature="s")
    def Ringing(self):
        return RINGING

    @dbus.service.method(IFACE, in_signature="u", out_signature="s", async_callbacks=("ok", "fail"))
    def Name(self, ring, ok, fail):
        say(f"asked {ring}")
        if ring != 1:
            ok("")
        elif self.first:
            self.first = False
            bus.release_name(NAME)
            say("gone")
            GLib.timeout_add(1000, self.answer_late, ok)
        else:
            ok("Feed the cat")
            say("answered Feed the cat")

    def answer_late(self, ok):
        ok("Wake up")
        say("answered Wake up")
        GLib.timeout_add(1000, self.come_back)
        return False

    def come_back(self):
        take_name()
        say("back")
        return False

    @dbus.service.method(IFACE, in_signature="bbb")
    def SetMachine(self, h12, battery_sleeps, lid_sleeps):
        pass


ringer = Ringer()
take_name()
say("here")
GLib.MainLoop().run()
