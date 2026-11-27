# Dimmer Switch — Studio UX/UI (modello C portabile)

## Obiettivo

Gestire filtri per-finestra e globali con una UX il più possibile indipendente dal
compositor, mantenendo la sicurezza (trial + ripristino) e la scopribilità
dell’app originale.

## Principi

1. **Portabilità prima**: pannello come finestra normale, non layer-shell.
2. **Sicurezza**: ogni modifica visiva parte in trial; senza conferma viene
   ripristinata.
3. **Finestra attiva al centro**: la scorciatoia apre il pannello sulla finestra
   attiva; la lista finestre resta disponibile.
4. **Progressive enhancement**: il dot nella decorazione è un extra Hyprland,
   non un requisito del pannello.
5. **Stato esplicito**: filtro attivo, trial in corso, nessun filtro, errore
   plugin non caricato.

## Flusso principale

1. L’utente preme la scorciatoia (o lancia `dimmer-panel`).
2. Il pannello mostra la finestra attiva e la lista finestre.
3. L’utente sceglie un preset.
4. “Applica” avvia un trial di 15s con countdown.
5. “Tieni” conferma; “Annulla” o scadenza rimuovono il filtro.
6. I filtri attivi restano elencati con preset e finestra.

## Stati

| Stato | UI |
|---|---|
| Plugin assente | Banner errore + “Riprova” / istruzioni |
| Nessuna finestra | Messaggio “Seleziona una finestra” |
| Nessun filtro | “Nessun filtro attivo” |
| Trial | Countdown + “Tieni” / “Annulla” |
| Attivo | Badge preset accanto alla finestra |
| Errore backend | Banner con dettaglio e retry |

## MVP attuale

- Pannello egui/eframe, finestra normale.
- Lista finestre con ricerca, finestra attiva evidenziata.
- Preset dinamici dal plugin + descrizione del preset selezionato.
- Trial 15s configurabile 3–60s, Keep/Revert con barra di avanzamento.
- Filtri attivi con rimozione singola o totale.
- Auto-load del plugin installato (`$XDG_DATA_HOME/dimmer-switch/hyprland/…`).
- Singola istanza: una seconda apertura porta in primo piano il pannello
  esistente.
- Tastiera: `Ctrl+Enter`, `Ctrl+F`, `Ctrl+R`, `Esc`.

## Fuori dall’MVP

- Dot nella decorazione Hyprland (hover → manopola).
- Slider custom (luminosità/temperatura/saturazione/contrasto) oltre ai preset.
- Persistenza per classe/app tra sessioni.
- Modalità globale con default e override.
- Single-instance e focus della finestra esistente.
- Adapter KWin/GNOME e fallback M3.
- Accessibilità avanzata/GTK4.

## Architettura UI

- `dimmer-panel`: UI egui, normal window.
- `FilterBackend` trait: operazioni indipendenti dal compositor.
- `HyprlandBackend`: oggi usa `hyprctl` + plugin Dimmer.
- In futuro: backend KWin/GNOME e, se serve, daemon IPC/D-Bus condiviso.

## Scorciatoia consigliata

```ini
bind = SUPER, D, exec, /percorso/dimmer-panel
```

Il pannello non applica nulla finché non si preme “Applica”.

## Questioni aperte

- Persistenza: sessione, per classe o per indirizzo?
- Comportamento globale: default, override o modalità separata?
- Dot: bordo, titolo o badge hover?
- Pannello definitivo: egui o migrazione a GTK4 per accessibilità?
