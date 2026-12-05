"""Exercise the real SNI menu on GNOME; requires the panel, tray and AT-SPI."""
import json
import time

import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib

Atspi.init()
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)


def dbus(dest, path, interface, method, params=None):
    return bus.call_sync(dest, path, interface, method, params, None,
                         Gio.DBusCallFlags.NONE, 3000, None).unpack()


def api(op, **fields):
    return json.loads(dbus("io.github.lumen.Gnome", "/io/github/lumen/Gnome",
        "io.github.lumen.Gnome", "Request",
        GLib.Variant("(s)", (json.dumps(dict(op=op, **fields)),)))[0])


def wait(check, seconds=5):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            if value := check():
                return value
        except GLib.Error:
            pass
        time.sleep(0.1)
    raise AssertionError("Condition not reached")


def find_tray():
    items = dbus("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher",
        "org.freedesktop.DBus.Properties", "Get",
        GLib.Variant("(ss)", ("org.kde.StatusNotifierWatcher", "RegisteredStatusNotifierItems")))[0]
    for item in items:
        dest, separator, path = item.partition("/")
        path = "/" + path if separator else "/StatusNotifierItem"
        name = dbus(dest, path, "org.freedesktop.DBus.Properties", "Get",
                    GLib.Variant("(ss)", ("org.kde.StatusNotifierItem", "Id")))[0]
        if name == "lumen":
            return dest
    return None


tray = wait(find_tray)


def menu():
    dbus(tray, "/MenuBar", "com.canonical.dbusmenu", "AboutToShow", GLib.Variant("(i)", (0,)))
    layout = dbus(tray, "/MenuBar", "com.canonical.dbusmenu", "GetLayout",
                  GLib.Variant("(iias)", (0, -1, [])))[1]
    return {entry[1].get("label", ""): entry[0] for entry in layout[2]}


def item(labels):
    return next((value for label, value in menu().items() if label in labels), None)


def click(item_id):
    dbus(tray, "/MenuBar", "com.canonical.dbusmenu", "Event",
          GLib.Variant("(isvu)", (item_id, "clicked", GLib.Variant("i", 0), 0)))


def trial_controls():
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
    return "Tieni" in names and "Annulla" in names


assert not api("system_state")["preset"], "Do not replace an existing global configuration"
try:
    api("system_apply", preset="custom", params=[0.8, 1, 1, 0], trial=0)
    click(wait(lambda: item({"Sospendi il filtro di sistema", "Pause system filter"})))
    paused = wait(lambda: state if not (state := api("system_state"))["active"] else None)
    assert paused["preset"] == "custom"
    print("PASS: tray suspends immediately and retains parameters", flush=True)
    click(wait(lambda: item({"Riattiva filtro di sistema…", "Resume system filter…"})))
    resumed = wait(lambda: state if (state := api("system_state"))["active"]
                   and not state["confirmed"] else None)
    assert 0 < resumed["remaining_ms"] <= 6000
    wait(trial_controls)
    assert sum(w["class"] == "lumen-panel" for w in api("windows")) == 1
    manage = wait(lambda: item({"Apri Lumen per gestire la prova", "Open Lumen to manage trial"}))
    before = api("system_state")["remaining_ms"]
    click(manage)
    assert api("system_state")["remaining_ms"] <= before
    print("PASS: tray resumes with visible trial controls, one panel and no timer restart", flush=True)
finally:
    api("system_revert")
    api("system_clear")
