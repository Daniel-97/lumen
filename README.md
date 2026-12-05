# Lumen

![CI](https://github.com/Daniel-97/lumen/actions/workflows/ci.yml/badge.svg)

Lumen makes your screen easier on the eyes. It dims displays, warms the
colors at night, and can apply a visual filter to a single window or to the
whole desktop — with a short trial before any change is kept.

| Reading preset on a PDF | Custom adjustments for a text editor |
|:---:|:---:|
| [![Lumen in light mode with the Reading preset applied to Field guide.pdf](docs/screenshots/panel-light.png)](docs/screenshots/panel-light.png) | [![Lumen in dark mode with brightness set to 85% and warmth to +0.20 for Meeting notes.txt](docs/screenshots/panel-dark.png)](docs/screenshots/panel-dark.png) |

## What it does

- **Brightness** — lowers the backlight where the hardware allows it, and
  dims in software when it does not.
- **Color** — adjusts color temperature, contrast and saturation.
- **Per-window filters** — night, reading, inverted, CRT and comic looks, or
  your own saved settings, applied to one window only.
- **Whole desktop** — the same filters over every window, wallpaper and panel.
- **Cinema / E-reader** — capture a window or the screen, filter it, and show
  it full screen.
- **Saved presets** — keep your own adjustments under a name and reuse them.

Every change runs as a trial: if you do not confirm it, Lumen restores what
was there before. Closing a window or crashing a client never leaves a filter
stuck.

## Two ways to use it

- `lumen-cli` — scripts, key bindings and a small background daemon.
- `lumen-panel` — a graphical panel to pick a window, preview and adjust
  filters, with mouse or keyboard.

### Optional tray icon

Lumen can keep a StatusNotifierItem in the desktop tray. A click on the icon
opens the panel; the menu shows the system filter state and one shortcut to
pause it or to resume it with the usual six-second trial. The icon never
becomes a second panel.

Enable **Show tray icon** in Settings. Lumen writes
`~/.config/autostart/lumen-tray.desktop` and starts the resident icon at once;
disabling removes the entry and stops the icon. Neither action changes filters.

A StatusNotifierItem host is required: KDE Plasma and most panels provide one,
GNOME needs the AppIndicator extension, and Waybar needs its `tray` module.
Without a host Lumen works normally.

```bash
lumen-panel --tray                 # run the resident icon directly
lumen-panel --resume-system-trial  # open the panel and start the system trial
```

## Modularity

Lumen is built as independent layers:

| Layer | Role |
|---|---|
| `lumen-core` | Pure logic: color math, dimming plans, limits. No desktop code. |
| `lumen-linux` | Linux adapters: backlight, DDC/CI, Wayland, Hyprland. |
| `lumen-wayland` | Small Wayland client: gamma, overlays, screen capture. |
| `lumen-gpu` | GPU filters for the Cinema / E-reader mode. |
| `lumen-cli` | Command line, daemon and failsafe trials. |
| `lumen-panel` | Slint desktop panel. |
| `plugins/hyprland` | Hyprland plugin for per-window filters. |

The core never depends on a specific desktop. Each desktop is supported by
its own adapter, so adding one does not change the rest.

## Desktop support

| Desktop | Status |
|---|---|
| **Hyprland** | **Supported** — per-window filters, global filter, panel, CLI. |
| wlroots compositors (Sway, labwc, River) | Partial — display-wide dimming, gamma and overlay; no per-window filters. |
| KDE Plasma (KWin) | Not started — planned as a KWin effect with a D-Bus bridge. |
| **GNOME 51 (Mutter)** | **Experimental** — panel, per-window and global filters via the Lumen Shell extension; CRT is not implemented yet. |
| X11 desktops | Not planned — Lumen targets Wayland. |
| macOS / Windows | Not planned. |

## Requirements

- Linux with Wayland.
- A supported desktop: Hyprland, or GNOME 51 with the experimental extension.
- Optional: `ddcutil` for external monitors, Hyprland headers to build the
  plugin.

CI builds, lints and tests the Rust workspace. The Hyprland plugin is built
locally against the headers of the compositor you run, so it is not part of CI;
see `plugins/hyprland/README.md`.

## Install

```bash
scripts/install.sh            # build, install CLI + panel and the user service
scripts/install.sh --enable   # also start the daemon at login
scripts/install.sh --uninstall
```

Binaries go to `~/.local/bin` (override with `LUMEN_BIN_DIR`). The daemon is a
`systemd --user` service; brightness trials rely on it.
Installation also adds **Lumen** to the application menu, with its logo.
The launcher and icon live under `$XDG_DATA_HOME` (normally `~/.local/share`)
and are removed by `--uninstall`. On Hyprland, use your launcher's desktop-app
mode, such as `wofi --show drun`, rather than searching only executable names.

Build and try without installing:

```bash
cargo build --release
./target/release/lumen-cli probe
./target/release/lumen-panel
```

See `crates/lumen-panel/README.md`, `plugins/hyprland/README.md` and
`plugins/gnome/README.md` for desktop integration details; `ARCHITECTURE.md`
describes the project structure.
