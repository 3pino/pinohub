#!/usr/bin/env python3
"""The extra screen's input on a real Android screen (development/display.md, "試験"): runs the installed app's
DisplayActivity on the device or emulator that adb has, stands in for the PC, makes a pen and a touch screen with
Android's uinput command, and checks what the PC is told. It also writes the value a Lenovo tablet has for an app in
its list of the highest refresh rate, and checks the note about the pen.

    scripts/android-screen/test.py [serial]

The device must let adb be root (an emulator with a google_apis image does): the activity is not exported. ADB names
the adb to run (default: adb of the path)."""
import json
import os
import queue
import re
import socket
import struct
import subprocess
import sys
import threading
import time

ADB = [os.environ.get("ADB", "adb")] + (["-s", sys.argv[1]] if len(sys.argv) > 1 else [])
APP = "dev.pinohub.app"
ACTIVITY = APP + "/dev.pinohub.hub.display.DisplayActivity"
LISTED = "highRefresh_" + APP
PEN_OFF, OPEN_SETTINGS = "高リフレッシュレート設定中はペン使用不可", "設定を開く"
HELLO, TOUCH, PING, INFO, PEN = 16, 17, 19, 21, 27
CONFIG = 1
PEN_ACTIONS = ["down", "move", "up", "cancel", "hover", "leave"]
TOUCH_ACTIONS = ["down", "move", "up", "cancel"]

# Linux input: event types and codes, and uinput's ioctls
SYN, KEY, ABS = 0, 1, 3
ABS_X, ABS_Y, ABS_PRESSURE, ABS_DISTANCE, ABS_TILT_X, ABS_TILT_Y = 0, 1, 24, 25, 26, 27
ABS_MT_SLOT, ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_MT_TRACKING_ID = 47, 53, 54, 57
BTN_TOOL_PEN, BTN_TOOL_RUBBER, BTN_TOUCH, BTN_STYLUS, BTN_STYLUS2 = 320, 321, 330, 331, 332
UI_SET_EVBIT, UI_SET_KEYBIT, UI_SET_ABSBIT, UI_SET_PROPBIT = 100, 101, 103, 110
INPUT_PROP_DIRECT = 1
# The panels of the two made devices: the whole screen, in their own units
WIDTH, HEIGHT = 7616, 12160


def adb(*args):
    return subprocess.run(ADB + list(args), capture_output=True, text=True, check=True, timeout=120).stdout


def root():
    """adbd as root. Right after an install on a busy emulator, asking for it can fail: asked again."""
    for _ in range(6):
        said = subprocess.run(ADB + ["root"], capture_output=True, text=True, timeout=120)
        adb("wait-for-device")
        who = subprocess.run(ADB + ["shell", "id", "-u"], capture_output=True, text=True, timeout=120)
        if who.stdout.strip() == "0":
            return
        print(f"  adb root: {(said.stderr or said.stdout).strip()}", flush=True)
        time.sleep(5)
    sys.exit("FAIL: adb is not root on the device")


