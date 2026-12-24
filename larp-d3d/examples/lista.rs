//! Tudo o que as listas, as filas e a tela fazem, só pelas interfaces do jogo,
//! conferindo os bytes que voltam.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    // SAFETY: um teste: todas as descrições estão completas.
    std::process::exit(i32::from(!unsafe { teste::roda() }));
}
#[cfg(windows)]
#[allow(clippy::missing_safety_doc, clippy::undocumented_unsafe_blocks)]
mod teste {
    use larp_d3d::{criador, tela::cria_tela};
    use std::{ffi::c_void, mem::ManuallyDrop};
    use windows::{
        Win32::{
            Foundation::{HWND, RECT},
            Graphics::{Direct3D::*, Direct3D12::*, Dxgi::{Common::*, *}},
            UI::WindowsAndMessaging::*,
        },
        core::{Interface, s, w},
    };

    type Lista = ID3D12GraphicsCommandList7;
    const PASSO: u32 = 256;
    const N: u32 = 64;
    const RGBA: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
    macro_rules! dxil { ($n:literal) => { include_bytes!(concat!("lista.", $n, ".dxil")) }; }

    struct T {
        d: ID3D12Device,
        q: [ID3D12CommandQueue; 3],
        a: [ID3D12CommandAllocator; 3],
        l: [Lista; 3],
        c: ID3D12Fence,
        v: u64,
        raiz: ID3D12RootSignature,
        ok: bool,
    }
    fn tipo(i: usize) -> D3D12_COMMAND_LIST_TYPE {
        [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY][i]
    }
    fn heap(t: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
        D3D12_HEAP_PROPERTIES { Type: t, ..Default::default() }
    }
    fn desc_buffer(n: u64, f: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: n, Height: 1, DepthOrArraySize: 1, MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, Flags: f, ..Default::default() }
    }
    impl T {
        fn diz(&mut self, nome: &str, certo: bool, mais: impl std::fmt::Display) {
            println!("{} {nome}: {mais}", if certo { "ok  " } else { "ERRO" });
            self.ok &= certo;
        }
        unsafe fn recurso(&self, t: D3D12_HEAP_TYPE, d: &D3D12_RESOURCE_DESC, e: D3D12_RESOURCE_STATES) -> ID3D12Resource {
            let mut r = None;
            unsafe { self.d.CreateCommittedResource(&heap(t), D3D12_HEAP_FLAG_NONE, d, e, None, &mut r) }.unwrap();
            r.unwrap()
        }
        unsafe fn subida<X: Copy>(&self, v: &[X]) -> ID3D12Resource {
            let n = size_of_val(v) as u64;
            unsafe {
                let r = self.recurso(D3D12_HEAP_TYPE_UPLOAD, &desc_buffer(n.max(256), D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_GENERIC_READ);
                let mut p = std::ptr::null_mut();
                r.Map(0, None, Some(&mut p)).unwrap();
                std::ptr::copy_nonoverlapping(v.as_ptr().cast::<u8>(), p.cast(), n as usize);
                r
            }
        }
        unsafe fn volta(&self, n: u64) -> ID3D12Resource {
            unsafe { self.recurso(D3D12_HEAP_TYPE_READBACK, &desc_buffer(n, D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_COPY_DEST) }
        }
        unsafe fn escrita(&self, n: u64) -> ID3D12Resource {
            unsafe { self.recurso(D3D12_HEAP_TYPE_DEFAULT, &desc_buffer(n, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), D3D12_RESOURCE_STATE_COMMON) }
        }
        unsafe fn imagem(&self, f: DXGI_FORMAT, lado: u32, mips: u16, amostras: u32, usos: D3D12_RESOURCE_FLAGS) -> ID3D12Resource {
            let d = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: lado.into(), Height: lado, DepthOrArraySize: 1, MipLevels: mips, Format: f, SampleDesc: DXGI_SAMPLE_DESC { Count: amostras, Quality: 0 }, Flags: usos, ..Default::default() };
            unsafe { self.recurso(D3D12_HEAP_TYPE_DEFAULT, &d, D3D12_RESOURCE_STATE_COMMON) }
        }
        unsafe fn heap(&self, t: D3D12_DESCRIPTOR_HEAP_TYPE, n: u32, visivel: bool) -> (ID3D12DescriptorHeap, usize) {
            let f = if visivel { D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE } else { D3D12_DESCRIPTOR_HEAP_FLAG_NONE };
            unsafe { (self.d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: t, NumDescriptors: n, Flags: f, NodeMask: 0 }).unwrap(), self.d.GetDescriptorHandleIncrementSize(t) as usize) }
        }
        unsafe fn comeca(&self, i: usize) -> Lista {
            unsafe {
                self.a[i].Reset().unwrap();
                self.l[i].Reset(&self.a[i], None).unwrap();
            }
            self.l[i].clone()
        }
        unsafe fn envia(&mut self, i: usize) -> u64 {
            unsafe {
                self.l[i].Close().unwrap();
                self.q[i].ExecuteCommandLists(&[Some(self.l[i].cast().unwrap())]);
                self.v += 1;
                self.q[i].Signal(&self.c, self.v).unwrap();
            }
            self.v
        }
        unsafe fn espera(&self) {
            unsafe { self.c.SetEventOnCompletion(self.v, Default::default()).unwrap() };
        }
        unsafe fn roda(&mut self, i: usize) {
            unsafe {
                self.envia(i);
                self.espera();
            }
        }
    }
    unsafe fn le<X: Copy>(r: &ID3D12Resource, em: usize, n: usize) -> Vec<X> {
        unsafe {
            let mut p = std::ptr::null_mut();
            r.Map(0, None, Some(&mut p)).unwrap();
            std::slice::from_raw_parts(p.cast::<u8>().add(em).cast::<X>(), n).to_vec()
        }
    }
    fn barra(r: &ID3D12Resource, de: D3D12_RESOURCE_STATES, para: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
        let t = D3D12_RESOURCE_TRANSITION_BARRIER { pResource: ManuallyDrop::new(Some(r.clone())), Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, StateBefore: de, StateAfter: para };
        D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, Anonymous: D3D12_RESOURCE_BARRIER_0 { Transition: ManuallyDrop::new(t) }, ..Default::default() }
    }
    fn barra_uav(r: Option<&ID3D12Resource>) -> D3D12_RESOURCE_BARRIER {
        D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, Anonymous: D3D12_RESOURCE_BARRIER_0 { UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER { pResource: ManuallyDrop::new(r.cloned()) }) }, ..Default::default() }
    }
    unsafe fn muda(l: &Lista, r: &ID3D12Resource, de: D3D12_RESOURCE_STATES, para: D3D12_RESOURCE_STATES) {
        unsafe { l.ResourceBarrier(&[barra(r, de, para)]) };
    }
    fn sub(r: &ID3D12Resource, i: u32) -> D3D12_TEXTURE_COPY_LOCATION {
        D3D12_TEXTURE_COPY_LOCATION { pResource: ManuallyDrop::new(Some(r.clone())), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i } }
    }
    fn pe(r: &ID3D12Resource, em: u64, f: DXGI_FORMAT, w: u32, h: u32, passo: u32) -> D3D12_TEXTURE_COPY_LOCATION {
        let p = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: em, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: f, Width: w, Height: h, Depth: 1, RowPitch: passo } };
        D3D12_TEXTURE_COPY_LOCATION { pResource: ManuallyDrop::new(Some(r.clone())), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: p } }
    }
    /// Os pontos de uma imagem RGBA lida com linhas de 256 bytes.
    unsafe fn pontos(r: &ID3D12Resource) -> Vec<u32> {
        unsafe { le(r, 0, (N * N) as usize) }
    }

    unsafe fn assinatura(d: &ID3D12Device) -> ID3D12RootSignature {
        let endereco = |t, reg| D3D12_ROOT_PARAMETER1 { ParameterType: t, Anonymous: D3D12_ROOT_PARAMETER1_0 { Descriptor: D3D12_ROOT_DESCRIPTOR1 { ShaderRegister: reg, RegisterSpace: 0, Flags: D3D12_ROOT_DESCRIPTOR_FLAG_NONE } }, ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL };
        let faixa = |t, reg, esp| D3D12_DESCRIPTOR_RANGE1 { RangeType: t, NumDescriptors: 1, BaseShaderRegister: reg, RegisterSpace: esp, Flags: D3D12_DESCRIPTOR_RANGE_FLAG_NONE, OffsetInDescriptorsFromTableStart: 0 };
        let (f0, f1) = (faixa(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0, 1), faixa(D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER, 1, 0));
        let tabela = |f: &D3D12_DESCRIPTOR_RANGE1| D3D12_ROOT_PARAMETER1 { ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, Anonymous: D3D12_ROOT_PARAMETER1_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 { NumDescriptorRanges: 1, pDescriptorRanges: f } }, ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL };
        let p = [
            D3D12_ROOT_PARAMETER1 { ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, Anonymous: D3D12_ROOT_PARAMETER1_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 8 } }, ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
            tabela(&f0),
            tabela(&f1),
            endereco(D3D12_ROOT_PARAMETER_TYPE_CBV, 1),
            endereco(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
            endereco(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
        ];
        let s = [D3D12_STATIC_SAMPLER_DESC { Filter: D3D12_FILTER_MIN_MAG_MIP_POINT, AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP, AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP, AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP, MaxLOD: 99., ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL, ..Default::default() }];
        let r = D3D12_ROOT_SIGNATURE_DESC1 { NumParameters: 6, pParameters: p.as_ptr(), NumStaticSamplers: 1, pStaticSamplers: s.as_ptr(), Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT };
        let v = D3D12_VERSIONED_ROOT_SIGNATURE_DESC { Version: D3D_ROOT_SIGNATURE_VERSION_1_1, Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 { Desc_1_1: r } };
        unsafe {
            let mut b = None;
            criador::serializa(&v, &mut b, None).unwrap();
            let b = b.unwrap();
            d.CreateRootSignature(0, std::slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize())).unwrap()
        }
    }
    fn codigo(b: &'static [u8]) -> D3D12_SHADER_BYTECODE {
        D3D12_SHADER_BYTECODE { pShaderBytecode: b.as_ptr().cast(), BytecodeLength: b.len() }
    }
    fn mistura() -> D3D12_BLEND_DESC {
        let mut b = D3D12_BLEND_DESC::default();
        b.RenderTarget.iter_mut().for_each(|r| r.RenderTargetWriteMask = 15);
        b
    }
    fn raster() -> D3D12_RASTERIZER_DESC {
        D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, DepthClipEnable: true.into(), ..Default::default() }
    }
    fn fundo() -> D3D12_DEPTH_STENCIL_DESC {
        let f = D3D12_DEPTH_STENCILOP_DESC { StencilFailOp: D3D12_STENCIL_OP_KEEP, StencilDepthFailOp: D3D12_STENCIL_OP_KEEP, StencilPassOp: D3D12_STENCIL_OP_KEEP, StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS };
        D3D12_DEPTH_STENCIL_DESC { DepthEnable: true.into(), DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL, DepthFunc: D3D12_COMPARISON_FUNC_LESS, FrontFace: f, BackFace: f, ..Default::default() }
    }
    unsafe fn grafico(t: &T, amostras: u32) -> ID3D12PipelineState {
        let e = |nome, f, i, classe, passo| D3D12_INPUT_ELEMENT_DESC { SemanticName: nome, SemanticIndex: 0, Format: f, InputSlot: i, AlignedByteOffset: 0, InputSlotClass: classe, InstanceDataStepRate: passo };
        let v = [e(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0), e(s!("COR"), DXGI_FORMAT_R32G32B32A32_FLOAT, 1, D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA, 1)];
        let mut p = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(t.raiz.clone())), VS: codigo(dxil!("VS")), PS: codigo(dxil!("PS")), BlendState: mistura(), SampleMask: u32::MAX, RasterizerState: raster(), DepthStencilState: fundo(),
            InputLayout: D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: v.as_ptr(), NumElements: 2 }, PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, NumRenderTargets: 1, DSVFormat: DXGI_FORMAT_D32_FLOAT, SampleDesc: DXGI_SAMPLE_DESC { Count: amostras, Quality: 0 }, ..Default::default()
        };
        p.RTVFormats[0] = RGBA;
        unsafe { t.d.CreateGraphicsPipelineState(&p).unwrap() }
    }
    #[repr(C, align(8))]
    struct Parte<X>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, X);
    unsafe fn malha(t: &T) -> ID3D12PipelineState {
        #[repr(C)]
        struct Fluxo {
            raiz: Parte<*mut c_void>,
            ms: Parte<D3D12_SHADER_BYTECODE>,
            ps: Parte<D3D12_SHADER_BYTECODE>,
            mistura: Parte<D3D12_BLEND_DESC>,
            mascara: Parte<u32>,
            raster: Parte<D3D12_RASTERIZER_DESC>,
            fundo: Parte<D3D12_DEPTH_STENCIL_DESC>,
            alvos: Parte<D3D12_RT_FORMAT_ARRAY>,
            dsv: Parte<DXGI_FORMAT>,
            amostras: Parte<DXGI_SAMPLE_DESC>,
        }
        let mut f = D3D12_RT_FORMAT_ARRAY { NumRenderTargets: 1, ..Default::default() };
        f.RTFormats[0] = RGBA;
        let mut x = Fluxo {
            raiz: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, t.raiz.as_raw()),
            ms: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, codigo(dxil!("MS"))),
            ps: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, codigo(dxil!("PS"))),
            mistura: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND, mistura()),
            mascara: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK, u32::MAX),
            raster: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, raster()),
            fundo: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL, fundo()),
            alvos: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, f),
            dsv: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, DXGI_FORMAT_D32_FLOAT),
            amostras: Parte(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC, DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }),
        };
        let d = D3D12_PIPELINE_STATE_STREAM_DESC { SizeInBytes: size_of::<Fluxo>(), pPipelineStateSubobjectStream: (&raw mut x).cast() };
        unsafe { t.d.cast::<ID3D12Device2>().unwrap().CreatePipelineState(&d).unwrap() }
    }
    unsafe fn compute(t: &T, b: &'static [u8]) -> ID3D12PipelineState {
        unsafe { t.d.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC { pRootSignature: ManuallyDrop::new(Some(t.raiz.clone())), CS: codigo(b), ..Default::default() }).unwrap() }
    }
    unsafe fn indireta(t: &T, tipo: D3D12_INDIRECT_ARGUMENT_TYPE, passo: u32) -> ID3D12CommandSignature {
        let a = [D3D12_INDIRECT_ARGUMENT_DESC { Type: tipo, ..Default::default() }];
        let mut s = None;
        unsafe { t.d.CreateCommandSignature(&D3D12_COMMAND_SIGNATURE_DESC { ByteStride: passo, NumArgumentDescs: 1, pArgumentDescs: a.as_ptr(), NodeMask: 0 }, None, &mut s).unwrap() };
        s.unwrap()
    }

    /// O que todo desenho deste teste usa.
    struct Cena {
        rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
        dsv: D3D12_CPU_DESCRIPTOR_HANDLE,
        alvo: ID3D12Resource,
        fundo: ID3D12Resource,
        recursos: ID3D12DescriptorHeap,
        samplers: ID3D12DescriptorHeap,
        vertices: ID3D12Resource,
        cores: ID3D12Resource,
        indices: ID3D12Resource,
        tinta: ID3D12Resource,
        p: ID3D12PipelineState,
        _h: [ID3D12DescriptorHeap; 2],
        _t: ID3D12Resource,
    }
    unsafe fn cena(t: &mut T) -> Cena {
        unsafe {
            let (alvo, fundo) = (t.imagem(RGBA, N, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET), t.imagem(DXGI_FORMAT_D32_FLOAT, N, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL));
            let (hr, _) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 4, false);
            let (hd, _) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 4, false);
            let (rtv, dsv) = (hr.GetCPUDescriptorHandleForHeapStart(), hd.GetCPUDescriptorHandleForHeapStart());
            t.d.CreateRenderTargetView(&alvo, None, rtv);
            t.d.CreateDepthStencilView(&fundo, None, dsv);
            let (recursos, passo) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 16, true);
            let (samplers, _) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, 4, true);
            // Uma textura branca na posição 3, e o próprio alvo na 4.
            let branca = t.imagem(RGBA, 4, 1, 1, D3D12_RESOURCE_FLAG_NONE);
            let r = recursos.GetCPUDescriptorHandleForHeapStart();
            t.d.CreateShaderResourceView(&branca, None, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: r.ptr + 3 * passo });
            t.d.CreateShaderResourceView(&alvo, None, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: r.ptr + 4 * passo });
            let c = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
            t.d.CreateSampler(&D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR, AddressU: c, AddressV: c, AddressW: c, MaxLOD: 99., ..Default::default() }, samplers.GetCPUDescriptorHandleForHeapStart());
            let sobe = t.subida(&[u32::MAX; 256]);
            let l = t.comeca(0);
            muda(&l, &branca, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
            l.CopyTextureRegion(&sub(&branca, 0), 0, 0, 0, &pe(&sobe, 0, RGBA, 4, 4, 256), None);
            muda(&l, &branca, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
            t.roda(0);
            Cena {
                rtv, dsv, alvo, fundo, recursos, samplers,
                // Um vértice a mais no começo, para o deslocamento dos índices.
                vertices: t.subida(&[[9f32, 9.], [0., 0.], [1., 0.], [0., 1.], [1., 1.]]),
                cores: t.subida(&[[1f32, 0., 0., 1.], [0., 1., 0., 1.], [0., 0., 1., 1.], [1., 1., 1., 1.]]),
                indices: t.subida(&[7u16, 7, 7, 0, 1, 2, 2, 1, 3, 0]),
                tinta: t.subida(&[[1f32; 4]; 16]),
                p: grafico(t, 1), _h: [hr, hd], _t: branca,
            }
        }
    }
    impl Cena {
        unsafe fn estado(&self, t: &T, l: &Lista) {
            unsafe {
                l.SetDescriptorHeaps(&[Some(self.recursos.clone()), Some(self.samplers.clone())]);
                l.SetGraphicsRootSignature(&t.raiz);
                let passo = u64::from(t.d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV));
                l.SetGraphicsRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.recursos.GetGPUDescriptorHandleForHeapStart().ptr + 3 * passo });
                l.SetGraphicsRootDescriptorTable(2, self.samplers.GetGPUDescriptorHandleForHeapStart());
                l.SetGraphicsRootConstantBufferView(3, self.tinta.GetGPUVirtualAddress());
                l.SetPipelineState(&self.p);
                l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                l.IASetVertexBuffers(0, Some(&[
                    D3D12_VERTEX_BUFFER_VIEW { BufferLocation: self.vertices.GetGPUVirtualAddress(), SizeInBytes: 40, StrideInBytes: 8 },
                    D3D12_VERTEX_BUFFER_VIEW { BufferLocation: self.cores.GetGPUVirtualAddress(), SizeInBytes: 64, StrideInBytes: 16 },
                ]));
                l.IASetIndexBuffer(Some(&D3D12_INDEX_BUFFER_VIEW { BufferLocation: self.indices.GetGPUVirtualAddress(), SizeInBytes: 20, Format: DXGI_FORMAT_R16_UINT }));
                l.RSSetViewports(&[D3D12_VIEWPORT { Width: N as f32, Height: N as f32, MaxDepth: 1., ..Default::default() }]);
                l.RSSetScissorRects(&[RECT { right: N as i32, bottom: N as i32, ..Default::default() }]);
                l.OMSetRenderTargets(1, Some(&self.rtv), false, Some(&self.dsv));
            }
        }
        /// Um retângulo em coordenadas de 0 a 1, com y para baixo.
        unsafe fn ret(&self, l: &Lista, r: [f32; 4], z: f32) {
            let v = [r[0] * 2. - 1., 1. - r[1] * 2., r[2] * 2. - 1., 1. - r[3] * 2., z];
            unsafe { l.SetGraphicsRoot32BitConstants(0, 5, v.as_ptr().cast(), 0) };
        }
        unsafe fn limpa(&self, l: &Lista) {
            unsafe {
                l.ResourceBarrier(&[barra(&self.alvo, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RENDER_TARGET), barra(&self.fundo, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_DEPTH_WRITE)]);
                l.ClearRenderTargetView(self.rtv, &[0.; 4], None);
                l.ClearDepthStencilView(self.dsv, D3D12_CLEAR_FLAG_DEPTH, 0.5, 0, None);
            }
        }
        unsafe fn guarda(&self, l: &Lista, v: &ID3D12Resource) {
            unsafe {
                muda(l, &self.alvo, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
                l.CopyTextureRegion(&pe(v, 0, RGBA, N, N, PASSO), 0, 0, 0, &sub(&self.alvo, 0), None);
                muda(l, &self.alvo, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
            }
        }
    }
    const VERMELHO: u32 = 0xff0000ff;
    const VERDE: u32 = 0xff00ff00;
    const AZUL: u32 = 0xffff0000;
    fn erros(v: &[u32], quer: impl Fn(u32, u32) -> u32) -> usize {
        (0..N * N).filter(|i| v[*i as usize] != quer(i % N, i / N)).count()
    }

    pub unsafe fn roda() -> bool {
        unsafe {
            let d = criador::cria_dispositivo().unwrap();
            let q = [0, 1, 2].map(|i| d.CreateCommandQueue::<ID3D12CommandQueue>(&D3D12_COMMAND_QUEUE_DESC { Type: tipo(i), ..Default::default() }).unwrap());
            let a = [0, 1, 2].map(|i| d.CreateCommandAllocator::<ID3D12CommandAllocator>(tipo(i)).unwrap());
            let l = [0, 1, 2].map(|i| d.CreateCommandList::<_, _, Lista>(0, tipo(i), &a[i], None).unwrap());
            l.iter().for_each(|l| l.Close().unwrap());
            let c = d.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let raiz = assinatura(&d);
            let mut t = T { d, q, a, l, c, v: 0, raiz, ok: true };
            let c = cena(&mut t);
            desenhos(&mut t, &c);
            copias(&mut t);
            contas(&mut t);
            indiretos(&mut t, &c);
            consultas(&mut t, &c);
            raios(&mut t);
            resolve(&mut t, &c);
            ladrilhos(&mut t);
            filas(&mut t);
            sobras(&mut t, &c);
            muitas(&mut t, &c);
            tela(&mut t, &c);
            println!("{}", if t.ok { "tudo certo" } else { "HOUVE ERROS" });
            t.ok
        }
    }

    unsafe fn desenhos(t: &mut T, c: &Cena) {
        unsafe {
            let (v, vf) = (t.volta(1 << 16), t.volta(1 << 16));
            let ms = malha(t);
            let l = t.comeca(0);
            c.limpa(&l);
            c.estado(t, &l);
            // Atrás do limpo: não aparece. Metade esquerda: verde (instância 1).
            c.ret(&l, [0., 0., 1., 1.], 0.7);
            l.DrawIndexedInstanced(6, 1, 3, 1, 0);
            c.ret(&l, [0., 0., 0.5, 1.], 0.3);
            l.DrawIndexedInstanced(6, 1, 3, 1, 1);
            // Um canto pela limpeza com áreas, dentro do passe.
            l.ClearRenderTargetView(c.rtv, &[0., 0., 1., 1.], Some(&[RECT { left: 48, top: 0, right: 64, bottom: 16 }]));
            // Sem índices, em faixa, só o recorte de baixo à direita.
            l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            l.RSSetScissorRects(&[RECT { left: 32, top: 48, right: 64, bottom: 64 }]);
            c.ret(&l, [0., 0., 1., 1.], 0.2);
            l.DrawInstanced(4, 1, 1, 0);
            c.guarda(&l, &v);
            muda(&l, &c.fundo, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.CopyTextureRegion(&pe(&vf, 0, DXGI_FORMAT_R32_FLOAT, N, N, PASSO), 0, 0, 0, &sub(&c.fundo, 0), None);
            muda(&l, &c.fundo, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
            t.roda(0);
            let e = erros(&pontos(&v), |x, y| if x >= 32 && y >= 48 { VERMELHO } else if x < 32 { VERDE } else if x >= 48 && y < 16 { AZUL } else { 0 });
            t.diz("limpezas, índices, instâncias, faixa e recorte", e == 0, format!("{e} errados"));
            let f: Vec<f32> = le(&vf, 0, (N * N) as usize);
            let e = (0..N * N).filter(|i| { let (x, y) = (i % N, i / N); (f[*i as usize] - if x >= 32 && y >= 48 { 0.2 } else if x < 32 { 0.3 } else { 0.5 }).abs() > 1e-6 }).count();
            t.diz("profundidade lida de volta", e == 0, format!("{e} errados"));

            let l = t.comeca(0);
            c.limpa(&l);
            // Uma limpeza com áreas fora de um passe, sem alvos postos.
            l.ClearRenderTargetView(c.rtv, &[1., 0., 0., 1.], Some(&[RECT { left: 0, top: 0, right: 64, bottom: 8 }]));
            c.estado(t, &l);
            l.SetPipelineState(&ms);
            c.ret(&l, [0.; 4], 0.1);
            l.RSSetScissorRects(&[RECT { left: 0, top: 32, right: 64, bottom: 64 }]);
            l.DispatchMesh(1, 1, 1);
            c.guarda(&l, &v);
            muda(&l, &c.fundo, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COMMON);
            t.roda(0);
            let e = erros(&pontos(&v), |_, y| if y < 8 { VERMELHO } else if y >= 32 { VERDE } else { 0 });
            t.diz("malha e limpeza fora do passe", e == 0, format!("{e} errados"));
        }
    }

    unsafe fn copias(t: &mut T) {
        unsafe {
            // Dois mips, a segunda linha de 256 bytes; e um BC1 de 16x16.
            let dados: Vec<u32> = (0..64 * 64).map(|i| i * 2654435761u32 | 1).collect();
            let sobe = t.subida(&dados);
            let (x, y) = (t.imagem(RGBA, 64, 2, 1, D3D12_RESOURCE_FLAG_NONE), t.imagem(RGBA, 64, 2, 1, D3D12_RESOURCE_FLAG_NONE));
            let bc = t.imagem(DXGI_FORMAT_BC1_UNORM, 16, 3, 1, D3D12_RESOURCE_FLAG_NONE);
            let (fundo, cor) = (t.imagem(DXGI_FORMAT_D32_FLOAT, 64, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL), t.imagem(DXGI_FORMAT_R32_FLOAT, 64, 1, 1, D3D12_RESOURCE_FLAG_NONE));
            let z = t.subida(&(0..64 * 64).map(|i| i as f32 / 8192.).collect::<Vec<_>>());
            let v: Vec<_> = (0..5).map(|_| t.volta(1 << 16)).collect();
            let meio = t.escrita(1 << 16);
            let l = t.comeca(0);
            let (geral, dest, fonte) = (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.ResourceBarrier(&[&x, &y, &bc, &fundo, &cor, &meio].map(|r| barra(r, geral, dest)));
            l.CopyTextureRegion(&sub(&x, 0), 0, 0, 0, &pe(&sobe, 0, RGBA, 64, 64, 256), None);
            l.CopyTextureRegion(&sub(&x, 1), 0, 0, 0, &pe(&sobe, 0, RGBA, 32, 32, 256), None);
            muda(&l, &x, dest, fonte);
            l.CopyResource(&y, &x);
            // Um pedaço de 8x4, de (16, 8) para (40, 20).
            muda(&l, &y, dest, dest);
            l.ResourceBarrier(&[barra_uav(None)]);
            l.CopyTextureRegion(&sub(&y, 0), 40, 20, 0, &sub(&x, 0), Some(&D3D12_BOX { left: 16, top: 8, front: 0, right: 24, bottom: 12, back: 1 }));
            muda(&l, &y, dest, fonte);
            l.CopyTextureRegion(&pe(&v[0], 0, RGBA, 64, 64, 256), 0, 0, 0, &sub(&y, 0), None);
            l.CopyTextureRegion(&pe(&v[1], 0, RGBA, 32, 32, 256), 0, 0, 0, &sub(&y, 1), None);
            for (m, lado) in [(0, 16), (1, 8), (2, 4)] {
                l.CopyTextureRegion(&sub(&bc, m), 0, 0, 0, &pe(&sobe, u64::from(m) * 1024, DXGI_FORMAT_BC1_UNORM, lado, lado, 256), None);
            }
            muda(&l, &bc, dest, fonte);
            for (m, lado) in [(0, 16), (1, 8), (2, 4)] {
                l.CopyTextureRegion(&pe(&v[2], u64::from(m) * 1024, DXGI_FORMAT_BC1_UNORM, lado, lado, 256), 0, 0, 0, &sub(&bc, m), None);
            }
            l.CopyTextureRegion(&sub(&fundo, 0), 0, 0, 0, &pe(&z, 0, DXGI_FORMAT_R32_FLOAT, 64, 64, 256), None);
            muda(&l, &fundo, dest, fonte);
            l.CopyResource(&cor, &fundo);
            muda(&l, &cor, dest, fonte);
            l.CopyTextureRegion(&pe(&v[3], 0, DXGI_FORMAT_R32_FLOAT, 64, 64, 256), 0, 0, 0, &sub(&cor, 0), None);
            l.CopyBufferRegion(&meio, 512, &sobe, 1024, 4096);
            muda(&l, &meio, dest, fonte);
            l.CopyBufferRegion(&v[4], 0, &meio, 512, 4096);
            t.roda(0);
            let p = pontos(&v[0]);
            let e = erros(&p, |x, y| { let (x, y) = if (40..48).contains(&x) && (20..24).contains(&y) { (x - 24, y - 12) } else { (x, y) }; dados[(y * 64 + x) as usize] });
            t.diz("buffer > imagem > imagem > buffer, com pedaço", e == 0, format!("{e} errados"));
            let p = pontos(&v[1]);
            let e = (0..32 * 32).filter(|i| p[i / 32 * 64 + i % 32] != dados[i / 32 * 64 + i % 32]).count();
            t.diz("segundo mip", e == 0, format!("{e} errados"));
            let p = pontos(&v[2]);
            let e = [(0, 4), (1, 2), (2, 1)].iter().map(|&(m, n)| (0..n).map(|b| (0..n * 2).filter(|w| p[m * 256 + b * 64 + w] != dados[m * 256 + b * 64 + w]).count()).sum::<usize>()).sum::<usize>();
            t.diz("BC1 em três mips", e == 0, format!("{e} errados"));
            let f: Vec<f32> = le(&v[3], 0, 64 * 64);
            let e = (0..64 * 64).filter(|&i| f[i] != i as f32 / 8192.).count();
            t.diz("buffer > profundidade > cor > buffer", e == 0, format!("{e} errados"));
            let b: Vec<u32> = le(&v[4], 0, 1024);
            t.diz("buffer a buffer", b[..] == dados[256..1280], "4096 bytes");
        }
    }

    /// Computação, as duas famílias de barreiras e escritas imediatas.
    unsafe fn contas(t: &mut T) {
        unsafe {
            let (p, b, v) = (compute(t, dxil!("PREENCHE")), t.escrita(4096), t.volta(4096));
            let zeros = t.subida(&[0u32; 1024]);
            for i in [0, 1] {
                let l = t.comeca(i);
                l.SetComputeRootSignature(&t.raiz);
                l.SetPipelineState(&p);
                l.SetComputeRootUnorderedAccessView(5, b.GetGPUVirtualAddress());
                l.WriteBufferImmediate(3, [0, 4, 4092].map(|k| D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: b.GetGPUVirtualAddress() + k, Value: 0 }).as_ptr(), None);
                l.CopyBufferRegion(&b, 8, &zeros, 0, 4084);
                muda(&l, &b, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                for k in 0..50 {
                    l.SetComputeRoot32BitConstant(0, k, 6);
                    l.Dispatch(128, 1, 1);
                    if k % 2 == 0 {
                        l.ResourceBarrier(&[barra_uav(Some(&b))]);
                    } else {
                        let g = [D3D12_GLOBAL_BARRIER { SyncBefore: D3D12_BARRIER_SYNC_COMPUTE_SHADING, SyncAfter: D3D12_BARRIER_SYNC_COMPUTE_SHADING, AccessBefore: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS, AccessAfter: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS }];
                        l.Barrier(&[D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: g.as_ptr() } }]);
                    }
                }
                let g = [D3D12_BUFFER_BARRIER { SyncBefore: D3D12_BARRIER_SYNC_COMPUTE_SHADING, SyncAfter: D3D12_BARRIER_SYNC_COPY, AccessBefore: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS, AccessAfter: D3D12_BARRIER_ACCESS_COPY_SOURCE, pResource: ManuallyDrop::new(Some(b.clone())), Offset: 0, Size: u64::MAX }];
                l.Barrier(&[D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_BUFFER, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pBufferBarriers: g.as_ptr() } }]);
                l.CopyResource(&v, &b);
                t.roda(i);
                let r: Vec<u32> = le(&v, 0, 1024);
                let e = (0..1024).filter(|&i| r[i as usize] != 50 * i + 1225).count();
                t.diz(["computação na fila gráfica", "computação na fila de computação"][i], e == 0, format!("{e} errados"));
            }
        }
    }

    unsafe fn indiretos(t: &mut T, c: &Cena) {
        unsafe {
            // Registros de 32 bytes: quatro desenhos, só dois contam.
            let mut r = [[0u32; 8]; 16];
            for i in 0..4 {
                r[i][..4].copy_from_slice(&[4, 1, 1, i as u32]);
                r[4 + i][..5].copy_from_slice(&[6, 1, 3, 1, i as u32]);
                r[8 + i][..3].copy_from_slice(&[1 << i, 1, 1]);
            }
            r[12][..3].copy_from_slice(&[1, 1, 1]);
            let (args, conta) = (t.subida(&r), t.subida(&[2u32, 1]));
            let (v, b, vb, p) = (t.volta(1 << 16), t.escrita(4096), t.volta(4096), compute(t, dxil!("PREENCHE")));
            let ms = malha(t);
            let s = [D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH].map(|x| indireta(t, x, 32));
            let l = t.comeca(0);
            c.limpa(&l);
            c.estado(t, &l);
            // Dois quadros um sobre o outro: o segundo não passa (z igual).
            l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.ret(&l, [0., 0., 0.5, 0.5], 0.4);
            l.ExecuteIndirect(&s[0], 4, &args, 32, &conta, 0);
            l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.ret(&l, [0.5, 0., 1., 0.5], 0.4);
            l.ExecuteIndirect(&s[1], 1, &args, 6 * 32, None, 0);
            l.SetPipelineState(&ms);
            l.RSSetScissorRects(&[RECT { left: 0, top: 32, right: 64, bottom: 64 }]);
            l.ExecuteIndirect(&s[3], 1, &args, 12 * 32, &conta, 4);
            c.guarda(&l, &v);
            muda(&l, &c.fundo, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COMMON);
            l.SetComputeRootSignature(&t.raiz);
            l.SetPipelineState(&p);
            l.SetComputeRootUnorderedAccessView(5, b.GetGPUVirtualAddress());
            l.SetComputeRoot32BitConstant(0, 100, 6);
            // Com conta: 1 e 2 grupos. Sem conta: 4 grupos.
            l.ExecuteIndirect(&s[2], 4, &args, 8 * 32, &conta, 0);
            l.ResourceBarrier(&[barra_uav(None)]);
            l.ExecuteIndirect(&s[2], 1, &args, 10 * 32, None, 0);
            muda(&l, &b, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.CopyResource(&vb, &b);
            t.roda(0);
            let e = erros(&pontos(&v), |x, y| if y >= 32 { VERDE } else if x < 32 { VERDE } else { AZUL });
            t.diz("desenhos indiretos com e sem conta, e malha", e == 0, format!("{e} errados"));
            let r: Vec<u32> = le(&vb, 0, 1024);
            let e = (0..1024u32).filter(|&i| r[i as usize] != [8, 16, 32].iter().filter(|n| i < **n).count() as u32 * (100 + i)).count();
            t.diz("computação indireta com e sem conta", e == 0, format!("{e} errados, {:?}", &r[..3]));
        }
    }

    unsafe fn consultas(t: &mut T, c: &Cena) {
        unsafe {
            let cria = |tipo| {
                let mut q: Option<ID3D12QueryHeap> = None;
                t.d.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: tipo, Count: 8, NodeMask: 0 }, &mut q).unwrap();
                q.unwrap()
            };
            let (o, h, v) = (cria(D3D12_QUERY_HEAP_TYPE_OCCLUSION), cria(D3D12_QUERY_HEAP_TYPE_TIMESTAMP), t.volta(4096));
            let mut certo = true;
            let mut mostra = vec![];
            // Duas vezes: a segunda usa consultas já escritas.
            for _ in 0..2 {
                let l = t.comeca(0);
                let sobra = t.volta(1 << 16);
                l.EndQuery(&h, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                c.limpa(&l);
                c.estado(t, &l);
                l.BeginQuery(&o, D3D12_QUERY_TYPE_OCCLUSION, 2);
                c.ret(&l, [0., 0., 0.5, 0.25], 0.4);
                l.DrawIndexedInstanced(6, 1, 3, 1, 0);
                l.EndQuery(&o, D3D12_QUERY_TYPE_OCCLUSION, 2);
                l.BeginQuery(&o, D3D12_QUERY_TYPE_OCCLUSION, 3);
                l.DrawIndexedInstanced(6, 1, 3, 1, 0);
                l.EndQuery(&o, D3D12_QUERY_TYPE_OCCLUSION, 3);
                l.ResolveQueryData(&o, D3D12_QUERY_TYPE_OCCLUSION, 2, 2, &v, 0);
                // A mesma consulta outra vez na mesma lista.
                l.BeginQuery(&o, D3D12_QUERY_TYPE_OCCLUSION, 2);
                c.ret(&l, [0., 0., 1., 1.], 0.3);
                l.DrawIndexedInstanced(6, 1, 3, 1, 0);
                l.EndQuery(&o, D3D12_QUERY_TYPE_OCCLUSION, 2);
                l.ResolveQueryData(&o, D3D12_QUERY_TYPE_OCCLUSION, 2, 1, &v, 16);
                l.EndQuery(&h, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                l.ResolveQueryData(&h, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &v, 24);
                c.guarda(&l, &sobra);
                muda(&l, &c.fundo, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COMMON);
                t.roda(0);
                let r: Vec<u64> = le(&v, 0, 5);
                certo &= r[..3] == [512, 0, 4096] && r[4] > r[3];
                mostra.push(r);
            }
            t.diz("oclusão e tempo", certo, format!("{mostra:?}"));
            let f = t.q[0].GetTimestampFrequency().unwrap();
            let (mut a, mut b, mut x, mut y) = (0, 0, 0, 0);
            t.q[0].GetClockCalibration(&mut a, &mut x).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            t.q[0].GetClockCalibration(&mut b, &mut y).unwrap();
            let ms = (b - a) as f64 * 1e3 / f as f64;
            t.diz("relógios", (90. ..200.).contains(&ms) && y > x && a > mostra[1][4], format!("{f} Hz, placa andou {ms:.1} ms, CPU {} tiques", y - x));
        }
    }

    unsafe fn raios(t: &mut T) {
        unsafe {
            let d5: ID3D12Device5 = t.d.cast().unwrap();
            let v = t.subida(&[[-1f32, -1., 0.], [1., -1., 0.], [-1., 1., 0.], [1., 1., 0.]]);
            let i = t.subida(&[0u16, 1, 2, 2, 1, 3]);
            let g = [D3D12_RAYTRACING_GEOMETRY_DESC {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES, Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 { Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC { Transform3x4: 0, IndexFormat: DXGI_FORMAT_R16_UINT, VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT, IndexCount: 6, VertexCount: 4, IndexBuffer: i.GetGPUVirtualAddress(), VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: v.GetGPUVirtualAddress(), StrideInBytes: 12 } } },
            }];
            let baixo = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS { Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL, Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_COMPACTION, NumDescs: 1, DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY, Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: g.as_ptr() } };
            let (mut p, mut p2) = Default::default();
            d5.GetRaytracingAccelerationStructurePrebuildInfo(&baixo, &mut p);
            let estrutura = |n| t.recurso(D3D12_HEAP_TYPE_DEFAULT, &desc_buffer(n, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE);
            let (a, menor, topo, ras) = (estrutura(p.ResultDataMaxSizeInBytes), estrutura(p.ResultDataMaxSizeInBytes), estrutura(1 << 16), t.escrita(1 << 20));
            let (tam, vt) = (t.escrita(256), t.volta(256));
            let uav = || [barra_uav(None)];
            // Uma que se compacta, medida das duas formas; outra que se atualiza
            // no lugar: nasce fora da vista e a segunda construção a corrige.
            let movel = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS { Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_UPDATE, ..baixo };
            let longe = t.subida(&[[8f32, 8., 0.], [9., 8., 0.], [8., 9., 0.], [9., 9., 0.]]);
            let mut gl = g.clone();
            gl[0].Anonymous.Triangles.VertexBuffer.StartAddress = longe.GetGPUVirtualAddress();
            d5.GetRaytracingAccelerationStructurePrebuildInfo(&movel, &mut p2);
            let muda_se = estrutura(p2.ResultDataMaxSizeInBytes);
            let l = t.comeca(0);
            let info = |k: u64| D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC { DestBuffer: tam.GetGPUVirtualAddress() + k, InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_COMPACTED_SIZE };
            let constroi = |i: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS, para: &ID3D12Resource, de: u64| D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC { DestAccelerationStructureData: para.GetGPUVirtualAddress(), Inputs: i, SourceAccelerationStructureData: de, ScratchAccelerationStructureData: ras.GetGPUVirtualAddress() };
            l.BuildRaytracingAccelerationStructure(&constroi(baixo, &a, 0), Some(&[info(0)]));
            l.ResourceBarrier(&uav());
            l.BuildRaytracingAccelerationStructure(&constroi(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS { Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: gl.as_ptr() }, ..movel }, &muda_se, 0), None);
            l.ResourceBarrier(&uav());
            let em = muda_se.GetGPUVirtualAddress();
            l.BuildRaytracingAccelerationStructure(&constroi(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS { Flags: movel.Flags | D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PERFORM_UPDATE, ..movel }, &muda_se, em), None);
            l.ResourceBarrier(&uav());
            l.EmitRaytracingAccelerationStructurePostbuildInfo(&info(8), &[a.GetGPUVirtualAddress()]);
            muda(&l, &tam, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.CopyBufferRegion(&vt, 0, &tam, 0, 16);
            t.roda(0);
            let n: Vec<u64> = le(&vt, 0, 2);
            t.diz("tamanho compactado", n[0] == n[1] && n[0] > 0 && n[0] < p.ResultDataMaxSizeInBytes, format!("{n:?} de {}", p.ResultDataMaxSizeInBytes));
            let ins: Vec<_> = [(-0.5f32, 0f32), (0.5, 2.)].iter().enumerate().map(|(k, &(x, z))| D3D12_RAYTRACING_INSTANCE_DESC { Transform: [0.4, 0., 0., x, 0., 0.4, 0., 0., 0., 0., 1., z], _bitfield1: (k as u32 + 1) | 0xff << 24, _bitfield2: 0, AccelerationStructure: [menor.GetGPUVirtualAddress(), em][k] }).collect();
            let ins = t.subida(&ins);
            let (ps, r, vr) = (compute(t, dxil!("RAIOS")), t.escrita(1 << 14), t.volta(1 << 14));
            let l = t.comeca(0);
            l.CopyRaytracingAccelerationStructure(menor.GetGPUVirtualAddress(), a.GetGPUVirtualAddress(), D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT);
            l.ResourceBarrier(&uav());
            let cima = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS { Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL, Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE, NumDescs: 2, DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY, Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: ins.GetGPUVirtualAddress() } };
            l.BuildRaytracingAccelerationStructure(&D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC { DestAccelerationStructureData: topo.GetGPUVirtualAddress(), Inputs: cima, SourceAccelerationStructureData: 0, ScratchAccelerationStructureData: ras.GetGPUVirtualAddress() }, None);
            l.ResourceBarrier(&uav());
            // Uma estrutura na raiz só se lê por um descritor de heap no Vulkan
            // ou pelo endereço dela, como aqui.
            l.SetComputeRootSignature(&t.raiz);
            l.SetPipelineState(&ps);
            l.SetComputeRootShaderResourceView(4, topo.GetGPUVirtualAddress());
            l.SetComputeRootUnorderedAccessView(5, r.GetGPUVirtualAddress());
            l.Dispatch(8, 8, 1);
            muda(&l, &r, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.CopyResource(&vr, &r);
            t.roda(0);
            let r: Vec<u32> = le(&vr, 0, 64 * 64);
            let e = erros(&r, |x, y| {
                let (px, py) = ((x as f32 + 0.5) / 32. - 1., (y as f32 + 0.5) / 32. - 1.);
                if py.abs() > 0.4 { 0 } else if (px + 0.5).abs() < 0.4 { 1 << 16 | 50 } else if (px - 0.5).abs() < 0.4 { 2 << 16 | 70 } else { 0 }
            });
            t.diz("raios na estrutura compactada e na atualizada", e == 0, format!("{e} errados"));
        }
    }

    unsafe fn resolve(t: &mut T, c: &Cena) {
        unsafe {
            let (m, mf) = (t.imagem(RGBA, N, 1, 4, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET), t.imagem(DXGI_FORMAT_D32_FLOAT, N, 1, 4, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL));
            let (hr, _) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, false);
            let (hd, _) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, false);
            let (rtv, dsv) = (hr.GetCPUDescriptorHandleForHeapStart(), hd.GetCPUDescriptorHandleForHeapStart());
            t.d.CreateRenderTargetView(&m, None, rtv);
            t.d.CreateDepthStencilView(&mf, None, dsv);
            let (p, v, vf) = (grafico(t, 4), t.volta(1 << 16), t.volta(1 << 16));
            let l = t.comeca(0);
            l.ResourceBarrier(&[barra(&m, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RENDER_TARGET), barra(&mf, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_DEPTH_WRITE)]);
            c.estado(t, &l);
            l.SetPipelineState(&p);
            l.OMSetRenderTargets(1, Some(&rtv), false, Some(&dsv));
            l.ClearRenderTargetView(rtv, &[0.; 4], None);
            l.ClearDepthStencilView(dsv, D3D12_CLEAR_FLAG_DEPTH, 0.75, 0, None);
            c.ret(&l, [0., 0., 0.5, 1.], 0.25);
            l.DrawIndexedInstanced(6, 1, 3, 1, 0);
            l.ResourceBarrier(&[barra(&m, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_RESOLVE_SOURCE), barra(&mf, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_RESOLVE_SOURCE), barra(&c.alvo, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RESOLVE_DEST), barra(&c.fundo, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_RESOLVE_DEST)]);
            l.ResolveSubresource(&c.alvo, 0, &m, 0, RGBA);
            l.ResolveSubresourceRegion(&c.fundo, 0, 0, 0, &mf, 0, None, DXGI_FORMAT_D32_FLOAT, D3D12_RESOLVE_MODE_MAX);
            muda(&l, &c.alvo, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET);
            muda(&l, &c.fundo, D3D12_RESOURCE_STATE_RESOLVE_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
            c.guarda(&l, &v);
            l.CopyTextureRegion(&pe(&vf, 0, DXGI_FORMAT_R32_FLOAT, N, N, PASSO), 0, 0, 0, &sub(&c.fundo, 0), None);
            t.roda(0);
            let e = erros(&pontos(&v), |x, _| if x < 32 { VERMELHO } else { 0 });
            let f: Vec<f32> = le(&vf, 0, (N * N) as usize);
            let ef = (0..f.len()).filter(|i| f[*i] != if i % 64 < 32 { 0.25 } else { 0.75 }).count();
            t.diz("4 amostras em 1, cor e profundidade", e + ef == 0, format!("{e} e {ef} errados"));
        }
    }

    /// Um buffer reservado cuja memória muda entre entregas, sem esperar.
    unsafe fn ladrilhos(t: &mut T) {
        unsafe {
            let mut r: Option<ID3D12Resource> = None;
            t.d.CreateReservedResource(&desc_buffer(4 << 16, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), D3D12_RESOURCE_STATE_COMMON, None, &mut r).unwrap();
            let r = r.unwrap();
            let h: ID3D12Heap = { let mut h = None; t.d.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: 2 << 16, Properties: heap(D3D12_HEAP_TYPE_DEFAULT), Alignment: 0, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS }, &mut h).unwrap(); h.unwrap() };
            let v = t.volta(1024);
            let liga = |x: u32, em: Option<u32>| {
                let (de, n) = (D3D12_TILED_RESOURCE_COORDINATE { X: x, ..Default::default() }, D3D12_TILE_REGION_SIZE { NumTiles: 1, ..Default::default() });
                let f = if em.is_some() { D3D12_TILE_RANGE_FLAG_NONE } else { D3D12_TILE_RANGE_FLAG_NULL };
                t.q[0].UpdateTileMappings(&r, 1, Some(&de), Some(&n), if em.is_some() { Some(&h) } else { None }, 1, Some(&f), Some(&em.unwrap_or(0)), Some(&1), D3D12_TILE_MAPPING_FLAG_NONE);
            };
            let manda = |f: &dyn Fn(&Lista)| {
                let a: ID3D12CommandAllocator = t.d.CreateCommandAllocator(tipo(0)).unwrap();
                let l: Lista = t.d.CreateCommandList(0, tipo(0), &a, None).unwrap();
                f(&l);
                l.Close().unwrap();
                t.q[0].ExecuteCommandLists(&[Some(l.cast().unwrap())]);
                (a, l)
            };
            // O ladrilho 1 aponta para o 0 do heap, depois para o 1; o 3 vê o 0.
            liga(1, Some(0));
            let (u1, u2) = (t.subida(&[11u32; 64]), t.subida(&[22u32; 64]));
            let g1 = manda(&|l| l.CopyBufferRegion(&r, 1 << 16, &u1, 0, 256));
            liga(1, Some(1));
            liga(3, Some(0));
            let g2 = manda(&|l| {
                l.CopyBufferRegion(&r, 1 << 16, &u2, 0, 256);
                muda(l, &r, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
                l.CopyBufferRegion(&v, 0, &r, 1 << 16, 256);
                l.CopyBufferRegion(&v, 256, &r, 3 << 16, 256);
            });
            liga(1, None);
            let g3 = manda(&|l| l.CopyBufferRegion(&v, 512, &r, 1 << 16, 256));
            t.v += 1;
            t.q[0].Signal(&t.c, t.v).unwrap();
            t.espera();
            drop((g1, g2, g3));
            let x: Vec<u32> = le(&v, 0, 192);
            let certo = x[..64] == [22; 64] && x[64..128] == [11; 64] && x[128..] == [0; 64];
            t.diz("trocas de ladrilhos na ordem das entregas", certo, format!("{} {} {}", x[0], x[64], x[128]));
        }
    }

    /// Cópia escreve, computação soma, gráfica lê, sem a CPU no meio.
    unsafe fn filas(t: &mut T) {
        unsafe {
            let (b, v, p) = (t.escrita(4096), t.volta(4096), compute(t, dxil!("PREENCHE")));
            let u = t.subida(&[1000u32; 1024]);
            let l = t.comeca(2);
            l.CopyResource(&b, &u);
            let e = t.envia(2);
            t.q[1].Wait(&t.c, e).unwrap();
            let l = t.comeca(1);
            l.SetComputeRootSignature(&t.raiz);
            l.SetPipelineState(&p);
            l.SetComputeRootUnorderedAccessView(5, b.GetGPUVirtualAddress());
            l.SetComputeRoot32BitConstant(0, 5, 6);
            l.Dispatch(128, 1, 1);
            let e = t.envia(1);
            t.q[0].Wait(&t.c, e).unwrap();
            let l = t.comeca(0);
            l.CopyResource(&v, &b);
            t.roda(0);
            let r: Vec<u32> = le(&v, 0, 1024);
            let e = (0..1024).filter(|&i| r[i as usize] != 1005 + i).count();
            t.diz("três filas em cadeia", e == 0, format!("{e} errados"));
        }
    }

    /// Alvo de inteiros, estêncil, fator de mistura, escritas imediatas e uma
    /// textura reservada.
    unsafe fn sobras(t: &mut T, c: &Cena) {
        unsafe {
            let (geral, fonte) = (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE);
            let u = t.imagem(DXGI_FORMAT_R32_UINT, N, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
            let ds = t.imagem(DXGI_FORMAT_D32_FLOAT_S8X24_UINT, N, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
            let (hr, _) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, false);
            let (hd, _) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, false);
            let (rtv, dsv) = (hr.GetCPUDescriptorHandleForHeapStart(), hd.GetCPUDescriptorHandleForHeapStart());
            t.d.CreateRenderTargetView(&u, None, rtv);
            t.d.CreateDepthStencilView(&ds, None, dsv);
            let mut mi = mistura();
            let r = &mut mi.RenderTarget[0];
            (r.BlendEnable, r.SrcBlend, r.DestBlend, r.BlendOp, r.SrcBlendAlpha, r.DestBlendAlpha, r.BlendOpAlpha) = (true.into(), D3D12_BLEND_BLEND_FACTOR, D3D12_BLEND_ZERO, D3D12_BLEND_OP_ADD, D3D12_BLEND_ONE, D3D12_BLEND_ZERO, D3D12_BLEND_OP_ADD);
            let mut f = fundo();
            (f.DepthEnable, f.StencilEnable, f.StencilReadMask, f.StencilWriteMask) = (false.into(), true.into(), 255, 255);
            (f.FrontFace.StencilFunc, f.BackFace.StencilFunc) = (D3D12_COMPARISON_FUNC_EQUAL, D3D12_COMPARISON_FUNC_EQUAL);
            let e = |nome, f, i, classe, passo| D3D12_INPUT_ELEMENT_DESC { SemanticName: nome, SemanticIndex: 0, Format: f, InputSlot: i, AlignedByteOffset: 0, InputSlotClass: classe, InstanceDataStepRate: passo };
            let v = [e(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0), e(s!("COR"), DXGI_FORMAT_R32G32B32A32_FLOAT, 1, D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA, 1)];
            let mut p = D3D12_GRAPHICS_PIPELINE_STATE_DESC { pRootSignature: ManuallyDrop::new(Some(t.raiz.clone())), VS: codigo(dxil!("VS")), PS: codigo(dxil!("PS")), BlendState: mi, SampleMask: u32::MAX, RasterizerState: raster(), DepthStencilState: f, InputLayout: D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: v.as_ptr(), NumElements: 2 }, PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, NumRenderTargets: 1, DSVFormat: DXGI_FORMAT_D32_FLOAT_S8X24_UINT, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, ..Default::default() };
            p.RTVFormats[0] = RGBA;
            let p: ID3D12PipelineState = t.d.CreateGraphicsPipelineState(&p).unwrap();
            // A textura reservada: 512 x 512 são 16 ladrilhos de 64 KB.
            let mut x: Option<ID3D12Resource> = None;
            let d = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 512, Height: 512, DepthOrArraySize: 1, MipLevels: 1, Format: RGBA, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE, ..Default::default() };
            t.d.CreateReservedResource(&d, geral, None, &mut x).unwrap();
            let x = x.unwrap();
            let h: ID3D12Heap = { let mut h = None; t.d.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: 16 << 16, Properties: heap(D3D12_HEAP_TYPE_DEFAULT), Alignment: 0, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES }, &mut h).unwrap(); h.unwrap() };
            t.q[0].UpdateTileMappings(&x, 1, None, None, &h, 1, None, Some(&0), Some(&16), D3D12_TILE_MAPPING_FLAG_NONE);
            let dados: Vec<u32> = (0..64 * 64).map(|i| i * 40503 | 1).collect();
            let sobe = t.subida(&dados);
            let (vu, vs, vc, vx, vi, im) = (t.volta(1 << 16), t.volta(1 << 16), t.volta(1 << 16), t.volta(1 << 16), t.volta(256), t.escrita(256));
            let l = t.comeca(0);
            l.ResourceBarrier(&[barra(&u, geral, D3D12_RESOURCE_STATE_RENDER_TARGET), barra(&ds, geral, D3D12_RESOURCE_STATE_DEPTH_WRITE), barra(&x, geral, D3D12_RESOURCE_STATE_COPY_DEST)]);
            l.ClearRenderTargetView(rtv, &[7., 0., 0., 0.], None);
            c.limpa(&l);
            c.estado(t, &l);
            l.OMSetRenderTargets(1, Some(&c.rtv), false, Some(&dsv));
            l.ClearDepthStencilView(dsv, D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL, 0.5, 9, None);
            l.ClearDepthStencilView(dsv, D3D12_CLEAR_FLAG_STENCIL, 0., 4, Some(&[RECT { left: 0, top: 0, right: 32, bottom: 64 }]));
            l.SetPipelineState(&p);
            l.OMSetStencilRef(9);
            l.OMSetBlendFactor(Some(&[0., 0., 1., 0.]));
            c.ret(&l, [0., 0., 1., 1.], 0.4);
            l.DrawIndexedInstanced(6, 1, 3, 1, 3);
            c.guarda(&l, &vc);
            l.ResourceBarrier(&[barra(&u, D3D12_RESOURCE_STATE_RENDER_TARGET, fonte), barra(&ds, D3D12_RESOURCE_STATE_DEPTH_WRITE, fonte), barra(&c.fundo, D3D12_RESOURCE_STATE_DEPTH_WRITE, geral)]);
            l.CopyTextureRegion(&pe(&vu, 0, DXGI_FORMAT_R32_UINT, N, N, PASSO), 0, 0, 0, &sub(&u, 0), None);
            l.CopyTextureRegion(&pe(&vs, 0, DXGI_FORMAT_R8_TYPELESS, N, N, PASSO), 0, 0, 0, &sub(&ds, 1), None);
            l.CopyTextureRegion(&sub(&x, 0), 200, 300, 0, &pe(&sobe, 0, RGBA, 64, 64, 256), None);
            muda(&l, &x, D3D12_RESOURCE_STATE_COPY_DEST, fonte);
            l.CopyTextureRegion(&pe(&vx, 0, RGBA, 64, 64, 256), 0, 0, 0, &sub(&x, 0), Some(&D3D12_BOX { left: 200, top: 300, front: 0, right: 264, bottom: 364, back: 1 }));
            l.WriteBufferImmediate(3, [(0, 5), (4, 6), (12, 8)].map(|(k, v)| D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: im.GetGPUVirtualAddress() + k, Value: v }).as_ptr(), None);
            muda(&l, &im, D3D12_RESOURCE_STATE_COPY_DEST, fonte);
            l.CopyResource(&vi, &im);
            t.roda(0);
            let e = erros(&pontos(&vu), |_, _| 7);
            t.diz("limpeza de inteiros", e == 0, format!("{e} errados"));
            let s: Vec<u8> = le(&vs, 0, 256 * 64);
            let e = (0..64 * 64).filter(|i| s[i / 64 * 256 + i % 64] != if i % 64 < 32 { 4 } else { 9 }).count();
            t.diz("estêncil limpo por partes e lido", e == 0, format!("{e} errados"));
            let e = erros(&pontos(&vc), |x, _| if x < 32 { 0 } else { AZUL });
            t.diz("referência de estêncil e fator de mistura", e == 0, format!("{e} errados"));
            let e = erros(&pontos(&vx), |x, y| dados[(y * 64 + x) as usize]);
            t.diz("textura reservada", e == 0, format!("{e} errados"));
            let i: Vec<u32> = le(&vi, 0, 4);
            t.diz("escritas imediatas e memória zerada", i == [5, 6, 0, 8], format!("{i:?}"));
        }
    }

    /// Muitas threads gravando ao mesmo tempo: quanto custa um desenho.
    unsafe fn muitas(t: &mut T, c: &Cena) {
        struct S<'a>(&'a T, &'a Cena);
        unsafe impl Sync for S<'_> {}
        const CADA: u32 = 4000;
        unsafe {
            let v = t.volta(1 << 16);
            let l = t.comeca(0);
            c.limpa(&l);
            t.envia(0);
            t.espera();
            let x = S(t, c);
            let ini = std::time::Instant::now();
            let listas: Vec<(usize, f64)> = std::thread::scope(|s| {
                let v: Vec<_> = (0..8u32).map(|k| { let x = &x; s.spawn(move || {
                    let x: &S = x;
                    let a: ID3D12CommandAllocator = x.0.d.CreateCommandAllocator(tipo(0)).unwrap();
                    let l: Lista = x.0.d.CreateCommandList(0, tipo(0), &a, None).unwrap();
                    x.1.estado(x.0, &l);
                    let ini = std::time::Instant::now();
                    for i in 0..CADA {
                        // Cada thread enche uma coluna de 8, linha por linha.
                        let y = (i % 64) as f32 / 64.;
                        x.1.ret(&l, [k as f32 / 8., y, (k + 1) as f32 / 8., y + 1. / 64.], 0.4);
                        l.SetGraphicsRootConstantBufferView(3, x.1.tinta.GetGPUVirtualAddress() + u64::from(i % 2) * 0);
                        l.IASetIndexBuffer(Some(&D3D12_INDEX_BUFFER_VIEW { BufferLocation: x.1.indices.GetGPUVirtualAddress(), SizeInBytes: 20 - (i % 2) * 2, Format: DXGI_FORMAT_R16_UINT }));
                        l.DrawIndexedInstanced(6, 1, 3, 1, k % 3);
                    }
                    let ns = ini.elapsed().as_secs_f64() * 1e9 / f64::from(CADA);
                    l.Close().unwrap();
                    std::mem::forget(a);
                    (l.into_raw() as usize, ns)
                }) }).collect();
                v.into_iter().map(|h| h.join().unwrap()).collect()
            });
            let ms = ini.elapsed().as_secs_f64() * 1e3;
            let todas: Vec<_> = listas.iter().map(|l| Some(Lista::from_raw(l.0 as *mut c_void).cast::<ID3D12CommandList>().unwrap())).collect();
            t.q[0].ExecuteCommandLists(&todas);
            let l = t.comeca(0);
            c.guarda(&l, &v);
            muda(&l, &c.fundo, D3D12_RESOURCE_STATE_DEPTH_WRITE, D3D12_RESOURCE_STATE_COMMON);
            t.roda(0);
            let e = erros(&pontos(&v), |x, _| [VERMELHO, VERDE, AZUL][(x / 8 % 3) as usize]);
            let ns = listas.iter().map(|l| l.1).sum::<f64>() / 8.;
            t.diz("8 threads gravando", e == 0, format!("{e} errados, {} desenhos em {ms:.1} ms, {ns:.0} ns cada", 8 * CADA));
        }
    }

    unsafe fn tela(t: &mut T, c: &Cena) {
        unsafe {
            let janela = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("larp-d3d"), WS_POPUP | WS_VISIBLE, 100, 100, 640, 360, None, None, None, None).unwrap();
            let d = DXGI_SWAP_CHAIN_DESC1 { Width: 640, Height: 360, Format: DXGI_FORMAT_R10G10B10A2_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32, ..Default::default() };
            let s = cria_tela(&t.q[0], HWND(janela.0), &d).unwrap();
            let (h, passo) = t.heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2, false);
            let em = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: h.GetCPUDescriptorHandleForHeapStart().ptr + i as usize * passo };
            let pega = || [0, 1].map(|i| { let b: ID3D12Resource = s.GetBuffer(i).unwrap(); t.d.CreateRenderTargetView(&b, None, em(i)); b });
            let mut b = pega();
            let (mut vistos, mut ordem, mut fora) = (0, true, 0);
            let ini = std::time::Instant::now();
            let (mut tempos, mut lentos) = ([0f64; 2], vec![]);
            for k in 0..120u32 {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                if k == 40 {
                    t.espera();
                    SetWindowPos(janela, None, 100, 100, 800, 450, SWP_NOZORDER).unwrap();
                    drop(b);
                    s.ResizeBuffers(2, 800, 450, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING).unwrap();
                    b = [0, 1].map(|i| { let b: ID3D12Resource = s.GetBuffer(i).unwrap(); t.d.CreateRenderTargetView(&b, None, em(i)); b });
                }
                let i = s.GetCurrentBackBufferIndex();
                ordem &= i == (if k < 40 { k } else { k - 40 }) % 2;
                t.espera();
                let q = std::time::Instant::now();
                let l = t.comeca(0);
                muda(&l, &b[i as usize], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
                l.ClearRenderTargetView(em(i), &[k as f32 / 120., 0.2, 0.5, 1.], None);
                muda(&l, &b[i as usize], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
                t.envia(0);
                // Os primeiros esperam a tela; os últimos, não.
                let r = if k < 80 { s.Present(1, DXGI_PRESENT(0)) } else { s.Present(0, DXGI_PRESENT_ALLOW_TEARING) };
                tempos[usize::from(k >= 80)] += q.elapsed().as_secs_f64() * 1e3;
                if q.elapsed().as_millis() > 100 {
                    lentos.push((k, q.elapsed().as_millis()));
                }
                vistos += u32::from(r.0 == 0);
                fora += u32::from(r.0 != 0);
            }
            t.espera();
            let d = s.GetDesc1().unwrap();
            println!("     lentos: {lentos:?}");
            let hdr = s.CheckColorSpaceSupport(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020).unwrap();
            let sdr = s.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709).is_ok() && s.cast::<IDXGISwapChain4>().is_ok();
            t.diz("120 quadros na tela", vistos == 120 && ordem && sdr && (d.Width, d.Height) == (800, 450), format!("{vistos} vistos, {fora} fora, {:.0} ms; {:.2} ms com vsync, {:.2} sem; hdr {hdr}", ini.elapsed().as_secs_f64() * 1e3, tempos[0] / 80., tempos[1] / 40.));
            drop((b, s));
            let _ = DestroyWindow(janela);
            let _ = &c.p;
        }
    }
}
