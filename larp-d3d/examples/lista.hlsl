// for p in vs_6_0:VS ps_6_0:PS ms_6_5:MS cs_6_0:PREENCHE cs_6_0:LE cs_6_5:RAIOS; do
//   dxc -T ${p%:*} -D ${p#*:} lista.hlsl -Fo lista.${p#*:}.dxil; done
struct K { float4 r; float z; uint n, valor, resto; };
ConstantBuffer<K> k : register(b0);
struct C { float4 tinta; };
ConstantBuffer<C> c : register(b1);
Texture2D<float4> tx : register(t0, space1);
RaytracingAccelerationStructure cena : register(t1);
RWByteAddressBuffer saida : register(u0);
SamplerState s0 : register(s0);
SamplerState s1 : register(s1);
struct P { float4 p : SV_Position; float4 cor : COR; };
#ifdef VS
P main(float2 p : POSITION, float4 cor : COR) { P o; o.p = float4(lerp(k.r.xy, k.r.zw, p), k.z, 1); o.cor = cor; return o; }
#endif
#ifdef MS
[outputtopology("triangle")][numthreads(1,1,1)] void main(uint3 g : SV_GroupID, out vertices P v[3], out indices uint3 t[1]) {
  SetMeshOutputCounts(3, 1);
  // Um triângulo que cobre o quadro todo.
  v[0].p = float4(-1, 1, k.z, 1); v[1].p = float4(3, 1, k.z, 1); v[2].p = float4(-1, -3, k.z, 1);
  v[0].cor = v[1].cor = v[2].cor = float4(g.x, 1, 0, 1);
  t[0] = uint3(0, 1, 2);
}
#endif
#ifdef PS
float4 main(P i) : SV_Target { return i.cor * c.tinta * tx.SampleLevel(s0, float2(.5, .5), 0) * tx.SampleLevel(s1, float2(.5, .5), 0); }
#endif
#ifdef PREENCHE
[numthreads(8,1,1)] void main(uint3 i : SV_DispatchThreadID) { uint o; saida.InterlockedAdd(i.x * 4, k.valor + i.x, o); }
#endif
#ifdef LE
[numthreads(8,8,1)] void main(uint3 i : SV_DispatchThreadID) { uint4 v = uint4(tx.Load(int3(i.xy, 0)) * 255 + .5); saida.Store((i.y * 64 + i.x) * 4, v.r | v.g << 8 | v.b << 16 | v.a << 24); }
#endif
#ifdef RAIOS
[numthreads(8,8,1)] void main(uint3 i : SV_DispatchThreadID) {
  RayDesc r; r.Origin = float3((i.xy + .5) / 32 - 1, -5); r.Direction = float3(0,0,1); r.TMin = 0; r.TMax = 100;
  RayQuery<RAY_FLAG_FORCE_OPAQUE> q; q.TraceRayInline(cena, 0, 255, r); q.Proceed();
  saida.Store((i.y * 64 + i.x) * 4, q.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? (q.CommittedInstanceID() << 16 | uint(q.CommittedRayT() * 10 + .5)) : 0);
}
#endif
