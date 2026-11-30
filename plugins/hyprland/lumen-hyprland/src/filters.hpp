#pragma once

#include <string>
#include <string_view>
#include <vector>

// A visual filter is one entry in filters.cpp: a stable name and the GLSL body
// that computes `vec3 result` from `vec4 src`.
struct SFilterShader {
    std::string_view name;
    std::string_view body;
};

// Manual adjustments for the parameterized `custom` filter. Defaults are
// neutral, so applying `custom` without parameters changes nothing.
struct SFilterParams {
    float brightness  = 1.0F;
    float contrast    = 1.0F;
    float saturation  = 1.0F;
    float temperature = 0.0F; // -1 = cool, 0 = neutral, +1 = warm

    bool operator==(const SFilterParams&) const = default;
};

constexpr float MIN_BRIGHTNESS  = 0.30F;
constexpr float MAX_BRIGHTNESS  = 1.50F;
constexpr float MIN_CONTRAST    = 0.50F;
constexpr float MAX_CONTRAST    = 1.80F;
constexpr float MIN_SATURATION  = 0.00F;
constexpr float MAX_SATURATION  = 1.80F;
constexpr float MIN_TEMPERATURE = -1.00F;
constexpr float MAX_TEMPERATURE = 1.00F;

// True when every parameter is finite and inside its supported range.
bool validFilterParams(const SFilterParams& params);

// Returns the registered filter, or nullptr for an unknown name.
const SFilterShader* findFilterShader(std::string_view name);

// Returns every registered filter name, in registration order.
std::vector<std::string_view> filterShaderNames();

// Wraps a filter body into the complete fragment shader expected by Hyprland
// for a window transformer.
std::string buildFragmentShader(const SFilterShader& filter);

// Wraps the same body into the final full-screen shader. `lumenRects` are
// monitor-local pixel rectangles in top-to-bottom order; windows flagged as
// owning a filter keep their own result and are skipped by the global effect.
std::string buildScreenFragmentShader(const SFilterShader& filter);
