# Handoff — Preset salvati dall’utente

Stato: implementato il 2026-12-01. Eliminazione dalla UI rimandata a un
passaggio successivo.
Data: 2026-12-01.

Aggiornamento post-implementazione: la griglia unica è stata separata in due
tab, **Predefiniti** e **I tuoi**, con auto-passaggio a **I tuoi** dopo il
salvataggio. Il pulsante **Salva preset** vive nella card **Personalizzato**.

## Stato di partenza

- Branch `main`, pulito, 4 commit locali non ancora pubblicati rispetto a
  `origin/main`. Ultimo commit: `4407b29`.
- Build, Clippy e test verdi: 91 test Rust, 1 test GPU ignorato.
- Pannello bilingue (italiano/inglese) con scelta persistente in
  `~/.config/lumen/language`.
- La sidebar mostra titolo del documento, app, desktop e dimensioni.
- Il pannello conosce le regolazioni di **Personalizzato** tramite
  `PanelState::custom_params()` e le applica con il preset `custom`.
- Il plugin Hyprland espone solo preset GLSL statici. Non esiste un comando
  per aggiungerne uno a runtime.

## Obiettivo

Aggiungere un pulsante **Salva preset** nella card **Personalizzato** che salvi i valori
attuali di **Personalizzato** (luce, calore, contrasto, saturazione) con un
nome scelto dall’utente. Il preset salvato deve:

