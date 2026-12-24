// Os registros além da conta viram grupos vazios: o Vulkan não tem um dispatch
// indireto que conte. dxc -T cs_6_0 -HV 2021 indireto.hlsl -Fo indireto.dxil
struct K { uint passo; uint max; };
ConstantBuffer<K> k : register(b0);
ByteAddressBuffer registros : register(t0);
ByteAddressBuffer conta : register(t1);
RWByteAddressBuffer saida : register(u0);
[numthreads(32,1,1)] void main(uint3 i : SV_DispatchThreadID) {
  if (i.x >= k.max) return;
  uint3 g = i.x < conta.Load(0) ? registros.Load3(i.x * k.passo) : 0;
  saida.Store3(i.x * 12, g);
}
