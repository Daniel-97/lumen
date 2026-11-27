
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
