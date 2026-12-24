// dxc -T cs_6_6 -E Tudo criador.hlsl -Fo criador.cs.dxil
// dxc -T cs_6_6 -E Embutida criador.hlsl -Fo criador.rs.dxil
// dxc -T vs_6_6 -E Vertice / -T ps_6_6 -E Pixel -> criador.vs.dxil, criador.ps.dxil
struct Doze { uint a, b, c; };
struct Bloco { uint4 v; };
cbuffer C : register(b0) { uint base; uint saida; };
SamplerState fixo : register(s0);
Texture2D<float4> da_tabela[2] : register(t0, space3);

[numthreads(1, 1, 1)]
void Tudo() {
    RWByteAddressBuffer o = ResourceDescriptorHeap[saida];
    ByteAddressBuffer cru = ResourceDescriptorHeap[base + 0];
    StructuredBuffer<Doze> doze = ResourceDescriptorHeap[base + 1];
    Buffer<float4> texel = ResourceDescriptorHeap[base + 2];
    ConstantBuffer<Bloco> cb = ResourceDescriptorHeap[base + 3];
    Texture2D<float4> tex = ResourceDescriptorHeap[base + 4];
    RWTexture2D<float4> rw = ResourceDescriptorHeap[base + 5];
    Texture2D<float4> nula = ResourceDescriptorHeap[base + 6];
    ByteAddressBuffer nulo = ResourceDescriptorHeap[base + 7];
    RWBuffer<uint> rwt = ResourceDescriptorHeap[base + 8];
    RaytracingAccelerationStructure ras = ResourceDescriptorHeap[base + 9];
    Texture2D<float4> trocada = ResourceDescriptorHeap[base + 10];
    TextureCube<float4> cubo = ResourceDescriptorHeap[base + 11];
    Texture3D<float4> volume = ResourceDescriptorHeap[base + 12];
    RWStructuredBuffer<Doze> rwd = ResourceDescriptorHeap[base + 13];
    SamplerState s = SamplerDescriptorHeap[1];

    o.Store(0, cru.Load(4));
    o.Store(4, doze[2].a * 100 + doze[2].c);
    o.Store(8, uint(texel[1].y * 255 + 0.5));
    o.Store(12, cb.v.z);
    o.Store(16, uint(tex.SampleLevel(s, float2(0.5, 0.5), 0).x * 255 + 0.5));
    o.Store(20, uint(tex.SampleLevel(fixo, float2(0.5, 0.5), 1).y * 255 + 0.5));
    o.Store(24, asuint(nula.Load(int3(0, 0, 0)).x));
    o.Store(28, nulo.Load(0));
    rw[uint2(1, 1)] = float4(1, 0, 1, 0);
    rwt[3] = 777;
    // A mesma view com formato, agora como crua: o jogo soma assim.
    RWByteAddressBuffer misto = ResourceDescriptorHeap[base + 8];
    uint antes;
    misto.InterlockedAdd(20, 3, antes);
    misto.Store(24, 4);
    o.Store(32, uint(trocada.Load(int3(0, 0, 0)).x * 255 + 0.5) | uint(trocada.Load(int3(0, 0, 0)).w * 255 + 0.5) << 8);
    o.Store(36, uint(cubo.SampleLevel(s, float3(-1, 0, 0), 0).x * 255 + 0.5));
    o.Store(40, uint(volume.Load(int4(0, 0, 3, 0)).x * 255 + 0.5));
    Doze d = { 11, 22, 33 };
    rwd[1] = d;
    o.Store(44, uint(da_tabela[1].Load(int3(0, 0, 0)).x * 255 + 0.5));
    RayDesc r = { float3(0.1, 0.1, -1), 0, float3(0, 0, 1), 10 };
    RayQuery<RAY_FLAG_FORCE_OPAQUE> q;
    q.TraceRayInline(ras, 0, 255, r);
    q.Proceed();
    o.Store(48, q.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? q.CommittedInstanceID() : 0);
    r.Origin.x = 5;
    q.TraceRayInline(ras, 0, 255, r);
    q.Proceed();
    o.Store(52, q.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? 1 : 0);
}

RWByteAddressBuffer raiz : register(u0);
cbuffer N : register(b0, space1) { uint soma; };
[RootSignature("UAV(u0), RootConstants(num32BitConstants=1, b0, space=1)")]
[numthreads(1, 1, 1)]
void Embutida(uint3 i : SV_DispatchThreadID) { uint x; raiz.InterlockedAdd(0, soma, x); }

struct V { float4 p : SV_Position; float4 cor : COR; };
// A matriz ocupa duas linhas: GIRO0 e GIRO1.
V Vertice(float2 p : POSICAO, row_major float2x2 giro : GIRO, float4 cor : COR, float desloca : COPIA) {
    float2 q = mul(p, giro);
    V v = { float4(q.x + desloca, q.y, 0.5, 1), cor };
    return v;
}
float4 Pixel(V v) : SV_Target { return v.cor; }
