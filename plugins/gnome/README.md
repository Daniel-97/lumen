# GNOME 51 integration

The experimental `lumen@lumen` extension connects the **real Lumen panel** to
GNOME Shell through the versioned session D-Bus API `io.github.lumen.Gnome`.
It supports window and global presets, custom brightness/contrast/saturation/warmth,
saved presets, six-second trials, confirmation, reset and pause/resume.

CRT is deliberately not exposed yet. AppIndicator
is only required for the optional tray, not for the Lumen extension itself.

## Install the real integration

Build/install the panel with `scripts/install.sh`, then copy the extension:

```bash
mkdir -p ~/.local/share/gnome-shell/extensions
cp -R plugins/gnome/lumen@lumen ~/.local/share/gnome-shell/extensions/
```

Log out and back in so GNOME discovers the extension (and reloads its JavaScript
after updates). Then run, as the graphical-session user:

```bash
gnome-extensions disable lumen-probe@lumen  # only if the old probe was installed
gnome-extensions enable lumen@lumen
lumen-panel
```

The panel now appears in the application launcher as **Lumen**. If the extension
is absent, disabled or incompatible, the panel opens with an error and Retry.
No unsafe Shell mode or arbitrary JavaScript evaluation is required.

## Current guarantees and limits

- GNOME **51 only** is declared supported.
- The extension and adapter use protocol **2** (extension version **3+** includes
  the session-generation handshake); update both and log out/in
  when upgrading the extension's JavaScript.
- Window IDs include an extension-instance UUID; stale IDs cannot target a
  different window after an extension reload.
- Requests are size-bounded and validate presets, parameters and trial duration.
- Presets: Neutral, Night, Ultra dark, Reading, Lift shadows, Invert, Comic,
  Custom. Custom uses shader uniforms instead of recompiling on every slider event.
- Timers run inside the extension. Closing/crashing the panel cannot leave a
  trial applied. For windows, cancellation/expiry removes the filter, matching
  the current panel's window-trial behavior.
- Locking removes all live effects, timers and compositor inhibitors, and
  unexports the API as before. Confirmed filters are kept only in the extension's
  memory and restored on unlock. Original window actors must still exist;
  closed/replaced windows are never retargeted. IDs remain stable across a lock.
  A separate session generation cancels queued slider edits before they can
  recreate an unconfirmed trial after unlocking.
- Window trials are discarded at lock. A global trial rolls back to its
  pre-trial confirmed configuration, including a paused global preset.
  No trial is confirmed or restarted automatically.
- Manual disabling while unlocked, logging out and restarting GNOME Shell still
  clear the filters. There is no on-disk session persistence or lock-screen
  extension privilege. The panel reconnects after unlock without requiring Retry.
- The global filter preserves its configuration when paused. Resume starts the
  panel's normal six-second trial, including from the tray. Cancel/expiry
  restores the complete pre-trial global state, even across a chain of presets.
- Global effects are applied to disjoint scene branches. Window actors receive
  either their own filter or the global one, never both. Overview clones inherit
  their source actor's effect and are excluded from parent effects.
- Effects preserve alpha and hold a balanced compositor-unredirect inhibitor
  while filtered windows exist. Real-GPU/direct-scanout performance remains untested.
- Global filtering uses per-surface composition, not a hardware output color
  transform. Nonlinear presets over translucent surfaces need not match another
  compositor pixel-for-pixel. ICC/Night Light settings are not modified.
- Separate popup surfaces, multi-monitor/scaling and interactions with other
  graphical extensions still need further testing before broader support.

The Fedora 45 / GNOME 51 VM passed `adapter-check.py`: input rejection, all
advertised presets, parameter updates, independent expiry, confirmation and
window destruction, global rollback, timer refresh and pause/resume. `panel-check.py`
exercised the real Slint panel through AT-SPI: Night → Cancel, Night → Keep,
Reset, global confirmation/pause/resume and Settings, on a Text Editor document.
`tray-check.py` verifies immediate suspension, resuming with visible trial controls
in the existing panel, and managing a trial without restarting its timer.

`system-visual.py` measures actual pixels with a temporary native Mutter/PipeWire
screen recording: two own filters over a global one, newly opened windows,
own/inherited Overview clones, a semitransparent surface and fullscreen.
It also verifies the pixels after pause, resume expiry and reset. The recording
indicator is visible; an idle inhibitor exists only while capturing and both
are released on exit. No SPICE connection or unsafe Shell mode is needed.

```bash
gjs -m tests/gnome-probe/filters-test.js
gjs -m tests/gnome-probe/system-test.js
gjs -m tests/gnome-probe/session-test.js
# In the VM, copy fixture.py and adapter-check.py together:
python3 adapter-check.py
# With the panel and supplied notes fixture selected, and AT-SPI enabled:
python3 panel-check.py
# With the tray also running and AT-SPI enabled:
python3 tray-check.py
# In a disposable VM, with the panel running and AT-SPI enabled:
# This explicitly locks/unlocks the current user's seat0 session via logind.
python3 lock-check.py
# In the unlocked VM, copy capture.py and system-visual.py beside fixture.py:
python3 system-visual.py --output ~/lumen-gnome-global-captures
```

The visual check requires GStreamer (GstApp/GstVideo introspection and
`pipewiresrc`), GTK 4/Cairo for the fixture and GdkPixbuf. Test scripts require
a clean filter state and remove their temporary filters/windows on exit.
`lock-check.py` additionally verifies confirmed restoration, canceled trials,
windows closed while locked, paused configuration, stable IDs, automatic panel
recovery and manual extension disable semantics.

