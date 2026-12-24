struct V { float4 rect; float z; };
struct Q { float4 cor; uint qual; };
#ifdef VS
ConstantBuffer<V> v : register(b0);
ByteAddressBuffer cantos : register(t0, space1);
float4 main(uint i : SV_VertexID) : SV_Position { float2 c = asfloat(cantos.Load2(i * 8)); return float4(lerp(v.rect.xy, v.rect.zw, c), v.z, 1); }
#endif
#ifdef MS
struct O { float4 p : SV_Position; };
[outputtopology("triangle")][numthreads(1,1,1)] void main(uint3 g : SV_GroupID, out vertices O v[4], out indices uint3 t[2]) {
  SetMeshOutputCounts(4, 2);
  float x = g.x * .5;
  v[0].p = float4(x, 0, .1, 1); v[1].p = float4(x + .5, 0, .1, 1); v[2].p = float4(x, 1, .1, 1); v[3].p = float4(x + .5, 1, .1, 1);
  t[0] = uint3(0, 2, 1); t[1] = uint3(1, 2, 3);
}
#endif
#ifdef PS
ConstantBuffer<Q> q : register(b0);
Texture2D<float4> tx[2] : register(t3, space2);
SamplerState s : register(s0);
float4 main(float4 p : SV_Position) : SV_Target { return tx[q.qual].SampleLevel(s, p.xy / 64, 0) * q.cor; }
#endif
#ifdef CS
struct K { uint tex; }; ConstantBuffer<K> k : register(b0);
RWByteAddressBuffer saida : register(u0);
[numthreads(8,8,1)] void main(uint3 i : SV_DispatchThreadID) {
  Texture2D<float4> t = ResourceDescriptorHeap[k.tex];
  uint4 c = uint4(t.Load(int3(i.xy, 0)) * 255 + .5);
  saida.Store((i.y * 64 + i.x) * 4, c.r | c.g << 8 | c.b << 16 | c.a << 24);
}
#endif
