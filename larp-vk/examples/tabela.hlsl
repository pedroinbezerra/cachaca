struct K { uint base, passo, cbv, saida; }; ConstantBuffer<K> k : register(b0);
struct T { uint4 v[16]; };
[RootSignature("RootFlags(CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED), RootConstants(num32BitConstants=4,b0)")]
[numthreads(1,1,1)] void main(uint3 i : SV_DispatchThreadID) {
  ByteAddressBuffer a = ResourceDescriptorHeap[NonUniformResourceIndex(k.base + i.x * k.passo)];
  ConstantBuffer<T> t = ResourceDescriptorHeap[k.cbv];
  RWByteAddressBuffer s = ResourceDescriptorHeap[k.saida];
  s.Store(i.x * 4, a.Load(0) + t.v[(i.x & 63) / 4][i.x & 3]);
}
