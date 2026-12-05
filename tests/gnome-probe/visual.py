"""Host-side pixel checks; requires virsh, Pillow and SSH key/control-socket access.

Start fixture.py in the guest first. Window trials use 75% RGB, the global
trial uses 50%; combined must preserve 75% on the overridden window.
"""
import argparse
import ast
import json
from pathlib import Path
import shlex
import subprocess
import time

from PIL import Image

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--ssh", required=True, help="user@guest")
parser.add_argument("--domain", required=True, help="libvirt domain")
parser.add_argument("--output", required=True, type=Path)
parser.add_argument("--control-path", help="existing SSH control socket")
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)
ssh = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"]
if args.control_path:
    ssh += ["-S", args.control_path]
ssh.append(args.ssh)
bus = "io.github.lumen.RenderingProbe"


def remote(command):
    return subprocess.check_output(ssh + [command], text=True, timeout=15).strip()


def call(method, *parameters):
    command = ("export XDG_RUNTIME_DIR=/run/user/$(id -u); "
               'export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"; ' +
               shlex.join(["gdbus", "call", "--session", "--dest", bus,
                           "--object-path", "/io/github/lumen/RenderingProbe",
                           "--method", f"{bus}.{method}", "--", *parameters]))
    result = ast.literal_eval(remote(command))
    return json.loads(result[0]) if result else None


def capture(name):
    time.sleep(0.3)
    path = args.output / f"{name}.png"
    subprocess.run(["virsh", "--connect", "qemu:///system", "screenshot",
                    args.domain, str(path)], check=True, capture_output=True, timeout=10)
    with Image.open(path) as image:
        return image.convert("RGB")


def scaled(actual, original, factor):
    return all(abs(a - b * factor) <= 4 for a, b in zip(actual, original))


report = {}
try:
    call("Reset")
    window = next(w for w in call("ListWindows") if w["title"] == "Lumen GNOME probe")
    rect = window["rect"]
    baseline = capture("baseline")
    points = {"window": (rect["x"] + rect["width"] // 2, rect["y"] + rect["height"] // 2)}
    if not window["fullscreen"]:
        points["wallpaper"] = (baseline.width // 10, baseline.height * 4 // 5)
        # A fixed system-status glyph, not the clock that can change mid-test.
        points["shell"] = max(
            ((x, y) for x in range(baseline.width - 70, baseline.width)
             for y in range(2, 28)),
            key=lambda point: sum(baseline.getpixel(point)))
    originals = {key: baseline.getpixel(point) for key, point in points.items()}
    assert min(originals["window"]) > 40, originals
    for mode in ("window", "global", "combined", "combined-reversed"):
        call("Reset")
        if mode in ("global", "combined"):
            call("StartGlobal")
        if mode in ("window", "combined", "combined-reversed"):
            call("StartWindow", window["id"])
        if mode == "combined-reversed":
            call("StartGlobal")
        image = capture(mode)
        assert call("GetState")["trials"], "Trial expired before capture"
        pixels = {key: image.getpixel(point) for key, point in points.items()}
        report[mode] = pixels
        for key, original in originals.items():
            factor = 0.75 if mode != "global" and key == "window" else 0.5
            if mode == "window" and key != "window":
                factor = 1
            assert scaled(pixels[key], original, factor), (mode, key, pixels[key], original, factor)
        print(f"PASS: {mode}: {pixels}", flush=True)
    # Actual pixels must recover, not only the reported state.
    time.sleep(6.2)
    assert call("GetState") == {"trials": [], "unredirect_blocked": False}
    restored = capture("expired")
    for key, point in points.items():
        assert scaled(restored.getpixel(point), originals[key], 1), key
    print("PASS: pixels restore after trial expiry", flush=True)
    if not window["fullscreen"]:
        for first, survivor in (("window", "global"), ("global", "window")):
            call("Reset")
            call("StartWindow", window["id"]) if first == "window" else call("StartGlobal")
            time.sleep(3)
            call("StartWindow", window["id"]) if survivor == "window" else call("StartGlobal")
            time.sleep(3.3)
            image = capture(f"expired-{first}")
            state = call("GetState")
            assert [trial["target"] for trial in state["trials"]] == [survivor], state
            for key, point in points.items():
                factor = 0.5 if survivor == "global" else (0.75 if key == "window" else 1)
                assert scaled(image.getpixel(point), originals[key], factor), (first, key)
            print(f"PASS: {first} expires, {survivor} remains correct", flush=True)
        call("Reset")
    call("StartGlobal")
    remote("export XDG_RUNTIME_DIR=/run/user/$(id -u); "
           'export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"; '
           "gnome-extensions disable lumen-probe@lumen")
    restored = capture("disabled")
    for key, point in points.items():
        assert scaled(restored.getpixel(point), originals[key], 1), key
    print("PASS: disabling the extension restores pixels", flush=True)
finally:
    remote("export XDG_RUNTIME_DIR=/run/user/$(id -u); "
           'export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"; '
           "gnome-extensions enable lumen-probe@lumen")
    call("Reset")
    (args.output / "pixels.json").write_text(json.dumps(report, indent=2) + "\n")
