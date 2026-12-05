"""Pixel checks inside GNOME 51 using native screen recording, not SPICE.

Requires a clean, unlocked VM, the updated panel/extension and GStreamer
pipewiresrc. Captures briefly show GNOME's recording indicator.
"""
import argparse
import json
from pathlib import Path
import subprocess
import time

from gi.repository import Gio, GLib

from capture import ScreenCapture

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
processes = []


def call(op, **fields):
    result = bus.call_sync("io.github.lumen.Gnome", "/io/github/lumen/Gnome",
        "io.github.lumen.Gnome", "Request",
        GLib.Variant("(s)", (json.dumps(dict(op=op, **fields)),)),
        None, Gio.DBusCallFlags.NONE, 3000, None).unpack()
    return json.loads(result[0])


def overview(active):
    bus.call_sync("org.gnome.Shell", "/org/gnome/Shell",
        "org.freedesktop.DBus.Properties", "Set",
        GLib.Variant("(ssv)", ("org.gnome.Shell", "OverviewActive", GLib.Variant("b", active))),
        None, Gio.DBusCallFlags.NONE, 3000, None)


def wait(check):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        if value := check():
            return value
        time.sleep(0.1)
    raise AssertionError("Condition not reached")


def fixture(title, *options):
    process = subprocess.Popen(["python3", str(Path(__file__).with_name("fixture.py")),
                                "--title", title, *options])
    processes.append(process)
    def mapped():
        window = next((w for w in call("windows") if w["title"] == title), None)
        if window:
            width, height = map(int, window["geometry"].split("+")[0].split("x"))
            if width > 100 and height > 100 and window["visible"]:
                return window
        return None
    window = wait(mapped)
    time.sleep(0.3)
    window = next(w for w in call("windows") if w["id"] == window["id"])
    return process, window


def pixel(image, point):
    x, y = point
    start = y * image.get_rowstride() + x * 3
    return tuple(image.get_pixels()[start:start + 3])


def center(window):
    # Geometry is desktop-owned; parse only within this GNOME-specific test.
    size, x, y = window["geometry"].split("+")
    width, height = map(int, size.split("x"))
    return int(x) + width // 2, int(y) + height // 2


def near(actual, expected):
    return all(abs(a - b) <= 4 for a, b in zip(actual, expected))


def scaled(rgb, factor):
    return tuple(value * factor for value in rgb)


def own(window, factor):
    call("apply", id=window["id"], preset="custom", params=[factor, 1, 1, 0], trial=0)


def global_filter(factor):
    call("system_apply", preset="custom", params=[factor, 1, 1, 0], trial=0)


def color_count(image, rgb):
    data = image.get_pixels()
    stride = image.get_rowstride()
    return sum(1 for y in range(image.get_height())
               for i in range(y * stride, y * stride + image.get_width() * 3, 3)
               if near(data[i:i + 3], rgb))


