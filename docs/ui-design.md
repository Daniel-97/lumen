# Lumen — UI declarativa (Slint)

Il pannello è una UI **Slint**: il layout e lo stile vivono in file `.slint`
dichiarativi, la logica resta in Rust. Questo è il punto di hand-off per un
design fatto da un altro modello o da un designer.

## Confine tra UI e desktop

`lumen-core` contiene dominio e porte senza dipendenze da Hyprland. Il
pannello usa `FilterBackend`; il controller riceve `Box<dyn FilterBackend>`
dal punto di avvio, senza costruire un adapter concreto.

All’apertura, `FilterBackend::activation_target()` restituisce un bersaglio
opaco prima che Slint acquisisca il focus. La richiesta passa anche
all’istanza già aperta tramite il socket, senza interpretare l’identificatore.
Solo l’adapter Hyprland usa `hyprctl` e `focusHistoryID`; ignora Lumen e i
launcher riconosciuti. I launcher layer-shell normalmente non compaiono tra
i client. Non si può riconoscere automaticamente qualsiasi launcher dal nome:
la lista dei launcher con finestra è limitata a quelli noti.

`lumen-core::filters` contiene `FilterParams`, i relativi limiti e
`SystemFilterState`, senza dipendenze dal desktop. Controller, preset e
anteprime usano questi tipi, non quelli dell'adapter Hyprland.

`backend.rs` definisce il contratto del pannello e sceglie l'adapter tramite
il rilevamento della sessione già presente in `lumen-linux::compositor`.
Solo `backend/hyprland.rs` conosce il plugin, gli shader e gli indirizzi
Hyprland. Gli identificatori finestra restano opachi e i desktop possono
avere nomi, non soltanto numeri.

La taratura esterna è opzionale (`display_calibration`, per default `None`):
espone nome, eventuali valori noti e se il filtro globale la sostituisce.
Il pannello non interpreta file shader né presume che ogni desktop li usi.
Un desktop senza adapter implementato viene rifiutato esplicitamente,
senza tentare di caricare il plugin Hyprland.

Per aggiungere un adapter occorre implementare `FilterBackend` e registrarlo
nella selezione. Se supporta solo una parte delle operazioni, andranno
aggiunte capacità esplicite e disabilitati i relativi controlli UI prima
di abilitarlo. `supports_system_filter()` permette di non offrire il bersaglio
globale negli adapter che non lo implementano; Hyprland e GNOME 51 ora lo
supportano. I preset visibili provengono
dall'adapter, quindi GNOME non offre CRT. L'estensione GNOME espone un protocollo
D-Bus versionato e possiede shader, timer e pulizia; il pannello resta Slint.
Su GNOME il globale è applicato a rami disgiunti della scena: le finestre con
filtro proprio sono escluse e i clone dell'Overview ereditano l'effetto della
finestra sorgente, senza un secondo passaggio globale.
Durante il blocco GNOME continua a disabilitare l'estensione: effetti, timer e
API vengono rimossi, ma uno snapshot in memoria conserva solo i filtri
confermati e la configurazione globale precedente a un eventuale trial.
Allo sblocco si ripristinano soltanto le finestre ancora esistenti, con gli
stessi identificatori. Il pannello rimuove automaticamente gli errori di
disconnessione al ritorno del backend e le conferme di prove ormai annullate.
Una generazione distinta dagli identificatori delle finestre invalida le
modifiche agli slider accodate prima del blocco, senza riprodurle allo sblocco.

GNOME usa un adapter proprio, KDE ne richiederà uno: Wayland non offre un protocollo
universale per elencare e filtrare le finestre di tutti i compositor.

## File

| File | Ruolo |
|---|---|
| `crates/lumen-panel/ui/theme.slint` | token di design: colori, spazi, radii, tipografia |
| `crates/lumen-panel/ui/app.slint` | layout, componenti, stati e callback |
| `crates/lumen-panel/src/controller.rs` | stato, trial, chiamate al backend |
| `crates/lumen-panel/src/ui_bridge.rs` | mapping stato Rust ↔ proprietà/modelli Slint |
| `crates/lumen-panel/src/tray.rs` | icona StatusNotifierItem, autostart e azioni rapide |
| `crates/lumen-panel/build.rs` | compila `ui/app.slint` in Rust |

Non serve CSS: Slint è già dichiarativo e supporta layout, colori, bordi,
radius, tipografia, animazioni e stati. Un file `.slint` può essere modificato
senza toccare la logica, purché i nomi di proprietà e callback restino gli
stessi.

## Hand-off consigliato

Passa al modello di design:

1. uno screenshot dell’app attuale;
2. il contenuto di `ui/theme.slint`;
3. il contenuto di `ui/app.slint`;
4. la lista dei componenti qui sotto.

Chiedi in uscita:

- una versione aggiornata di `theme.slint` con i token;
- eventuali modifiche a `app.slint` limitate a layout/stile;
- nessuna modifica ai callback o alle proprietà `in`/`out` senza indicarlo.

