//! Read-only support for the `vibrancy.frag` color panel.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const MAX_SHADER_BYTES: u64 = 64 * 1024;

/// The configured Hyprland screen shader, even if its controls are unknown.
#[derive(Debug, Clone, PartialEq)]
pub struct HyprlandScreenShader {
    /// File name as shown in the panel.
    pub name: String,
    /// Values understood for the supported `vibrancy.frag` format.
    pub vibrancy: Option<VibrancyCalibration>,
}

/// Display calibration read from `vibrancy.frag`, independent of Lumen's sliders.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VibrancyCalibration {
    /// Saturation multiplier; `1.0` is neutral.
    pub saturation: f32,
    /// Contrast multiplier; `1.0` is neutral.
    pub contrast: f32,
    /// Temperature adjustment; positive values warm, negative values cool.
    pub warmth: f32,
}

pub(super) fn read_configured_shader(path: &Path) -> Option<HyprlandScreenShader> {
    let name = path.file_name()?.to_string_lossy();
    let vibrancy = if name == "vibrancy.frag" {
        read_vibrancy(path)
    } else {
        None
    };
    Some(HyprlandScreenShader {
        name: name.into_owned(),
        vibrancy,
    })
}

fn read_vibrancy(path: &Path) -> Option<VibrancyCalibration> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_SHADER_BYTES {
        return None;
    }
    let mut source = String::new();
    let bytes = File::open(path)
        .ok()?
        .take(MAX_SHADER_BYTES + 1)
        .read_to_string(&mut source)
        .ok()?;
    if bytes as u64 > MAX_SHADER_BYTES {
        return None;
    }
    parse_vibrancy(&source)
}

fn parse_vibrancy(source: &str) -> Option<VibrancyCalibration> {
    let mut saturation = None;
    let mut contrast = None;
    let mut warmth = None;

    for line in without_comments(source).lines() {
        let Some((declaration, value)) = line.split_once('=') else {
            continue;
        };
        let mut words = declaration.split_whitespace();
        let slot = match (words.next(), words.next(), words.next(), words.next()) {
            (Some("const"), Some("float"), Some("SAT"), None) => &mut saturation,
            (Some("const"), Some("float"), Some("CONTR"), None) => &mut contrast,
            (Some("const"), Some("float"), Some("WARM"), None) => &mut warmth,
            _ => continue,
        };
        let value = value.trim().strip_suffix(';')?.trim().parse::<f32>().ok()?;
        if !value.is_finite() || slot.replace(value).is_some() {
            return None;
        }
    }

    Some(VibrancyCalibration {
        saturation: saturation?,
        contrast: contrast?,
        warmth: warmth?,
    })
}

fn without_comments(source: &str) -> String {
    let mut code = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        match (ch, chars.peek()) {
            ('/', Some('/')) => {
                if chars.any(|ch| ch == '\n') {
                    code.push('\n');
                }
            }
            ('/', Some('*')) => {
                chars.next();
                while let Some(ch) = chars.next() {
                    if ch == '*' && chars.next_if_eq(&'/').is_some() {
                        break;
                    }
                }
                code.push(' ');
            }
            _ => code.push(ch),
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_vibrancy_color_panel_constants() {
        let source = "\
            // const float SAT = 9.0;
            /*
            const float CONTR = 9.0;
            */
            const float SAT   = 1.40; // base saturation
            const float CONTR = 1.04;
            const /* temperature */ float WARM=-0.08;
        ";
        assert_eq!(
            parse_vibrancy(source),
            Some(VibrancyCalibration {
                saturation: 1.40,
                contrast: 1.04,
                warmth: -0.08,
            })
        );
    }

    #[test]
    fn leaves_unrecognized_shaders_without_values() {
        assert_eq!(read_configured_shader(Path::new("")), None);
        assert_eq!(
            read_configured_shader(Path::new("/shaders/other shader.frag")),
            Some(HyprlandScreenShader {
                name: "other shader.frag".to_owned(),
                vibrancy: None,
            })
        );
        assert_eq!(parse_vibrancy("const float SAT = 1.40;"), None);
        let source = "const float SAT = 1.4;\nconst float CONTR = 1.04;\n";
        for warmth in ["nan", "0.0 / 0.0", "0.0;\nconst float WARM = 0.1"] {
            assert_eq!(
                parse_vibrancy(&format!("{source}const float WARM = {warmth};")),
                None
            );
        }
    }
}
