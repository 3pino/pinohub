#!/usr/bin/python3
"""A stand-in for the Android device (a 1904x3040 screen of 120 Hz held upright, at 50%), which looks into the video
it gets.
Windows are put on the virtual monitor as a user would put them there (KWin moves them, by its scripting), and after
each thing the newest frame is decoded: the window must be in it."""
import json
import os
import re
import signal
import socket
import struct
import subprocess
import sys
import threading
import time

import numpy
from PIL import Image

FAKE = os.environ["PINOHUB_FAKE"]
APP = int(os.environ["PINOHUB_APP_PID"])
# The device's side of display/protocol.rs
CONFIG, VIDEO, HELLO, ORIENTATION, PING = 1, 2, 16, 18, 19
OUTPUT = "Virtual-Pinohub-FAKE1234"
MAGENTA, YELLOW = (255, 0, 255), (255, 255, 0)
failures = []
commands = 0
scripts = 0


def say(line):
    print(f"{time.monotonic():.3f} {line}", flush=True)


def check(what, passed, detail=""):
    say(f"{'ok  ' if passed else 'FAIL'} {what}{f' ({detail})' if detail else ''}")
    if not passed:
        failures.append(what)


def wait(what, test, limit=30):
    until = time.monotonic() + limit
    while time.monotonic() < until:
        value = test()
        if value:
            return value
        time.sleep(0.05)
    sys.exit(f"FAIL: {what}")


def read(name):
    try:
        with open(f"{FAKE}/{name}") as file:
            return file.read().strip()
    except OSError:
        return None


def window(word):
    """Tells the other program's window what to show (window.py)."""
    global commands
    commands += 1
    with open(f"{FAKE}/window.cmd.tmp", "w") as out:
        out.write(f"{commands} {word}")
    os.replace(f"{FAKE}/window.cmd.tmp", f"{FAKE}/window.cmd")


def kwin(script):
    """Runs a KWin script: `g` is the virtual monitor's place, `probe` the other program's window, `app`
    Pinohub's."""
    global scripts
    scripts += 1
    path = f"{FAKE}/script-{scripts}.js"
    with open(path, "w") as out:
        out.write(f"const screen = workspace.screens.find(s => s.name === '{OUTPUT}');\n"
                  "const g = screen ? screen.geometry : null;\n"
                  "const windows = workspace.windowList();\n"
                  "const probe = windows.find(w => w.caption === 'probe');\n"
                  "const app = windows.find(w => w.resourceClass === 'pinohub-app' && w.normalWindow);\n"
                  f"{script}\n")

    def call(path_of_object, method, *args):
        return subprocess.run(["gdbus", "call", "--session", "--dest", "org.kde.KWin", "--object-path",
                               path_of_object, "--method", method, *args],
                              capture_output=True, text=True, check=True).stdout

    # KWin keeps a loaded script by its name: one of a run before would be in the way
    loaded = call("/Scripting", "org.kde.kwin.Scripting.loadScript", path, f"pinohub-test-{os.getpid()}-{scripts}")
    number = int(re.search(r"-?\d+", loaded).group())
    call(f"/Scripting/Script{number}", "org.kde.kwin.Script.run")


def monitor_there():
    listed = subprocess.run(["kscreen-doctor", "-o"], capture_output=True, text=True).stdout
    return OUTPUT in listed


def monitor_hz():
    said = subprocess.run(["kscreen-doctor", "-j"], capture_output=True, text=True, check=True).stdout
    for output in json.loads(said)["outputs"]:
        if output["name"] == OUTPUT:
            return round(next(m["refreshRate"] for m in output["modes"] if m["id"] == output["currentModeId"]))
    return None


def monitor_processes():
    found = subprocess.run(["pgrep", "-f", "--", "--virtual-monitor"], capture_output=True, text=True).stdout
    return found.split()


class Control:
    def __init__(self, port):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=10)
        self.sock.settimeout(None)
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.ping, daemon=True).start()

    def read(self):
        for line in self.sock.makefile(encoding="utf-8"):
            if line.startswith("state"):
                say(line.rstrip("\n").replace("\t", " | "))

    def ping(self):
        while True:
            time.sleep(2)
            try:
                self.sock.sendall(b"ping\n")
            except OSError:
                return

    def send(self, line):
        self.sock.sendall((line + "\n").encode())


