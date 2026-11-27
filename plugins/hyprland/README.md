# Dimmer Switch — Hyprland plugin (Milestone 4)

Plugin C++ che applica i filtri di Dimmer Switch **alla singola finestra** tramite
il pipeline dei `IWindowTransformer` di Hyprland. Non usa overlay, non cambia
risoluzione e non tocca lo shader globale `decoration:screen_shader`.

## Build

Il plugin va compilato contro gli header della **stessa versione di Hyprland**
in esecuzione. Il modo supportato è `hyprpm`, che installa gli header corretti
e passa il `PKG_CONFIG_PATH` giusto al `Makefile`.

```bash
# prerequisiti (una tantum)
sudo dnf install gcc-c++ cmake ninja-build meson hyprwayland-scanner
sudo dnf builddep hyprland
sudo install -d -o "$USER" -g "$USER" /var/cache/hyprpm
sudo install -d -o "$USER" -g "$USER" "/var/cache/hyprpm/$USER"

# dalla root del repository
git init plugins/hyprland
git -C plugins/hyprland add .
git -C plugins/hyprland commit -m "dimmer-hyprland"
hyprpm add "file://$PWD/plugins/hyprland"
hyprpm enable dimmer-hyprland
hyprpm reload
```

In alternativa, con header Hyprland già installati:

```bash
cd plugins/hyprland/dimmer-hyprland
PKG_CONFIG_PATH=/path/to/hyprland-headers/share/pkgconfig make all
hyprctl plugin load "$PWD/dimmer-hyprland.so"
```

## Comandi

```text
hyprctl dimmer set <selector> <preset> [trial_seconds]
hyprctl dimmer confirm
hyprctl dimmer clear [selector]
hyprctl dimmer list
```

- `selector`: `active`, indirizzo Hyprland (`0x...`), `class` o `title`.
- `preset`: `neutral`, `night`, `ultradark`, `ereader`, `shadow`, `invert`,
  `crt`, `onebit`, `comic`.
- `trial_seconds`: default `15`; `0` applica senza trial.
- Se il trial scade senza `confirm`, il timer interno disattiva il filtro e
  forza un danno full-window, quindi la finestra torna normale tutta insieme.

La CLI Rust incapsula il flusso con trial/failsafe:

```bash
dimmer-cli hyprland-windows
dimmer-cli hyprland-filter active ereader --trial 15
dimmer-cli confirm
dimmer-cli hyprland-clear
```

## Limiti noti

- Il transformer agisce sul pass principale della finestra: menu contestuali e
  popup possono non essere filtrati.
- È attivo un preset per finestra; applicarne un altro sostituisce il precedente.
- Il plugin deve essere caricato all’avvio della sessione (`hyprpm enable` +
  `hyprpm reload` o `hyprctl plugin load`).

## Note

- Il plugin deve restare caricato finché il filtro è attivo.
- `hyprctl plugin unload` rimuove tutti i transformer del plugin.
- La build richiede ABI/header Hyprland coerenti: non usare header di versioni
  diverse dal compositor in esecuzione.
