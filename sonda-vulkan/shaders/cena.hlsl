#define RS "RootConstants(num32BitConstants=8,b0), SRV(t0,space=1), CBV(b1,space=1)"
struct C { float4 pos; uint4 k; };
ConstantBuffer<C> c : register(b0);
ByteAddressBuffer v : register(t0, space1);
struct D { float4 cor[4]; };
ConstantBuffer<D> d : register(b1, space1);
struct O { float4 p : SV_Position; float2 uv : TEXCOORD0; nointerpolation uint i : TEXCOORD1; };
[RootSignature(RS)]
O vs(uint id : SV_VertexID) {
  O o; float2 p = asfloat(v.Load2(id * 8)); o.uv = p; o.i = c.k.x;
  o.p = float4(p * c.pos.zw + c.pos.xy, 0, 1); return o;
}
float4 ps(O i) : SV_Target {
  float r = length(i.uv); if (r > 1) discard;
  float w = 0; for (uint n = 0; n < c.k.y; n++) w += sin(r * 9 + n * i.uv.x);
  return d.cor[i.i & 3] * (0.5 + 0.5 * cos(w)) + float4(ddx(r), ddy(r), 0, 0) * 8;
}