1. comparire nella griglia insieme ai preset integrati;
2. essere applicabile a una finestra e a **Tutto il sistema**;
3. usare sempre il trial di 6 secondi, con **Tieni**/**Annulla**;
4. mostrare il nome scelto nel badge, nella pillola del trial e nella riga
   del sistema;
5. restare disponibile dopo la chiusura e la riapertura del pannello;
6. funzionare in italiano e in inglese.

## Decisioni confermate

- Si salvano i valori di **Personalizzato**, non shader GLSL esterni.
- Il preset salvato è una voce della libreria del pannello, non un nuovo
  preset del plugin.
- L’applicazione usa il percorso `custom` già esistente: il plugin riceve
  i quattro parametri e non va modificato.
- Non si applica nulla al momento del salvataggio: salvare un preset non
  conferma un trial in corso né cambia il filtro attivo.

## Architettura

### Perché lato pannello

Il registro in `plugins/hyprland/lumen-hyprland/src/filters.cpp` è compilato
in C++ e non accetta preset dinamici. Aggiungere un registro persistente al
plugin richiederebbe nuovi comandi IPC, un file di stato del plugin,
validazione e gestione del ciclo di vita. Il percorso `custom` esiste già,
accetta parametri validati e funziona sia per finestra sia per sistema.

Quindi:

- **libreria**: file JSON del pannello;
- **applicazione**: `custom` con i parametri salvati;
- **visualizzazione**: il pannello traduce `custom` + parametri nel nome
  del preset salvato quando c’è una corrispondenza.

Limite accettato: un `custom` applicato da CLI con gli stessi parametri verrà
mostrato con il nome del preset salvato. È coerente col significato dei dati
e va documentato.

### Identificatori

Ogni preset salvato ha:

```rust
pub struct UserPreset {
    pub id: String,       // "user:morbido", stabile nel file
    pub name: String,     // "Morbido", mostrato in UI
    pub params: FilterParams,
}
```

- `id` deriva dal nome: minuscole ASCII, `a-z0-9`, gruppi separati da `-`,
  lunghezza massima 24; se vuoto si usa `preset`; in caso di collisione si
  aggiunge `-2`, `-3`, …
- L’`id` è salvato nel file, quindi non cambia se in futuro cambia la
  normalizzazione.
- `selected_preset` può contenere un id `user:…`; il resto del codice
  distingue gli id utente dai preset del plugin.

### Corrispondenza con lo stato del plugin

Il plugin riporta `custom` e i parametri con due decimali. Per rendere
affidabile il riconoscimento:

- al salvataggio i parametri vengono arrotondati a due decimali;
- il confronto usa i centesimi interi, non `f32 == f32`;
- si rifiuta un preset con parametri identici a uno già salvato, così il
  nome mostrato è sempre univoco;
- in caso di più corrispondenze (file modificato a mano) vince il primo.

Funzione pura condivisa, testabile senza backend:

```rust
fn match_user_preset<'a>(
    presets: &'a [UserPreset],
    params: FilterParams,
) -> Option<&'a UserPreset>;
```

### Persistenza

Percorso: `$XDG_CONFIG_HOME/lumen/presets.json`, con fallback
`~/.config/lumen/presets.json`.

Formato:

```json
{
  "version": 1,
  "presets": [
    {
      "id": "user:morbido",
      "name": "Morbido",
      "brightness": 0.85,
      "contrast": 1.10,
      "saturation": 0.70,
      "temperature": 0.20
    }
  ]
}
```

Regole:

- massimo 32 preset;
- nome obbligatorio, 1–32 caratteri, senza caratteri di controllo;
- nome unico senza distinzione tra maiuscole e minuscole;
- nome non uguale a un identificatore integrato (`neutral`, `night`,
  `ultradark`, `ereader`, `shadow`, `invert`, `crt`, `comic`, `custom`);
- parametri validati con `FilterParams::is_valid()`;
- file assente → libreria vuota;
- file corrotto o non leggibile → libreria vuota e avviso non bloccante;
- scrittura atomica: file temporaneo + rename, come già fa la lingua.

### Refactor del percorso di configurazione

`crates/lumen-panel/src/i18n.rs` ha già `preference_path()` privato. Estrarre
in `crates/lumen-panel/src/paths.rs`:

```rust
pub fn config_dir() -> Option<PathBuf>;
pub fn config_file(name: &str) -> Option<PathBuf>;
```

`i18n` usa `config_file("language")`, i preset usano
`config_file("presets.json")`.

## Modifiche per file

### Nuovo `crates/lumen-panel/src/presets.rs`

- `UserPreset`, `PresetStore` (o funzioni libere) con:
  - `load() -> (Vec<UserPreset>, Option<String>)`;
  - `save(&[UserPreset]) -> io::Result<()>`;
  - `add(&mut Vec<UserPreset>, name, params) -> Result<UserPreset, PresetError>`;
  - `make_id`, `validate_name`, `rounded`, `params_match`;
  - `match_user_preset`.
- `PresetError` con varianti tipizzate: nome vuoto, troppo lungo, duplicato,
  riservato, troppi preset, parametri duplicati, I/O.
- DTO serde separato (`StoredPreset`) per non aggiungere `Serialize` a
  `FilterParams` in `lumen-linux`.
- Dipendenze: `serde` con `derive` e `serde_json` in `lumen-panel`.
- Test unitari in fondo al modulo.

### `crates/lumen-panel/src/paths.rs` (nuovo)

- `config_dir`, `config_file`.
- `i18n.rs` aggiornato per usarlo.

### `crates/lumen-panel/src/controller.rs`

Nuovi campi:

```rust
user_presets: Vec<UserPreset>,
preset_dialog_open: bool,
preset_dialog_error: Option<Notice>,
```

Nuovi metodi pubblici:

```rust
pub fn open_preset_dialog(&mut self);
pub fn cancel_preset_dialog(&mut self);
pub fn save_user_preset(&mut self, name: &str);
pub fn preset_dialog_open(&self) -> bool;
pub fn preset_dialog_error(&self) -> Option<&str>;
pub fn preset_values_summary(&self) -> String; // per il dialogo
```

Comportamento:

- `open_preset_dialog`: disponibile quando c’è un bersaglio selezionato;
  azzera l’errore.
- `save_user_preset`:
  1. valida il nome;
  2. arrotonda `custom_params`;
  3. aggiunge alla libreria;
  4. scrive il file;
  5. chiude il dialogo e imposta lo stato “Preset salvato.”;
  6. aggiorna la griglia senza applicare nulla.
  In caso di errore il dialogo resta aperto con il messaggio.
- `refresh_presets`: unisce i preset del plugin con quelli utente. Se il
  preset selezionato non esiste più, ricade sul primo disponibile.
- `select_preset`: accetta anche gli id `user:…`.
- `apply_selected`:
  - id utente → `apply_custom(params)` o
    `apply_system("custom", params)`;
  - il trial usa il nome visualizzato del preset;
  - nessun cambiamento per i preset integrati.
- `custom_active`: resta basato su `custom`; la UI distingue il nome.
- `begin_window_trial` / `begin_system_trial`: il campo `preset` di
  `PendingTrial` diventa un’etichetta già risolta (nome utente o nome
  tradotto del preset integrato). `countdown_text` riceve l’etichetta e non
  richiama `preset_label`.
- Nuovo helper:

```rust
pub fn preset_display(&self, preset: &str, params: Option<FilterParams>) -> String;
```

usato da badge, pillola sistema, riepilogo della finestra e stato del trial.

### `crates/lumen-panel/src/ui_bridge.rs`

- Espone `preset-dialog-visible`, `preset-dialog-error`, `preset-values`.
- Nuovi callback: `open-preset-dialog()`, `save-preset(string)`,
  `cancel-preset-dialog()`.
- `PresetRow` guadagna `user: bool` per lo stile e per l’etichetta
  accessibile.
- I badge usano `state.preset_display(...)`:
  - filtro finestra `custom` + parametri corrispondenti → nome utente;
  - sistema `custom` + parametri corrispondenti → nome utente;
  - altrimenti comportamento attuale.
- La riga “Filtro proprio / Eredita” usa lo stesso helper.
- Test del mapping `custom` + parametri → nome utente.

### `crates/lumen-panel/ui/app.slint`

- `PresetRow` con `user: bool`.
- Riga del titolo Preset:

```text
Preset                              [+]
```

  `ActionButton` compatto, testo `+`, etichetta accessibile
  “Salva le impostazioni attuali come preset”, disabilitato senza selezione.
- Overlay del dialogo, dichiarato dopo `shortcut-scope` così copre la
  finestra:
  - scrim semitrasparente, click per annullare;
  - card con titolo “Salva preset”, `TextInput` per il nome, riepilogo dei
    quattro valori, errore inline, **Annulla** e **Salva**;
  - `TextInput.accepted` salva; `Esc` annulla;
  - focus sul campo all’apertura e ripristino del focus alla chiusura.
- **Correzione necessaria**: il `capture-key-pressed` globale che avvia la
  ricerca deve ignorare i tasti quando `preset-dialog-visible` è vero,
  altrimenti digitare il nome finisce nella ricerca.
- I preset utente possono avere un piccolo indicatore (punto o bordo
  diverso) per distinguerli dai preset integrati.

### Traduzioni

Aggiungere a `crates/lumen-panel/translations/it/LC_MESSAGES/lumen-panel.po`:

- “Save preset” / “Salva preset”
- “Preset name” / “Nome del preset”
- “Save” / “Salva”
- “Save current settings as a preset” / “Salva le impostazioni attuali come preset”
- “Preset saved.” / “Preset salvato.”
- “Enter a preset name.” / “Inserisci un nome per il preset.”
- “This name is already used.” / “Questo nome è già in uso.”
- “This name is reserved.” / “Questo nome è riservato.”
- “A preset with these settings already exists.” /
  “Esiste già un preset con queste impostazioni.”
- “Too many saved presets.” / “Hai raggiunto il numero massimo di preset salvati.”
- “Could not save presets.” / “Impossibile salvare i preset.”
- “Could not load saved presets.” / “Impossibile caricare i preset salvati.”
- “Saves the current Custom values: brightness {0}, warmth {1}, contrast {2}, saturation {3}.” /
  “Salva i valori attuali di Personalizzato: luce {0}, calore {1}, contrasto {2}, saturazione {3}.”

### Documentazione

- `crates/lumen-panel/README.md`: pulsante **Salva preset**, cosa salva, dove sta il
  file, limite di 32, niente applicazione automatica.
- `docs/ux-ui.md`: flusso “regola Personalizzato → salva con un nome →
  applica a finestra o sistema”.
- `docs/ui-design.md`: nuove proprietà e callback del contratto Slint.

## Casi limite

| Caso | Comportamento |
|---|---|
| Nome vuoto o solo spazi | Errore nel dialogo, nessun salvataggio |
| Nome > 32 caratteri | Errore nel dialogo |
| Nome uguale a un preset integrato | Errore “nome riservato” |
| Nome duplicato (case-insensitive) | Errore |
| Parametri identici a un preset esistente | Errore, per rendere univoco il nome mostrato |
| 32 preset già salvati | Errore |
| File corrotto | Libreria vuota + avviso; il pannello resta usabile |
| Preset eliminato a mano dal file mentre è selezionato | Al refresh ricade sul primo preset disponibile |
| Trial in corso durante il salvataggio | Il preset viene salvato; il trial continua e può scadere normalmente |
| Applicazione di un preset utente | Sempre con trial di 6 s |
| Preset utente applicato da CLI | Il pannello mostra il nome utente se i parametri coincidono |

## Test

### Unitari

- Creazione dell’id: nomi ASCII, spazi, caratteri non ASCII, nome vuoto,
  collisioni.
- Validazione: vuoto, lungo, riservato, duplicato.
- Arrotondamento e confronto a due decimali.
- `match_user_preset` con 0, 1 e più corrispondenze.
- Roundtrip salvataggio/caricamento.
- JSON corrotto → vuoto + avviso.
- Limite di 32.
- Parametri duplicati rifiutati.

### Integrazione nell’istanza Hyprland isolata

Estendere `/tmp/opencode/lumen-isolated/check.py`:

1. selezionare una finestra, applicare **Personalizzato** con valori noti;
2. aprire il dialogo col pulsante **Salva preset** nella card Personalizzato;
3. digitare “Morbido” e premere Invio;
4. verificare che la tessera compaia e che `presets.json` contenga i valori
   arrotondati;
5. cliccare la tessera: trial di 6 s con testo “Morbido”;
6. **Tieni**: il badge e la riga della finestra mostrano “Morbido”;
7. riavviare il pannello: la tessera è ancora presente e riapplicabile;
8. selezionare **Tutto il sistema** e applicare “Morbido”: la pillola del
   sistema e il trial mostrano il nome;
9. nome duplicato: il dialogo resta aperto e mostra l’errore;
10. digitare nel dialogo non modifica la ricerca;
11. finestra stretta (860 px): dialogo e pulsanti restano raggiungibili;
12. `Esc` chiude il dialogo senza salvare;
13. ripetere i punti principali in inglese.

Controllare anche che salvare durante un trial non invii `confirm` al plugin.

## Ordine di implementazione

1. `paths.rs` + refactor di `i18n.rs`; test.
2. `presets.rs` con store, validazione, mapping; test unitari.
3. Integrazione nel controller: refresh, selezione, applicazione, dialogo;
   test del mapping.
4. UI Slint: pulsante, dialogo, `PresetRow.user`, correzione della cattura
   dei tasti.
5. Traduzioni e documentazione.
6. Build, Clippy, test, integrazione isolata.
7. Commit unico: “Add saved custom presets to the panel”.

## Fuori scope

- Eliminazione dalla UI: il file resta modificabile a mano. Consigliata come
  seguito, con una “×” sulle tessere utente e conferma.
- Import/export di preset.
- Preset per classe/app o per desktop.
- Sincronizzazione tra macchine.
- Nuovi shader GLSL.

## Rischi

- **Focus e tastiera**: l’overlay deve impedire che la cattura globale dei
  tasti scriva nella ricerca. È il punto più delicato della UI.
- **Corrispondenza dei parametri**: il plugin riporta due decimali; senza
  arrotondamento e confronto a centesimi il nome utente potrebbe non
  comparire.
- **File utente**: un JSON scritto male non deve impedire l’avvio; va gestito
  come libreria vuota con avviso.
- **Accessibilità**: `TextInput` e pulsanti del dialogo devono avere
  etichette tradotte e focus visibile; verificare con AT-SPI.

## Definizione di “fatto”

- Il pulsante **Salva preset** è nella card **Personalizzato** e apre il dialogo.
- Un preset salvato compare, si applica con trial, mostra il suo nome in
  badge/pillola e sopravvive al riavvio.
- Funziona su finestra e su **Tutto il sistema**.
- Errori di nome e duplicati sono comprensibili, in entrambe le lingue.
- Build, Clippy, test unitari e integrazione isolata verdi.
