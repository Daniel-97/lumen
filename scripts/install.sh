#!/usr/bin/env bash
# Build and install Lumen's CLI, panel, desktop launcher and user service.
#
# Usage:
#   scripts/install.sh [--no-build] [--enable] [--uninstall]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${LUMEN_BIN_DIR:-$HOME/.local/bin}"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
UNIT="$UNIT_DIR/lumen-daemon.service"
SERVICE=lumen-daemon.service
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
DESKTOP="$DATA_DIR/applications/lumen-panel.desktop"
ICON="$DATA_DIR/icons/hicolor/256x256/apps/lumen-panel.png"

DO_BUILD=1
DO_ENABLE=0
DO_UNINSTALL=0

for arg in "$@"; do
    case "$arg" in
        --no-build) DO_BUILD=0 ;;
        --enable) DO_ENABLE=1 ;;
        --uninstall) DO_UNINSTALL=1 ;;
        -h|--help) sed -n '2,5p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

if (( DO_UNINSTALL )); then
    systemctl --user disable --now "$SERVICE" 2>/dev/null || true
    systemctl --user daemon-reload 2>/dev/null || true
    rm -f "$UNIT" "$BIN_DIR/lumen-cli" "$BIN_DIR/lumen-panel"
    rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/lumen-tray.desktop"
    rm -f "$DESKTOP" "$ICON"
    echo "Removed binaries and $SERVICE"
    exit 0
fi

if (( DO_BUILD )); then
    echo "Building release binaries..."
    cargo build --release -p lumen-cli -p lumen-panel --manifest-path "$ROOT/Cargo.toml"
fi

for bin in lumen-cli lumen-panel; do
    install -Dm755 "$ROOT/target/release/$bin" "$BIN_DIR/$bin"
    echo "Installed $BIN_DIR/$bin"
done

# Desktop Exec has its own quoting, followed by desktop-entry string escaping.
# An absolute path also works when ~/.local/bin is not on the launcher's PATH.
PANEL="$(cd "$BIN_DIR" && pwd)/lumen-panel"
if [[ "$PANEL" == *$'\n'* || "$PANEL" == *$'\r'* ]]; then
    echo "Executable paths with line breaks cannot be used in a desktop entry." >&2
    exit 1
fi
EXEC="${PANEL//\\/\\\\}"
EXEC="${EXEC//\"/\\\"}"
EXEC="${EXEC//\`/\\\`}"
EXEC="${EXEC//\$/\\\$}"
EXEC="${EXEC//%/%%}"
EXEC="${EXEC//\\/\\\\}"
EXEC="${EXEC//$'\t'/\\t}"
install -Dm644 "$ROOT/packaging/lumen-panel.desktop" "$DESKTOP"
while IFS= read -r line; do
    if [[ "$line" == Exec=* ]]; then
        # env keeps percent escapes out of the executable token (GLib checks
        # that token before expanding %% in the remaining arguments).
        printf 'Exec=/usr/bin/env "%s"\n' "$EXEC"
    else
        printf '%s\n' "$line"
    fi
done < "$ROOT/packaging/lumen-panel.desktop" > "$DESKTOP"
install -Dm644 "$ROOT/crates/lumen-panel/ui/icons/lumen.png" "$ICON"
echo "Installed $DESKTOP and application icon"

mkdir -p "$UNIT_DIR"
sed "s|ExecStart=.*|ExecStart=$BIN_DIR/lumen-cli daemon|" \
    "$ROOT/packaging/lumen-daemon.service" > "$UNIT"
echo "Installed $UNIT"

if (( DO_ENABLE )); then
    systemctl --user daemon-reload
    systemctl --user enable --now "$SERVICE"
    echo "Enabled $SERVICE"
else
    echo
    echo "To start the daemon at login:"
    echo "  systemctl --user daemon-reload && systemctl --user enable --now $SERVICE"
fi

echo
echo "If $BIN_DIR is not on your PATH, add it or use the absolute path."
