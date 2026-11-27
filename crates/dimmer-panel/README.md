# dimmer-panel

Pannello portabile (egui/eframe) per gestire i filtri per-finestra del plugin
Hyprland.

## Avvio

```bash
cargo run -p dimmer-panel
```

Il pannello:

- carica automaticamente il plugin installato in
  `$XDG_DATA_HOME/dimmer-switch/hyprland/dimmer-hyprland.so`
  (oppure `$DIMMER_HYPRLAND_PLUGIN`);
- elenca finestre e preset dal plugin;
- non applica nessun filtro finché non premi **Applica**;
- usa un trial di default di 15s, con **Tieni** / **Annulla** e ripristino
  automatico alla scadenza.

## Scorciatoia Hyprland

```ini
bind = SUPER, D, exec, /percorso/al/repo/target/release/dimmer-panel
```

In alternativa, compila con `cargo build --release -p dimmer-panel` e usa il
percorso del binario.

Una seconda invocazione non apre una nuova finestra: invia un comando
all’istanza già attiva e la porta in primo piano (socket
`$XDG_RUNTIME_DIR/dimmer-panel.sock`).

## Tastiera

- `Ctrl+Enter`: applica il preset selezionato
- `Ctrl+F`: focus sulla ricerca
- `Ctrl+R`: aggiorna finestre/filtri
- `Esc`: chiude il pannello (il trial eventualmente attivo viene ripristinato
  dal timer del plugin)

## Note

- La UI è una finestra normale, non un layer-shell: è il punto di partenza
  portabile del modello C.
- Il dot nella decorazione della finestra e gli slider custom sono evoluzioni
  successive, non requisiti dell’MVP.
- Vedi `docs/ux-ui.md` per flussi, stati e questioni aperte.