class Screen:
    """The connection of the extra screen itself: what the device's DisplayActivity does."""

    def __init__(self, port):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=10)
        self.sock.settimeout(None)
        self.lock = threading.Lock()
        self.configs = []
        self.fps = None
        self.pictures = []  # since the last CONFIG
        self.closed = False
        # The version, held upright, no diagnosis
        self.send(HELLO, bytes([3, 0, 0]))
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.ping, daemon=True).start()

    def send(self, kind, payload=b""):
        with self.lock:
            self.sock.sendall(struct.pack(">BI", kind, len(payload)) + payload)

    def ping(self):
        while not self.closed:
            time.sleep(2)
            try:
                self.send(PING)
            except OSError:
                return

    def exactly(self, count):
        data = bytearray()
        while len(data) < count:
            part = self.sock.recv(count - len(data))
            if not part:
                raise EOFError
            data += part
        return bytes(data)

    def read(self):
        try:
            while True:
                kind, length = struct.unpack(">BI", self.exactly(5))
                payload = self.exactly(length)
                if kind == CONFIG:
                    _, width, height, fps, _ = struct.unpack(">BHHBB", payload)
                    say(f"CONFIG {width}x{height} at {fps} fps")
                    self.fps = fps
                    self.pictures = []
                    self.configs.append((width, height))
                elif kind == VIDEO:
                    self.pictures.append(payload)
        except (EOFError, OSError):
            self.closed = True

    def leave(self):
        self.closed = True
        self.sock.shutdown(socket.SHUT_RDWR)

    def frame(self, name):
        """The newest frame, decoded; kept as `name`.png. How many frames there are so far is `self.count`."""
        width, height = self.configs[-1]
        video = f"{FAKE}/{name}.h264"
        with open(video, "wb") as out:
            out.write(b"".join(list(self.pictures)))
        decoder = subprocess.Popen(
            ["ffmpeg", "-v", "error", "-f", "h264", "-i", video, "-vf",
             "scale=in_color_matrix=bt709:in_range=tv:out_range=pc", "-fps_mode", "passthrough", "-f", "rawvideo",
             "-pix_fmt", "rgb24", "-"], stdout=subprocess.PIPE)
        size, last, self.count = width * height * 3, None, 0
        while True:
            data = decoder.stdout.read(size)
            if len(data) < size:
                break
            last, self.count = data, self.count + 1
        decoder.wait()
        os.remove(video)
        if last is None:
            sys.exit(f"FAIL: {name}: no frame can be decoded")
        picture = numpy.frombuffer(last, numpy.uint8).reshape(height, width, 3)
        Image.fromarray(picture).save(f"{FAKE}/{name}.png")
        return picture.astype(numpy.int16)


def share(picture, color, box):
    """How much of the box (left, top, right, bottom) has the color."""
    left, top, right, bottom = box
    return float((numpy.abs(picture[top:bottom, left:right] - numpy.array(color)).max(axis=2) < 48).mean())


def look(screen, name, what, color, box, least=0.98):
    """Waits for the window to be drawn and sent, then looks for its color."""
    time.sleep(2)
    picture = screen.frame(name)
    found = share(picture, color, box)
    check(what, found >= least, f"{found:.0%} of {box}")
    return picture