class Pc:
    """The PC's side of the screen's connection: says the picture's size (the pen is taken as a pen), and keeps what the
    device tells."""

    def __init__(self):
        self.server = socket.socket()
        self.server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.server.bind(("127.0.0.1", 0))
        self.server.listen(1)
        self.port = self.server.getsockname()[1]
        self.told = queue.Queue()
        self.infos = []

    def serve(self):
        connection, _ = self.server.accept()
        lock = threading.Lock()

        def send(kind, payload=b""):
            with lock:
                connection.sendall(struct.pack(">BI", kind, len(payload)) + payload)

        def exact(count):
            data = bytearray()
            while len(data) < count:
                part = connection.recv(count - len(data))
                if not part:
                    raise EOFError
                data += part
            return bytes(data)

        def ping():
            while True:
                time.sleep(1.5)
                try:
                    send(PING)
                except OSError:
                    return

        try:
            while True:
                kind, length = struct.unpack(">BI", exact(5))
                payload = exact(length)
                if kind == HELLO:
                    # A picture that covers the screen as it is held (the hello says how), at 60 fps; 3: kept while
                    # hidden, the pen is taken
                    width, height = (1280, 800) if payload[1] == 1 else (800, 1280)
                    send(CONFIG, struct.pack(">BHHBB", 3, width, height, 60, 3))
                    threading.Thread(target=ping, daemon=True).start()
                elif kind == PEN:
                    action, eraser, buttons, x, y, pressure, tilt_x, tilt_y = struct.unpack(">BBBHHHbb", payload[:11])
                    self.told.put(("pen", PEN_ACTIONS[action], {
                        "eraser": eraser, "buttons": buttons, "x": x, "y": y, "pressure": pressure,
                        "tilt": (tilt_x, tilt_y)}))
                elif kind == TOUCH:
                    action, pointer, x, y = struct.unpack(">BBHH", payload[:6])
                    self.told.put(("touch", TOUCH_ACTIONS[action], {"pointer": pointer, "x": x, "y": y}))
                elif kind == INFO:
                    line = payload.decode(errors="replace")
                    self.infos.append(line)
                    print(f"  device: {line}", flush=True)
        except (EOFError, OSError):
            pass

    def take(self, first=10.0, quiet=1.5):
        """What the device told since the last call: the first is waited for `first` seconds (an emulator can be slow),
        the rest until nothing has come for `quiet` seconds."""
        out = []
        while True:
            try:
                out.append(self.told.get(timeout=quiet if out else first))
            except queue.Empty:
                return out


class Devices:
    """A pen and a touch screen of Android's uinput command, which takes its commands from its input."""
    PEN, FINGERS = 1, 2

    def __init__(self):
        self.uinput = subprocess.Popen(ADB + ["shell", "uinput", "-"], stdin=subprocess.PIPE, text=True)

        def axis(code, low, high):
            return {"code": code, "info": {"value": 0, "minimum": low, "maximum": high, "fuzz": 0, "flat": 0,
                                           "resolution": 0}}

        def register(number, name, keys, axes):
            self.say({"id": number, "command": "register", "name": name, "vid": 0x1234, "pid": number, "bus": "usb",
                      "configuration": [
                          {"type": UI_SET_EVBIT, "data": [KEY, ABS]},
                          {"type": UI_SET_KEYBIT, "data": keys},
                          {"type": UI_SET_ABSBIT, "data": [a["code"] for a in axes]},
                          {"type": UI_SET_PROPBIT, "data": [INPUT_PROP_DIRECT]}],
                      "abs_info": axes})

        # As the pen device of a tablet with a Novatek panel: a device of its own, beside the touch screen
        register(self.PEN, "NVTCapacitivePen", [BTN_TOOL_PEN, BTN_TOOL_RUBBER, BTN_TOUCH, BTN_STYLUS, BTN_STYLUS2], [
            axis(ABS_X, 0, WIDTH), axis(ABS_Y, 0, HEIGHT), axis(ABS_PRESSURE, 0, 4095), axis(ABS_DISTANCE, 0, 1),
            axis(ABS_TILT_X, -60, 60), axis(ABS_TILT_Y, -60, 60)])
        register(self.FINGERS, "test-touch", [BTN_TOUCH], [
            axis(ABS_MT_SLOT, 0, 9), axis(ABS_MT_TRACKING_ID, 0, 65535), axis(ABS_MT_POSITION_X, 0, WIDTH),
            axis(ABS_MT_POSITION_Y, 0, HEIGHT)])
        # Android takes a moment to add them
        time.sleep(3)

    def say(self, command):
        self.uinput.stdin.write(json.dumps(command) + "\n")
        self.uinput.stdin.flush()

    def frame(self, number, *events):
        flat = [value for event in events for value in event]
        self.say({"id": number, "command": "inject", "events": flat + [SYN, 0, 0]})
        time.sleep(0.02)

    def near(self, x, y, tool=BTN_TOOL_PEN):
        self.frame(self.PEN, (ABS, ABS_X, x), (ABS, ABS_Y, y), (ABS, ABS_DISTANCE, 1), (KEY, tool, 1))

    def press(self, x, y, pressure, tilt=(0, 0)):
        self.frame(self.PEN, (ABS, ABS_X, x), (ABS, ABS_Y, y), (ABS, ABS_DISTANCE, 0), (ABS, ABS_PRESSURE, pressure),
                   (ABS, ABS_TILT_X, tilt[0]), (ABS, ABS_TILT_Y, tilt[1]), (KEY, BTN_TOUCH, 1))

    def lift(self):
        self.frame(self.PEN, (ABS, ABS_PRESSURE, 0), (ABS, ABS_DISTANCE, 1), (KEY, BTN_TOUCH, 0))

    def away(self, tool=BTN_TOOL_PEN):
        self.frame(self.PEN, (KEY, tool, 0))

    def stroke(self, x, y, tool=BTN_TOOL_PEN):
        self.near(x, y, tool)
        self.near(x + 100, y + 50, tool)
        time.sleep(0.1)
        self.press(x + 200, y + 100, 1500)
        self.press(x + 600, y + 300, 2500)
        self.press(x + 1000, y + 500, 3000, (20, -10))
        self.lift()
        time.sleep(0.1)
        self.away(tool)

    def touch(self, slot, x, y):
        self.frame(self.FINGERS, (ABS, ABS_MT_SLOT, slot), (ABS, ABS_MT_TRACKING_ID, 100 + slot),
                   (ABS, ABS_MT_POSITION_X, x), (ABS, ABS_MT_POSITION_Y, y), (KEY, BTN_TOUCH, 1))

    def move(self, slot, x, y):
        self.frame(self.FINGERS, (ABS, ABS_MT_SLOT, slot), (ABS, ABS_MT_POSITION_X, x), (ABS, ABS_MT_POSITION_Y, y))

    def release(self, slot):
        self.frame(self.FINGERS, (ABS, ABS_MT_SLOT, slot), (ABS, ABS_MT_TRACKING_ID, -1), (KEY, BTN_TOUCH, 0))


