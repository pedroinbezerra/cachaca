#version 460
// O mesmo trabalho com ponteiros: as tabelas são lidas da memória, sem montar nada.
#extension GL_EXT_buffer_reference : require
#extension GL_EXT_buffer_reference_uvec2 : require
layout(buffer_reference, std430) readonly buffer U { uint v[]; };
layout(buffer_reference, std430) readonly buffer T { U v[]; };
layout(push_constant) uniform P { uvec4 a[4]; U r[6]; T ta; T tb; } p;
void main() {
  uint s = 0;
  for (int i = 0; i < 6; i++) s += p.r[i].v[gl_VertexIndex];
  s += p.ta.v[p.a[0].x & 15].v[0] + p.tb.v[p.a[0].y & 15].v[0];
  gl_Position = vec4(uintBitsToFloat(s & 0x3fffffff) + 2.0, 3, 0, 1);
}
