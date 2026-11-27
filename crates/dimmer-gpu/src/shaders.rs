//! Compile-time embedded WGSL shader source strings for all visual filters.
//!
//! Each filter is a fullscreen fragment shader consuming a sampled input texture
//! and a uniform buffer of filter parameters.

/// Common vertex shader: fullscreen triangle (3 vertices, no vertex buffer needed).
pub const FULLSCREEN_VERT: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    // Fullscreen triangle covering clip space [-1,1]x[-1,1] with 3 vertices.
    var out: VertexOutput;
    let x = f32(i32(vertex_index & 1u) * 4 - 1);
    let y = f32(i32(vertex_index & 2u) * 2 - 1);
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}
"#;

/// Shared uniform layout: all filters read from the same compact parameter block.
pub const FILTER_UNIFORMS_STRUCT: &str = r#"
struct FilterParams {
    // Brightness / color [0]
    brightness: f32,       // 0.0 = black, 1.0 = neutral, >1.0 = boost
    temperature_shift: f32, // -1.0 = cool blue, 0.0 = neutral, 1.0 = warm amber
    saturation: f32,       // 0.0 = grayscale, 1.0 = neutral, 2.0 = vivid
    contrast: f32,         // 0.0 = flat, 1.0 = neutral, 2.0 = punchy

    // Filter intensities [16]
    shadow_boost: f32,     // 0.0 = off, 1.0 = full lift
    ereader: f32,          // 0.0 = off, 1.0 = full paper mode
    smart_invert: f32,     // 0.0 = off, 1.0 = full luminance inversion
    _pad0: f32,

    // Retro filter params [32]
    crt_intensity: f32,    // 0.0 = off, 1.0 = full CRT effect
    onebit_threshold: f32, // 0.0 = off, >0 = dithered 1-bit at this threshold
    comic_intensity: f32,  // 0.0 = off, 1.0 = full comic/posterize
    _pad1: f32,

    // Viewport [48]
    resolution: vec2<f32>, // output width, height in pixels
    time: f32,             // monotonic seconds for animated effects (CRT flicker)
    _pad2: f32,
};
"#;

/// **E-reader** shader: warm paper tone, contrast compression, optional grain.
pub const EREADER_FRAG: &str = r#"
@group(0) @binding(0) var input_tex: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> params: FilterParams;

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_ereader(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let src = textureSample(input_tex, input_sampler, uv);
    let lum = luminance(src.rgb);

    // Paper colors: warm white background, dark sepia ink.
    let paper = vec3<f32>(0.94, 0.90, 0.82);
    let ink   = vec3<f32>(0.20, 0.16, 0.12);

    // Compress dynamic range to simulate matte paper reflection.
    let paper_black = 0.04 * params.ereader;
    let paper_white = 1.0 - 0.14 * params.ereader;
    let compressed = paper_black + lum * (paper_white - paper_black);

    let tinted = mix(ink, paper, compressed);
    let result = mix(src.rgb, tinted, params.ereader);
    return vec4<f32>(result, src.a);
}
"#;

/// **Shadow Boost** shader: lifts dark regions via smooth gamma curve.
pub const SHADOW_BOOST_FRAG: &str = r#"
@group(0) @binding(0) var input_tex: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> params: FilterParams;

@fragment
fn fs_shadow_boost(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let src = textureSample(input_tex, input_sampler, uv);
    // Gamma lift: exponent from 1.0 (off) down to 0.55 (full boost).
    let gamma = 1.0 - 0.45 * params.shadow_boost;
    let lifted = pow(clamp(src.rgb, vec3(0.0), vec3(1.0)), vec3(gamma));
    let result = mix(src.rgb, lifted, params.shadow_boost);
    return vec4<f32>(result, src.a);
}
"#;

/// **Smart Dark Mode** shader: luminance inversion preserving hue and photo content.
pub const SMART_INVERT_FRAG: &str = r#"
@group(0) @binding(0) var input_tex: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> params: FilterParams;

