# Lumen for Wayland — Architettura (SOLID + TigerStyle)

## Obiettivo
Porting concettuale di Lumen su **Linux Wayland**, compatibile al 100% con qualsiasi hardware (Intel, AMD, NVIDIA, ARM/Raspberry Pi, Asahi) e progressivamente adattabile a tutti i compositor Wayland.

## Principi di Design

### 1. SOLID in Rust
- **S — Single Responsibility:**
  - `lumen-core`: logica pura di dominio, tipi vincolati, matematica colore/LUT, pianificazione luminosità unificata (hardware + ultra-dimming). Zero I/O.
  - `lumen-linux`: adattatori concreti per Linux (`sysfs`, `logind` D-Bus, `DDC/CI`, Wayland).
  - `lumen-cli` (e futuro `lumen-daemon` / `lumen-hud`): composizione delle dipendenze (Dependency Injection) e interazione utente.
- **O — Open/Closed:** Nuovi backend compositor (KWin, GNOME Shell, Hyprland) o nuovi filtri si aggiungono implementando i trait in `lumen-core::ports` senza modificare il core.
- **L — Liskov Substitution:** Ogni implementazione di `BrightnessControlPort` o `GammaOutputPort` rispetta esattamente i contratti `[0, 1000]` permille e le pre/post-condizioni.
- **I — Interface Segregation:** Trait piccoli e separati (`DisplayEnumeratorPort`, `BrightnessControlPort`, `GammaOutputPort`, `OverlayLumenPort`).
- **D — Dependency Inversion:** `LumenController` dipende esclusivamente da astrazioni (`ports`), mai da struct OS-specifiche.

### 2. TigerStyle
- **Invarianti esplicite (`assert!` / `debug_assert!`):** Validazione di pre-condizioni, post-condizioni e spazio negativo. I tipi di dominio rendono non rappresentabili stati invalidi (`Permille`, `Kelvin`, `GammaLut256`).
- **Limiti fissi e zero allocazioni illimitate:** Costanti esplicite (`MAX_DISPLAYS`, `MAX_SYSFS_DEVICES`, `GAMMA_LUT_LEN`, `MAX_RETRY_COUNT`), nessuna ricorsione, nessun loop senza limite superiore.
- **Unità esplicite nei nomi:** `_permille`, `_kelvin`, `_ms`, `_nits_ratio`. Aritmetica intera deterministica (`u16`/`u32`/`u64`) dove possibile.
- **Nessun `.unwrap()` / `.expect()` in produzione:** Tutti gli errori OS/I/O vengono propagati esplicitamente con `Result<T, DomainError>`. Le `assert!` sono riservate alle invarianti interne del programmatore.
- **Funzioni brevi, piatte e leggibili:** Early return, nesting ridotto, separazione netta tra calcolo puro e I/O.

### 3. Failsafe per modifiche visibili
- Ogni comando che altera la vista (`set`, `preset`, `cinema`, `cinema-live`, `hyprland-filter`) parte in **modalità trial** (default 15 secondi).
- L'utente conferma con **Invio** nel terminale oppure eseguendo `lumen-cli confirm`; se non conferma, la configurazione viene ripristinata automaticamente.
- `--no-trial` applica subito ed è riservato a un consenso esplicito (script o test controllati).
- Il plugin Hyprland ha un proprio timer di trial: se la CLI viene terminata, il filtro si disattiva comunque da solo.
- I trial di luminosità sono posseduti dal **daemon**, non dal processo CLI:
  se il client muore, la scadenza e il ripristino continuano. Senza daemon un
  trial hardware viene rifiutato prima di cambiare lo schermo.
- La conferma avviene su un socket privato in `$XDG_RUNTIME_DIR/lumen`, mai
  tramite PID o file condivisi in `/tmp`. Un solo trial può essere attivo per
  volta; `lumen-cli confirm` conferma quello corrente.

## Struttura a Fasi
Il pannello usa un contratto indipendente dal compositor (`FilterBackend`).
Parametri e stato dei filtri sono in `lumen-core::filters`; il rilevamento della
sessione seleziona l'adapter disponibile. I dettagli Hyprland (plugin, focus,
shader e codifica IPC) restano negli adapter. La taratura esterna è opzionale
e descritta tramite dati comuni; non è parte dei preset utente.

1. **Milestone 1 (Completata):** Core puro + Controllo unificato luminosità hardware (`sysfs`/`logind` + `DDC/CI`) + Pianificatore Ultra-Dimming + Matematica Temperatura Colore / LUT / Shadow Boost.
2. **Milestone 2 (Completata):** Backend Wayland puro (`wlr-gamma-control`, overlay click-through `wlr-layer-shell` / XDG fallback) + HUD leggero.
3. **Milestone 3 (In corso):** Motore shader portabile (`wgpu`: Vulkan + fallback GLES3) con modalità "Cinema / E-reader":
   - `lumen-gpu`: 7 filtri WGSL componibili, filter chain ping-pong e readback RGBA8.
   - `lumen-cli cinema`: cattura one-shot `wlr-screencopy` + overlay full-screen.
   - `lumen-cli cinema-ext` / `window-capture-ext`: cattura portabile one-shot via `ext-image-copy-capture-v1` (output e toplevel).
   - `lumen-cli cinema-live`: cattura live per-finestra via `hyprland_toplevel_export_manager_v1`, con buffer pool e release tracking.
   - Fallback automatico a `ext-image-copy-capture` in `cinema` quando `wlr-screencopy` non è disponibile.
   - Da completare: presentazione portabile (oltre a layer-shell) e loop live basato su ext; eventuale fallback PipeWire/`ashpd` per GNOME/KDE.
4. **Milestone 4 (Hyprland completata; altri bridge opzionali):** Bridge di controllo per filtri in-place per singola finestra:
   - `[x]` Hyprland: plugin C++ (`IWindowTransformer`) con shader per-finestra, maschera di arrotondamento, trial e auto-ripristino.
   - `[x]` CLI Rust: `hyprland-windows`, `hyprland-filter`, `hyprland-clear`, selezione per indirizzo Hyprland e failsafe.
   - `[ ]` KWin: effetto/plugin con bridge D-Bus.
   - `[ ]` GNOME/Mutter: estensione con bridge D-Bus.
