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

// Returns the registered filter, or nullptr for an unknown name.
const SFilterShader* findFilterShader(std::string_view name);

// Returns every registered filter name, in registration order.
std::vector<std::string_view> filterShaderNames();

// Wraps a filter body into the complete fragment shader expected by Hyprland.
std::string buildFragmentShader(const SFilterShader& filter);
