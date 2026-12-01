// SPDX-License-Identifier: GPL-3.0-only
#version 450
layout(push_constant) uniform DrawState { layout(offset=16) float depth; } pc;
void main(){
    vec2 p=vec2(float((gl_VertexIndex<<1)&2),float(gl_VertexIndex&2))*2.0-1.0;
    gl_Position=vec4(p,pc.depth,1.0);
}
