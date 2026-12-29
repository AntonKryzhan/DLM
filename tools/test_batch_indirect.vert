#version 450
// The same relative list lookup as AK's surface vertex path. Rasterization
// is disabled, so a headless driver only needs to execute the indexed draw.
layout(std430, set=0, binding=4) buffer Scene { uint data[]; };
layout(push_constant) uniform Draw { uint list; uint observed; uint capacity; } draw;
void main() {
    uint i = uint(gl_InstanceIndex);
    if (gl_VertexIndex == 0 && i < draw.capacity) {
        uint object = data[data[1] + draw.list + i];
        atomicExchange(data[data[1] + draw.observed + i], object);
    }
    gl_Position = vec4(0.,0.,0.,1.);
}
