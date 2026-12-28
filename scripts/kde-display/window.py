#!/usr/bin/python3
"""A window of another program, "probe": one color with a black square. What it shows is changed by the commands in
$PINOHUB_FAKE/window.cmd (a number and a word)."""
import os

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402

FAKE = os.environ["PINOHUB_FAKE"]
COLORS = {"magenta": (1, 0, 1), "yellow": (1, 1, 0)}

color = COLORS["magenta"]
step = 0
moving = None
done = 0

window = Gtk.Window(title="probe")
window.set_default_size(600, 500)
area = Gtk.DrawingArea()
window.add(area)


def draw(widget, cr):
    width, height = widget.get_allocated_width(), widget.get_allocated_height()
    cr.set_source_rgb(*color)
    cr.paint()
    cr.set_source_rgb(0, 0, 0)
    cr.rectangle((step * 13) % max(1, width - 80), height / 2, 80, 80)
    cr.fill()


def animate(*_):
    global step
    step += 1
    area.queue_draw()
    return True


def commands():
    global color, moving, done
    try:
        with open(f"{FAKE}/window.cmd") as cmd:
            number, what = cmd.read().split()
    except (OSError, ValueError):
        return True
    if int(number) <= done:
        return True
    done = int(number)
    if what in COLORS:
        color = COLORS[what]
        area.queue_draw()
    elif what == "move" and moving is None:
        moving = area.add_tick_callback(animate)
    elif what == "still" and moving is not None:
        area.remove_tick_callback(moving)
        moving = None
    return True


area.connect("draw", draw)
GLib.timeout_add(30, commands)
window.show_all()
Gtk.main()
