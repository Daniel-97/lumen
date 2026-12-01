# Lumen — Hyprland plugin (Milestone 4)

Plugin C++ che applica i filtri di Lumen **alla singola finestra** tramite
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
git -C plugins/hyprland commit -m "lumen-hyprland"
hyprpm add "file://$PWD/plugins/hyprland"
hyprpm enable lumen-hyprland
hyprpm reload
```

In alternativa, con header Hyprland già installati:

```bash
cd plugins/hyprland/lumen-hyprland
PKG_CONFIG_PATH=/path/to/hyprland-headers/share/pkgconfig make all
hyprctl plugin load "$PWD/lumen-hyprland.so"
```

## Install script

```bash
# build + install in ~/.local/share/lumen/hyprland
LUMEN_HYPRLAND_HEADERS=/path/to/headers scripts/install-hyprland-plugin.sh --install

# load/unload/status
scripts/install-hyprland-plugin.sh --load
scripts/install-hyprland-plugin.sh --unload
scripts/install-hyprland-plugin.sh --status
scripts/install-hyprland-plugin.sh --uninstall
```

`LUMEN_HYPRLAND_HEADERS` deve puntare al prefisso che contiene
`share/pkgconfig/hyprland.pc`; se `pkg-config --exists hyprland` funziona già,
può essere omesso. Lo script non modifica la configurazione di Hyprland: per
l’avvio automatico aggiungi manualmente:

```ini
exec-once = sh -c 'hyprctl plugin load "$HOME/.local/share/lumen/hyprland/lumen-hyprland.so"'
```

## Aggiungere o rimuovere un filtro

I filtri del plugin sono in un’unica registry in `src/filters.cpp`.

**Aggiungere un filtro:**

1. aggiungi una voce a `FILTERS` in `src/filters.cpp` con nome univoco e corpo
   GLSL che dichiara `vec3 result`;
2. ricompila il plugin (`make all` o `hyprpm reload`).

Non serve modificare la CLI Rust: `hyprctl lumen presets` espone la lista e
`lumen-cli hyprland-presets` la legge dal plugin.

**Rimuovere un filtro:** elimina la sua voce da `FILTERS` e ricompila.

## Comandi

```text
hyprctl lumen set <selector> <preset> [trial_seconds] [b c s t]
hyprctl lumen params <selector> <b> <c> <s> <t> [trial_seconds]
hyprctl lumen confirm [selector]
hyprctl lumen clear [selector]
hyprctl lumen list
hyprctl lumen system status
hyprctl lumen system screen-shader
hyprctl lumen system set <preset> [trial_seconds] [b c s t]
hyprctl lumen system params <b> <c> <s> <t> [trial_seconds]
hyprctl lumen system confirm
hyprctl lumen system revert
hyprctl lumen system on [trial_seconds]
hyprctl lumen system off
hyprctl lumen system clear
hyprctl lumen system toggle [trial_seconds]
```

- `selector`: `active`, indirizzo Hyprland (`0x...`), `class` o `title`.
  `confirm <selector>` approva solo quella finestra; senza selettore approva
  tutti i filtri, come prima.
- `preset`: la lista corrente si ottiene con `hyprctl lumen presets` (oggi:
  `neutral`, `night`, `ultradark`, `ereader`, `shadow`, `invert`, `crt`,
  `comic`, `custom`).
- `trial_seconds`: default `15`; `0` applica senza trial.
- `b c s t`: solo per `custom`; sono luminosità (`0.30–1.50`), contrasto
  (`0.50–1.80`), saturazione (`0.00–1.80`) e temperatura (`-1.00–1.00`,
  freddo→caldo). I default sono neutri (`1 1 1 0`).
- `params` aggiorna un filtro `custom` già attivo. Con `trial_seconds` il timer
  riparte da quel valore; senza, il countdown continua e riparte solo se manca
  meno di 2s, così un drag lungo non fa sparire il filtro.
- Se il trial scade senza `confirm`, il timer interno disattiva il filtro e
  forza un danno full-window, quindi la finestra torna normale tutta insieme.
- `list` usa campi separati da tab: `address, class, title, preset, params,
  active`; i titoli che contengono `" | "` non spostano più i campi.
- `system` applica il preset all’intero output tramite lo screen shader
  finale del plugin. La maschera segue l’ordine effettivo del pass di render:
  dove le finestre si sovrappongono conta quella in primo piano. Una finestra
  con filtro proprio è esclusa dal passaggio globale.
- `system` conserva preset e parametri su `off`; `clear` li elimina. Un trial
  non confermato viene ripristinato dal timer del plugin anche se il pannello
  muore. `system params` senza durata mantiene la scadenza del trial in corso
  oppure ne avvia uno di 15 s se non ce n'è uno; `system revert` ha effetto
  solo durante un trial. Lumen usa il proprio shader solo nel passaggio
  finale del frame: Hyprland continua a ricaricare il suo shader configurato,
  che torna visibile quando il filtro Lumen termina.
- `system screen-shader` riporta il percorso configurato di
  `decoration:screen_shader`, risolto come fa Hyprland, anche quando è attivo
  uno shader Lumen.
- `neutral` e `custom` con parametri neutri possono restare abilitati
  senza sostituire lo shader configurato di Hyprland.
- Un filtro globale non neutro sospende il direct scanout delle finestre
  fullscreen: vengono composte, così lo shader finale si applica anche a
  video e giochi fullscreen. Il blocco è attivo solo con un effetto visibile e
  viene rimosso quando si esce dal fullscreen, si spegne il globale o si
  scarica il plugin.

La CLI Rust incapsula il flusso con trial/failsafe:

```bash
lumen-cli hyprland-windows
lumen-cli hyprland-filter active ereader --trial 15
lumen-cli confirm
lumen-cli hyprland-clear
```

## Limiti noti

- Il transformer agisce sul pass principale della finestra: menu contestuali e
  popup possono non essere filtrati.
- La maschera globale usa fino a 32 superfici principali per output.
  Approssima i bordi arrotondati e non separa i contributi di superfici
  trasparenti già composte.
- È attivo un preset per finestra; applicarne un altro sostituisce il precedente.
- Il plugin deve essere caricato all’avvio della sessione (`hyprpm enable` +
  `hyprpm reload` o `hyprctl plugin load`).

## Note

- Il plugin deve restare caricato finché il filtro è attivo.
- `hyprctl plugin unload` rimuove tutti i transformer del plugin.
- La build richiede ABI/header Hyprland coerenti: non usare header di versioni
  diverse dal compositor in esecuzione.
