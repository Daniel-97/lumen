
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
