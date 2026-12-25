#!/usr/bin/env python3
"""A small GTK 3 form for the computer-use tests (#289): crates/computer/tests/x11.rs starts it on
a display of its own. Prints "ready", then one line per Save. `--hang` stops answering on Freeze;
`--title T` names the window."""
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gtk  # noqa: E402

title = sys.argv[sys.argv.index("--title") + 1] if "--title" in sys.argv else "Order form"
win = Gtk.Window(title=title)
win.set_default_size(420, 420)
win.connect("destroy", Gtk.main_quit)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, margin=12)
win.add(box)


def field(text, secret=False):
    label = Gtk.Label(label=text, xalign=0)
    entry = Gtk.Entry(visibility=not secret)
    label.set_mnemonic_widget(entry)
    box.pack_start(label, False, False, 0)
    box.pack_start(entry, False, False, 0)
    return entry


name = field("Name")
secret = field("Password", True)
secret.set_text("hunter2")
gift = Gtk.CheckButton(label="Gift wrap")
save = Gtk.Button(label="Save")
said = Gtk.Label(label="Nothing saved yet", xalign=0)
area = Gtk.DrawingArea()
area.set_size_request(-1, 90)
area.add_events(0xFFFFFE)
notes = Gtk.TextView()
notes.get_accessible().set_name("Notes")
scroll = Gtk.ScrolledWindow()
scroll.add(notes)


def on_save(_):
    said.set_text(f"Saved {name.get_text()}, gift: {gift.get_active()}")
    print(said.get_text(), flush=True)


def seen(what):
    def show(_, e):
        print(f"{what} {int(e.x)},{int(e.y)} b{getattr(e, 'button', 0)}", flush=True)

    return show


save.connect("clicked", on_save)
area.connect("button-press-event", seen("press"))
area.connect("button-release-event", seen("release"))
area.connect("scroll-event", seen("scroll"))
area.get_accessible().set_name("Canvas")
for w in (gift, save, said, area):
    box.pack_start(w, False, False, 0)
if "--hang" in sys.argv:
    freeze = Gtk.Button(label="Freeze")
    freeze.connect("clicked", lambda _: time.sleep(30))
    box.pack_start(freeze, False, False, 0)
box.pack_start(scroll, True, True, 0)
win.show_all()
print("ready", flush=True)
Gtk.main()
