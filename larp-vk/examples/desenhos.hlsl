struct K { uint4 k; }; ConstantBuffer<K> k : register(b0);
struct D { float4 a[16]; }; ConstantBuffer<D> d0 : register(b1); ConstantBuffer<D> d1 : register(b2); ConstantBuffer<D> d2 : register(b3);
struct O { float4 p : SV_Position;
#if VARIA == 2
  float4 x[8] : TEXCOORD;
#endif
};
[outputtopology("triangle")][numthreads(3,1,1)] void main(uint i : SV_GroupIndex, uint3 g : SV_GroupID, out vertices O v[3], out indices uint3 t[1]) {
  SetMeshOutputCounts(3, 1);
  v[i].p = d0.a[3] + d1.a[5] + d2.a[7] + float4(k.k.x + VARIA, k.k.y, .1, 1);
#if VARIA == 2
  float4 a = float4(i, g.xyz);
  for (uint n = 0; n < 200; n++) a = sin(a * 1.7 + a.yzwx);
  for (uint m = 0; m < 8; m++) v[i].x[m] = a * m;
#endif
  if (i == 0) t[0] = uint3(0, 1, 2);
}
