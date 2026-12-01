#version 300 es
precision mediump float;
in vec2 v_texcoord;
layout(location = 0) out vec4 fragColor;
uniform sampler2D tex;
const float SAT   = 1.40;
const float CONTR = 1.04;
const float WARM  = 0.00;
void main() { fragColor = texture(tex, v_texcoord); }
