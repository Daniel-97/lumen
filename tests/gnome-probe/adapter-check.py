"""Run inside GNOME 51 with lumen@lumen enabled; no panel or libvirt needed."""
import json
from pathlib import Path
import subprocess
import time

from gi.repository import Gio, GLib

BUS = "io.github.lumen.Gnome"
proxy = Gio.DBusProxy.new_for_bus_sync(
    Gio.BusType.SESSION, Gio.DBusProxyFlags.DO_NOT_AUTO_START,
    None, BUS, "/io/github/lumen/Gnome", BUS, None)


def call(op, **fields):
    payload = json.dumps(dict(op=op, **fields))
    result = proxy.call_sync("Request", GLib.Variant("(s)", (payload,)),
                             Gio.DBusCallFlags.NONE, 3000, None).unpack()
    return json.loads(result[0])


def wait(check, seconds=8):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if value := check():
            return value
        time.sleep(0.1)
    raise AssertionError("Condition not reached")


hello = call("hello")
assert hello["version"] == 2 and hello["system"] is True
assert "custom" in hello["presets"] and "crt" not in hello["presets"]
assert call("filters") == [], "Run this check without existing user filters"
assert not call("system_state")["preset"], "Run this check without a saved global filter"
fixture = subprocess.Popen(["python3", str(Path(__file__).with_name("fixture.py"))])
try:
    call("clear", id=None)
    window = wait(lambda: next((w for w in call("windows")
                               if w["title"] == "Lumen GNOME probe"), None))
    args = dict(id=window["id"], preset="custom", params=[0.7, 1.1, 0.8, 0.2], trial=1)
    for changed in (dict(params=[100, 1, 1, 0]), dict(preset="crt"),
                    dict(trial=-1), dict(id="old-session:123")):
        try:
            call("apply", **(args | changed))
        except GLib.Error:
            pass
        else:
            raise AssertionError(f"Invalid operation accepted: {changed}")
    assert call("filters") == []
    call("apply", **args)
    assert call("filters")[0]["params"] == args["params"]
    # A refresh must not restart or confirm a running trial.
    call("update", id=args["id"], params=[0.8, 1, 1, 0], trial=0)
    wait(lambda: call("filters") == [])
    print("PASS: parameter validation and independent trial expiry", flush=True)
    for preset in hello["presets"]:
        call("apply", **(args | dict(preset=preset)))
        # Give Shell a frame to compile the shader.
        time.sleep(0.15)
        assert call("filters")[0]["preset"] == preset
    call("confirm", id=args["id"])
    time.sleep(1.2)
    assert len(call("filters")) == 1
    print("PASS: supported presets and confirmation", flush=True)
    call("update", id=args["id"], params=[0.9, 1, 1, 0], trial=1)
    wait(lambda: call("filters") == [])
    print("PASS: editing a confirmed custom filter arms a new trial", flush=True)
    call("apply", **args)
    fixture.terminate()
    fixture.wait(timeout=5)
    wait(lambda: call("filters") == [])
    print("PASS: filtered window destruction cleans up", flush=True)
    call("system_apply", preset="night", params=[1, 1, 1, 0], trial=0)
    baseline = call("system_state")
    call("system_apply", preset="invert", params=[1, 1, 1, 0], trial=1)
    wait(lambda: call("system_state") == baseline)
    call("system_revert")
    assert call("system_state") == baseline
    print("PASS: global expiry and late revert preserve confirmed state", flush=True)
    call("system_apply", preset="invert", params=[1, 1, 1, 0], trial=6)
    call("system_apply", preset="custom", params=[0.6, 1, 1, 0], trial=6)
    call("system_revert")
    assert call("system_state") == baseline
    call("system_enabled", enabled=False, trial=0)
    paused = call("system_state")
    assert not paused["active"] and paused["preset"] == "night"
    call("system_enabled", enabled=True, trial=1)
    wait(lambda: call("system_state") == paused)
    print("PASS: chained trials and resume expiry restore the original state", flush=True)
    call("system_apply", preset="custom", params=[0.8, 1, 1, 0], trial=0)
    call("system_update", params=[0.7, 1, 1, 0], trial=1)
    first = call("system_state")
    assert not first["confirmed"] and 0 < first["remaining_ms"] <= 1000
    call("system_update", params=[0.6, 1, 1, 0], trial=0)
    assert call("system_state")["remaining_ms"] <= first["remaining_ms"]
    call("system_confirm")
    time.sleep(1.2)
    assert call("system_state")["params"] == [0.6, 1, 1, 0]
    assert call("system_state")["confirmed"]
    print("PASS: global custom refresh preserves timer; confirmation cancels it", flush=True)
    state = call("system_state")
    for changed in (dict(enabled="false", trial=0), dict(enabled=True, trial=-1)):
        try:
            call("system_enabled", **changed)
        except GLib.Error:
            pass
        else:
            raise AssertionError("Invalid system operation accepted")
    assert call("system_state") == state
finally:
    if fixture.poll() is None:
        fixture.terminate()
        fixture.wait(timeout=5)
    if proxy.get_name_owner():
        call("clear", id=None)
        call("system_clear")
