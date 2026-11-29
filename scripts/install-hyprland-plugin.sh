#!/usr/bin/env bash
# Install/load the Hyprland Lumen plugin.
#
# Usage:
#   scripts/install-hyprland-plugin.sh [--install] [--build] [--load]
#   scripts/install-hyprland-plugin.sh --load
#   scripts/install-hyprland-plugin.sh --unload
#   scripts/install-hyprland-plugin.sh --uninstall
#   scripts/install-hyprland-plugin.sh --status
#
# The plugin must be built against the headers of the running Hyprland.
# Set LUMEN_HYPRLAND_HEADERS to the prefix containing share/pkgconfig/hyprland.pc
# (for example a hyprpm headersRoot or a local header install), or make sure
# `pkg-config --exists hyprland` succeeds.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PLUGIN_DIR="$ROOT/plugins/hyprland/lumen-hyprland"
INSTALL_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/lumen/hyprland"
INSTALL_SO="$INSTALL_DIR/lumen-hyprland.so"

DO_BUILD=0
DO_INSTALL=0
DO_LOAD=0
DO_UNLOAD=0
DO_UNINSTALL=0
DO_STATUS=0

usage() {
    sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
}

for arg in "$@"; do
    case "$arg" in
        --build) DO_BUILD=1 ;;
        --no-build) DO_BUILD=0 ;;
        --install) DO_INSTALL=1 ;;
        --no-install) DO_INSTALL=0 ;;
        --load) DO_LOAD=1 ;;
        --unload) DO_UNLOAD=1 ;;
        --uninstall) DO_UNINSTALL=1 ;;
        --status) DO_STATUS=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown option: $arg" >&2; usage; exit 2 ;;
    esac
done

if (( $# == 0 )); then
    DO_BUILD=1
    DO_INSTALL=1
fi

if (( DO_INSTALL )); then
    DO_BUILD=1
fi

if (( DO_UNINSTALL )); then
    DO_UNLOAD=1
    DO_INSTALL=0
fi

if (( DO_STATUS )); then
    DO_BUILD=0
    DO_INSTALL=0
fi

pc_paths=()
if [[ -n "${LUMEN_HYPRLAND_HEADERS:-}" ]]; then
    pc_paths+=("$LUMEN_HYPRLAND_HEADERS/share/pkgconfig")
fi
if [[ -n "${HYPRPM_HEADERS:-}" ]]; then
    pc_paths+=("$HYPRPM_HEADERS/share/pkgconfig")
fi
if [[ -d "/var/cache/hyprpm/$USER/headersRoot/share/pkgconfig" ]]; then
    pc_paths+=("/var/cache/hyprpm/$USER/headersRoot/share/pkgconfig")
fi

pkg_path=""
for path in "${pc_paths[@]}"; do
    pkg_path="${pkg_path:+$pkg_path:}$path"
done

build_plugin() {
    if [[ -n "$pkg_path" ]]; then
        if ! PKG_CONFIG_PATH="$pkg_path${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" pkg-config --exists hyprland; then
            echo "hyprland.pc not found in the selected header prefixes." >&2
            echo "Set LUMEN_HYPRLAND_HEADERS or run hyprpm to install matching headers." >&2
            exit 1
        fi
        echo "Building plugin against the selected Hyprland headers..."
        PKG_CONFIG_PATH="$pkg_path${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" make -C "$PLUGIN_DIR" clean all
    else
        if ! pkg-config --exists hyprland; then
            echo "hyprland.pc not found. Install matching Hyprland headers first." >&2
            echo "Examples:" >&2
            echo "  LUMEN_HYPRLAND_HEADERS=/path/to/headers $0 --install" >&2
            echo "  sudo install -d -o \"\$USER\" -g \"\$USER\" /var/cache/hyprpm/\$USER" >&2
            exit 1
        fi
        echo "Building plugin against the system Hyprland headers..."
        make -C "$PLUGIN_DIR" clean all
    fi
}

install_plugin() {
    mkdir -p "$INSTALL_DIR"
    install -m 0755 "$PLUGIN_DIR/lumen-hyprland.so" "$INSTALL_SO"
    echo "Installed: $INSTALL_SO"
    echo
    echo "Autostart snippet (add to ~/.config/hypr/hyprland.conf or a conf.d file):"
    echo "  exec-once = sh -c 'hyprctl plugin load \"\$HOME/.local/share/lumen/hyprland/lumen-hyprland.so\"'"
    echo
    echo "Or load it now with: $0 --load"
}

load_plugin() {
    if [[ ! -f "$INSTALL_SO" ]]; then
        echo "Plugin is not installed at $INSTALL_SO; run with --install first." >&2
        exit 1
    fi
    hyprctl plugin load "$INSTALL_SO"
}

unload_plugin() {
    # Stop the screen-wide shader before unloading the code that owns it.
    hyprctl lumen system off >/dev/null 2>&1 || true
    if [[ -f "$INSTALL_SO" ]]; then
        hyprctl plugin unload "$INSTALL_SO" || true
    fi
}

status() {
    echo "Installed file: $INSTALL_SO"
    if [[ -f "$INSTALL_SO" ]]; then
        echo "Status: installed"
    else
        echo "Status: not installed"
    fi
    echo "Loaded plugins:"
    hyprctl plugin list
}

if (( DO_STATUS )); then
    status
    exit 0
fi

if (( DO_UNLOAD )); then
    unload_plugin
fi

if (( DO_UNINSTALL )); then
    rm -f "$INSTALL_SO"
    rmdir "$INSTALL_DIR" 2>/dev/null || true
    echo "Uninstalled $INSTALL_SO"
fi

if (( DO_BUILD )); then
    build_plugin
fi

if (( DO_INSTALL )); then
    install_plugin
fi

if (( DO_LOAD )); then
    load_plugin
fi
