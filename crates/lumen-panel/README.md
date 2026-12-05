# Lumen — pannello Slint

Pannello portabile (Slint) per gestire filtri per-finestra e globali tramite
un adapter desktop, scelto all'avvio rilevando la sessione. Hyprland offre
filtri per finestra e globali. L'adapter sperimentale GNOME 51 richiede
l'estensione `lumen@lumen` e offre filtri per finestra e globali, regolazioni e
preset salvati; CRT non è ancora esposto. Il pannello segnala
l'assenza dell'estensione e permette di riprovare, senza caricare plugin Hyprland.
Installazione e limiti: `plugins/gnome/README.md`.

## Avvio

```bash
cargo run -p lumen-panel
```

Con l'adapter Hyprland il pannello:

- **Impostazioni**, in fondo alla sidebar, apre un dialogo con **Aspetto**,
  **Lingua** e **Area di notifica**. Il tema si sceglie con tre pulsanti
  **Auto / Chiaro / Scuro**. Le preferenze si salvano subito, senza pulsante
  Salva; Esc chiude il dialogo e restituisce il focus a Impostazioni. Il tema
  cambia subito e la scelta viene ricordata in `$XDG_CONFIG_HOME/lumen/theme`.
  **Auto** segue il tema di sistema esposto da Slint; anteprime e filtri non
  cambiano con il tema del pannello;
- subito sopra l'elenco delle finestre, dopo **Tutto il sistema**, offre
  **Tutte / Con filtro**: la seconda vista mostra solo
  finestre con un filtro proprio, non quelle che ereditano il globale. Ricerca e
  selettore si combinano; la vista vale anche da collassata e per le frecce della
  tastiera. Cambiarla non modifica il bersaglio o i filtri. **Tutto il sistema**
  resta sempre accessibile, anche tramite l'icona nella sidebar collassata;
  la vista predefinita è **Tutte**;
- permette di chiudere/riaprire la barra laterale dal pulsante accanto a **Lumen**
  o con **Ctrl+B**. Il separatore si trascina per ridimensionarla; con il focus
  sul separatore, **←/→** regolano la larghezza e **Home/End** raggiungono i limiti.
  Da chiusa resta una colonna stretta con il pulsante di riapertura, l'icona
  monitor per **Tutto il sistema** e le icone
  delle finestre in un elenco scorrevole: cliccarle cambia il bersaglio senza
  riaprire la barra o applicare filtri. Le tooltip mostrano titolo e dettagli.
  Un simbolo sul pulsante di espansione segnala una ricerca o una vista filtrata;
  la tooltip ne descrive il contesto. Le icone delle finestre indicano anche la
  presenza di un filtro proprio o ereditato;
  La larghezza scelta resta durante la sessione; **Ctrl+F** o la ricerca digitata
  riaprono la barra senza cambiare il bersaglio o applicare filtri;
- si apre sulla finestra attiva prima del lancio, anche quando viene richiamata
  un’istanza già aperta. La selezione viene portata in vista nella sidebar;
  una ricerca precedente viene cancellata per non nascondere il bersaglio.
  Richiamarlo con Lumen già in focus mantiene la selezione. Non applica filtri
  e non conferma o annulla trial; un dialogo aperto mantiene la precedenza;
- carica automaticamente il plugin installato in
  `$XDG_DATA_HOME/lumen/hyprland/lumen-hyprland.so`
  (oppure `$LUMEN_HYPRLAND_PLUGIN`);
- elenca finestre e preset dal plugin;
- nella sidebar mette in primo piano il titolo del documento o della pagina;
  sotto mostra l'app e, se ci sono finestre su desktop diversi, il desktop.
  Dimensioni e dettagli completi restano nella tooltip e nel nome accessibile.
  Le righe sono raggiungibili con Tab, hanno un focus visibile e si attivano
  con Invio o Spazio, senza spostare il focus alla finestra del desktop;
- sotto il bersaglio mostra desktop e dimensioni; la barra di stato del bersaglio distingue filtro proprio, ereditato e assente;
- risolve gli app id (`com.mitchell.ghostty`) nel nome leggibile dell’app
  (`Ghostty`) e nella relativa icona, leggendo `.desktop` e temi icone XDG,
  Flatpak e Snap;