## Earlier rendering probe

`lumen-probe@lumen` is **not the GNOME adapter**. It is a disposable-VM experiment to check
Clutter/Cogl rendering before connecting GNOME to `FilterBackend`.
It is kept for isolated global-composition experiments. Never enable the probe
and the real Lumen extension together: their effects would stack.

The extension exposes only six-second trials with fixed RGB multipliers:
75% for a window, 50% for the global filter. Distinct values make accidental
stacking or loss of the window override visible in pixel checks.
There is no confirmation, permanent filter, arbitrary shader input or code
execution API. Trials expire inside GNOME Shell even if the caller exits.
Reset, disabling the extension and entering the locked session remove effects.
Window destruction cancels its trial. Each active set of trials holds one
balanced compositor unredirect inhibitor.

## Install in the VM

Copy `lumen-probe@lumen/` to
`~/.local/share/gnome-shell/extensions/lumen-probe@lumen/`, then log out and
back in so GNOME discovers it. Enable as the desktop user:

```bash
gnome-extensions enable lumen-probe@lumen
```

Only GNOME 51 is declared supported. Use a disposable VM: extension code runs
inside GNOME Shell, so mistakes can disrupt the graphical session.

## Run checks

Copy `tests/gnome-probe/{fixture,check}.py` together into the VM. They require
Python GObject introspection, GTK 4 and Cairo bindings. From SSH into the same
user as the unlocked graphical session:

```bash
export XDG_RUNTIME_DIR="/run/user/$(id -u)"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
# Use the display name from `systemctl --user show-environment`.
export WAYLAND_DISPLAY=wayland-0
python3 check.py
```

The script checks input rejection, six-second expiry, simultaneous trials,
reset and window-close cleanup. It does **not** prove visible rendering.
For that, capture the VM display from the host (e.g. `virsh screenshot`) and
compare the fixture, wallpaper and panel before/during/after a trial.

## Probe API

Session bus name/interface: `io.github.lumen.RenderingProbe`.
Object path: `/io/github/lumen/RenderingProbe`.

| Method | Purpose |
|---|---|
| `ListWindows() → s` | JSON array with session-local window IDs and geometry |
| `StartWindow(s)` | Dim one window for six seconds; replace the prior window trial |
| `StartGlobal()` | Dim the scene for six seconds, excluding the overridden window |
| `Reset()` | Remove all probe effects immediately |
| `GetState() → s` | JSON trials, remaining milliseconds and inhibitor state |

For example:

```bash
gdbus call --session --dest io.github.lumen.RenderingProbe \
  --object-path /io/github/lumen/RenderingProbe \
  --method io.github.lumen.RenderingProbe.StartGlobal
```

The diagnostic JSON is not a proposed production protocol.

## Measured result (Fedora 45 / GNOME Shell 51.0)

The probe was tested in the `fedora-gnome` libvirt VM:

| Check | Result |
|---|---|
| Window-only effect | Fixture RGB `(204,153,102)` becomes `(153,115,76)`; wallpaper and Shell glyph stay unchanged |
| Global effect | Fixture, wallpaper and Shell glyph are halved |
| Both effects, either activation order | Fixture stays `(153,115,76)`; wallpaper and Shell glyph are halved |
| Fullscreen fixture | Window override remains correct in either activation order |
| One trial expires before the other | The surviving global/window effect remains correct |
| Trial expiry | State and sampled pixels return to baseline |
| Disable while filtered | Sampled pixels return to baseline |
| Window closes during trial | Trial and our unredirect inhibitor are removed |
| Invalid/stale window IDs | Rejected without starting a trial |

The initial parent shader double-applied. The current probe instead attaches
global effects to disjoint scene branches that do not contain the overridden
window. It updates that partition when the scene changes and restores the
parent effect when the override ends. `scene-test.js` exercises insertion,
reparenting and a missing override without loading GNOME Shell.

The current override was measured on the normal desktop and fullscreen.
This establishes rendering feasibility for linear dimming, **not production
parity with Hyprland**. Filtering separate branches can differ from filtering
the final composed image for nonlinear/spatial presets and transparency.
Overview clones need separate investigation. Do not select this probe as a
panel backend yet.

The host-side pixel check is reproducible with a fixture already open in the VM:

```bash
# Requires virsh, Pillow, SSH access and the GNOME extension enabled.
python3 tests/gnome-probe/visual.py \
  --ssh user@guest --domain fedora-gnome --output /path/to/captures
```

For the fullscreen test, start `fixture.py --fullscreen` instead. Optional
`--control-path` reuses an existing SSH control socket. The script resets
trials and temporarily disables/re-enables the probe; it leaves no active filter.
Captures and pixel measurements are saved outside the repository.
The latest VM measurements used its read-only SPICE framebuffer because new
host libvirt screenshot connections were timing out during authorization.

Run the scene partition self-check locally:

```bash
gjs -m tests/gnome-probe/scene-test.js
```

## Known limits / experiments still required

- Validate transparency, popup surfaces, Overview clones,
  multi-monitor/scaling, lock/unlock and interaction with Night Light.
- A VM demonstrates basic rendering, not real-GPU performance or direct scanout.
- The pointer may be rendered outside the filtered scene.
- No preset library, persistence, CLI, tray or panel integration is added.

To disable and clean up effects:

```bash
gnome-extensions disable lumen-probe@lumen
```