fn rgb_to_hsl(c: vec3<f32>) -> vec3<f32> {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    let l = (mx + mn) * 0.5;
    if mx == mn { return vec3(0.0, 0.0, l); }
    let d = mx - mn;
    let s = select(d / (mx + mn), d / (2.0 - mx - mn), l > 0.5);
    var h: f32;
    if mx == c.r {
        h = (c.g - c.b) / d + select(0.0, 6.0, c.g < c.b);
    } else if mx == c.g {
        h = (c.b - c.r) / d + 2.0;
    } else {
        h = (c.r - c.g) / d + 4.0;
    }
    return vec3(h / 6.0, s, l);
}

fn hue2rgb(p: f32, q: f32, t_in: f32) -> f32 {
    var t = t_in;
    if t < 0.0 { t += 1.0; }
    if t > 1.0 { t -= 1.0; }
    if t < 1.0/6.0 { return p + (q - p) * 6.0 * t; }
    if t < 1.0/2.0 { return q; }
    if t < 2.0/3.0 { return p + (q - p) * (2.0/3.0 - t) * 6.0; }
    return p;
}

fn hsl_to_rgb(hsl: vec3<f32>) -> vec3<f32> {
    if hsl.y == 0.0 { return vec3(hsl.z); }
    let q = select(hsl.z * (1.0 + hsl.y), hsl.z + hsl.y - hsl.z * hsl.y, hsl.z < 0.5);
    let p = 2.0 * hsl.z - q;
    return vec3(
        hue2rgb(p, q, hsl.x + 1.0/3.0),
        hue2rgb(p, q, hsl.x),
        hue2rgb(p, q, hsl.x - 1.0/3.0),
    );
}

@fragment
fn fs_smart_invert(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let src = textureSample(input_tex, input_sampler, uv);
    let hsl = rgb_to_hsl(src.rgb);

    // Invert only lightness, preserve hue and saturation.
    let inverted_hsl = vec3(hsl.x, hsl.y, 1.0 - hsl.z);
    let inverted = hsl_to_rgb(inverted_hsl);

    // Detect "photo-like" pixels: high saturation + mid-lightness = likely photo content.
    let photo_score = hsl.y * (1.0 - abs(hsl.z - 0.5) * 2.0);
    let mask = 1.0 - smoothstep(0.15, 0.4, photo_score);

    let result = mix(src.rgb, inverted, params.smart_invert * mask);
    return vec4<f32>(result, src.a);
}
"#;

/// **CRT TV** shader: scanlines, slight barrel distortion, phosphor glow, flicker.
pub const CRT_FRAG: &str = r#"
@group(0) @binding(0) var input_tex: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> params: FilterParams;

fn barrel_distort(uv: vec2<f32>, strength: f32) -> vec2<f32> {
    let centered = uv - 0.5;
    let r2 = dot(centered, centered);
    let distorted = centered * (1.0 + strength * r2);
    return distorted + 0.5;
}

@fragment
fn fs_crt(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let intensity = params.crt_intensity;
    if intensity < 0.001 {
        return textureSample(input_tex, input_sampler, uv);
    }

    // Barrel distortion (subtle curvature).
    let curved_uv = barrel_distort(uv, 0.15 * intensity);
    if curved_uv.x < 0.0 || curved_uv.x > 1.0 || curved_uv.y < 0.0 || curved_uv.y > 1.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    var color = textureSample(input_tex, input_sampler, curved_uv).rgb;

    // Scanlines: darken every other row.
    let scanline = sin(curved_uv.y * params.resolution.y * 3.14159) * 0.5 + 0.5;
    let scanline_dim = 1.0 - intensity * 0.3 * (1.0 - scanline);
    color *= scanline_dim;

    // Phosphor RGB sub-pixel separation.
    let px = curved_uv.x * params.resolution.x;
    let sub = i32(px) % 3;
    var phosphor = vec3<f32>(0.7);
    if sub == 0 { phosphor.r = 1.0; }
    else if sub == 1 { phosphor.g = 1.0; }
    else { phosphor.b = 1.0; }
    color = mix(color, color * phosphor, 0.3 * intensity);

    // Subtle temporal flicker.
    let flicker = 1.0 - 0.02 * intensity * sin(params.time * 60.0);
    color *= flicker;

    // Slight glow / bloom on bright pixels.
    let brightness = dot(color, vec3(0.299, 0.587, 0.114));
    let glow = smoothstep(0.6, 1.0, brightness) * 0.15 * intensity;
    color += glow;

    return vec4<f32>(clamp(color, vec3(0.0), vec3(1.0)), 1.0);
}
"#;

