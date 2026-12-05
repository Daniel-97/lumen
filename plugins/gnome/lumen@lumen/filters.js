// These ranges and shader bodies match lumen-core and the Hyprland adapter.
export const PRESETS = ['neutral', 'night', 'ultradark', 'ereader', 'shadow', 'invert', 'comic', 'custom'];
export const NEUTRAL = [1, 1, 1, 0];

export function validateParams(params) {
    const ranges = [[0.3, 1.5], [0.5, 1.8], [0, 1.8], [-1, 1]];
    if (!Array.isArray(params) || params.length !== 4 ||
        !params.every((value, i) => typeof value === 'number' && Number.isFinite(value) &&
            value >= ranges[i][0] && value <= ranges[i][1]))
        throw new Error('Invalid filter parameters');
    return [...params];
}

export function validateTrial(seconds) {
    if (!Number.isInteger(seconds) || seconds < 0 || seconds > 30)
        throw new Error('Trial must be between 0 and 30 seconds');
    return seconds;
}

export function shader(preset) {
    const bodies = {
        neutral: 'vec3 result = src;',
        night: `vec3 result = src * 0.82;
            result = mix(result, result * vec3(1.0, 0.85, 0.65), 0.55);
            float lum = dot(result, vec3(0.2126, 0.7152, 0.0722));
            result = mix(vec3(lum), result, 0.90);`,
        ultradark: 'vec3 result = src * 0.18;',
        ereader: `float lum = dot(src, vec3(0.2126, 0.7152, 0.0722));
            vec3 result = mix(vec3(0.20, 0.16, 0.12), vec3(0.94, 0.90, 0.82), 0.04 + lum * 0.92);`,
        shadow: 'vec3 result = pow(clamp(src, 0.0, 1.0), vec3(0.55));',
        invert: 'vec3 result = vec3(1.0) - src;',
        comic: 'vec3 result = floor(src * 5.0 + 0.5) / 5.0;',
        custom: `vec3 result = src * lumen.x;
            result = (result - 0.5) * lumen.y + 0.5;
            result *= mix(vec3(1.0), vec3(1.0, 0.82, 0.62), max(lumen.w, 0.0));
            result *= mix(vec3(1.0), vec3(0.72, 0.86, 1.0), max(-lumen.w, 0.0));
            float lum = dot(result, vec3(0.2126, 0.7152, 0.0722));
            result = mix(vec3(lum), result, lumen.z);`,
    };
    if (!PRESETS.includes(preset))
        throw new Error('Unsupported preset');
    // Cogl stores premultiplied color; do color math without changing opacity.
    return `float alpha = cogl_color_out.a;
        vec3 src = alpha > 0.0 ? cogl_color_out.rgb / alpha : vec3(0.0);
        ${bodies[preset]}
        cogl_color_out = vec4(clamp(result, 0.0, 1.0) * alpha, alpha);`;
}