- mostra i preset come tessere con miniature segnaposto disegnate in Slint;
  le miniature dei preset utente derivano dai quattro parametri salvati
  (luce, calore, contrasto, saturazione), così si distinguono a colpo d’occhio;
- il pulsante **Salva preset** nella card **Personalizzato** salva luce,
  calore, contrasto e saturazione con un nome scelto dall’utente. I preset
  salvati vivono in `$XDG_CONFIG_HOME/lumen/presets.json` (al massimo 32) e
  sono separati dai preset integrati tramite il controllo **Predefiniti /
  I tuoi**. Dopo il salvataggio il pannello passa a **I tuoi**; un puntino sul
  tab nascosto segnala il gruppo del filtro attivo. I due tab condividono la
  stessa altezza limitata della griglia, così la card **Personalizzato** non si
  sposta cambiando gruppo. Le librerie lunghe scorrono nel proprio riquadro;
  il focus da tastiera mantiene visibile la tessera raggiunta.
  La **×** su una tessera elimina il preset dopo conferma;
  se era attivo, il filtro resta applicato come **Personalizzato**. Salvare
  non applica né conferma alcun filtro;
- in cima alla sidebar offre il bersaglio **Tutto il sistema**, con badge del
  preset: cliccarlo seleziona soltanto il bersaglio. Nel pannello principale,
  **Sospendi / Riattiva** compare solo se esiste una configurazione globale e
  ne conserva le impostazioni; la riattivazione avvia un trial di 6 secondi.
  **Rimuovi sistema** elimina invece anche la configurazione. Un preset neutro
  può essere abilitato, ma non mostra i badge «sistema» sulle finestre;
- in **Tutto il sistema**, il pulsante **Taratura del desktop** apre in sola lettura
  saturazione, contrasto e temperatura configurati in `vibrancy.frag`, oppure
  il nome di un altro shader configurato. Questi valori sono separati da
  **Personalizzato**; l'avviso sulla sostituzione della taratura resta visibile
  anche con i dettagli chiusi, quando un effetto globale la sostituisce;
- applica l’effetto globale a finestre, barre, layer shell, wallpaper e
  pannello, comprese le finestre fullscreen: il direct scanout viene sospeso
  solo mentre il globale ha un effetto visibile; le finestre con un filtro
  proprio mantengono il proprio effetto, senza sommarlo al globale;
- applica il preset non appena clicchi sulla tessera; nessun filtro viene
  applicato prima del clic;
- evidenzia con un bordo nel colore di accento e un segno di spunta il preset attivo sulla finestra selezionata,
  anche tornando sulla stessa finestra in un secondo momento;
- nella barra di stato mostra **Rimuovi tutti i filtri**, che rimuove in
  un clic tutti i filtri applicati e l’eventuale preset di sistema salvato;
- sotto il titolo della finestra selezionata mostra **Reset finestra**, che
  rimuove solo il filtro di quella finestra (compare solo se è attivo); con il
  sistema selezionato diventa **Rimuovi sistema**;
- badge grigio **sistema** sulle finestre che non hanno un filtro proprio;
- usa un trial fisso di 6s, con preset, bersaglio e countdown nella barra di stato, **Tieni** /
  **Annulla** e ripristino automatico alla scadenza;
- mostra sempre la card **Personalizzato** con quattro cursori per **Luce**, **Calore**,
  **Contrasto** e **Saturazione**: il primo movimento avvia un trial, i successivi aggiornano il
  filtro in tempo reale e il countdown riparte 1,5 s dopo l’ultima modifica,
  non a ogni singolo movimento. I cursori mostrano i valori del filtro
  personalizzato del bersaglio selezionato, o i valori neutri se non ce n’è uno.
  La didascalia chiarisce che modificare uno slider passa a **Personalizzato**,
  senza sommare le regolazioni al preset. Su una finestra, **Ripristina** rimuove il filtro
  personalizzato: la finestra torna a seguire l’eventuale filtro di sistema.
- **Aiuto**, **F1** o **?** nella card Personalizzato spiegano valori neutri,
  comportamento dei preset, trial e scorciatoie. Il riquadro si chiude con Esc
  e restituisce il focus al pulsante Aiuto; Tab resta nel riquadro.

## Tray

In **Impostazioni**, **Mostra icona nella tray** salva un autostart XDG in
`$XDG_CONFIG_HOME/autostart/lumen-tray.desktop` e avvia subito
`lumen-panel --tray`. Disattivarlo rimuove la voce e chiude l’icona; nessuna
delle due azioni cambia i filtri. Il processo residente non apre Slint e resta
vivo finché la preferenza esiste.

