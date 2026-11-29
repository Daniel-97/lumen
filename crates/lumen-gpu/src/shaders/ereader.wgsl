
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
