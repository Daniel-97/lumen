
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