/// **1-bit dithered** shader: ordered Bayer 4x4 dithering to black/white.
pub const ONEBIT_FRAG: &str = r#"
@group(0) @binding(0) var input_tex: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> params: FilterParams;

fn bayer4x4(pos: vec2<i32>) -> f32 {
    // Bayer 4x4 ordered dithering matrix (normalized to [0,1]).
    let x = pos.x & 3;
    let y = pos.y & 3;
    let idx = y * 4 + x;
    // Hardcoded Bayer 4x4 lookup (no array indexing needed).
    var val: f32;
    if idx == 0 { val = 0.0; } else if idx == 1 { val = 8.0; }
    else if idx == 2 { val = 2.0; } else if idx == 3 { val = 10.0; }
    else if idx == 4 { val = 12.0; } else if idx == 5 { val = 4.0; }
    else if idx == 6 { val = 14.0; } else if idx == 7 { val = 6.0; }
    else if idx == 8 { val = 3.0; } else if idx == 9 { val = 11.0; }
    else if idx == 10 { val = 1.0; } else if idx == 11 { val = 9.0; }
    else if idx == 12 { val = 15.0; } else if idx == 13 { val = 7.0; }
    else if idx == 14 { val = 13.0; } else { val = 5.0; }
    return (val + 0.5) / 16.0;
}

@fragment
fn fs_onebit(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let src = textureSample(input_tex, input_sampler, uv);
    let lum = dot(src.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));

    let pixel_pos = vec2<i32>(vec2<f32>(uv * params.resolution));
    let threshold = bayer4x4(pixel_pos);

    let bit = select(0.0, 1.0, lum > threshold * params.onebit_threshold);
    let result = mix(src.rgb, vec3(bit), params.onebit_threshold);
    return vec4<f32>(result, src.a);
}
"#;

/// **Comic / Posterize** shader: edge detection + color quantization.
pub const COMIC_FRAG: &str = r#"
@group(0) @binding(0) var input_tex: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> params: FilterParams;

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_comic(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let src = textureSample(input_tex, input_sampler, uv);
    let texel = 1.0 / params.resolution;

    // Sobel edge detection on luminance.
    let tl = luminance(textureSample(input_tex, input_sampler, uv + vec2(-texel.x, -texel.y)).rgb);
    let tc = luminance(textureSample(input_tex, input_sampler, uv + vec2(0.0, -texel.y)).rgb);
    let tr = luminance(textureSample(input_tex, input_sampler, uv + vec2(texel.x, -texel.y)).rgb);
    let ml = luminance(textureSample(input_tex, input_sampler, uv + vec2(-texel.x, 0.0)).rgb);
    let mr = luminance(textureSample(input_tex, input_sampler, uv + vec2(texel.x, 0.0)).rgb);
    let bl = luminance(textureSample(input_tex, input_sampler, uv + vec2(-texel.x, texel.y)).rgb);
    let bc = luminance(textureSample(input_tex, input_sampler, uv + vec2(0.0, texel.y)).rgb);
    let br = luminance(textureSample(input_tex, input_sampler, uv + vec2(texel.x, texel.y)).rgb);

    let gx = -tl - 2.0*ml - bl + tr + 2.0*mr + br;
    let gy = -tl - 2.0*tc - tr + bl + 2.0*bc + br;
    let edge = sqrt(gx*gx + gy*gy);
    let edge_mask = smoothstep(0.05, 0.2, edge);

    // Posterize: quantize to N levels.
    let levels = 5.0;
    let posterized = floor(src.rgb * levels + 0.5) / levels;

    // Blend: posterized color with dark ink edges.
    let ink = vec3<f32>(0.1, 0.08, 0.06);
    var result = mix(posterized, ink, edge_mask * params.comic_intensity);
    result = mix(src.rgb, result, params.comic_intensity);
    return vec4<f32>(result, src.a);
}
"#;