assert call("filters") == [] and not call("system_state")["preset"], "Do not replace user filters"
assert call("hello")["version"] == 2
try:
    overview(False)
    with ScreenCapture() as capture:
        first_process, first = fixture("Lumen global own")
        baseline = capture.read()
        baseline.savev(str(args.output / "baseline.png"), "png", [], [])
        first_point = center(first)
        original = pixel(baseline, first_point)
        assert near(original, (204, 153, 102)), original
        background = (baseline.get_width() // 10, baseline.get_height() * 4 // 5)
        background_rgb = pixel(baseline, background)
        global_filter(0.5)
        own(first, 0.75)
        image = capture.read()
        assert near(pixel(image, first_point), scaled(original, 0.75)), pixel(image, first_point)
        assert near(pixel(image, background), scaled(background_rgb, 0.5))
        image.savev(str(args.output / "override.png"), "png", [], [])
        print("PASS: window overrides global; wallpaper inherits global", flush=True)

        second_process, second = fixture("Lumen global inherited", "--small")
        image = capture.read()
        second_point = center(second)
        assert near(pixel(image, second_point), scaled(original, 0.5)), pixel(image, second_point)
        own(second, 0.6)
        image = capture.read()
        assert near(pixel(image, second_point), scaled(original, 0.6))
        # A corner of the larger window remains visible behind the small one.
        size, x, y = first["geometry"].split("+")
        first_corner = (int(x) + 35, int(y) + 90)
        assert near(pixel(image, first_corner), scaled(original, 0.75))
        print("PASS: new windows inherit; two own filters never stack", flush=True)

        third_process, third = fixture("Lumen overview inherited", "--small")
        image = capture.read()
        assert near(pixel(image, center(third)), scaled(original, 0.5))
        overview(True)
        time.sleep(0.5)
        image = capture.read()
        image.savev(str(args.output / "overview.png"), "png", [], [])
        assert color_count(image, scaled(original, 0.75)) > 2000, "Own Overview clone changed color"
        assert color_count(image, scaled(original, 0.6)) > 1000, "Second Overview clone changed color"
        assert color_count(image, scaled(original, 0.5)) > 1000, "Inherited Overview clone changed color"
        assert color_count(image, scaled(original, 0.375)) < 1000, "Overview double-applied global"
        assert color_count(image, scaled(original, 0.25)) < 1000, "Inherited Overview clone filtered twice"
        overview(False)
        print("PASS: Overview clones preserve their source filters", flush=True)
        third_process.terminate()
        third_process.wait(timeout=5)
        second_process.terminate()
        second_process.wait(timeout=5)
        wait(lambda: all(w["id"] != second["id"] for w in call("windows")))
        call("clear", id=None)
        call("system_clear")
        underlying = capture.read()
        transparent_process, transparent = fixture("Lumen transparent", "--small", "--transparent")
        point = center(transparent)
        before = capture.read()
        before_rgb, beneath = pixel(before, point), pixel(underlying, point)
        assert not near(before_rgb, original), "Transparent fixture did not change the scene"
        global_filter(0.5)
        own(transparent, 0.75)
        image = capture.read()
        expected = tuple(0.75 * c - 0.125 * b for c, b in zip(before_rgb, beneath))
        assert near(pixel(image, point), expected), (pixel(image, point), expected, before_rgb, beneath)
        image.savev(str(args.output / "transparent-override.png"), "png", [], [])
        transparent_process.terminate()
        transparent_process.wait(timeout=5)
        wait(lambda: all(w["id"] != transparent["id"] for w in call("windows")))
        print("PASS: transparent own surface blends over globally filtered content", flush=True)
        call("system_clear")
        own(first, 0.75)
        global_filter(0.5)
        restored = capture.read()
        assert near(pixel(restored, first_point), scaled(original, 0.75))
        call("clear", id=None)
        call("system_clear")
        restored = capture.read()
        assert near(pixel(restored, first_point), original)
        print("PASS: reverse activation order and reset restore the right pixels", flush=True)
        first_process.terminate()
        first_process.wait(timeout=5)
        full_process, full = fixture("Lumen fullscreen", "--fullscreen")
        full_point = center(full)
        full_baseline = capture.read()
        full_rgb = pixel(full_baseline, full_point)
        assert near(full_rgb, original), full_rgb
        global_filter(0.5)
        own(full, 0.75)
        image = capture.read()
        assert near(pixel(image, full_point), scaled(original, 0.75))
        call("clear", id=full["id"])
        image = capture.read()
        assert near(pixel(image, full_point), scaled(original, 0.5))
        call("system_enabled", enabled=False, trial=0)
        image = capture.read()
        assert near(pixel(image, full_point), original)
        call("system_enabled", enabled=True, trial=1)
        image = capture.read()
        assert near(pixel(image, full_point), scaled(original, 0.5))
        wait(lambda: not call("system_state")["active"])
        image = capture.read()
        assert near(pixel(image, full_point), original)
        print("PASS: fullscreen override, pause/resume and expiry restore the pixels", flush=True)
finally:
    try:
        overview(False)
        call("clear", id=None)
        call("system_clear")
    finally:
        for process in reversed(processes):
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)
