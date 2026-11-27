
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
