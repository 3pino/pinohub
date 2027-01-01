"""A fullscreen window that prints the keys and clicks it gets: what an app under the capture still receives."""

import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gtk  # noqa: E402


def report(text):
    print(text, flush=True)


window = Gtk.Window()
window.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
window.connect("key-press-event", lambda _, event: report(f"key {event.hardware_keycode - 8}"))
window.connect("button-press-event", lambda _, event: report(f"button {event.button}"))
window.connect("destroy", Gtk.main_quit)
window.fullscreen()
window.show_all()
report("ready")
sys.stdout.flush()
Gtk.main()