def main():
    wait("the other program's window did not open", lambda: read("window.log") is not None)
    time.sleep(4)
    usb = os.environ["PINOHUB_USB"]
    for name, value in [("1-9:1.0/bInterfaceClass", "ff"), ("1-9:1.0/bInterfaceSubClass", "42"),
                        ("1-9:1.0/bInterfaceProtocol", "01"), ("1-9/serial", "FAKE1234")]:
        os.makedirs(os.path.dirname(f"{usb}/{name}"), exist_ok=True)
        with open(f"{usb}/{name}", "w") as out:
            out.write(value + "\n")
    control = Control(int(wait("the PC did not offer the screen", lambda: read("control.port"), 60)))
    control.send("who\t100.64.0.2")
    time.sleep(3)

    def start(hz):
        if os.path.exists(f"{FAKE}/screen.port"):
            os.remove(f"{FAKE}/screen.port")
        control.send(f"start\t50\t{hz}\thz")
        screen = Screen(int(wait("the screen did not start", lambda: read("screen.port"), 90)))
        wait("no CONFIG", lambda: screen.configs, 40)
        wait("no picture", lambda: screen.pictures, 20)
        return screen

    # None chosen: the fastest the device shows
    screen = start(0)
    time.sleep(2)
    empty = screen.frame("0-empty")
    check("the monitor is 800x1280", screen.configs[-1] == (800, 1280), str(screen.configs[-1]))
    check("the monitor and the pictures are at 120 Hz", (monitor_hz(), screen.fps) == (120, 120),
          f"monitor {monitor_hz()} Hz, {screen.fps} fps")
    check("nothing is on the monitor at first", share(empty, MAGENTA, (0, 0, 800, 1280)) == 0)

    # The boxes are inside the window, below its title bar
    kwin("probe.frameGeometry = {x: g.x + 100, y: g.y + 200, width: 600, height: 500};")
    look(screen, "1-moved-there", "a window moved onto the monitor is in the picture", MAGENTA, (120, 260, 680, 440))
    window("yellow")
    look(screen, "2-changed", "what the window shows changes in the picture", YELLOW, (120, 260, 680, 440))
    window("magenta")
    kwin("probe.frameGeometry = {x: g.x + 20, y: g.y + 700, width: 600, height: 500};")
    moved = look(screen, "3-moved", "a window moved on the monitor is in the picture where it is", MAGENTA,
                 (40, 760, 600, 940))
    check("and no longer where it was", share(moved, MAGENTA, (120, 260, 680, 440)) == 0)
    kwin("probe.setMaximize(true, true);")
    look(screen, "4-maximized", "a maximized window is in the picture", MAGENTA, (10, 80, 790, 560))

    kwin("probe.setMaximize(false, false); probe.fullScreen = true;")
    window("move")
    time.sleep(3)
    first = screen.frame("5-video-a")
    frames = screen.count
    time.sleep(1.2)
    second = screen.frame("5-video-b")
    check("a fullscreen video is in the picture", share(second, MAGENTA, (0, 0, 800, 600)) >= 0.98)
    check("and goes on", screen.count - frames >= 10 and bool((numpy.abs(first - second) > 128).any()),
          f"{screen.count - frames} frames in 1.2 s")
    window("still")

    kwin("probe.fullScreen = false; probe.frameGeometry = {x: 100, y: 100, width: 600, height: 500};")
    time.sleep(2)
    # Pinohub's own window: KWin leaves the windows of the program that asked for a stream out of it
    empty = screen.frame("6-empty-again")
    check("a window moved away is gone from the picture", share(empty, MAGENTA, (0, 0, 800, 1280)) == 0)
    kwin("app.frameGeometry = {x: g.x, y: g.y + 200, width: 800, height: 748};")
    time.sleep(3)
    own = screen.frame("7-pinohub-window")
    drawn = float((numpy.abs(own - empty)[260:900, 20:780].max(axis=2) > 48).mean())
    check("Pinohub's own window is in the picture", drawn >= 0.9, f"{drawn:.0%} of its place is drawn")
    kwin("app.frameGeometry = {x: 100, y: 100, width: 800, height: 748};")

    # The device turns: the monitor is made again
    screen.send(ORIENTATION, bytes([1]))
    wait("no CONFIG after turning", lambda: screen.configs[-1] == (1280, 800) and screen.pictures)
    time.sleep(1)
    kwin("probe.frameGeometry = {x: g.x + 600, y: g.y + 100, width: 600, height: 500};")
    look(screen, "8-turned", "after a turn, a window on the monitor is in the picture", MAGENTA, (620, 160, 1180, 340))
    check("the turn leaves no process of the monitor before it", len(monitor_processes()) <= 1,
          f"{monitor_processes()}")
    check("the turned monitor is at 120 Hz", monitor_hz() == 120, f"{monitor_hz()} Hz")

    screen.leave()
    wait_gone = lambda: not monitor_there() and not monitor_processes()
    time.sleep(3)
    check("the monitor goes when the device leaves", wait_gone())

    screen = start(60)
    check("the monitor is back for the next use", monitor_there())
    check("and at the 60 Hz that was chosen now", (monitor_hz(), screen.fps) == (60, 60),
          f"monitor {monitor_hz()} Hz, {screen.fps} fps")
    os.kill(APP, signal.SIGKILL)
    time.sleep(3)
    check("the monitor goes when Pinohub is killed", wait_gone())

    if failures:
        sys.exit(f"{len(failures)} checks failed: {'; '.join(failures)}")
    say("all checks passed")


main()
