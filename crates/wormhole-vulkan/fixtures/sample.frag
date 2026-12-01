// SPDX-License-Identifier: GPL-3.0-only
#version 450
layout(set=0,binding=0) uniform sampler2D source_image;
layout(push_constant) uniform SampleState { uvec2 extent; } pc;
layout(location=0) out vec4 color;
void main(){
    color=textureLod(source_image,gl_FragCoord.xy/vec2(pc.extent),0.0);
}
