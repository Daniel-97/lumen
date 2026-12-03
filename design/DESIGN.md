# Lumen — UI redesign specification

## Scope
Redesign the existing Rust/Slint control panel, not the filtering engine. The SVGs are illustrative reference designs, not runtime UI or exact shader output. Both themes use the same layout. English UI labels are examples; preserve existing localization.

## Layout
- Reference canvas 840 × 660 logical px, resizable. Sidebar 235 px, main area fills remainder with 26 px padding. Sidebar and main body scroll independently when necessary; keep footer reachable. Use Slint layouts rather than fixed SVG coordinates. At narrow widths collapse sidebar or reduce preset grid to 2 columns.
- Sidebar: Lumen header, collapse action, search, GLOBAL section with Whole system, WINDOWS section with count, All / Active filter tabs, scrollable window list, Settings and Help at bottom. Retain all nine sample windows as illustrative content only; bind real models.
- Window row: application icon 23–24 px, primary title with ellipsis, secondary desktop/application and active preset; selected row uses accent-tinted background and 3 px accent rail. Active filter uses green dot and explicit preset/state text; selection and activity are independent. Hover quick remove is optional and must be keyboard accessible if implemented.
- Main: selected application icon 37 px, title 18 px semibold, context line 11 px, enable toggle if existing semantics permit. Status strip shows current effective filter and appropriate remove action. Presets section, four-column grid, adjustments, save action, status footer.
- Preset tiles: 132 × 76 px at reference width, 7 px radius, 7 px padding, preview with Aa and sample text; selected border and checkmark. Built-in / My presets tabs. Render previews from actual filter parameters when possible, not invented colors; CRT scanlines are illustrative.
- Adjustments: four rows (Brightness, Warmth, Contrast, Saturation), each with icon, label, flexible track, numeric value aligned right. Track 7 px, thumb 15 px, warmth gradient cool to warm. Maintain real ranges, units, defaults, quantization and trial behavior. No hardcoded demo values. Show advanced rows only if supported. Reset and save as preset keep existing semantics.
- Footer: global status count and optional Pause all filters; move theme/language to Settings only if existing access remains discoverable. Trial expiry/remaining time must remain visible and accurate, preferably near adjustments. Do not remove licensing/trial restrictions.

## Visual system
Use design-tokens.json and theme.slint. Neutral surfaces, restrained borders, no decorative shadows. System font or Inter if already bundled; use logical pixels. Base spacing 4 px. Text 13 px, secondary 11–12 px, section 14 px semibold, title 18–20 px semibold. Secondary light text and active green are slightly darker than the initial chat concept for legibility. Respect existing system theme behavior and test contrast, keyboard focus, high DPI and long translated labels.

## State and behavior
- Distinguish no filter, inherited global filter, explicit filter, temporarily previewing, disabled/expired, and selected window according to actual backend state. Do not infer activity from selection. Global filter applies only according to existing rules.
- Preset selection, custom edits, save/reset, removal, search, filtering, theme and localization should preserve existing callbacks and data models. Do not create two sources of truth. Use real window IDs, not title strings.
- Toggle and Pause all are proposed affordances, not required backend features. If unavailable, use existing actions or omit them. Compact mode is optional future work, not part of this redesign; do not build per-window popups.
- Optional future compact mode: standalone small Lumen window, selecting last focused external window if platform support exists; never require embedding a panel in another app.

## Slint implementation approach
Inspect Cargo.toml, build.rs, existing .slint files and Rust bridge first. Reuse existing exported component properties, callbacks, model types and translations. Import LumenTheme from theme.slint or merge into the existing theme system. Consider reusable WindowRow, PresetTile, AdjustmentRow and SectionHeader components. Prefer VerticalLayout, HorizontalLayout, GridLayout and existing ScrollView/ListView components. Use existing icons, not SVG mockup glyphs. Reuse native controls where possible; for custom controls preserve keyboard/mouse interaction, accessibility and focus states. Match project Slint version; the included theme is an uncompiled starter, not a verified drop-in replacement.

## Acceptance checks
- Existing filter engine, window discovery, global inheritance, preset persistence and trial rules unchanged.
- Light and dark themes closely match reference; all UI remains usable at existing minimum window size and high DPI.
- Real active/selected states and counts, correct live adjustment values, no clipping of normal or long translated strings.
- Search and Active tabs work; no duplicated window titles when avoidable; scrolling works with many windows.
- Run existing build/test commands (at minimum cargo check if applicable), report failures and capture before/after screenshots if possible. No unrelated refactors.
