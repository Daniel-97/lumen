//! Compiles the Slint UI files into Rust at build time.

fn main() -> Result<(), slint_build::CompileError> {
    slint_build::compile("ui/app.slint")?;
    Ok(())
}
