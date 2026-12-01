// SPDX-License-Identifier: GPL-3.0-only
#version 450
layout(location=0) in vec2 position;
layout(push_constant) uniform DrawState { layout(offset=16) float depth; } pc;
void main(){ gl_Position=vec4(position,pc.depth,1.0); }
