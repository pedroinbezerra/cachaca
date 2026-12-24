RaytracingAccelerationStructure cena : register(t0);
RWByteAddressBuffer saida : register(u0);
[numthreads(8,8,1)] void main(uint3 i : SV_DispatchThreadID) {
  RayDesc r; r.Origin = float3((i.xy + .5) / 32 - 1, -5); r.Direction = float3(0,0,1); r.TMin = 0; r.TMax = 100;
  RayQuery<RAY_FLAG_FORCE_OPAQUE> q; q.TraceRayInline(cena, 0, 255, r); q.Proceed();
  uint v = q.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? (q.CommittedInstanceID() << 16 | uint(q.CommittedRayT() * 10 + .5)) : 0;
  saida.Store((i.y * 64 + i.x) * 4, v);
}
