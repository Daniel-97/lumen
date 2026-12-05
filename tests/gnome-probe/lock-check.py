"""Real lock/unlock regression in a disposable GNOME VM, using its own logind session.

Requires a clean filter state and the actual panel running. No SPICE, screenshot,
Shell unsafe mode, password injection or persistent settings change is used.
"""
import json
import os
from pathlib import Path
import subprocess
import time

import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib

Atspi.init()
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
system_bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
BUS = "io.github.lumen.Gnome"
processes = []
locked_by_test = False


def dbus(connection, dest, path, interface, method, params=None):
    return connection.call_sync(dest, path, interface, method, params, None,
                                Gio.DBusCallFlags.NONE, 3000, None).unpack()


def api(op, **fields):
    return json.loads(dbus(bus, BUS, "/io/github/lumen/Gnome", BUS, "Request",
                           GLib.Variant("(s)", (json.dumps(dict(op=op, **fields)),)))[0])


def owner():
    return dbus(bus, "org.freedesktop.DBus", "/org/freedesktop/DBus",
                "org.freedesktop.DBus", "NameHasOwner", GLib.Variant("(s)", (BUS,)))[0]


def wait(check, seconds=10):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            if value := check():
                return value
        except GLib.Error:
            pass
        time.sleep(0.1)
    raise AssertionError("Condition not reached")


def fixture(title):
    process = subprocess.Popen(["python3", str(Path(__file__).with_name("fixture.py")),
                                "--title", title, "--small"])
    processes.append(process)
    window = wait(lambda: next((w for w in api("windows") if w["title"] == title), None))
    return process, window


def apply(window, trial=0):
    api("apply", id=window["id"], preset="custom", params=[0.75, 1, 1, 0], trial=trial)


def panel_recovered():
    desktop = Atspi.get_desktop(0)
    app = next((desktop.get_child_at_index(i) for i in range(desktop.get_child_count())
                if desktop.get_child_at_index(i).get_name() == "lumen-panel"), None)
    if not app:
        return False
    names = set()
    def walk(node):
        names.add(node.get_name())
        for i in range(node.get_child_count()):
            child = node.get_child_at_index(i)
            if child:
                walk(child)
    walk(app)
    return bool({"Impostazioni", "Settings"} & names) and "Riprova" not in names and "Retry" not in names


sessions = dbus(system_bus, "org.freedesktop.login1", "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager", "ListSessions")[0]
session = next(s[0] for s in sessions if s[1] == os.getuid() and s[3] == "seat0")
assert not api("filters") and not api("system_state")["preset"], "Do not replace user filters"


def cycle(close=None, locked_seconds=2.5):
    global locked_by_test
    generation = api("hello")["generation"]
    dbus(bus, "org.gnome.ScreenSaver", "/org/gnome/ScreenSaver",
          "org.gnome.ScreenSaver", "Lock")
    locked_by_test = True
    try:
        wait(lambda: dbus(bus, "org.gnome.ScreenSaver", "/org/gnome/ScreenSaver",
                          "org.gnome.ScreenSaver", "GetActive")[0])
        wait(lambda: not owner())
        # Give the already-running panel time to observe the unavailable backend.
        time.sleep(locked_seconds)
        if close:
            close.terminate()
            close.wait(timeout=5)
    finally:
        subprocess.run(["loginctl", "unlock-session", session], check=True, timeout=10)
        locked_by_test = False
    wait(owner)
    assert api("hello")["generation"] != generation
    wait(panel_recovered)


try:
    _, confirmed = fixture("Lumen lock confirmed")
    _, pending = fixture("Lumen lock pending")
    closing_process, closing = fixture("Lumen lock closing")
    apply(confirmed)
    apply(closing)
    api("system_apply", preset="custom", params=[0.8, 1, 1, 0.1], trial=0)
    baseline = api("system_state")
    apply(pending, 6)
    api("system_apply", preset="invert", params=[1, 1, 1, 0], trial=6)
    cycle(close=closing_process)
    filters = api("filters")
    assert len(filters) == 1 and filters[0]["id"] == confirmed["id"], filters
    assert filters[0]["params"] == [0.75, 1, 1, 0]
    assert api("system_state") == baseline
    assert all(w["id"] != closing["id"] for w in api("windows"))
    time.sleep(6.5)
    assert api("filters") == filters and api("system_state") == baseline
    print("PASS: confirmed window/global restored; trials and closed windows not restored", flush=True)
    api("system_enabled", enabled=False, trial=0)
    paused = api("system_state")
    api("system_enabled", enabled=True, trial=6)
    cycle()
    assert api("system_state") == paused and not paused["active"]
    assert api("filters")[0]["id"] == confirmed["id"]
    print("PASS: paused configuration and stable window IDs survive a second lock", flush=True)
    apply(pending, 6)
    api("system_enabled", enabled=True, trial=6)
    cycle(locked_seconds=0.1)
    assert api("system_state") == paused
    assert [f["id"] for f in api("filters")] == [confirmed["id"]]
    print("PASS: rapid lock/unlock also discards trials", flush=True)
    subprocess.run(["gnome-extensions", "disable", "lumen@lumen"], check=True)
    try:
        wait(lambda: not owner())
    finally:
        subprocess.run(["gnome-extensions", "enable", "lumen@lumen"], check=True)
    wait(owner)
    assert not api("filters") and not api("system_state")["preset"]
    assert next(w for w in api("windows") if w["title"] == confirmed["title"])["id"] != confirmed["id"]
    wait(panel_recovered)
    print("PASS: manual disable still clears filters; panel recovers without Retry", flush=True)
finally:
    for process in reversed(processes):
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
    if locked_by_test:
        subprocess.run(["loginctl", "unlock-session", session], check=True, timeout=10)
        wait(owner)
    if owner():
        api("clear", id=None)
        api("system_clear")
