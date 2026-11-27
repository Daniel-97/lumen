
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
