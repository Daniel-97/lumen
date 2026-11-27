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

## Install script

```bash
# build + install in ~/.local/share/dimmer-switch/hyprland
DIMMER_HYPRLAND_HEADERS=/path/to/headers scripts/install-hyprland-plugin.sh --install

# load/unload/status
scripts/install-hyprland-plugin.sh --load
scripts/install-hyprland-plugin.sh --unload
scripts/install-hyprland-plugin.sh --status
scripts/install-hyprland-plugin.sh --uninstall
```

`DIMMER_HYPRLAND_HEADERS` deve puntare al prefisso che contiene
`share/pkgconfig/hyprland.pc`; se `pkg-config --exists hyprland` funziona già,
può essere omesso. Lo script non modifica la configurazione di Hyprland: per
l’avvio automatico aggiungi manualmente:

```ini
exec-once = sh -c 'hyprctl plugin load "$HOME/.local/share/dimmer-switch/hyprland/dimmer-hyprland.so"'
```

## Aggiungere o rimuovere un filtro

I filtri del plugin sono in un’unica registry in `src/filters.cpp`.

**Aggiungere un filtro:**

1. aggiungi una voce a `FILTERS` in `src/filters.cpp` con nome univoco e corpo
   GLSL che dichiara `vec3 result`;
2. ricompila il plugin (`make all` o `hyprpm reload`).

Non serve modificare la CLI Rust: `hyprctl dimmer presets` espone la lista e
`dimmer-cli hyprland-presets` la legge dal plugin.

**Rimuovere un filtro:** elimina la sua voce da `FILTERS` e ricompila.

## Comandi

```text
hyprctl dimmer set <selector> <preset> [trial_seconds]
hyprctl dimmer confirm
hyprctl dimmer clear [selector]
hyprctl dimmer list
```

- `selector`: `active`, indirizzo Hyprland (`0x...`), `class` o `title`.
- `preset`: la lista corrente si ottiene con `hyprctl dimmer presets` (oggi:
  `neutral`, `night`, `ultradark`, `ereader`, `shadow`, `invert`, `crt`,
  `onebit`, `comic`).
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