failures = []


def window(part, pattern):
    """What one part of the window manager's dump has (the whole of it also keeps what was on the screen at the last
    ANR). A dead system gives nothing, so that a report of a failure goes on."""
    said = subprocess.run(ADB + ["shell", "dumpsys", "window", part], capture_output=True, text=True, timeout=120)
    return re.findall(pattern, said.stdout)


def check(what, ok, found):
    print(f"{'ok  ' if ok else 'FAIL'} {what}", flush=True)
    if not ok:
        print(f"     told: {[(k, a) for k, a, _ in found]}", flush=True)
        # What had the input: another window over the screen takes the pen and the fingers
        print(f"     focus: {window('displays', r'mCurrentFocus=(.*)')}", flush=True)
        failures.append(what)


def actions(told, kind):
    """The actions of one kind, without repeats in a row."""
    out = []
    for k, action, _ in told:
        if k == kind and (not out or out[-1] != action):
            out.append(action)
    return out


def of(told, kind, action):
    return [facts for k, a, facts in told if k == kind and a == action]


def without_early_leave(told):
    """The pen's part of `told`, without one "leave" just before the first "down". The app cannot tell the HOVER_EXIT of
    a pen that comes down from that of one that goes away, so this may be told (DisplayActivity). Measured on a PC with
    that order (Windows' pointer and mouse messages, libinput): the line starts at the same place with the same
    pressure, only the pen is made anew for it."""
    pens = [t for t in told if t[0] == "pen"]
    first = next((i for i, t in enumerate(pens) if t[1] == "down"), 0)
    if first and pens[first - 1][1] == "leave":
        del pens[first - 1]
    return pens


def wait(found, seconds=30):
    until = time.time() + seconds
    while not found():
        if time.time() > until:
            return False
        time.sleep(0.5)
    return True


def start():
    """Opens the extra screen with a new stand-in PC, and waits for its picture to be set up."""
    pc = Pc()
    threading.Thread(target=pc.serve, daemon=True).start()
    adb("reverse", f"tcp:{pc.port}", f"tcp:{pc.port}")
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    adb("shell", "wm", "dismiss-keyguard")
    adb("shell", "am", "start", "-n", ACTIVITY, "--ei", "port", str(pc.port))
    if not wait(lambda: any("low latency keys taken" in line for line in pc.infos), 90):
        sys.exit("FAIL: the screen did not connect to the stand-in PC")
    return pc


