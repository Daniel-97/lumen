import json
import os
import re
from pathlib import Path
import signal
import socket
import subprocess
import sys
import time


root = Path(__file__).parent
repo = Path(sys.argv[1])
plugin = repo / "plugins/hyprland/lumen-hyprland/lumen-hyprland.so"
# Third-party binaries are not committed: point this at a directory holding
# usr/bin/sway, usr/lib64, sway-xdg-version.so, usr/bin/wtype and solid-window.
tools = Path(os.environ.get("LUMEN_ISOLATED_TOOLS", root))
import tempfile
# Keep it short: Hyprland's UNIX socket path must fit in 108 bytes.
runtime = Path(os.environ.get("LUMEN_ISOLATED_RUNTIME",
                             tempfile.mkdtemp(prefix="li-", dir="/tmp")))
runtime.mkdir(mode=0o700, exist_ok=True)
home = runtime / "home"
home.mkdir(exist_ok=True)
(home / ".config").mkdir(exist_ok=True)
config = runtime / "hyprland.lua"
config.write_text(
    'hl.config({ misc = { disable_hyprland_logo = true }, xwayland = { enabled = false } })\n'
)
env = dict(os.environ)
for name in ("HYPRLAND_INSTANCE_SIGNATURE", "DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "NOTIFY_SOCKET"):
    env.pop(name, None)
env.update(XDG_RUNTIME_DIR=str(runtime), HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"), LANGUAGE="it")
pref = home / ".config/lumen/language"
theme_pref = home / ".config/lumen/theme"
pref.unlink(missing_ok=True)
theme_pref.unlink(missing_ok=True)
(home / ".config/lumen/presets.json").unlink(missing_ok=True)
processes = []


def start(name, args, overrides):
    with (runtime / f"{name}.log").open("w") as log:
        process = subprocess.Popen(args, env={**env, **overrides}, stdout=log, stderr=subprocess.STDOUT)
    processes.append(process)
    return process


def wait_until(check, process, seconds=8):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline and process.poll() is None:
        if result := check():
            return result
        time.sleep(0.05)
    raise AssertionError(f"Not ready; PID {process.pid}, exit {process.poll()}")


def raw_ctl(*args):
    return subprocess.check_output(["hyprctl", *args], env=env, timeout=3, text=True, stderr=subprocess.DEVNULL).strip("\n")


def ctl(*args, expected=None):
    value = raw_ctl(*args)
    if expected is not None:
        assert value == expected, (args, value)
    return value


def status():
    tag, active, confirmed, preset, params, ttl = ctl("lumen", "system", "status").split("\t")
    assert tag == "lumen-system"
    return (int(active), int(confirmed), preset, params, int(ttl))


def system(*args, expected=None):
    return ctl("lumen", "system", *args, expected=expected)


try:
    sway_config = runtime / "sway.conf"
    sway_config.write_text("xwayland disable\n")
    parent = start("sway", [tools / "usr/bin/sway", "-c", sway_config],
                   {"LD_LIBRARY_PATH": str(tools / "usr/lib64"), "WLR_BACKENDS": "headless",
                    "LD_PRELOAD": str(tools / "sway-xdg-version.so"),
                    "WLR_RENDERER": "gles2", "WLR_RENDER_DRM_DEVICE": "/dev/dri/renderD128"})
    parent_socket = wait_until(lambda: next((path.name for path in runtime.glob("wayland-*") if path.is_socket()), None), parent)
    child = start("hyprland", ["Hyprland", "--config", config],
                  {"WAYLAND_DISPLAY": parent_socket, "AQ_DRM_DEVICES": "/dev/null"})

    def isolated_instance():
        instances = raw_ctl("instances", "-j")
        if not instances.startswith("["):
            return None
        return next((entry for entry in json.loads(instances)
                     if entry["pid"] == child.pid), None)

    instance = wait_until(isolated_instance, child)
    env["HYPRLAND_INSTANCE_SIGNATURE"] = instance["instance"]
    env["WAYLAND_DISPLAY"] = instance["wl_socket"]
    a11y_socket = runtime / "a11y"
    env["AT_SPI_BUS_ADDRESS"] = f"unix:path={a11y_socket}"
    a11y_bus = start("a11y-bus", ["dbus-daemon", "--session", "--nofork", "--address", env["AT_SPI_BUS_ADDRESS"]], {})
    wait_until(a11y_socket.is_socket, a11y_bus)
    start("a11y-registry", ["/usr/libexec/at-spi2-registryd"], {})
    subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus",
                    "--method", "org.freedesktop.DBus.Properties.Set", "org.a11y.Status", "IsEnabled", "<true>"],
                   env=env, check=True, capture_output=True, timeout=5)
    assert json.loads(ctl("monitors", "-j")), "Expected a nested output"
    ctl("plugin", "load", str(plugin), expected="ok")

    system("set", "night", "0")
    baseline = status()
    assert baseline == (1, 1, "night", "", 0), baseline
    system("revert")
    assert status() == baseline
    system("set", "invert", "1")
    assert status()[0:3] == (1, 0, "invert")
    time.sleep(1.2)
    assert status() == baseline
    system("revert")
    assert status() == baseline
    print("Expiry restores confirmed state; late revert is harmless.", flush=True)

    system("set", "custom", "0", "1", "1", "1", "0")
    baseline = status()
    system("params", "0.80", "1", "1", "0")
    first = status()
    assert first[:3] == (1, 0, "custom") and list(map(float, first[3].split())) == [0.8, 1, 1, 0] and 14000 <= first[4] <= 15000, first
    time.sleep(0.15)
    system("params", "0.90", "1", "1", "0")
    assert status()[4] < first[4]
    system("params", "0.90", "1", "1", "0", "1")
    time.sleep(1.2)
    assert status() == baseline
    print("First parameter update arms a timer; following updates keep it unless explicitly restarted.", flush=True)

    system("set", "invert", "8")
    system("confirm", expected="lumen: system confirmed")
    system("revert")
    assert status() == (1, 1, "invert", "", 0)
    system("set", "night", "8")
    system("set", "custom", "0")
    system("revert")
    assert status()[:3] == (1, 1, "custom")
    system("set", "invert", "8")
    system("revert")
    assert status()[:3] == (1, 1, "custom")
    system("off")
    system("on", "1")
    time.sleep(1.2)
    assert status()[:3] == (0, 1, "custom")
    print("Confirm, immediate apply, explicit revert and off/on preserve the right state.", flush=True)

    panel = start("panel", [repo / "target/debug/lumen-panel"], {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})

    def panel_window():
        return next((client for client in json.loads(ctl("clients", "-j"))
                     if client.get("class") == "lumen-panel"), None)

    def fit_panel(width=1010, height=670):
        # Tiling may ignore Slint's minimum size on this small nested output.
        if not panel_window()["floating"]:
            ctl("dispatch", 'hl.dsp.window.float({ action = "set", window = hl.get_window("class:lumen-panel") })', expected="ok")
        ctl("dispatch", f'hl.dsp.window.resize({{ x = {width}, y = {height}, window = hl.get_window("class:lumen-panel") }})', expected="ok")
        wait_until(lambda: abs(panel_window()["size"][0] - width) <= 2, panel)

    window = wait_until(panel_window, panel)
    address = window["address"]
    ctl("lumen", "set", address, "night", "1", expected="lumen: filter applied")
    time.sleep(1.2)
    ctl("lumen", "list", expected="lumen: no active filters")
    ctl("lumen", "set", address, "night", "6", expected="lumen: filter applied")
    system("set", "invert", "1")
    panel.send_signal(signal.SIGKILL)
    panel.wait(3)
    time.sleep(1.2)
    assert status()[:3] == (0, 1, "custom")
    print("Window trial expires; global rollback still runs after killing the panel.", flush=True)

    for action in ("expiry", "confirm", "revert", "off", "running"):
        system("set", "night", "1" if action == "expiry" else "8")
        if action == "expiry":
            time.sleep(1.2)
        elif action != "running":
            system(action)
        ctl("plugin", "unload", str(plugin), expected="ok")
        time.sleep(0.2)
        assert child.poll() is None
        ctl("plugin", "load", str(plugin), expected="ok")
        assert status() == (0, 1, "", "", 0)
    print("Unload/reload succeeds after expiry, confirm, revert, off and while a trial runs.", flush=True)

    replacement_panel = start("panel-reopened", [repo / "target/debug/lumen-panel"],
                              {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})
    window = wait_until(panel_window, replacement_panel)
    ctl("lumen", "set", window["address"], "night", "8", expected="lumen: filter applied")
    assert "night" in ctl("lumen", "list")
    ctl("plugin", "unload", str(plugin), expected="ok")
    time.sleep(0.5)
    assert child.poll() is None
    print("Unload with a mapped window and live window timer succeeds.", flush=True)

    ctl("plugin", "load", str(plugin), expected="ok")
    system("screen-shader", expected="lumen-screen-shader\t")
    fixtures = root / "shader samples"
    shader_dir = runtime / "shader samples"
    shader_dir.mkdir(exist_ok=True)
    for fixture in fixtures.glob("*.frag"):
        (shader_dir / fixture.name).write_text(fixture.read_text())
    shader = shader_dir / "vibrancy.frag"
    original = """#version 300 es
precision mediump float;
in vec2 v_texcoord;
layout(location = 0) out vec4 fragColor;
uniform sampler2D tex;
const float SAT   = 1.40;
const float CONTR = 1.04;
const float WARM  = 0.00;
void main() { fragColor = texture(tex, v_texcoord); }
"""
    shader.write_text(original)

    def configure_shader(relative):
        config.write_text(
            'hl.config({ misc = { disable_hyprland_logo = true }, xwayland = { enabled = false }, animations = { enabled = false }, '
            f'decoration = {{ screen_shader = "{relative}" }} }})\n'
        )
        ctl("reload", expected="ok")

    configure_shader("shader samples/vibrancy.frag")
    system("screen-shader", expected=f"lumen-screen-shader\t{shader}")
    system("set", "night", "6")
    system("screen-shader", expected=f"lumen-screen-shader\t{shader}")
    system("revert")
    print("Configured shader query resolves relative paths and is independent of Lumen trials.", flush=True)

    def accessibility(action="list"):
        tree = subprocess.check_output(["gjs", str(root / "calibration-ui.js"), action], env=env, text=True, timeout=5)
        (runtime / "accessibility-tree.log").write_text(tree)
        return tree

    wait_until(lambda: "Selected system" in accessibility("select"), replacement_panel)
    wait_until(lambda: "Selected system" in accessibility("Mostra taratura del desktop"), replacement_panel)
    wait_until(lambda: "Saturazione 1,40 · Contrasto 1,04 · Temperatura neutra" in accessibility(), replacement_panel)
    shader.write_text(original.replace("1.40", "1.25").replace("0.00", "-0.15"))
    wait_until(lambda: "Saturazione 1,25 · Contrasto 1,04 · Temperatura -0,15" in accessibility(), replacement_panel)
    (shader_dir / "other shader.frag").write_text(original)
    configure_shader("shader samples/other shader.frag")
    wait_until(lambda: "other shader.frag" in accessibility(), replacement_panel)
    configure_shader("")
    wait_until(lambda: "Nessuna taratura esterna segnalata" in accessibility(), replacement_panel)
    print("Panel shows calibration, refreshes changed values, and handles unknown/missing shaders.", flush=True)

    replacement_panel.terminate()
    replacement_panel.wait(5)
    for name, rgb in (("red", "1.0, 0.0, 0.0"), ("green", "0.0, 1.0, 0.0")):
        (shader_dir / f"{name}.frag").write_text(
            "#version 300 es\nprecision mediump float;\nlayout(location = 0) out vec4 fragColor;\n"
            f"void main() {{ fragColor = vec4({rgb}, 1.0); }}\n"
        )

    def center_pixel(point=None):
        # Capture the outer headless compositor: its input is Hyprland's
        # already-filtered output. Keep the PPM entirely in memory.
        data = subprocess.check_output(["grim", "-t", "ppm", "-"], timeout=3,
                                       env={**env, "WAYLAND_DISPLAY": parent_socket})
        encoding, size, maximum, pixels = data.split(b"\n", 3)
        assert encoding == b"P6" and maximum == b"255"
        width, height = (int(field) for field in size.split())
        x, y = point if point else (width // 2, height // 2)
        offset = 3 * (y * width + x)
        return tuple(pixels[offset:offset + 3])

    def is_red(rgb):
        red, green, blue = rgb
        return red > 230 and green < 20 and blue < 20

    def is_green(rgb):
        red, green, blue = rgb
        return red < 20 and green > 230 and blue < 20

    def is_inverted(rgb):
        return min(rgb) > 200

    configure_shader("shader samples/red.frag")
    red = wait_until(lambda: rgb if is_red(rgb := center_pixel()) else None, child)
    system("set", "invert", "8")
    inverted = wait_until(lambda: rgb if is_inverted(rgb := center_pixel()) else None, child)
    configure_shader("shader samples/green.frag")
    time.sleep(0.3)
    after_reload = center_pixel()
    assert is_inverted(after_reload) and status()[:3] == (1, 0, "invert"), (red, inverted, after_reload, status())
    system("off")
    green = wait_until(lambda: rgb if is_green(rgb := center_pixel()) else None, child)
    print(f"Rendered pixels: baseline {red}, Lumen {inverted}, after reload {after_reload}, after off {green}.", flush=True)

    system("set", "invert", "1")
    wait_until(lambda: rgb if is_inverted(rgb := center_pixel()) else None, child)
    configure_shader("shader samples/red.frag")
    wait_until(lambda: rgb if is_red(rgb := center_pixel()) else None, child)
    assert status()[:2] == (0, 1)
    system("set", "invert", "0")
    wait_until(lambda: rgb if is_inverted(rgb := center_pixel()) else None, child)
    ctl("plugin", "unload", str(plugin), expected="ok")
    wait_until(lambda: rgb if is_red(rgb := center_pixel()) else None, child)
    print("Expiry and unload also restore the most recently configured shader on screen.", flush=True)

    configure_shader("")
    ctl("plugin", "load", str(plugin), expected="ok")

    def client(name):
        return next((entry for entry in json.loads(ctl("clients", "-j")) if entry["class"] == name), None)

    floating = start("floating", [tools / "solid-window", "lumen-float", "00ff00"], {})
    wait_until(lambda: client("lumen-float"), floating)
    ctl("dispatch", 'hl.dsp.window.float({ action = "set", window = hl.get_window("class:lumen-float") })', expected="ok")
    ctl("dispatch", 'hl.dsp.window.resize({ x = 225, y = 145, window = hl.get_window("class:lumen-float") })', expected="ok")
    ctl("dispatch", 'hl.dsp.window.move({ x = 190, y = 100, relative = false, window = hl.get_window("class:lumen-float") })', expected="ok")
    tiled = start("tiled", [tools / "solid-window", "lumen-tile", "ff0000"], {})
    tile = wait_until(lambda: client("lumen-tile"), tiled)
    float_window = client("lumen-float")
    assert float_window["floating"] and not tile["floating"]
    x, y = float_window["at"]
    w, h = float_window["size"]
    sample_in_overlap = (x + w // 3, y + h // 3)
    tile_x, tile_y = tile["at"]
    assert tile_x < sample_in_overlap[0] < tile_x + tile["size"][0] and tile_y < sample_in_overlap[1] < tile_y + tile["size"][1], (tile, float_window)
    scale = json.loads(ctl('monitors', '-j'))[0]['scale']
    overlap = tuple(int(value * scale) for value in sample_in_overlap)
    tiled_only = (int((tile_x + 35) * scale), int((tile_y + 35) * scale))
    time.sleep(0.5)
    print(f"Overlap fixture: {overlap} {center_pixel(overlap)}, tile-only {tiled_only} {center_pixel(tiled_only)}, {tile}, {float_window}, {ctl('monitors', '-j')}", flush=True)
    wait_until(lambda: is_green(center_pixel(overlap)) and is_red(center_pixel(tiled_only)), child)

    def near(point, rgb):
        return max(abs(actual - expected) for actual, expected in zip(center_pixel(point), rgb)) < 14

    system("set", "invert", "0")
    ctl("lumen", "set", tile["address"], "custom", "0", "1", "1", "1", "0", expected="lumen: filter applied")
    wait_until(lambda: near(overlap, (255, 0, 255)) and near(tiled_only, (255, 0, 0)), child)
    print("Filtered tiled window beneath inheriting floating window: overlap receives global only.", flush=True)
    ctl("lumen", "clear", tile["address"], expected="lumen: cleared")
    ctl("lumen", "set", float_window["address"], "custom", "0", "1", "1", "1", "0", expected="lumen: filter applied")
    wait_until(lambda: near(overlap, (0, 255, 0)) and near(tiled_only, (0, 255, 255)), child)
    print("Filtered floating window above inheriting tiled window: overlap receives its own filter only.", flush=True)

    configure_shader("shader samples/red.frag")
    system("off")
    wait_until(lambda: is_red(center_pixel(overlap)) and is_red(center_pixel(tiled_only)), child)
    for args in (("neutral", "0"), ("custom", "0", "1", "1", "1", "0")):
        system("set", *args)
        time.sleep(0.25)
        assert status()[:3] == (1, 1, args[0])
        assert is_red(center_pixel(overlap)) and is_red(center_pixel(tiled_only)), args
    print("Both neutral presets preserve the visible native screen shader.", flush=True)

    system("clear")
    # Keep the sidebar list usable before testing its rows on the small nested output.
    ctl("eval", 'hl.monitor({ output = "WAYLAND-1", scale = "1" })')
    ctl("dispatch", 'hl.dsp.focus({ window = hl.get_window("class:lumen-float") })', expected="ok")
    panel = start("panel-system-toggle", [repo / "target/debug/lumen-panel"],
                  {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})
    wait_until(panel_window, panel)
    ctl("dispatch", 'hl.dsp.window.float({ action = "set", window = hl.get_window("class:lumen-panel") })', expected="ok")
    ctl("dispatch", 'hl.dsp.window.resize({ x = 1010, y = 670, window = hl.get_window("class:lumen-panel") })', expected="ok")
    wait_until(lambda: "label: Float — lumen-float\n" in accessibility(), panel)

    def reopen_panel():
        subprocess.run([repo / "target/debug/lumen-panel"], env=env, check=True, timeout=5)

    system("set", "night", "30")
    wait_until(lambda: "button: Tieni" in accessibility(), panel)
    ctl("dispatch", 'hl.dsp.focus({ window = hl.get_window("class:lumen-tile") })', expected="ok")
    time.sleep(2.2)
    assert "label: Float — lumen-float\n" in accessibility()
    reopen_panel()
    wait_until(lambda: "label: Tile — lumen-tile\n" in accessibility(), panel)
    assert status()[:3] == (1, 0, "night"), status()
    ctl("dispatch", 'hl.dsp.focus({ window = hl.get_window("class:lumen-panel") })', expected="ok")
    reopen_panel()
    assert "label: Tile — lumen-tile\n" in accessibility()
    launcher = start("activation-launcher", [tools / "solid-window", "wofi", "000000"], {})
    wait_until(lambda: client("wofi"), launcher)
    ctl("dispatch", 'hl.dsp.focus({ window = hl.get_window("class:wofi") })', expected="ok")
    reopen_panel()
    wait_until(lambda: "label: Tile — lumen-tile\n" in accessibility(), panel)
    launcher.terminate()
    launcher.wait(3)
    system("clear")
    print("Activation selects the previous window on startup and reopen, preserves selection with panel focused, and leaves trials running.", flush=True)
    if os.environ.get("LUMEN_ACTIVATION_ONLY"):
        sys.exit(0)
    wait_until(lambda: "label: Tile — lumen-tile\n" in accessibility(), panel)
    ctl("lumen", "clear", expected="lumen: cleared")
    tree = wait_until(lambda: text if "Filtro proprio:" not in (text := accessibility())
                      and "Eredita dal sistema:" not in text
                      and "button: lumen-tile ·" in text else None, panel)
    assert "Nessun filtro Lumen" not in tree
    assert not re.search(r"^label: \d+x\d+\+-?\d+\+-?\d+$", tree, re.MULTILINE)
    assert "Desktop 1 ·" in tree
    system("set", "night", "0")
    wait_until(lambda: "Eredita dal sistema: Notte" in accessibility(), panel)
    for selected in (float_window, tile):
        ctl("lumen", "set", selected["address"], "invert", "0", expected="lumen: filter applied")
    wait_until(lambda: "Filtro proprio: Inverti colori · Dopo il reset: Notte (sistema)" in accessibility(), panel)
    system("clear")
    print("Selected window distinguishes none, inherited and own filters.", flush=True)
    wait_until(lambda: "Selected system" in accessibility("select"), panel)
    tree = wait_until(lambda: text if "label: Taratura del desktop\n" in (text := accessibility()) else None, panel)
    assert "Interruttore effetto di sistema" not in tree
    assert "button: Sospendi il filtro di sistema" not in tree
    assert "button: Riattiva il filtro di sistema" not in tree
    assert status() == (0, 1, "", "", 0)
    print("System sidebar row only selects the target; pause/resume is hidden without a saved configuration.", flush=True)

    ctl("lumen", "clear", float_window["address"], expected="lumen: cleared")
    system("set", "custom", "0", "1", "1", "1", "0")
    tree = wait_until(lambda: (text if "Nessun effetto (neutro)" in (text := accessibility()) else None), panel)
    assert "label: sistema\n" not in tree
    system("set", "night", "0")
    wait_until(lambda: "label: sistema\n" in accessibility(), panel)
    assert "sostituisce questa taratura" in accessibility()
    wait_until(lambda: "Selected system" in accessibility("Sospendi il filtro di sistema"), panel)
    wait_until(lambda: status() == (0, 1, "night", "", 0), child)
    wait_until(lambda: "label: sistema\n" not in accessibility(), panel)
    wait_until(lambda: "Selected system" in accessibility("Riattiva il filtro di sistema"), panel)
    trial = wait_until(lambda: current if (current := status())[:3] == (1, 0, "night") else None, child)
    assert 5000 <= trial[4] <= 6000, trial
    assert "label: su Tutto il sistema" in accessibility()
    wait_until(lambda: "Selected system" in accessibility("Sospendi il filtro di sistema"), panel)
    wait_until(lambda: status()[:3] == (0, 1, "night"), child)
    wait_until(lambda: "Selected system" in accessibility("Rimuovi tutti i filtri"), panel)
    wait_until(lambda: status() == (0, 1, "", "", 0), child)
    wait_until(lambda: "button: Sospendi il filtro di sistema" not in (tree := accessibility())
               and "button: Riattiva il filtro di sistema" not in tree, panel)
    print("Neutral settings hide inherited badges; a saved preset restarts a six-second trial and Reset removes it even when off.", flush=True)
    ctl("plugin", "unload", str(plugin), expected="ok")
    wait_until(lambda: "button: Riprova" in accessibility(), panel)
    assert "Selected system" in accessibility("Riprova")
    wait_until(lambda: "button: Riprova" not in accessibility(), panel)
    assert status() == (0, 1, "", "", 0)
    print("Idle disconnect shows retry; retry reloads plugin without reopening the panel.", flush=True)

    ctl("eval", 'hl.monitor({ output = "WAYLAND-1", scale = "1" })')
    ctl("dispatch", 'hl.dsp.window.resize({ x = 1010, y = 670, window = hl.get_window("class:lumen-panel") })', expected="ok")
    ctl("dispatch", 'hl.dsp.focus({ window = hl.get_window("class:lumen-panel") })', expected="ok")
    assert json.loads(ctl("activewindow", "-j"))["class"] == "lumen-panel"
    # Keep keyboard focus alive for the entire suite, including the final language checks.
    virtual_keyboard = start("virtual-keyboard", [tools / "usr/bin/wtype", "-M", "shift", "-m", "shift", "-s", "600000"], {})
    time.sleep(0.3)
    assert virtual_keyboard.poll() is None

    def key(name, mods=""):
        command = [tools / "usr/bin/wtype"]
        if mods:
            command.extend(["-M", mods.lower()])
        command.extend(["-s", "150", "-k", name, "-s", "150"])
        if mods:
            command.extend(["-m", mods.lower()])
        subprocess.run(command, env=env, check=True, timeout=3)
        time.sleep(0.13)

    def sidebar_width():
        prefix = "value: Larghezza barra laterale "
        return next((float(line[len(prefix):]) for line in accessibility().splitlines()
                     if line.startswith(prefix)), None)

    before_help_filters, before_help_system = ctl("lumen", "list"), status()
    wait_until(lambda: "Selected system" in accessibility("Aiuto"), panel)
    wait_until(lambda: "Usare Lumen" in accessibility(), panel)
    for _ in range(3):
        key("Tab")
        assert "focus: Chiudi" in accessibility()
    assert "luminosità 100%" in accessibility() or "luce 100%" in accessibility()
    key("Escape")
    wait_until(lambda: "Usare Lumen" not in accessibility() and "focus: Aiuto" in accessibility(), panel)
    assert ctl("lumen", "list") == before_help_filters and status() == before_help_system
    print("Help is keyboard-contained, closes with Escape, restores focus, and leaves filters unchanged.", flush=True)

    # Check repeated panel colors in memory, independent of native decorations and scale.
    def theme_color_count(color):
        image = subprocess.check_output(["grim", "-t", "ppm", "-"], timeout=3,
                                        env={**env, "WAYLAND_DISPLAY": parent_socket})
        return image.split(b"\n", 3)[3].count(bytes(color))

    configure_shader("")
    before_theme_filters, before_theme_system = ctl("lumen", "list"), status()
    def open_settings():
        tree = accessibility()
        if "button: Theme:" not in tree and "button: Tema:" not in tree:
            name = "Settings" if "button: Settings" in tree else "Impostazioni"
            wait_until(lambda: "Selected system" in accessibility(name), panel)

    open_settings()
    for action, label, code, color in (
        ("Tema: Auto", "Tema: Chiaro", "light", (245, 246, 248)),
        ("Tema: Chiaro", "Tema: Scuro", "dark", (18, 20, 25)),
        ("Tema: Scuro", "Tema: Auto", "auto", None),
        ("Tema: Auto", "Tema: Chiaro", "light", (245, 246, 248)),
    ):
        wait_until(lambda: "Selected system" in accessibility(label), panel)
        wait_until(lambda: theme_pref.is_file() and theme_pref.read_text().strip() == code
                   and f"button: {label}" in accessibility(), panel)
        if color is not None:
            key("Escape")
            try:
                wait_until(lambda: theme_color_count(color) > 500, panel)
            except AssertionError as error:
                raise AssertionError(f"{code} theme: expected repeated {color}, got "
                                     f"{theme_color_count(color)} pixels") from error
            open_settings()
    assert ctl("lumen", "list") == before_theme_filters and status() == before_theme_system
    assert "Le preferenze vengono salvate automaticamente." in accessibility()
    # Tab and Shift+Tab stay in the dialog; Escape returns to its launcher.
    for modifier in ("", "shift"):
        for _ in range(8):
            key("Tab", modifier)
            tree = accessibility()
            assert any(f"focus: {name}\n" in tree for name in (
                "Tema: Auto", "Tema: Chiaro", "Tema: Scuro", "Lingua",
                "Mostra icona nella tray", "Chiudi",
            )), tree
    key("Escape")
    wait_until(lambda: "focus: Impostazioni" in accessibility(), panel)
    configure_shader("shader samples/red.frag")
    print("Theme cycles Auto/Light/Dark, changes rendered colors, and persists without changing filters.", flush=True)

    def focus_sidebar_divider():
        wait_until(lambda: "Selected system" in accessibility("Comprimi barra laterale"), panel)
        wait_until(lambda: "button: Espandi barra laterale" in accessibility(), panel)
        wait_until(lambda: "Selected system" in accessibility("Espandi barra laterale"), panel)
        wait_until(lambda: "button: Comprimi barra laterale" in accessibility(), panel)
        for _ in range(35):
            key("Tab")
            if "focus: Larghezza barra laterale" in accessibility():
                return
        raise AssertionError("Sidebar divider not reached with Tab")

    wait_until(lambda: sidebar_width() is not None, panel)
    focus_sidebar_divider()
    original_width = sidebar_width()
    key("Right")
    wait_until(lambda: abs(sidebar_width() - (original_width + 16)) < 2, panel)
    key("Left")
    wait_until(lambda: abs(sidebar_width() - original_width) < 2, panel)
    key("Home")
    wait_until(lambda: abs(sidebar_width() - 224) < 2, panel)
    key("End")
    wider_sidebar = wait_until(lambda: value if (value := sidebar_width()) > original_width else None, panel)
    wait_until(lambda: "Selected system" in accessibility("Comprimi barra laterale"), panel)
    wait_until(lambda: "button: Espandi barra laterale" in accessibility(), panel)
    assert sidebar_width() is None
    collapsed_tree = accessibility()
    assert "label: Finestre\n" not in collapsed_tree
    assert "button: Tutto il sistema\n" in collapsed_tree
    before_filters = ctl("lumen", "list")
    before_system = status()
    wait_until(lambda: "Selected system" in accessibility("select"), panel)
    tree = wait_until(lambda: text if "label: Taratura del desktop\n" in (text := accessibility()) else None, panel)
    assert "button: Espandi barra laterale" in tree
    assert ctl("lumen", "list") == before_filters and status() == before_system
    for app, title in (("lumen-float", "Float"), ("lumen-tile", "Tile")):
        assert f"button: {app} ·" in collapsed_tree
        wait_until(lambda: "Selected system" in accessibility(f"~{app}"), panel)
        wait_until(lambda: f"label: {title} — {app}\n" in accessibility(), panel)
        assert "button: Espandi barra laterale" in accessibility()
    assert ctl("lumen", "list") == before_filters
    assert status() == before_system
    wait_until(lambda: "Selected system" in accessibility("Espandi barra laterale"), panel)
    wait_until(lambda: "button: Comprimi barra laterale" in accessibility(), panel)
    assert abs(sidebar_width() - wider_sidebar) < 2
    wait_until(lambda: "Selected system" in accessibility("Comprimi barra laterale"), panel)
    key("x")
    wait_until(lambda: "button: Comprimi barra laterale" in accessibility(), panel)
    key("Escape")
    focus_sidebar_divider()
    key("Home")
    for _ in range(6):
        key("Right")
    wait_until(lambda: abs(sidebar_width() - 320) < 2, panel)
    print("Sidebar collapses, restores its width, reopens for search, and resizes with keyboard limits.", flush=True)

    ctl("lumen", "set", float_window["address"], "custom", "0", "0.65", "1.25", "0.75", "-0.25",
        expected="lumen: filter applied")
    system("set", "night", "0")
    wait_until(lambda: "Selected system" in accessibility("~lumen-float"), panel)
    wait_until(lambda: "Filtro proprio: Personalizzato" in accessibility(), panel)
    tree = accessibility()
    assert "label: 65%" in tree, tree
    wait_until(lambda: "Selected system" in accessibility("~lumen-tile"), panel)
    wait_until(lambda: "Eredita dal sistema: Notte" in accessibility(), panel)
    tree = accessibility()
    assert "label: 100%" in tree and "value: Calore 0" in tree, tree
    assert status()[:3] == (1, 1, "night")
    assert "lumen-tile" not in ctl("lumen", "list")
    before_filters = ctl("lumen", "list")
    wait_until(lambda: "Selected system" in accessibility("Con filtro"), panel)
    tree = wait_until(lambda: text if "button: lumen-tile ·" not in (text := accessibility()) else None, panel)
    assert "button: lumen-float ·" in tree and "button: Tutto il sistema" in tree
    assert "label: Tile — lumen-tile\n" in tree
    wait_until(lambda: "Selected system" in accessibility("Comprimi barra laterale"), panel)
    tree = wait_until(lambda: text if "button: Espandi barra laterale" in (text := accessibility()) else None, panel)
    assert "button: lumen-float ·" in tree and "button: lumen-tile ·" not in tree
    assert "Solo finestre con un filtro proprio" in tree
    wait_until(lambda: "Selected system" in accessibility("Espandi barra laterale"), panel)
    wait_until(lambda: "Selected system" in accessibility("Tutte"), panel)
    wait_until(lambda: "button: lumen-tile ·" in accessibility(), panel)
    assert ctl("lumen", "list") == before_filters and status()[:3] == (1, 1, "night")
    print("All/With filter excludes inherited effects, preserves the target, and also filters collapsed icons.", flush=True)
    wait_until(lambda: "Selected system" in accessibility("~lumen-float"), panel)
    wait_until(lambda: "label: 65%" in accessibility(), panel)
    print("Switching targets reloads their own slider values without applying a filter.", flush=True)

    custom_reset = "Reset Personalizzato"
    wait_until(lambda: "Selected system" in accessibility(custom_reset), panel)
    tree = wait_until(lambda: value if "Eredita dal sistema: Notte" in (value := accessibility()) else None, panel)
    assert "label: 100%" in tree and "label: sistema\n" in tree
    ctl("lumen", "list", expected="lumen: no active filters")

    system("off")
    ctl("lumen", "set", float_window["address"], "custom", "0", "0.65", "1.25", "0.75", "-0.25",
        expected="lumen: filter applied")
    wait_until(lambda: "Filtro proprio: Personalizzato" in accessibility(), panel)
    wait_until(lambda: "Selected system" in accessibility(custom_reset), panel)
    tree = wait_until(lambda: value if "Filtro proprio:" not in (value := accessibility())
                      and "label: 100%" in value else None, panel)
    assert "Nessun filtro Lumen" not in tree
    assert "label: 100%" in tree and "label: sistema\n" not in tree
    ctl("lumen", "list", expected="lumen: no active filters")

    ctl("lumen", "set", float_window["address"], "night", "0", expected="lumen: filter applied")
    wait_until(lambda: "Filtro proprio: Notte" in accessibility(), panel)
    assert "passare a Personalizzato" in accessibility()
    wait_until(lambda: "Selected system" in accessibility(custom_reset), panel)
    assert "night" in ctl("lumen", "list")
    system("set", "night", "0")
    print("Custom Reset removes the badge and restores inheritance or no filter; other presets are preserved.", flush=True)

    system("set", "invert", "30")
    wait_until(lambda: "button: Tieni" in accessibility(), panel)
    key("F6")
    wait_until(lambda: "focus: Tieni" in accessibility(), panel)
    key("Tab")
    wait_until(lambda: "focus: Annulla" in accessibility(), panel)
    key("Return")
    wait_until(lambda: status()[:3] == (1, 1, "night"), child)
    system("set", "invert", "30")
    wait_until(lambda: "button: Tieni" in accessibility(), panel)
    key("F6")
    wait_until(lambda: "focus: Tieni" in accessibility(), panel)
    key("Return")
    wait_until(lambda: status()[:3] == (1, 1, "invert"), child)
    print("Keyboard Tab focus and Return cancel/keep the correct trial.", flush=True)

    def focus_language():
        open_settings()
        for _ in range(50):
            key("Tab")
            tree = accessibility()
            if "focus: Lingua" in tree or "focus: Language" in tree:
                return
        raise AssertionError("Language selector not reached with Tab")

    ctl("dispatch", 'hl.dsp.window.resize({ x = 860, y = 625, window = hl.get_window("class:lumen-panel") })', expected="ok")
    for _ in range(60):
        panels = [client for client in json.loads(ctl("clients", "-j"))
                  if client.get("class") == "lumen-panel"]
        if any(850 <= client["size"][0] <= 870 for client in panels):
            break
        time.sleep(0.1)
    else:
        raise AssertionError(f"Panel did not resize: {panels}")
    assert len(panels) == 1, panels
    # AT-SPI keyboard traversal can take over 30s on a loaded runner.
    system("set", "night", "120")
    wait_until(lambda: "button: Tieni" in accessibility(), panel)
    focus_language()
    key("Down")
    wait_until(lambda: pref.is_file() and pref.read_text().strip() == "it", panel)
    key("Down")
    wait_until(lambda: pref.is_file() and pref.read_text().strip() == "en", panel)
    tree = wait_until(lambda: text if "Lumen — window filters" in (text := accessibility()) else None, panel)
    assert all(text in tree for text in ("button: Whole system", "Own filter: Night", "button: Keep", "button: Cancel")), tree
    assert status()[:3] == (1, 0, "night")
    system("revert")
    key("Escape")
    panel.terminate()
    panel.wait(5)
    panel = start("panel-english", [repo / "target/debug/lumen-panel"], {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})
    wait_until(panel_window, panel)
    fit_panel()
    wait_until(lambda: "Lumen — window filters" in accessibility(), panel)
    open_settings()
    assert "button: Theme: Light" in accessibility()
    ctl("dispatch", 'hl.dsp.focus({ window = hl.get_window("class:lumen-panel") })', expected="ok")
    focus_language()
    key("Up")
    wait_until(lambda: "Lumen — filtri per finestra" in accessibility(), panel)
    key("Up")
    wait_until(lambda: pref.read_text().strip() == "system" and "Lumen — filtri per finestra" in accessibility(), panel)
    print("Language changes live, persists across restart, and follows system locale again when selected.", flush=True)
    key("Escape")

    # ------------------------------------------------- Saved preset library
    presets_path = home / ".config/lumen/presets.json"
    presets_path.unlink(missing_ok=True)
    system("clear")
    ctl("lumen", "clear", expected="lumen: cleared")
    ctl("dispatch", 'hl.dsp.focus({ window = hl.get_window("class:lumen-float") })', expected="ok")
    panel.terminate()
    panel.wait(5)
    panel = start("panel-presets-start", [repo / "target/debug/lumen-panel"],
                  {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})
    wait_until(panel_window, panel)
    fit_panel()
    ctl("lumen", "set", float_window["address"], "custom", "0", "0.80", "1.20", "0.70", "0.10",
        expected="lumen: filter applied")
    wait_until(lambda: "Filtro proprio: Personalizzato" in accessibility(), panel)

    def dialog_target(name):
        ctl("dispatch", 'hl.dsp.focus({ window = hl.get_window("class:lumen-panel") })', expected="ok")
        return wait_until(lambda: "Selected system" in accessibility(name), panel)

    def select_preset_tab(name):
        dialog_target("~" + name)

    select_preset_tab("I tuoi")
    wait_until(lambda: "Nessun preset salvato. Usa Salva preset in Personalizzato." in accessibility(), panel)
    select_preset_tab("Predefiniti")
    wait_until(lambda: "button: Notte" in accessibility(), panel)
    assert "button: Morbido" not in accessibility()

    def type_text(text):
        subprocess.run([tools / "usr/bin/wtype", text], env=env, check=True, timeout=3)
        time.sleep(0.15)

    def open_dialog():
        tree = accessibility()
        target = ("Save current settings as a preset"
                  if "Save current settings as a preset" in tree
                  else "Salva le impostazioni attuali come preset")
        assert target in tree, "preset button is not visible"
        dialog_target(target)
        wait_until(lambda: "Nome del preset" in accessibility() or "Preset name" in accessibility(), panel)

    assert "Salva le impostazioni attuali come preset" in accessibility()
    open_dialog()
    wait_until(lambda: "Nome del preset" in accessibility(), panel)
    type_text("Morbido")
    assert "Nessuna finestra corrisponde alla ricerca." not in accessibility()
    key("Return")
    wait_until(lambda: "button: Morbido" in accessibility(), panel)
    tree = accessibility()
    assert "button: Notte" not in tree, tree
    wait_until(lambda: presets_path.is_file(), panel)
    stored = json.loads(presets_path.read_text())
    assert stored["version"] == 1 and len(stored["presets"]) == 1, stored
    saved = stored["presets"][0]
    assert saved["id"] == "user:morbido" and saved["name"] == "Morbido", saved
    assert [saved[key] for key in ("brightness", "contrast", "saturation", "temperature")] == [0.8, 1.2, 0.7, 0.1], saved
    print("Panel saves the current custom values under a new name and persists them.", flush=True)

    dialog_target("Morbido")
    wait_until(lambda: "custom\t0.80 1.20 0.70 0.10" in ctl("lumen", "list"), child)
    wait_until(lambda: "Morbido · " in accessibility(), panel)
    ctl("lumen", "confirm", expected="lumen: confirmed")
    wait_until(lambda: "Filtro proprio: Morbido" in accessibility(), panel)
    assert "label: Morbido" in accessibility()
    print("Saved preset applies with a trial and shows its name in the badge and trial pill.", flush=True)

    system("clear")
    dialog_target("Tutto il sistema")
    dialog_target("Morbido")
    wait_until(lambda: status()[:3] == (1, 0, "custom"), child)
    wait_until(lambda: "Morbido · " in accessibility(), panel)
    system("confirm")
    wait_until(lambda: status()[:3] == (1, 1, "custom"), child)
    wait_until(lambda: "Morbido" in accessibility(), panel)
    print("Saved preset also applies to the whole system and keeps its name.", flush=True)

    panel.terminate()
    panel.wait(5)
    panel = start("panel-presets", [repo / "target/debug/lumen-panel"],
                  {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})
    wait_until(panel_window, panel)
    fit_panel()
    wait_until(lambda: "Selected system" in accessibility("~lumen-float"), panel)
    wait_until(lambda: "button: Notte" in accessibility(), panel)
    assert "button: Morbido" not in accessibility()
    select_preset_tab("I tuoi")
    wait_until(lambda: "button: Morbido" in accessibility(), panel)
    assert "button: Notte" not in accessibility()
    print("Saved presets survive a panel restart.", flush=True)

    open_dialog()
    type_text("Morbido")
    key("Return")
    wait_until(lambda: "Questo nome è già in uso." in accessibility(), panel)
    assert "Nome del preset" in accessibility()
    key("Escape")
    wait_until(lambda: "Nome del preset" not in accessibility(), panel)
    assert "Nessuna finestra corrisponde alla ricerca." not in accessibility()
    print("Duplicate names keep the dialog open with an error; typing never reaches the search field.", flush=True)

    fit_panel(860, 625)
    open_dialog()
    tree = wait_until(lambda: text if "Nome del preset" in (text := accessibility()) else None, panel)
    assert "button: Salva" in tree and "button: Annulla" in tree, tree
    key("Escape")
    wait_until(lambda: "Nome del preset" not in accessibility(), panel)

    delete_target = "Elimina preset Morbido"

    def open_delete_dialog():
        for _ in range(5):
            dialog_target(delete_target)
            time.sleep(0.3)
            if 'Eliminare "Morbido"?' in accessibility():
                return
        raise AssertionError(f"Delete dialog did not open: {accessibility()}")

    open_delete_dialog()
    assert "Il filtro resta applicato come Personalizzato." in accessibility()
    dialog_target("Annulla")
    wait_until(lambda: 'Eliminare "Morbido"?' not in accessibility(), panel)
    assert len(json.loads(presets_path.read_text())["presets"]) == 1

    open_delete_dialog()
    dialog_target("Elimina")
    wait_until(lambda: json.loads(presets_path.read_text())["presets"] == [], panel)
    wait_until(lambda: "button: Morbido" not in accessibility(), panel)
    wait_until(lambda: "Nessun preset salvato. Usa Salva preset in Personalizzato." in accessibility(), panel)
    assert status()[:3] == (1, 1, "custom")
    assert "label: Regolazioni personalizzate" in accessibility()
    print("Deleting a saved preset asks first, then keeps the active filter as Custom.", flush=True)

    focus_language()
    key("Down")
    key("Down")
    wait_until(lambda: pref.read_text().strip() == "en", panel)
    panel.terminate()
    panel.wait(5)
    panel = start("panel-presets-en", [repo / "target/debug/lumen-panel"],
                  {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})
    wait_until(panel_window, panel)
    fit_panel(860, 625)
    wait_until(lambda: "Selected system" in accessibility("~lumen-float"), panel)
    open_dialog()
    tree = wait_until(lambda: text if "Preset name" in (text := accessibility()) else None, panel)
    assert "Preset name" in tree and "button: Save" in tree, tree
    key("Escape")
    print("Preset dialog works in a narrow window and in English.", flush=True)

    # A full library must not push Custom down when switching preset groups.
    panel.terminate()
    panel.wait(5)
    presets_path.write_text(json.dumps({"version": 1, "presets": [
        {"id": f"user:fixture-{index}", "name": f"Fixture {index:02}",
         "brightness": round(0.5 + index / 100, 2), "contrast": 1.0, "saturation": 1.0, "temperature": 0.0}
        for index in range(32)
    ]}))
    panel = start("panel-full-library", [repo / "target/debug/lumen-panel"],
                  {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})
    wait_until(panel_window, panel)
    fit_panel()

    def custom_bounds():
        return next((json.loads(line[len("bounds: "):])
                     for line in accessibility("bounds:About custom adjustments").splitlines()
                     if line.startswith("bounds: ")), None)

    builtin_bounds = wait_until(custom_bounds, panel)
    dialog_target("~Yours")
    wait_until(lambda: "Yours (32)" in accessibility(), panel)
    saved_bounds = wait_until(custom_bounds, panel)
    assert abs(saved_bounds[1] - builtin_bounds[1]) <= 2, (builtin_bounds, saved_bounds)
    for _ in range(100):
        key("Tab")
        if "focus: Fixture 31\n" in accessibility():
            break
    else:
        raise AssertionError("Last preset is not keyboard-reachable")
    key("Return")
    wait_until(lambda: "Fixture 31 ·" in accessibility(), panel)
    print("A full 32-preset library remains reachable without changing the Custom section position.", flush=True)

    # ------------------------------------------------------- Optional tray
    autostart = home / ".config/autostart/lumen-tray.desktop"
    autostart.unlink(missing_ok=True)
    open_settings()
    wait_until(lambda: "check box: Show tray icon" in accessibility(), panel)

    def tray_processes():
        found = subprocess.run(["pgrep", "-f", "lumen-panel --tray"],
                               capture_output=True, text=True, timeout=3)
        isolated = []
        for pid in found.stdout.split():
            try:
                environment = Path(f"/proc/{pid}/environ").read_bytes().split(b"\0")
                if f"XDG_RUNTIME_DIR={runtime}".encode() in environment:
                    isolated.append(pid)
            except (FileNotFoundError, PermissionError):
                pass
        return isolated

    # The preference is the autostart entry, so the checkbox both writes it and
    # starts the resident icon immediately.
    wait_until(lambda: "Selected system" in accessibility("Show tray icon"), panel)
    wait_until(autostart.is_file, panel)
    entry = autostart.read_text()
    assert "Exec=\"" in entry and entry.count("--tray") == 1 and "\nHidden" not in entry, entry
    wait_until(tray_processes, panel)
    # A second resident process must exit at once instead of fighting the first.
    time.sleep(0.5)
    subprocess.run([repo / "target/debug/lumen-panel", "--tray"], env=env,
                   check=True, timeout=5)

    wait_until(lambda: "Selected system" in accessibility("Show tray icon"), panel)
    wait_until(lambda: not autostart.exists(), panel)
    wait_until(lambda: not tray_processes(), panel, seconds=8)
    print("Tray preference writes a quoted autostart entry, starts one icon and stops it when disabled.", flush=True)

    # Resume reuses the panel's normal trial, and the panel reports it over the
    # same socket the tray queries. Start without a pending preset trial:
    # activation must never replace one.
    panel.terminate()
    panel.wait(5)
    panel = start("panel-tray-resume", [repo / "target/debug/lumen-panel"],
                  {"LUMEN_HYPRLAND_PLUGIN": str(plugin), "WINIT_UNIX_BACKEND": "wayland"})
    wait_until(panel_window, panel)
    fit_panel()
    system("set", "night", "0")
    system("off")
    assert status()[:3] == (0, 1, "night"), status()
    open_settings()
    subprocess.run([repo / "target/debug/lumen-panel", "--resume-system-trial"], env=env,
                   check=True, timeout=5)
    trial = wait_until(lambda: current if (current := status())[:3] == (1, 0, "night") else None, panel)
    assert 5000 <= trial[4] <= 6000, trial
    wait_until(lambda: "Preferences are saved automatically." not in accessibility(), panel)

    def panel_trial_reported():
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(1)
            client.connect(str(runtime / "lumen/panel.sock"))
            client.sendall(b"trial?")
            client.shutdown(socket.SHUT_WR)
            return client.recv(1) == b"\x01"

    wait_until(panel_trial_reported, panel)
    system("revert")
    wait_until(lambda: status()[:3] == (0, 1, "night"), panel)
    wait_until(lambda: not panel_trial_reported(), panel)
    system("clear")
    print("Tray resume opens a six-second system trial and the panel reports pending trials.", flush=True)

    # ------------------------------------------------ Direct-scanout blocker
    panel.terminate()
    panel.wait(5)
    floating.terminate()
    floating.wait(3)
    ctl("dispatch", 'hl.dsp.window.fullscreen({ mode = "fullscreen", action = "set", window = hl.get_window("class:lumen-tile") })', expected="ok")
    wait_until(lambda: client("lumen-tile")["fullscreen"] != 0, child)

    def scanout_blockers():
        return int(ctl("lumen", "system", "debug").split("\t")[-1])

    system("set", "neutral", "0")
    time.sleep(0.4)
    assert scanout_blockers() == 0, scanout_blockers()
    system("set", "night", "0")
    wait_until(lambda: scanout_blockers() == 1, child)
    system("off")
    wait_until(lambda: scanout_blockers() == 0, child)
    system("set", "night", "0")
    wait_until(lambda: scanout_blockers() == 1, child)
    ctl("dispatch", 'hl.dsp.window.fullscreen({ mode = "fullscreen", action = "unset", window = hl.get_window("class:lumen-tile") })', expected="ok")
    wait_until(lambda: scanout_blockers() == 0, child)
    system("clear")

    ctl("dispatch", 'hl.dsp.window.fullscreen({ mode = "fullscreen", action = "set", window = hl.get_window("class:lumen-tile") })', expected="ok")
    wait_until(lambda: client("lumen-tile")["fullscreen"] != 0, child)

    def fullscreen_cyan():
        red, green, blue = center_pixel()
        return green > 230 and blue > 230 and red < 25

    system("set", "invert", "0")
    wait_until(fullscreen_cyan, child)
    system("off")
    wait_until(lambda: is_red(center_pixel()), child)

    system("set", "night", "0")
    wait_until(lambda: scanout_blockers() == 1, child)
    ctl("plugin", "unload", str(plugin), expected="ok")
    time.sleep(0.3)
    assert child.poll() is None
    ctl("plugin", "load", str(plugin), expected="ok")
    time.sleep(0.3)
    assert scanout_blockers() == 0
    ctl("dispatch", 'hl.dsp.window.fullscreen({ mode = "fullscreen", action = "unset", window = hl.get_window("class:lumen-tile") })', expected="ok")
    wait_until(lambda: scanout_blockers() == 0, child)

    # Reverse order: the global filter is already active when the window becomes
    # the fullscreen scanout candidate, so the blocker must still be installed.
    system("set", "night", "0")
    time.sleep(0.3)
    assert scanout_blockers() == 0, scanout_blockers()
    ctl("dispatch", 'hl.dsp.window.fullscreen({ mode = "fullscreen", action = "set", window = hl.get_window("class:lumen-tile") })', expected="ok")
    wait_until(lambda: scanout_blockers() == 1, child)
    ctl("dispatch", 'hl.dsp.window.fullscreen({ mode = "fullscreen", action = "unset", window = hl.get_window("class:lumen-tile") })', expected="ok")
    wait_until(lambda: scanout_blockers() == 0, child)
    system("clear")
    print("Global filter blocks direct scanout only while it has a visible effect.", flush=True)
finally:
    for process in reversed(processes):
        if process.poll() is not None:
            continue
        process.terminate()
        try:
            process.wait(5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