È utile chiedere esplicitamente:

- palette e contrasto;
- spaziature e radii;
- scala tipografica;
- stati normal/hover/pressed/disabled;
- trattamento di lista finestre, card preset, slider, trial nella barra
  di stato;
- cosa fare su finestre strette (< 840 px).

## Token disponibili

`theme.slint` espone:

- superfici: `bg`, `panel`, `panel-raised`, `surface`, `surface-hover`,
  `surface-selected`;
- linee: `border`, `border-strong`;
- testo: `text`, `text-muted`, `text-faint`;
- accenti/stati: `accent`, `accent-strong`, `accent-soft`, `success`,
  `warning`, `danger`, `danger-soft`;
- spazi: `space-2xs` … `space-2xl`;
- radii: `radius-sm`, `radius-md`, `radius-lg`, `radius-pill`;
- tipografia: `font-xs` … `font-xl`, `weight-regular`/`medium`/`semibold`;
- dimensioni: altezze header/status/actionbar/righe, slider, chip, sidebar,
  breakpoint responsive.

L’elenco completo e aggiornato è in `ui/theme.slint`.

## Componenti in `app.slint`

| Componente | Uso |
|---|---|
| `PresetTile` | tessera preset con miniatura, etichetta e stato applicato |
| `ActionButton` | pulsanti primari/secondari |
| `SidebarRow` | riga finestra nella lista |
| `SliderRow` | label + slider sottile + valore |
| `CustomCard` | quattro regolazioni, ripristino e salvataggio |
| `SystemRow` | riga “Tutto il sistema” con badge, seleziona solo il bersaglio |
| `MainWindow` | header, sidebar, contenuto, trial, footer |

Proprietà e callback di `MainWindow` sono il contratto con Rust: non vanno
rinominati senza aggiornare `ui_bridge.rs`.

### Icone e miniature nel contratto

- `WindowRow.icon: image` contiene l’icona dell’app, vuota se non risolta.
- `MainWindow.selected-icon: image` contiene l’icona della finestra
  selezionata.
- Le miniature dei preset sono disegnate in Slint con `Swatch`; non vengono
  catturate immagini della finestra.
- `PresetRow.applied` indica che quel preset è il filtro attualmente attivo
  sulla finestra selezionata; la tessera usa bordo accentato e spunta.
- `MainWindow.custom-applied` fa lo stesso per la card Personalizzato.
- `WindowRow.system: bool` distingue il badge grigio “sistema” da quello
  verde del filtro proprio.
- `PresetRow.user: bool` distingue i preset salvati dall’utente da quelli
  integrati del plugin.
- `PresetRow.preview-page`, `preview-ink` e `preview-link` contengono i colori
  di anteprima dei preset utente, calcolati dai quattro parametri; i preset
  integrati continuano a usare `Swatch.page(name)`.
- `MainWindow.preset-tab`, `user-preset-count`, `builtin-preset-applied` e
  `user-preset-applied` alimentano il controllo segmentato **Predefiniti /
  I tuoi**; `preset-tab-changed(int)` cambia gruppo. Il puntino sul tab
  nascosto indica dove si trova il filtro attivo.
- `MainWindow.preset-dialog-visible`, `preset-dialog-error`, `preset-values`
  e `preset-name` descrivono il dialogo di salvataggio;
  `open-preset-dialog()`, `save-preset(string)` e
  `cancel-preset-dialog()` sono le relative azioni.
- `MainWindow.preset-delete-visible`, `preset-delete-question`,
  `preset-delete-note` e `preset-delete-error` descrivono la conferma di
  eliminazione; `request-remove-preset(string)`,
  `confirm-delete-preset()` e `cancel-delete-preset()` sono le relative
  azioni.
- `MainWindow.system-selected`, `system-active` e `system-preset` descrivono
  il bersaglio globale; `select-system()`, `toggle-system()` e
  `remove-system()` sono le relative azioni.
- `MainWindow.system-enabled` determina **Sospendi / Riattiva** nel pannello
  principale, visibile solo con il sistema selezionato e una configurazione
  salvata; il comando conserva le impostazioni e riattiva con trial. `system-active`
  indica che il preset abilitato produce un effetto non neutro.
- `MainWindow.system-calibration: string` è il riepilogo in sola lettura dello
  della taratura esterna esposta dall'adapter, mostrato solo con il sistema selezionato.
- `MainWindow.preset-description` è usato solo per l’avviso del sistema con
  `invert`.
- `MainWindow.has-window-filters` indica se esistono filtri per finestra; la
  UI non riceve più l’elenco completo, che non veniva mostrato.
- Il controller gira su un thread dedicato: le callback Slint accodano azioni
  e il timer legge l’ultimo snapshot. Il thread UI non lancia `hyprctl`, così
  un compositor lento non blocca i pulsanti.

## Vincoli pratici

