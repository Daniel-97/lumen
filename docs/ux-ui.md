# Lumen — Studio UX/UI (modello C portabile)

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

1. L’utente preme la scorciatoia (o lancia `lumen-panel`).
2. Il pannello mostra la finestra attiva e la lista finestre.
3. L’utente clicca una tessera preset.
4. Il filtro parte subito con un trial fisso di 6s e countdown.
5. “Tieni” conferma; “Annulla” o scadenza ripristinano lo stato precedente.
6. La riga **Tutto il sistema** permette lo stesso flusso sull’intero output;
   il suo interruttore accende/spegne il globale e le finestre senza filtro
   proprio lo seguono.
7. Dopo aver regolato **Personalizzato**, **Salva preset** nella card salva
   quei valori con un nome. Il preset salvato compare nel tab **I tuoi** e si
   applica con lo stesso trial, a una finestra o al sistema. I due tab
   riservano la stessa altezza, quindi la card Personalizzato resta ferma.
8. Nel tab **I tuoi**, la **×** elimina un preset dopo conferma. Se il preset
   era attivo, il filtro resta applicato e torna a chiamarsi
   **Personalizzato**.
8. I filtri restano indicati dal badge nella lista finestre e dal bordo
   verde del preset; **Reset** nella barra del titolo rimuove finestre e
   sistema.

## Stati

| Stato | UI |
|---|---|
| Plugin assente | Banner errore + “Riprova” / istruzioni |
| Nessuna finestra | Messaggio “Seleziona una finestra” |
| Nessun filtro | “Nessun filtro attivo” |
| Trial | Countdown nella barra del titolo + “Tieni” / “Annulla” |
| Attivo | Badge preset accanto alla finestra |
| Errore backend | Banner con dettaglio e retry |

## MVP attuale

- Pannello Slint, finestra normale, UI dichiarativa in `ui/app.slint`.
- Lista finestre con ricerca, finestra attiva evidenziata.
- Preset dinamici dal plugin, senza descrizione testuale sotto la griglia.
- Card **Personalizzato** sempre visibile con barre spesse **Luce** e
  **Calore**; contrasto e saturazione stanno nella sezione richiudibile
  **Avanzate**, chiusa di default. Non è una tessera preset. Countdown che
  riparte 1,5 s dopo l’ultima modifica.
- Trial fisso 6s, Keep/Revert con barra di avanzamento.
- Bersaglio **Tutto il sistema** con effetto globale nativo (screen shader
  del plugin), precedenza ai filtri per-finestra, TTL lato plugin e stato
  persistente alla chiusura del pannello.
- Badge grigio **sistema** per le finestre senza filtro proprio; badge verde
  per i filtri propri.
- **Reset** accanto al titolo globale **Lumen** rimuove tutti i filtri
  attivi, incluso il sistema, in un clic; **Reset finestra/Rimuovi sistema**
  sotto il titolo rimuove solo il bersaglio selezionato. Lo stato resta
  visibile nei badge della lista finestre.
- Auto-load del plugin installato (`$XDG_DATA_HOME/lumen/hyprland/…`).
- Singola istanza: una seconda apertura chiede all’istanza esistente di
  mostrarsi (il focus effettivo dipende dal compositor).
- Tastiera: digita un carattere per cercare subito, `Ctrl+Enter`, `Ctrl+F`,
  `Ctrl+R`; `Esc` cancella la ricerca.

## Fuori dall’MVP

- Dot nella decorazione Hyprland (hover → manopola).
- Esclusione di una singola finestra dal globale.
- Persistenza per classe/app tra sessioni.
- Modalità globale con default e override.
- Focus garantito della finestra esistente su ogni compositor.
- Adapter KWin/GNOME e fallback M3.
- Accessibilità avanzata/GTK4.

## Architettura UI

- `lumen-panel`: UI Slint dichiarativa, normal window.
- `FilterBackend` trait: operazioni indipendenti dal compositor.
- `HyprlandBackend`: oggi usa `hyprctl` + plugin Lumen.
- In futuro: backend KWin/GNOME e, se serve, daemon IPC/D-Bus condiviso.

## Scorciatoia consigliata

```ini
bind = SUPER, B, exec, /percorso/lumen-panel
```

Il pannello applica il filtro quando si clicca una tessera preset.

## Design dichiarativo

Il restyling si fa in `crates/lumen-panel/ui/theme.slint` (token) e
`crates/lumen-panel/ui/app.slint` (layout). Vedi `docs/ui-design.md` per il
formato di hand-off a un modello di design.

## Questioni aperte

- Persistenza: sessione, per classe o per indirizzo?
- Comportamento globale: default, override o modalità separata?
- Dot: bordo, titolo o badge hover?
- Pannello definitivo: Slint basta, o serve GTK4 per l’accessibilità nativa?
