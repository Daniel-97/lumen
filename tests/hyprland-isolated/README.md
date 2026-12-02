# Lumen end-to-end test (isolated Hyprland)

Checks the panel, plugin and CLI inside a throwaway compositor. Nothing is
applied to your real session, and no screenshots are saved.

## What you need

- a user session with `dbus-run-session`, `gjs`, AT-SPI (`at-spi2-registryd`)
  and `hyprctl` from Hyprland on `PATH`;
- the plugin built against headers matching the Hyprland you run:
  `LUMEN_HYPRLAND_HEADERS=... scripts/install-hyprland-plugin.sh --build`;
- the binaries in `target/debug` (`cargo build --workspace`);
- a tools directory with the third-party pieces, which are **not** committed:

```text
<tools>/usr/bin/sway            # headless wlroots compositor
<tools>/usr/lib64               # its shared libraries
<tools>/usr/bin/wtype           # keyboard injection
<tools>/sway-xdg-version.so     # LD_PRELOAD that relaxes xdg-version checks
<tools>/solid-window            # built from solid-window.c
```

`sway` must run headless (`WLR_BACKENDS=headless`); `solid-window` is a tiny
Wayland client that paints one colour and is compiled from source:

```bash
cc solid-window.c -o <tools>/solid-window $(pkg-config --cflags --libs wayland-client)
```

`wtype` and `sway` come from distribution packages; extract them into the
tools directory or install them system-wide and symlink them there.

## Run

```bash
LUMEN_ISOLATED_TOOLS=/path/to/tools \
  dbus-run-session -- python3 tests/hyprland-isolated/check.py "$PWD"
```

The script writes logs and the isolated `HOME` under a temporary directory
(override with `LUMEN_ISOLATED_RUNTIME`). It never touches your real
`~/.config/lumen` or your running compositor.

## What it covers

- trial expiry, confirmation and late revert for window and system filters;
- the panel: window targeting on launch, preset save/apply/delete, language
  switch, keyboard focus and retry after a plugin disconnect;
- sidebar collapse/expand, compact window selection without applying filters,
  width restoration, keyboard resizing and search reopening;
- All/With filter views, excluding inherited effects and retaining the target
  and filtered icons when the sidebar is collapsed;
- Auto/Light/Dark theme switching with in-memory pixel checks and preference
  persistence across a panel restart;
- keyboard-contained help, visible trial targets, compact filter context,
  collapsible calibration with a persistent replacement warning, and a full
  32-preset library with stable layout and keyboard access to the last preset;
- pixel checks for the global filter, including a fullscreen window;
- direct-scanout blocker bookkeeping and plugin unload/reload.
