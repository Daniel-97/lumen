#include "filters.hpp"

#include <algorithm>
#include <array>

// To add a filter:
//   1. append one entry below with a unique name and its GLSL body;
//   2. rebuild the plugin.
// To remove a filter: delete its entry. The Rust CLI discovers the list through
// `hyprctl dimmer presets`, so no Rust-side list needs to change.
//
// Each body must declare `vec3 result` and may read `src`, `v_texcoord` and the
// `tex` sampler. The wrapper adds the rounded-window mask and alpha handling.
namespace {
constexpr std::array<SFilterShader, 9> FILTERS = {{
    {"neutral", "vec3 result = src.rgb;"},
    {"night", R"(
        vec3 result = src.rgb * 0.82;
        result = mix(result, result * vec3(1.0, 0.85, 0.65), 0.55);
        float lum = dot(result, vec3(0.2126, 0.7152, 0.0722));
        result = mix(vec3(lum), result, 0.90);
        )"},
    {"ultradark", "vec3 result = src.rgb * 0.18;"},
    {"ereader", R"(
        float lum = dot(src.rgb, vec3(0.2126, 0.7152, 0.0722));
        float compressed = 0.04 + lum * (0.96 - 0.04);
        vec3 ink = vec3(0.20, 0.16, 0.12);
        vec3 paper = vec3(0.94, 0.90, 0.82);
        vec3 result = mix(ink, paper, compressed);
        )"},
    {"shadow", "vec3 result = pow(clamp(src.rgb, 0.0, 1.0), vec3(0.55));"},
    {"invert", "vec3 result = vec3(1.0) - src.rgb;"},
    {"crt", R"(
        vec3 result = src.rgb;
        float scanline = sin(v_texcoord.y * float(textureSize(tex, 0).y) * 3.14159) * 0.5 + 0.5;
        result *= 1.0 - 0.3 * (1.0 - scanline);
        result *= 1.0 + 0.15 * smoothstep(0.6, 1.0, dot(result, vec3(0.299, 0.587, 0.114)));
        )"},
    {"onebit", R"(
        float lum = dot(src.rgb, vec3(0.2126, 0.7152, 0.0722));
        ivec2 p = ivec2(v_texcoord * vec2(textureSize(tex, 0)));
        int idx = (p.y & 3) * 4 + (p.x & 3);
        float bayer[16] = float[16](0.0, 8.0, 2.0, 10.0,
                                    12.0, 4.0, 14.0, 6.0,
                                    3.0, 11.0, 1.0, 9.0,
                                    15.0, 7.0, 13.0, 5.0);
        float threshold = (bayer[idx] + 0.5) / 16.0;
        vec3 result = vec3(lum > threshold ? 1.0 : 0.0);
        )"},
    {"comic", R"(
        float levels = 5.0;
        vec3 result = floor(src.rgb * levels + 0.5) / levels;
        )"},
}};
} // namespace

const SFilterShader* findFilterShader(std::string_view name) {
    const auto IT = std::ranges::find_if(FILTERS, [name](const auto& filter) { return filter.name == name; });
    return IT == FILTERS.end() ? nullptr : &*IT;
}

std::vector<std::string_view> filterShaderNames() {
    std::vector<std::string_view> names;
    names.reserve(FILTERS.size());
    for (const auto& filter : FILTERS)
        names.emplace_back(filter.name);
    return names;
}

std::string buildFragmentShader(const SFilterShader& filter) {
    std::string shader = "#version 320 es\n"
                         "precision highp float;\n"
                         "in vec2 v_texcoord;\n"
                         "layout(location = 0) out vec4 fragColor;\n"
                         "uniform sampler2D tex;\n"
                         "uniform vec2 windowTopLeft;\n"
                         "uniform vec2 windowBottomRight;\n"
                         "uniform float radius;\n"
                         "uniform float roundingPower;\n"
                         "float roundedMask(vec2 uv) {\n"
                         "    vec2 size = windowBottomRight - windowTopLeft;\n"
                         "    vec2 p = windowTopLeft + uv * size;\n"
                         "    vec2 halfSize = size * 0.5;\n"
                         "    vec2 q = abs(p - halfSize) - (halfSize - vec2(radius));\n"
                         "    float d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - radius;\n"
                         "    return radius <= 0.5 ? 1.0 : 1.0 - smoothstep(-1.0, 0.0, d);\n"
                         "}\n"
                         "void main() {\n"
                         "    vec4 src = texture(tex, v_texcoord);\n";
    shader.append(filter.body);
    shader += "\n    float mask = roundedMask(v_texcoord);\n"
              "    float alpha = src.a * mask;\n"
              "    fragColor = vec4(clamp(result, 0.0, 1.0) * alpha, alpha);\n"
              "}\n";
    return shader;
}