La revisione UX mantiene palette e struttura a due colonne. La sidebar espone
metadati brevi e dettagli completi tramite `WindowRow.full-detail`; le righe
supportano focus/Invio/Spazio. Il filtro dell'elenco è segnalato anche nella
barra collassata, senza cancellare query o cambiare bersaglio.

Il trial mostra anche `trial-window`. La taratura è richiudibile, ma
`calibration-warning` resta visibile indipendentemente dai dettagli.
La griglia preset ha un viewport limitato da `preset-grid-max-height` e
altezza stabile tra i gruppi, senza contenuto vuoto scorrevole per il gruppo
più corto. Il focus delle tessere ne mantiene la visibilità.

Aiuto raccoglie istruzioni e scorciatoie precedentemente permanenti; si apre
dalla sidebar, da Personalizzato o con F1, trattiene Tab e restituisce il focus alla
chiusura. La dicitura del reset generale ne rende esplicito l'ambito.

Il tema chiaro/scuro è definito nei token di `theme.slint`, senza duplicare il
layout. **Impostazioni** apre un dialogo centrato, separato dalla sidebar,
con sezioni Aspetto, Lingua e Area di notifica. Tre pulsanti selezionano
esplicitamente **Auto / Chiaro / Scuro**, senza ciclare:
`theme-index` e `theme-changed(int)` collegano Slint alla preferenza Rust
(`appearance.rs`), salvata atomicamente come quella della lingua.
`Palette.color-scheme` mantiene i widget standard coerenti; i token leggono
la palette nativa risolta anche in Auto, seguendo gli aggiornamenti di sistema.
Anteprime dei filtri e gradienti dei controlli mantengono i loro colori.
Le preferenze restano immediate; Tab rimane nel dialogo ed Esc lo chiude,
restituendo il focus al pulsante Impostazioni. Il contenuto scorre quando
lo spazio verticale è limitato. Aprire il dialogo non interrompe le prove.

La tray è opzionale e vive fuori dalla finestra: `tray.rs` espone un
StatusNotifierItem, non un secondo pannello. In **Impostazioni** la casella
`tray-enabled` usa `tray-changed(bool)`; la preferenza è la presenza di
`$XDG_CONFIG_HOME/autostart/lumen-tray.desktop`, quindi attivarla avvia subito
il processo residente e disattivarla lo chiude senza toccare i filtri. Il menu
apre il pannello e mostra lo stato del sistema con una sola azione rapida:
sospensione immediata, oppure ripresa tramite `--resume-system-trial`, che
richiama il pannello e riusa il trial di 6 secondi. Durante una prova l’unica
voce è **Apri Lumen per gestire la prova**; senza preset globale non compare
alcun interruttore. Il processo si chiude da solo quando l’autostart sparisce.

Il selettore **Tutte / Con filtro**, dopo **Tutto il sistema** e subito sopra
l'elenco delle finestre, usa
`MainWindow.only-filtered` e `window-filter-changed(bool)`. Il controller combina
la ricerca con la presenza di un filtro proprio, senza contare l'eredità dal
sistema. Lo stesso predicato serve modello, indice selezionato e navigazione
da tastiera, anche nella vista a icone. Cambiare vista non modifica bersaglio
o effetti; il valore predefinito a ogni avvio è **Tutte**.

La barra laterale è stato locale Slint: il pulsante accanto a **Lumen** o `Ctrl+B`
la chiude/riapre, senza cambiare selezione o filtri. Da chiusa resta una colonna
stretta con il pulsante di riapertura e la stessa `ListView` in modalità icone,
senza comandi nell'header. Le icone mantengono selezione, tooltip e azioni
accessibili; cambiare finestra non riapre la barra né applica filtri.
La freccia del pulsante è un SVG centrato, indipendente dalle metriche del font.
Il separatore permette
trascinamento e regolazione da tastiera (`←/→`, `Home/End`), rispettando i
limiti in `theme.slint` e lo spazio minimo per il contenuto. La larghezza scelta
resta durante la sessione, senza nuovo file di preferenze. `Ctrl+F` e la ricerca
digitata riaprono la barra se nascosta; dialoghi aperti mantengono la precedenza.

- Slint non usa CSS: i colori sono `#rrggbb` o `#rrggbbaa`, le misure sono
  `px`/`rem`.
- I layout disponibili sono `VerticalLayout`, `HorizontalLayout`,
  `GridLayout`, `FlexboxLayout` (con wrap), `ScrollView`, `ListView`.
- I widget standard (`Slider`, `ScrollView`, `ListView`) possono essere
  sostituiti da componenti custom se il design lo richiede.
- Le callback con parametri sono tipizzate: `callback select-window(string)`.
- Per animazioni e stati usare `states [...]` e `animate` di Slint.
- La UI deve restare usabile con la sola tastiera: `Esc` (cancella la
  ricerca), `Ctrl+Enter`,
  `Ctrl+F`, `Ctrl+R`, frecce su/giù.

## Nota sulla licenza

Slint è distribuito con licenza GPL-3.0, royalty-free 2.0 o commerciale.
Valuta la licenza prima di distribuire il binario.
