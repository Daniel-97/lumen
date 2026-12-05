"""GNOME panel smoke test: select the supplied Lumen notes fixture first.

Requires the panel, lumen@lumen, AT-SPI enabled, and lumen-gnome-notes.txt open.
No screenshots, input injection or libvirt/SPICE connection is used.
"""
import atexit
import json
import subprocess
import time

import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib

Atspi.init()
proxy = Gio.DBusProxy.new_for_bus_sync(
    Gio.BusType.SESSION, Gio.DBusProxyFlags.DO_NOT_AUTO_START, None,
    "io.github.lumen.Gnome", "/io/github/lumen/Gnome", "io.github.lumen.Gnome", None)


def call(op, **fields):
    result = proxy.call_sync("Request", GLib.Variant("(s)", (json.dumps(dict(op=op, **fields)),)),
                             Gio.DBusCallFlags.NONE, 3000, None).unpack()
    return json.loads(result[0])

def filters():
    return call("filters")


def nodes():
    desktop = Atspi.get_desktop(0)
    app = next(desktop.get_child_at_index(i) for i in range(desktop.get_child_count())
               if desktop.get_child_at_index(i).get_name() == "lumen-panel")

    def walk(node):
        yield node
        for i in range(node.get_child_count()):
            child = node.get_child_at_index(i)
            if child:
                yield from walk(child)
    return list(walk(app))


def click(name):
    def action():
        button = next((node for node in nodes()
                       if node.get_role() == Atspi.Role.PUSH_BUTTON and node.get_name() == name), None)
        return button is not None and button.get_action_iface().do_action(0)
    wait(action)


def wait(check, seconds=5):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            if value := check():
                return value
        except (GLib.Error, StopIteration):
            # AccessKit replaces accessible nodes while synchronizing a trial.
            pass
        time.sleep(0.1)
    raise AssertionError("Condition not reached")


assert not filters(), "Do not replace an existing filter during a smoke test"
assert not call("system_state")["preset"], "Do not replace a saved global filter"

def cleanup():
    # These checks start with no filters; failures must not leave a confirmed one.
    if proxy.get_name_owner():
        call("clear", id=None)
        call("system_clear")

atexit.register(cleanup)
wait(lambda: any("lumen-gnome-notes.txt" in node.get_name() for node in nodes()))
wait(lambda: any(node.get_role() == Atspi.Role.PUSH_BUTTON and node.get_name() == "Tutto il sistema"
                     for node in nodes()))
click("Notte")
applied = wait(filters)
assert len(applied) == 1 and applied[0]["class"] == "org.gnome.TextEditor", applied
assert applied[0]["preset"] == "night", applied
wait(lambda: any(node.get_name() == "Annulla" for node in nodes()))
click("Annulla")
wait(lambda: not filters())
print("PASS: real panel starts and cancels a trial on Text Editor", flush=True)
click("Notte")
wait(filters)
wait(lambda: any(node.get_name() == "Tieni" for node in nodes()))
click("Tieni")
time.sleep(6.5)
assert len(filters()) == 1
click("Rimuovi il filtro dalla finestra selezionata")
wait(lambda: not filters())
print("PASS: confirmation survives expiry; Reset removes the filter", flush=True)
click("Tutto il sistema")
click("Notte")
wait(lambda: any(node.get_name() == "Annulla" for node in nodes()))
click("Tieni")
wait(lambda: any(node.get_name() == "Sospendi il filtro di sistema" for node in nodes()))
click("Sospendi il filtro di sistema")
wait(lambda: any(node.get_name() == "Riattiva il filtro di sistema" for node in nodes()))
click("Riattiva il filtro di sistema")
wait(lambda: any(node.get_name() == "Annulla" for node in nodes()))
click("Annulla")
wait(lambda: any(node.get_name() == "Riattiva il filtro di sistema" for node in nodes()))
click("Rimuovi l'effetto di sistema")
print("PASS: global confirmation, pause/resume trial and rollback in the panel", flush=True)
click("Impostazioni")
wait(lambda: any(node.get_name() == "Mostra icona nella tray" for node in nodes()))
click("Chiudi")
print("PASS: settings dialog remains available on GNOME", flush=True)
try:
    subprocess.run(["gnome-extensions", "disable", "lumen@lumen"], check=True)
    wait(lambda: any(node.get_name() == "Riprova" for node in nodes()), seconds=10)
finally:
    subprocess.run(["gnome-extensions", "enable", "lumen@lumen"], check=True)
wait(lambda: not any(node.get_name() == "Riprova" for node in nodes()), seconds=10)
print("PASS: missing extension shows Retry; enabling it restores the panel automatically", flush=True)
