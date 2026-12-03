# Task: redesign the existing Lumen management panel

You are modifying an existing Rust + Slint desktop application. Read DESIGN.md, design-tokens.json, theme.slint, lumen-light.svg and lumen-dark.svg (PNG versions are also included). The supplied mockups are visual targets, not source code or screenshots of a functional application.

1. Inspect the repository, Slint version, existing UI components, Rust callbacks/properties/models, theme, translations, and filter/trial semantics. Identify the files to change.
2. Implement the reference layout in the existing application using responsive Slint layouts and reusable components. Preserve the existing Rust filter engine, public UI bridge and functionality. Do not replace the framework or use the mockup as a background image.
3. Apply the theme tokens, active/selected states, compact preset grid and four adjustment rows as supported by the actual application. Keep original slider limits and behavior. Use real app icons and actual data. Preserve language/theme choices, trial and licensing rules.
4. Do not implement per-window embedded panels; the management panel must remain centralized. Treat optional controls (enable toggle, pause all, compact mode) as proposals: do not invent backend APIs or change product semantics to match the demo. Prioritize existing behavior if the mockups conflict with it.
5. Run the existing build and tests, fix issues caused by the changes, and provide a summary of changed files, validation results, screenshots if available, and any design deviations or unavailable features.

Make focused edits to the existing repository. Avoid unrelated refactors. Use DESIGN.md as the specification and the mockups as the visual reference.
