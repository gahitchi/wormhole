// SPDX-License-Identifier: GPL-3.0-only
#version 450
layout(push_constant) uniform Color { vec4 rgba; } pc;
layout(location=0) out vec4 out_color;
void main() { out_color=pc.rgba; }