def stop(pc):
    adb("shell", "am", "force-stop", APP)
    adb("reverse", "--remove", f"tcp:{pc.port}")


def shown():
    """The texts on the screen, each with the middle of its place."""
    for _ in range(5):
        said = subprocess.run(ADB + ["exec-out", "uiautomator", "dump", "/dev/tty"], capture_output=True, text=True,
                              timeout=120)
        tree = said.stdout
        if "<hierarchy" in tree:
            break
        print(f"  uiautomator: {(tree + said.stderr).strip()}", flush=True)
        time.sleep(1)
    else:
        sys.exit("FAIL: the screen could not be read")
    out = {}
    for text, left, top, right, bottom in re.findall(r' text="([^"]+)"[^>]*?bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', tree):
        out[text] = ((int(left) + int(right)) // 2, (int(top) + int(bottom)) // 2)
    return out


def close_error_dialogs():
    """A new emulator is slow enough for the system's own apps to stop answering, and the dialog that says so lies over
    the whole screen and takes the pen and the fingers: none is shown from here on, and one that is up is closed."""
    adb("shell", "settings", "put", "global", "hide_error_dialogs", "1")
    for _ in range(5):
        found = window("windows", r"(?:Application Not Responding|Application Error): [^}\s]+")
        if not found:
            return
        print(f"  on the screen: {found[0]}", flush=True)
        texts = shown()
        button = texts.get("Wait") or texts.get("Close app")
        if button:
            adb("shell", "input", "tap", str(button[0]), str(button[1]))
        time.sleep(1)
    sys.exit("FAIL: a dialog of the system stays over the screen")


def in_front():
    found = re.findall(r"ResumedActivity[=:].*? (\S+/\S+)[ }]", adb("shell", "dumpsys", "activity", "activities"))
    return found[0] if found else ""


def note_about_the_pen():
    print("a device whose high refresh rate list has Pinohub", flush=True)
    adb("shell", "settings", "put", "system", LISTED, "1")
    pc = start()
    check("is told to the PC", any("high refresh list on" in line for line in pc.infos), [])
    check("is noted on the screen", wait(lambda: PEN_OFF in shown()), [])
    button = shown().get(OPEN_SETTINGS)
    check("with a way to the settings", bool(button), [])
    if button:
        adb("shell", "input", "tap", str(button[0]), str(button[1]))
        check("which opens them", wait(lambda: "com.android.settings" in in_front()), [])
        adb("shell", "settings", "put", "system", LISTED, "0")
        # A tablet's settings have two panes: back may close one first
        for _ in range(3):
            adb("shell", "input", "keyevent", "KEYCODE_BACK")
            if wait(lambda: "DisplayActivity" in in_front(), 5):
                break
        check("and the screen is back after them", "DisplayActivity" in in_front(), [])
        check("without the note once the list is off", wait(lambda: PEN_OFF not in shown()), [])
    stop(pc)
    adb("shell", "settings", "delete", "system", LISTED)


def main():
    root()
    adb("shell", "am", "force-stop", APP)
    # The system's note about leaving the full screen, on a new device, lies over the screen and takes the touches
    adb("shell", "settings", "put", "secure", "immersive_mode_confirmations", "confirmed")
    close_error_dialogs()
    adb("shell", "settings", "delete", "system", LISTED)
    pc = start()
    devices = Devices()
    pc.take(first=1.0)

    print("the pen", flush=True)
    devices.stroke(3000, 5000)
    told = pc.take()
    check("a stroke is told as the pen: near, down, moves, up, gone",
          actions(without_early_leave(told), "pen") == ["hover", "down", "move", "up", "hover", "leave"], told)
    check("and not as a finger", not actions(told, "touch"), told)
    pressed = [f["pressure"] for f in of(told, "pen", "down") + of(told, "pen", "move")]
    check("with its pressure", bool(pressed) and pressed[0] > 10000 and pressed[-1] > pressed[0], told)
    check("and its tilt", any(f["tilt"] != (0, 0) for f in of(told, "pen", "move")), told)
    down, move = of(told, "pen", "down"), of(told, "pen", "move")
    # Which way on the screen the panel's axes go depends on how the emulator's screen is held
    check("and it moves across the screen", bool(down) and bool(move) and move[-1]["x"] != down[0]["x"]
          and move[-1]["y"] != down[0]["y"], told)

    print("the pen without hovering first", flush=True)
    devices.frame(Devices.PEN, (ABS, ABS_X, 2000), (ABS, ABS_Y, 2000), (ABS, ABS_PRESSURE, 2000),
                  (KEY, BTN_TOOL_PEN, 1), (KEY, BTN_TOUCH, 1))
    devices.frame(Devices.PEN, (ABS, ABS_X, 2500), (ABS, ABS_Y, 2500))
    devices.frame(Devices.PEN, (ABS, ABS_PRESSURE, 0), (KEY, BTN_TOUCH, 0), (KEY, BTN_TOOL_PEN, 0))
    told = pc.take()
    check("is told as down, up and gone",
          [a for a in actions(told, "pen") if a in ("down", "up", "leave")] == ["down", "up", "leave"], told)

    print("the side button and the eraser", flush=True)
    devices.near(3000, 3000)
    devices.frame(Devices.PEN, (KEY, BTN_STYLUS, 1))
    devices.press(3000, 3000, 2000)
    devices.lift()
    devices.frame(Devices.PEN, (KEY, BTN_STYLUS, 0))
    devices.away()
    told = pc.take()
    check("the side button goes with the contact", any(f["buttons"] & 1 for f in of(told, "pen", "down")), told)
    devices.stroke(3000, 7000, BTN_TOOL_RUBBER)
    told = pc.take()
    check("the eraser is told as one", any(f["eraser"] == 1 for f in of(told, "pen", "down")), told)

    print("a finger", flush=True)
    devices.touch(0, 4000, 6000)
    devices.move(0, 4500, 6500)
    devices.release(0)
    told = pc.take()
    check("is told as a finger", actions(told, "touch") == ["down", "move", "up"] and not actions(told, "pen"), told)

    print("a hand that rests while the pen writes", flush=True)
    devices.touch(0, 6000, 9000)
    time.sleep(0.2)
    devices.near(3000, 5000)
    devices.press(3000, 5000, 1500)
    devices.move(0, 6100, 9100)
    devices.press(3500, 5500, 2500)
    devices.lift()
    devices.move(0, 6200, 9200)
    devices.away()
    devices.release(0)
    told = pc.take()
    check("the pen writes", [a for a in actions(told, "pen") if a in ("down", "up")] == ["down", "up"], told)
    check("the hand is taken back and tells nothing more", actions(told, "touch")[-1:] in (["cancel"], []), told)

    print("a hand that comes while the pen is near", flush=True)
    devices.near(3000, 5000)
    time.sleep(0.2)
    devices.touch(0, 6000, 9000)
    devices.press(3000, 5000, 1500)
    devices.press(3500, 5500, 2500)
    devices.lift()
    devices.release(0)
    devices.away()
    told = pc.take()
    check("the pen writes", [a for a in actions(told, "pen") if a in ("down", "up")] == ["down", "up"], told)
    check("the hand is not told", not actions(told, "touch"), told)

    print("a finger after the pen", flush=True)
    devices.touch(0, 4000, 6000)
    devices.release(0)
    told = pc.take()
    check("is a finger again", actions(told, "touch") == ["down", "up"], told)

    check("the device told what came to the screen",
          any(line.startswith("input: the first stylus down, of NVTCapacitivePen") for line in pc.infos), [])
    check("and no note about the pen", PEN_OFF not in shown(), [])
    # The counts and the screen's Hz come when the screen is hidden
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    check("and the counts when hidden", wait(lambda: any(
        line.startswith("input so far: ") and "pen down" in line for line in pc.infos)), [])
    check("and the screen's Hz", wait(lambda: any(line.startswith("the screen's Hz") for line in pc.infos)), [])
    stop(pc)

    # The pen made above is still there
    note_about_the_pen()

    devices.uinput.stdin.close()
    if failures:
        sys.exit(f"FAIL: {len(failures)} check(s)")
    print("all checks passed")


main()
