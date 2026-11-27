# dimmer-gpu

Motore GPU portabile (wgpu: Vulkan + fallback GLES) per i filtri full-frame
della modalità Cinema/E-reader (Milestone 3).

## Layout

- `src/shaders/*.wgsl`: un file per filtro, più vertex shader e uniform comuni.
- `src/filters.rs`: `FilterKind`, `FilterParamsGpu` e la registry `FILTER_SPECS`.
- `src/cinema/preset.rs`: `CinemaPreset` e la registry `PRESET_SPECS`.
- `src/pipeline.rs` / `src/cinema/processor.rs`: pipeline e processing end-to-end.

## Aggiungere un filtro

1. Aggiungi un file `src/shaders/<nome>.wgsl` con il fragment shader. Deve
   dichiarare un entry point e usare il blocco uniform comune (`FilterParams`).
2. Aggiungi una variante a `FilterKind` in `src/filters.rs`.
3. Aggiungi una voce a `FILTER_SPECS` con nome, sorgente e entry point.
4. Se vuoi esporlo come preset, aggiungi una variante a `CinemaPreset` e una
   voce a `PRESET_SPECS` in `src/cinema/preset.rs`.

I test `naga` validano automaticamente ogni WGSL e la coerenza della registry;
non serve aggiornare liste duplicate.

## Rimuovere un filtro

Rimuovi il file `.wgsl`, la variante `FilterKind`, la voce in `FILTER_SPECS` e
l’eventuale preset collegato. I test falliscono se restano riferimenti orfani.

## Preset

Per aggiungere un preset: variante `CinemaPreset` + voce in `PRESET_SPECS`
(nome, `FilterKind`, funzione parametri). La CLI usa `from_name`/`all`, quindi
non serve modificare il parser.
