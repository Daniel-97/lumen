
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
