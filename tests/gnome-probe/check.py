"""Run inside the unlocked GNOME VM, with its session D-Bus environment."""
import json
import subprocess
import time
from pathlib import Path

import gi

from gi.repository import Gio, GLib

BUS = "io.github.lumen.RenderingProbe"
proxy = Gio.DBusProxy.new_for_bus_sync(
    Gio.BusType.SESSION, Gio.DBusProxyFlags.DO_NOT_AUTO_START,
    None, BUS, "/io/github/lumen/RenderingProbe", BUS, None)


def call(method, params=None):
    result = proxy.call_sync(method, params, Gio.DBusCallFlags.NONE, 3000, None).unpack()
    return json.loads(result[0]) if result else None


def wait(check, seconds=10):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if value := check():
            return value
        time.sleep(0.1)
    raise AssertionError("Condition not reached")


def empty():
    state = call("GetState")
    return state == {"trials": [], "unredirect_blocked": False}


fixture = subprocess.Popen(["python3", str(Path(__file__).with_name("fixture.py"))])
try:
    call("Reset")
    assert empty()
    window = wait(lambda: next(
        (w for w in call("ListWindows") if w["title"] == "Lumen GNOME probe"), None))
    for identifier in ("not-an-id", "99999999999999999999"):
        try:
            call("StartWindow", GLib.Variant("(s)", (identifier,)))
        except GLib.Error:
            pass
        else:
            raise AssertionError("Invalid or stale window identifier accepted")
    assert empty()
    call("StartWindow", GLib.Variant("(s)", (window["id"],)))
    state = call("GetState")
    assert state["unredirect_blocked"] and len(state["trials"]) == 1, state
    assert 5000 < state["trials"][0]["remaining_ms"] <= 6000, state
    wait(empty, 8)
    print("PASS: window trial expires without a panel", flush=True)
    call("StartGlobal")
    assert call("GetState")["unredirect_blocked"]
    call("StartWindow", GLib.Variant("(s)", (window["id"],)))
    assert len(call("GetState")["trials"]) == 2
    inherited = subprocess.Popen([
        "python3", str(Path(__file__).with_name("fixture.py")),
        "--title", "Lumen GNOME inherited"])
    try:
        wait(lambda: any(w["title"] == "Lumen GNOME inherited" for w in call("ListWindows")))
        assert len(call("GetState")["trials"]) == 2
    finally:
        inherited.terminate()
        inherited.wait(timeout=5)
    call("Reset")
    assert empty()
    print("PASS: global/window trials reset together", flush=True)
    call("StartGlobal")
    call("StartWindow", GLib.Variant("(s)", (window["id"],)))
    fixture.terminate()
    fixture.wait(timeout=5)
    wait(lambda: [trial["target"] for trial in call("GetState")["trials"]] == ["global"])
    print("PASS: closing the overridden window preserves the global trial", flush=True)
    call("Reset")
    wait(empty)
    print("PASS: reset cleans up after scene changes", flush=True)
    call("StartGlobal")
    wait(empty, 8)
    print("PASS: global trial expires", flush=True)
finally:
    call("Reset")
    if fixture.poll() is None:
        fixture.terminate()
        fixture.wait(timeout=5)