/// **Combined / passthrough** shader for brightness, temperature, saturation, contrast adjustments.
pub const COLOR_ADJUST_FRAG: &str = r#"
@group(0) @binding(0) var input_tex: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> params: FilterParams;

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_color_adjust(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let src = textureSample(input_tex, input_sampler, uv);
    var color = src.rgb;

    // Brightness.
    color *= params.brightness;

    // Temperature shift: warm (+) adds amber, cool (-) adds blue.
    let warm = vec3<f32>(1.0, 0.85, 0.65);
    let cool = vec3<f32>(0.75, 0.88, 1.0);
    if params.temperature_shift > 0.0 {
        color = mix(color, color * warm, params.temperature_shift);
    } else if params.temperature_shift < 0.0 {
        color = mix(color, color * cool, -params.temperature_shift);
    }

    // Saturation.
    let lum = luminance(color);
    color = mix(vec3(lum), color, params.saturation);

    // Contrast (pivot at 0.5).
    color = (color - 0.5) * params.contrast + 0.5;

    return vec4<f32>(clamp(color, vec3(0.0), vec3(1.0)), src.a);
}
"#;

/// Returns a combined WGSL module for a specific filter, including vertex shader,
/// uniform struct, and the requested fragment shader.
pub fn build_shader_module(filter_frag: &str) -> String {
    let mut module = String::with_capacity(
        FULLSCREEN_VERT
            .len()
            .saturating_add(FILTER_UNIFORMS_STRUCT.len())
            .saturating_add(filter_frag.len())
            .saturating_add(32),
    );
    module.push_str(FILTER_UNIFORMS_STRUCT);
    module.push_str(FULLSCREEN_VERT);
    module.push_str(filter_frag);
    module
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::FilterKind;

    const ALL_FILTERS: [FilterKind; 7] = [
        FilterKind::ColorAdjust,
        FilterKind::EReader,
        FilterKind::ShadowBoost,
        FilterKind::SmartInvert,
        FilterKind::Crt,
        FilterKind::OneBit,
        FilterKind::Comic,
    ];

    #[test]
    fn every_filter_module_parses_as_valid_wgsl() {
        for kind in ALL_FILTERS {
            let source = build_shader_module(kind.frag_source());
            let parsed = naga::front::wgsl::parse_str(&source);
            assert!(
                parsed.is_ok(),
                "{} is not valid WGSL: {:?}",
                kind.entry_point(),
                parsed.err()
            );
        }
    }

    #[test]
    fn every_filter_module_exposes_its_fragment_entry_point() {
        for kind in ALL_FILTERS {
            let source = build_shader_module(kind.frag_source());
            let parsed = naga::front::wgsl::parse_str(&source);
            assert!(parsed.is_ok(), "{} failed to parse", kind.entry_point());

            if let Ok(module) = parsed {
                let has_entry = module
                    .entry_points
                    .iter()
                    .any(|entry| entry.name == kind.entry_point());
                assert!(
                    has_entry,
                    "missing entry point {} in {}",
                    kind.entry_point(),
                    kind.frag_source().len()
                );
            }
        }
    }
}
