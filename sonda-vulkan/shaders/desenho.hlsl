#define RS "RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), RootConstants(num32BitConstants=16,b0), SRV(t0), SRV(t1), SRV(t2), SRV(t3), SRV(t4), SRV(t5), DescriptorTable(SRV(t0,space=1,numDescriptors=16)), DescriptorTable(SRV(t0,space=2,numDescriptors=16))"
struct C { uint4 a[4]; };
ConstantBuffer<C> c : register(b0);
ByteAddressBuffer r0:register(t0); ByteAddressBuffer r1:register(t1); ByteAddressBuffer r2:register(t2);
ByteAddressBuffer r3:register(t3); ByteAddressBuffer r4:register(t4); ByteAddressBuffer r5:register(t5);
ByteAddressBuffer ta[16]:register(t0,space1); ByteAddressBuffer tb[16]:register(t0,space2);
[RootSignature(RS)]
float4 vs(uint v:SV_VertexID):SV_Position {
  uint s=r0.Load(v*4)+r1.Load(v*4)+r2.Load(v*4)+r3.Load(v*4)+r4.Load(v*4)+r5.Load(v*4)+ta[c.a[0].x&15].Load(0)+tb[c.a[0].y&15].Load(0);
  return float4(asfloat(s&0x3fffffff)+2.0,3,0,1);
}
