//! Compiles the Slint UI files into Rust at build time.

use std::fmt::Write as _;
use std::path::PathBuf;

use rspolib::TranslatedEntry;
use slint_build::{CompilerConfiguration, DefaultTranslationContext};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = "translations/it/LC_MESSAGES/lumen-panel.po";
    println!("cargo:rerun-if-changed={catalog}");
    let configuration = CompilerConfiguration::new()
        .with_bundled_translations("translations")
        .with_default_translation_context(DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", configuration)?;

    // Rust messages and Slint labels share one catalog.
    let mut lookup = String::from("fn italian(source: &str) -> &str {\n    match source {\n");
    for entry in rspolib::pofile(catalog)?.entries {
        if entry.translated()
            && entry.msgctxt.is_none()
            && let Some(translation) = entry.msgstr
        {
            writeln!(lookup, "        {:?} => {:?},", entry.msgid, translation)?;
        }
    }
    lookup.push_str("        _ => source,\n    }\n}\n");
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    std::fs::write(out.join("panel_translations.rs"), lookup)?;
    Ok(())
}