La tray è un StatusNotifierItem: serve un host compatibile (KDE Plasma e molti
pannelli; su GNOME l’estensione AppIndicator; su Waybar il modulo `tray`). Il
clic principale e la prima voce del menu aprono o richiamano il pannello. Il
menu mostra lo stato del filtro di sistema e una sola azione rapida:
**Sospendi filtro di sistema** oppure **Riattiva filtro di sistema…**, che
richiama il pannello e avvia il normale trial di 6 secondi. Durante una prova
mostra solo **Apri Lumen per gestire la prova**. Senza un preset globale
configurato non offre interruttori.

Il menu viene aggiornato ogni 2 secondi, così anche gli host che non inviano
`AboutToShow` riflettono lo stato reale. Un secondo `--tray` esce subito grazie
al lock `$XDG_RUNTIME_DIR/lumen/tray.lock`.

## Lingua

Il selettore in **Impostazioni** permette di scegliere **Lingua di sistema**,
**Italiano** o **English**. La lingua cambia senza riaprire il pannello e
viene salvata in `$XDG_CONFIG_HOME/lumen/language` (di norma
`~/.config/lumen/language`). Se nessuna lingua di sistema è supportata,
il pannello usa l’inglese. La traduzione riguarda solo il pannello:
gli identificatori dei preset nei comandi restano invariati.

## UI dichiarativa

Il layer UI è in Slint, non più in egui:

```text
crates/lumen-panel/ui/theme.slint   # token di design
crates/lumen-panel/ui/app.slint     # layout e componenti
```

Per il restyling e l’hand-off a un modello di design vedi `docs/ui-design.md`.
La logica (backend, trial, filtri) resta in Rust e non va modificata per un
cambio puramente visivo.

## Scorciatoia Hyprland

```ini
bind = SUPER, B, exec, /percorso/al/repo/target/release/lumen-panel
```

Tasto di emergenza indipendente dalla UI (nessun trial, consenso esplicito):

```ini
bind = SUPER SHIFT, L, exec, /percorso/al/repo/target/release/lumen-panel --system-toggle
bind = SUPER SHIFT, O, exec, /percorso/al/repo/target/release/lumen-panel --system-off
```

`--system-toggle` spegne il globale se è attivo, altrimenti riapplica l’ultima
configurazione salvata; `--system-off` lo spegne. Entrambi agiscono anche se
il pannello è già aperto, senza aprire una seconda finestra.

In alternativa, compila con `cargo build --release -p lumen-panel` e usa il
percorso del binario.

Una seconda invocazione non apre una nuova finestra: invia un comando
all’istanza già attiva (socket `$XDG_RUNTIME_DIR/lumen/panel.sock`). Su
Wayland il focus della finestra esistente dipende dal compositor; nella
maggior parte dei casi viene rialzata, ma non è garantito come in un toolkit
nativo.

## Tastiera

- `F6`: porta il focus su **Tieni** durante una prova; Tab raggiunge **Annulla**
- `Ctrl+Enter`: applica il preset selezionato
- digita un carattere qualsiasi: la ricerca finestre prende il focus e parte
  subito, senza cliccare la barra
- `Ctrl+F`: focus sulla ricerca
- `Ctrl+R`: aggiorna finestre/filtri
- durante il trial, `Tab` raggiunge **Tieni** e **Annulla**; `Invio` o `Spazio`
  azionano il pulsante con il focus.
- `Esc`: cancella la ricerca (non chiude più il pannello)
- frecce su/giù: cambia finestra nella lista

## Note

- La UI è una finestra normale, non un layer-shell: è il punto di partenza
  portabile del modello C.
- Il pannello usa un timer a 10 Hz solo durante countdown o modifica degli
  slider; da fermo si aggiorna ogni 2 s.
- L’effetto globale vive nel plugin: resta attivo chiudendo il pannello, copre
  le finestre nuove e un trial non confermato viene ripristinato dal plugin
  anche se il pannello termina.
- Con `invert` il pannello stesso viene invertito, come tutto il resto dello
  schermo; i contrasti restano leggibili.
- Vedi `docs/ux-ui.md` per flussi e stati, `docs/ui-design.md` per il design.
