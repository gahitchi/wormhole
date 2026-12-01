// SPDX-License-Identifier: GPL-3.0-only
#version 450
layout(push_constant) uniform Clip { vec4 bounds; } pc;
layout(location=0) out vec4 color;
void main(){
    if(any(lessThan(gl_FragCoord.xy,pc.bounds.xy)) ||
       any(greaterThanEqual(gl_FragCoord.xy,pc.bounds.zw))) discard;
    color=vec4(0.0);
}
