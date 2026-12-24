//! Cada tipo de objeto do dispositivo, só pelas interfaces COM, com o que os
//! shaders leram e escreveram conferido na CPU.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    // SAFETY: tudo o que a placa usa vive até as esperas.
    unsafe { teste::tudo() }.unwrap();
}

#[cfg(windows)]
mod teste {
    use larp_d3d::criador::*;
    use std::ffi::c_void;
    use std::mem::ManuallyDrop;
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::{Direct3D::*, Direct3D12::*, Dxgi::Common::*};
    use windows::Win32::System::Threading::*;
    use windows::core::{GUID, IUnknown, Interface, Result, implement, s};

    static SOLTOS: AtomicU32 = AtomicU32::new(0);
    #[implement(ID3DBlob)]
    struct Aviso;
    impl ID3DBlob_Impl for Aviso_Impl {
        fn GetBufferPointer(&self) -> *mut c_void {
            std::ptr::null_mut()
        }
        fn GetBufferSize(&self) -> usize {
            0
        }
    }
    impl Drop for Aviso {
        fn drop(&mut self) {
            SOLTOS.fetch_add(1, SeqCst);
        }
    }

    struct T {
        d: ID3D12Device12,
        fila: ID3D12CommandQueue,
        cerca: ID3D12Fence,
        n: std::cell::Cell<u64>,
    }
    fn heap(t: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
        D3D12_HEAP_PROPERTIES { Type: t, ..Default::default() }
    }
    fn dbuf(n: u64, f: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: n, Height: 1, DepthOrArraySize: 1, MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, Flags: f, ..Default::default() }
    }
    fn dtex(f: DXGI_FORMAT, l: u32, camadas: u16, mips: u16, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: l.into(), Height: l, DepthOrArraySize: camadas, MipLevels: mips, Format: f, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: flags, ..Default::default() }
    }
    const UAV: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    const NENHUMA: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAG_NONE;
    const RGBA: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
    const COMUM: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_COMMON;

    impl T {
        unsafe fn cria(&self, t: D3D12_HEAP_TYPE, d: &D3D12_RESOURCE_DESC) -> Result<ID3D12Resource> {
            let mut r = None;
            unsafe { self.d.CreateCommittedResource(&heap(t), D3D12_HEAP_FLAG_NONE, d, COMUM, None, &mut r)? };
            Ok(r.unwrap())
        }
        unsafe fn roda(&self, f: impl FnOnce(&ID3D12GraphicsCommandList7)) -> Result<()> {
            unsafe {
                let a: ID3D12CommandAllocator = self.d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let l: ID3D12GraphicsCommandList7 = self.d.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &a, None)?;
                f(&l);
                tudo_visivel(&l);
                l.Close()?;
                self.fila.ExecuteCommandLists(&[Some(l.cast()?)]);
                self.espera()
            }
        }
        unsafe fn espera(&self) -> Result<()> {
            self.n.set(self.n.get() + 1);
            unsafe {
                self.fila.Signal(&self.cerca, self.n.get())?;
                self.cerca.SetEventOnCompletion(self.n.get(), HANDLE::default())
            }
        }
    }
    unsafe fn tudo_visivel(l: &ID3D12GraphicsCommandList7) {
        let b = [D3D12_GLOBAL_BARRIER { SyncBefore: D3D12_BARRIER_SYNC_ALL, SyncAfter: D3D12_BARRIER_SYNC_ALL, AccessBefore: D3D12_BARRIER_ACCESS_COMMON, AccessAfter: D3D12_BARRIER_ACCESS_COMMON }];
        unsafe { l.Barrier(&[D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: b.as_ptr() } }]) };
    }
    unsafe fn dados(r: &ID3D12Resource) -> *mut u8 {
        let mut p = std::ptr::null_mut();
        unsafe { r.Map(0, None, Some(&mut p)).unwrap() };
        assert!(!p.is_null());
        p.cast()
    }
    fn sub(r: &ID3D12Resource, i: u32) -> D3D12_TEXTURE_COPY_LOCATION {
        D3D12_TEXTURE_COPY_LOCATION { pResource: ManuallyDrop::new(Some(r.clone())), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i } }
    }
    fn no_buffer(r: &ID3D12Resource, em: u64, l: u32, z: u32) -> D3D12_TEXTURE_COPY_LOCATION {
        let f = D3D12_SUBRESOURCE_FOOTPRINT { Format: RGBA, Width: l, Height: l, Depth: z, RowPitch: (l * 4).next_multiple_of(256) };
        D3D12_TEXTURE_COPY_LOCATION { pResource: ManuallyDrop::new(Some(r.clone())), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: em, Footprint: f } } }
    }
    unsafe fn copia(l: &ID3D12GraphicsCommandList7, para: D3D12_TEXTURE_COPY_LOCATION, de: D3D12_TEXTURE_COPY_LOCATION) {
        unsafe { l.CopyTextureRegion(&para, 0, 0, 0, &de, None) };
        [para, de].into_iter().for_each(|mut x| unsafe { ManuallyDrop::drop(&mut x.pResource) });
    }
    fn curta(s: &[u8]) -> D3D12_SHADER_BYTECODE {
        D3D12_SHADER_BYTECODE { pShaderBytecode: s.as_ptr().cast(), BytecodeLength: s.len() }
    }

    pub unsafe fn tudo() -> Result<()> {
        unsafe {
            let d0 = cria_dispositivo()?;
            assert!(cria_dispositivo()?.as_raw() == d0.as_raw());
            macro_rules! versoes { ($($t:ty),*) => { $(d0.cast::<$t>()?;)* } }
            versoes!(ID3D12Device1, ID3D12Device2, ID3D12Device3, ID3D12Device4, ID3D12Device5, ID3D12Device6, ID3D12Device7, ID3D12Device8, ID3D12Device9, ID3D12Device10, ID3D12Device11);
            assert!(d0.cast::<ID3D12InfoQueue>().is_err());
            let d: ID3D12Device12 = d0.cast()?;
            let fila: ID3D12CommandQueue = d.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())?;
            let t = T { cerca: d.CreateFence(0, D3D12_FENCE_FLAG_NONE)?, fila, n: 0.into(), d: d.clone() };
            capacidades(&d)?;
            cercas(&d)?;
            presos(&t)?;
            tamanhos(&d);
            memoria(&t)?;
            reservados(&t)?;
            let topo = raios(&t)?;
            shaders(&t, &topo)?;
            desenho(&t)?;
            recusas(&t)?;
            juntos(&t)?;
            drop(topo);
            d.GetDeviceRemovedReason()?;
            println!("criador: tudo certo");
            Ok(())
        }
    }

    unsafe fn capacidades(d: &ID3D12Device12) -> Result<()> {
        unsafe {
            macro_rules! ve { ($f:expr, $v:expr) => {{ let mut v = $v; d.CheckFeatureSupport($f, (&raw mut v).cast(), size_of_val(&v) as u32)?; v }} }
            let o = ve!(D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS::default());
            let o1 = ve!(D3D12_FEATURE_D3D12_OPTIONS1, D3D12_FEATURE_DATA_D3D12_OPTIONS1::default());
            let o5 = ve!(D3D12_FEATURE_D3D12_OPTIONS5, D3D12_FEATURE_DATA_D3D12_OPTIONS5::default());
            let o12 = ve!(D3D12_FEATURE_D3D12_OPTIONS12, D3D12_FEATURE_DATA_D3D12_OPTIONS12::default());
            let o16 = ve!(D3D12_FEATURE_D3D12_OPTIONS16, D3D12_FEATURE_DATA_D3D12_OPTIONS16::default());
            let sm = ve!(D3D12_FEATURE_SHADER_MODEL, D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL_6_6 });
            assert!(sm.HighestShaderModel == D3D_SHADER_MODEL_6_6 && o12.EnhancedBarriersSupported.as_bool());
            for (f, quer) in [(RGBA, D3D12_FORMAT_SUPPORT1_RENDER_TARGET | D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW | D3D12_FORMAT_SUPPORT1_BUFFER), (DXGI_FORMAT_D32_FLOAT, D3D12_FORMAT_SUPPORT1_DEPTH_STENCIL), (DXGI_FORMAT_BC7_UNORM, D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE)] {
                let s = ve!(D3D12_FEATURE_FORMAT_SUPPORT, D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: f, ..Default::default() });
                assert!(s.Support1.0 & quer.0 == quer.0, "{f:?} {:x}", s.Support1.0);
            }
            assert_eq!(ve!(D3D12_FEATURE_FORMAT_INFO, D3D12_FEATURE_DATA_FORMAT_INFO { Format: DXGI_FORMAT_D32_FLOAT_S8X24_UINT, PlaneCount: 0 }).PlaneCount, 2);
            let mut curto = 0u8;
            assert!(d.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, (&raw mut curto).cast(), 1).is_err());
            println!("capacidades: heap {:?} ladrilhos {:?} ondas {}..{} raios {:?} sobe direto {}", o.ResourceHeapTier, o.TiledResourcesTier, o1.WaveLaneCountMin, o1.WaveLaneCountMax, o5.RaytracingTier, o16.GPUUploadHeapSupported.as_bool());
            println!("luid {:?}, passos {} {} {}", d.GetAdapterLuid(), d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV), d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER), d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV));
            Ok(())
        }
    }

    unsafe fn cercas(d: &ID3D12Device12) -> Result<()> {
        unsafe {
            let (a, b): (ID3D12Fence1, ID3D12Fence) = (d.CreateFence(3, D3D12_FENCE_FLAG_NONE)?, d.CreateFence(0, D3D12_FENCE_FLAG_NONE)?);
            assert_eq!(a.GetCompletedValue(), 3);
            let e = [0; 3].map(|_| CreateEventW(None, false, false, None).unwrap());
            a.SetEventOnCompletion(2, e[0])?;
            assert_eq!(WaitForSingleObject(e[0], 0), WAIT_OBJECT_0);
            a.SetEventOnCompletion(5, e[0])?;
            let duas = [Some(a.cast::<ID3D12Fence>()?), Some(b.clone())];
            d.SetEventOnMultipleFenceCompletion(duas.as_ptr(), [5, 1].as_ptr(), 2, D3D12_MULTIPLE_FENCE_WAIT_FLAG_ALL, e[1])?;
            d.SetEventOnMultipleFenceCompletion(duas.as_ptr(), [9, 1].as_ptr(), 2, D3D12_MULTIPLE_FENCE_WAIT_FLAG_ANY, e[2])?;
            assert_eq!(WaitForSingleObject(e[0], 30), WAIT_TIMEOUT);
            a.Signal(5)?;
            a.Signal(4)?; // para trás: nada acontece
            assert_eq!(WaitForSingleObject(e[0], 2000), WAIT_OBJECT_0);
            assert_eq!(WaitForSingleObject(e[1], 30), WAIT_TIMEOUT);
            b.Signal(1)?;
            assert_eq!(WaitForSingleObject(e[1], 2000), WAIT_OBJECT_0);
            assert_eq!(WaitForSingleObject(e[2], 2000), WAIT_OBJECT_0);
            assert_eq!(a.GetCompletedValue(), 5);
            d.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_NONE, &[Some(a.cast()?)], &b, 7)?;
            assert_eq!(b.GetCompletedValue(), 7);
            println!("cercas: eventos, todas, qualquer uma e residência");
            Ok(())
        }
    }

    unsafe fn presos(t: &T) -> Result<()> {
        const G: GUID = GUID::from_u128(0x1234);
        unsafe {
            let r = t.cria(D3D12_HEAP_TYPE_UPLOAD, &dbuf(256, NENHUMA))?;
            r.SetPrivateData(&G, 4, Some([1u8, 2, 3, 4].as_ptr().cast()))?;
            let (mut v, mut n) = ([0u8; 8], 8);
            r.GetPrivateData(&G, &mut n, Some(v.as_mut_ptr().cast()))?;
            assert!(n == 4 && v[..4] == [1, 2, 3, 4]);
            let a: ID3DBlob = Aviso.into();
            r.SetPrivateDataInterface(&G, &a.cast::<IUnknown>()?)?;
            drop(a);
            r.SetName(windows::core::w!("nome"))?;
            assert_eq!(SOLTOS.load(SeqCst), 0);
            let mut dono: Option<ID3D12Device> = None;
            r.GetDevice(&mut dono)?;
            assert!(dono.unwrap().as_raw() == t.d.as_raw());
            drop(r);
            assert_eq!(SOLTOS.load(SeqCst), 1);
            println!("presos: dados, interface solta com o recurso, GetDevice");
            Ok(())
        }
    }

    unsafe fn tamanhos(d: &ID3D12Device12) {
        unsafe {
            let q = [dbuf(100, NENHUMA), dtex(RGBA, 512, 1, 1, NENHUMA)];
            let mut cada = [D3D12_RESOURCE_ALLOCATION_INFO1::default(); 2];
            let i = d.GetResourceAllocationInfo1(0, 2, q.as_ptr(), Some(cada.as_mut_ptr()));
            assert!(cada[0].SizeInBytes == 65536 && cada[1].Offset == 65536 && i.SizeInBytes == 65536 + cada[1].SizeInBytes && cada[1].SizeInBytes >= 1 << 20);
            let pequena = D3D12_RESOURCE_DESC { Alignment: 4096, ..dtex(RGBA, 16, 1, 1, NENHUMA) };
            let p = d.GetResourceAllocationInfo(0, &[pequena]);
            let ruim = D3D12_RESOURCE_DESC { Width: 0, ..q[1] };
            assert_eq!(d.GetResourceAllocationInfo(0, &[ruim]).SizeInBytes, u64::MAX);
            // BC7 de 20 com dois mips: 5 e 3 blocos de lado.
            let c = dtex(DXGI_FORMAT_BC7_UNORM, 20, 1, 2, NENHUMA);
            let (mut l, mut n, mut b, mut total) = ([D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); 2], [0; 2], [0; 2], 0);
            d.GetCopyableFootprints(&c, 0, 2, 64, Some(l.as_mut_ptr()), Some(n.as_mut_ptr()), Some(b.as_mut_ptr()), Some(&mut total));
            assert_eq!((n, b, l[0].Offset, l[1].Offset, l[1].Footprint.Width, l[1].Footprint.RowPitch), ([5, 3], [80, 48], 64, 64 + 1536, 12, 256));
            assert_eq!(total, 1536 + 2 * 256 + 48);
            println!("tamanhos: pequena {} a {}", p.SizeInBytes, p.Alignment);
        }
    }

    unsafe fn memoria(t: &T) -> Result<()> {
        unsafe {
            let volta = t.cria(D3D12_HEAP_TYPE_READBACK, &dbuf(1 << 20, NENHUMA))?;
            let ida = t.cria(D3D12_HEAP_TYPE_UPLOAD, &dbuf(1 << 20, NENHUMA))?;
            let (pi, pv) = (dados(&ida), dados(&volta).cast::<u32>());
            for i in 0..65536usize {
                pi.cast::<u32>().add(i).write(i as u32 * 7 + 1);
            }
            let h: ID3D12Heap = { let mut h = None; t.d.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: 4 << 20, Properties: heap(D3D12_HEAP_TYPE_DEFAULT), ..Default::default() }, &mut h)?; h.unwrap() };
            let poe = |em: u64, q: &D3D12_RESOURCE_DESC| -> Result<ID3D12Resource> { let mut r = None; t.d.CreatePlacedResource(&h, em, q, COMUM, None, &mut r)?; Ok(r.unwrap()) };
            // Dois buffers no mesmo lugar, e uma imagem ao lado no mesmo heap.
            let (a, b) = (poe(65536, &dbuf(65536, UAV))?, poe(65536, &dbuf(131072, UAV))?);
            let img = poe(1 << 20, &dtex(RGBA, 64, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET))?;
            assert_eq!(a.GetGPUVirtualAddress(), b.GetGPUVirtualAddress());
            assert!(buffer_em(a.GetGPUVirtualAddress() + 100).is_some_and(|x| x.1 == 65536 + 100));
            t.roda(|l| {
                l.CopyBufferRegion(&volta, 512 << 10, &b, 65536, 4096); // heap novo: zeros
                l.CopyBufferRegion(&a, 0, &ida, 0, 65536);
                copia(l, sub(&img, 0), no_buffer(&ida, 65536, 64, 1));
                tudo_visivel(l);
                l.CopyBufferRegion(&volta, 0, &b, 0, 65536);
                copia(l, no_buffer(&volta, 65536, 64, 1), sub(&img, 0));
            })?;
            assert!((0..16384 + 4096).all(|i| pv.add(i).read() == i as u32 * 7 + 1), "o que um escreveu o outro lê");
            assert!((0..1024).all(|i| pv.add((512 << 10) / 4 + i).read() == 0), "heap novo zerado");
            drop((a, b, img, h));
            // Um do tipo GPU_UPLOAD: a CPU escreve direto na placa.
            let g = t.cria(D3D12_HEAP_TYPE_GPU_UPLOAD, &dbuf(65536, UAV))?;
            dados(&g).cast::<u32>().write(0xabcd);
            t.roda(|l| l.CopyBufferRegion(&volta, 0, &g, 0, 4))?;
            assert_eq!(pv.read(), 0xabcd);
            // Uma textura comprimida que também se vê como inteiros (os casts).
            let q = D3D12_RESOURCE_DESC1 { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 64, Height: 64, DepthOrArraySize: 1, MipLevels: 3, Format: DXGI_FORMAT_BC1_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, ..Default::default() };
            let mut r: Option<ID3D12Resource2> = None;
            t.d.CreateCommittedResource3(&heap(D3D12_HEAP_TYPE_DEFAULT), D3D12_HEAP_FLAG_NONE, &q, D3D12_BARRIER_LAYOUT_COMMON, None, None, Some(&[DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_R32G32_UINT]), &mut r)?;
            assert_eq!(r.unwrap().GetDesc1().MipLevels, 3);
            println!("memoria: heap comum com sobreposição, zeros, GPU_UPLOAD, casts");
            Ok(())
        }
    }

    unsafe fn liga(t: &T, r: &ID3D12Resource, em: D3D12_TILED_RESOURCE_COORDINATE, n: u32, h: Option<(&ID3D12Heap, u32)>) {
        let regiao = D3D12_TILE_REGION_SIZE { NumTiles: n, ..Default::default() };
        let f = if h.is_some() { D3D12_TILE_RANGE_FLAG_NONE } else { D3D12_TILE_RANGE_FLAG_NULL };
        let de = h.map_or(0, |h| h.1);
        unsafe { t.fila.UpdateTileMappings(r, 1, Some(&em), Some(&regiao), h.map(|h| h.0), 1, Some(&f), Some(&de), Some(&n), D3D12_TILE_MAPPING_FLAG_NONE) };
    }

    unsafe fn reservados(t: &T) -> Result<()> {
        unsafe {
            let (volta, ida) = (t.cria(D3D12_HEAP_TYPE_READBACK, &dbuf(1 << 20, NENHUMA))?, t.cria(D3D12_HEAP_TYPE_UPLOAD, &dbuf(1 << 20, NENHUMA))?);
            let (pi, pv) = (dados(&ida).cast::<u32>(), dados(&volta).cast::<u32>());
            (0..65536).for_each(|i| pi.add(i).write(i as u32 ^ 0x5a5a));
            let mut h: Option<ID3D12Heap> = None;
            t.d.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: 8 << 20, Properties: heap(D3D12_HEAP_TYPE_DEFAULT), ..Default::default() }, &mut h)?;
            let h = h.unwrap();
            let mut b: Option<ID3D12Resource> = None;
            t.d.CreateReservedResource(&dbuf(1 << 30, UAV), COMUM, None, &mut b)?;
            let b = b.unwrap();
            assert!(b.GetHeapProperties(None, None).is_err());
            let mut n = 0;
            t.d.GetResourceTiling(&b, Some(&mut n), None, None, None, 0, std::ptr::null_mut());
            assert_eq!(n, 16384);
            let c = |x, s| D3D12_TILED_RESOURCE_COORDINATE { X: x, Subresource: s, ..Default::default() };
            liga(t, &b, c(9000, 0), 2, Some((&h, 4)));
            liga(t, &b, c(1, 0), 1, Some((&h, 5))); // a mesma memória em dois lugares
            t.roda(|l| {
                l.CopyBufferRegion(&b, 9000 << 16, &ida, 0, 131072);
                tudo_visivel(l);
                l.CopyBufferRegion(&volta, 0, &b, 1 << 16, 65536);
            })?;
            assert!((0..16384).all(|i| pv.add(i).read() == (i as u32 + 16384) ^ 0x5a5a));
            // Textura: os mips soltos e a cauda.
            let q = D3D12_RESOURCE_DESC { Layout: D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE, ..dtex(RGBA, 512, 1, 10, NENHUMA) };
            let mut x: Option<ID3D12Resource> = None;
            t.d.CreateReservedResource(&q, COMUM, None, &mut x)?;
            let x = x.unwrap();
            let (mut cauda, mut forma, mut np, mut p) = (D3D12_PACKED_MIP_INFO::default(), D3D12_TILE_SHAPE::default(), 10, [D3D12_SUBRESOURCE_TILING::default(); 10]);
            t.d.GetResourceTiling(&x, Some(&mut n), Some(&mut cauda), Some(&mut forma), Some(&mut np), 0, p.as_mut_ptr());
            assert_eq!((forma.WidthInTexels, forma.HeightInTexels, p[0].WidthInTiles, p[1].StartTileIndexInOverallResource), (128, 128, 4, 16));
            assert!(cauda.NumPackedMips > 0 && cauda.NumStandardMips + cauda.NumPackedMips == 10 && n == cauda.StartTileIndexInOverallResource + cauda.NumTilesForPackedMips);
            liga(t, &x, c(0, 0), cauda.StartTileIndexInOverallResource, Some((&h, 16)));
            liga(t, &x, c(0, cauda.NumStandardMips.into()), cauda.NumTilesForPackedMips, Some((&h, 80)));
            t.roda(|l| {
                copia(l, sub(&x, 1), no_buffer(&ida, 0, 256, 1));
                copia(l, sub(&x, 9), no_buffer(&ida, 1024, 1, 1));
                tudo_visivel(l);
                copia(l, no_buffer(&volta, 0, 256, 1), sub(&x, 1));
                copia(l, no_buffer(&volta, 512 << 10, 1, 1), sub(&x, 9));
            })?;
            assert!((0..65536).all(|i| pv.add(i).read() == i as u32 ^ 0x5a5a), "mip 1 ladrilhado");
            assert_eq!(pv.add((512 << 10) / 4).read(), 256 ^ 0x5a5a);
            liga(t, &b, c(9000, 0), 2, None);
            liga(t, &b, c(1, 0), 1, None);
            t.espera()?;
            println!("reservados: 1 GB com 128 KB, textura de {n} ladrilhos com {} mips na cauda", cauda.NumPackedMips);
            Ok(())
        }
    }

    pub struct Topo {
        r: ID3D12Resource,
        em: u64,
        _h: ID3D12Heap,
    }
    unsafe fn raios(t: &T) -> Result<Topo> {
        unsafe {
            let d = t.cria(D3D12_HEAP_TYPE_UPLOAD, &dbuf(65536, NENHUMA))?;
            let (p, e) = (dados(&d), d.GetGPUVirtualAddress());
            p.cast::<[[f32; 3]; 3]>().write([[-1., -1., 0.], [3., -1., 0.], [-1., 3., 0.]]);
            let g = D3D12_RAYTRACING_GEOMETRY_DESC { Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES, Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE, Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 { Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC { VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT, VertexCount: 3, VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: e, StrideInBytes: 12 }, ..Default::default() } } };
            let base = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS { Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL, NumDescs: 1, DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY, Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: &g }, ..Default::default() };
            let topo = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS { Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL, Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: e + 512 }, ..base };
            let (mut ib, mut it) = (D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default(), D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default());
            t.d.GetRaytracingAccelerationStructurePrebuildInfo(&base, &mut ib);
            t.d.GetRaytracingAccelerationStructurePrebuildInfo(&topo, &mut it);
            assert!(ib.ResultDataMaxSizeInBytes > 0 && it.ScratchDataSizeInBytes > 0);
            // Endereços reservados para estruturas, com memória só onde elas ficam.
            let mut r: Option<ID3D12Resource> = None;
            t.d.CreateReservedResource(&dbuf(256 << 20, UAV), D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE, None, &mut r)?;
            let r = r.unwrap();
            let mut h: Option<ID3D12Heap> = None;
            t.d.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: 1 << 20, Properties: heap(D3D12_HEAP_TYPE_DEFAULT), Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, ..Default::default() }, &mut h)?;
            let h = h.unwrap();
            let c = |x| D3D12_TILED_RESOURCE_COORDINATE { X: x, ..Default::default() };
            liga(t, &r, c(100), 1, Some((&h, 3)));
            liga(t, &r, c(3000), 1, Some((&h, 7)));
            let (eb, et) = (r.GetGPUVirtualAddress() + (100 << 16), r.GetGPUVirtualAddress() + (3000 << 16) + 256);
            let i = D3D12_RAYTRACING_INSTANCE_DESC { Transform: [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.], _bitfield1: 42 | 0xff << 24, _bitfield2: 0, AccelerationStructure: eb };
            p.add(512).cast::<D3D12_RAYTRACING_INSTANCE_DESC>().write(i);
            let ras = t.cria(D3D12_HEAP_TYPE_DEFAULT, &dbuf(1 << 20, UAV))?;
            let faz = |i, para, em| D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC { DestAccelerationStructureData: para, Inputs: i, SourceAccelerationStructureData: 0, ScratchAccelerationStructureData: ras.GetGPUVirtualAddress() + em };
            t.roda(|l| {
                l.BuildRaytracingAccelerationStructure(&faz(base, eb, 0), None);
                tudo_visivel(l);
                l.BuildRaytracingAccelerationStructure(&faz(topo, et, 512 << 10), None);
            })?;
            assert!(estrutura_em(eb) == estrutura_em(eb) && estrutura_em(eb) != estrutura_em(et));
            assert!(estrutura_em(eb + 4).is_none());
            // As instâncias guardam endereços do buffer: têm de ser os das estruturas.
            for x in [eb, et] {
                let i = ash::vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(estrutura_em(x).unwrap());
                assert_eq!(larp_d3d::comum::placa().base.raios.get_acceleration_structure_device_address(&i), x);
            }
            println!("raios: base {} topo {} bytes em 256 MB reservados", ib.ResultDataMaxSizeInBytes, it.ResultDataMaxSizeInBytes);
            Ok(Topo { r, em: et, _h: h })
        }
    }

    unsafe fn heap_de(d: &ID3D12Device12, t: D3D12_DESCRIPTOR_HEAP_TYPE, n: u32, ve: bool) -> Result<ID3D12DescriptorHeap> {
        unsafe { d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: t, NumDescriptors: n, Flags: if ve { D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE } else { D3D12_DESCRIPTOR_HEAP_FLAG_NONE }, NodeMask: 0 }) }
    }
    unsafe fn assina(d: &ID3D12Device12, p: &[D3D12_ROOT_PARAMETER1], s: &[D3D12_STATIC_SAMPLER_DESC], f: D3D12_ROOT_SIGNATURE_FLAGS) -> Result<ID3D12RootSignature> {
        unsafe {
            let q = D3D12_VERSIONED_ROOT_SIGNATURE_DESC { Version: D3D_ROOT_SIGNATURE_VERSION_1_1, Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 { Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 { NumParameters: p.len() as u32, pParameters: p.as_ptr(), NumStaticSamplers: s.len() as u32, pStaticSamplers: s.as_ptr(), Flags: f } } };
            let mut b = None;
            serializa(&q, &mut b, None)?;
            let b = b.unwrap();
            let v = std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize());
            let mut l: Option<ID3D12RootSignatureDeserializer> = None;
            desserializa(v.as_ptr().cast(), v.len(), &ID3D12RootSignatureDeserializer::IID, (&raw mut l).cast())?;
            assert_eq!((*l.unwrap().GetRootSignatureDesc()).NumParameters, p.len() as u32);
            d.CreateRootSignature(0, v)
        }
    }

    unsafe fn shaders(t: &T, topo: &Topo) -> Result<()> {
        unsafe {
            let d = &t.d;
            let ida = t.cria(D3D12_HEAP_TYPE_UPLOAD, &dbuf(1 << 20, NENHUMA))?;
            let p = dados(&ida);
            (0..64).for_each(|i| p.cast::<u32>().add(i).write(1000 + i as u32));
            p.add(1024).cast::<[u8; 8]>().write([1, 2, 3, 4, 5, 60, 7, 8]);
            p.add(4096).cast::<[u32; 4]>().write([9, 8, 7, 6]);
            // Texturas de uma cor só, uma depois da outra: 64 KB cada.
            (0..12u8).for_each(|k| (0..4096).for_each(|i| p.add((k as usize + 1) * 65536 + i * 4).cast::<[u8; 4]>().write([10 * (k + 1), 10 * (k + 1) + 1, 3, 4])));
            // O volume: a fatia `z` vale 100 + z.
            (0..4usize).for_each(|z| (0..1024).for_each(|i| p.add(9 * 65536 + z * 1024 + i).write(100 + z as u8)));
            let (tex, cubo) = (t.cria(D3D12_HEAP_TYPE_DEFAULT, &dtex(RGBA, 4, 1, 3, NENHUMA))?, t.cria(D3D12_HEAP_TYPE_DEFAULT, &dtex(RGBA, 4, 6, 1, NENHUMA))?);
            let volume = t.cria(D3D12_HEAP_TYPE_DEFAULT, &D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..dtex(RGBA, 4, 4, 1, NENHUMA) })?;
            let rw = t.cria(D3D12_HEAP_TYPE_DEFAULT, &dtex(RGBA, 4, 1, 1, UAV))?;
            let fora = t.cria(D3D12_HEAP_TYPE_DEFAULT, &dbuf(65536, UAV))?;
            let volta = t.cria(D3D12_HEAP_TYPE_READBACK, &dbuf(65536, NENHUMA))?;
            t.roda(|l| {
                (0..2).for_each(|m| copia(l, sub(&tex, m), no_buffer(&ida, u64::from(m + 1) << 16, 4 >> m, 1)));
                (0..6).for_each(|m| copia(l, sub(&cubo, m), no_buffer(&ida, u64::from(m + 3) << 16, 4, 1)));
                copia(l, sub(&volume, 0), no_buffer(&ida, 9 << 16, 4, 4));
            })?;
            // As views nascem num heap da CPU e vão por cópia para o dos shaders.
            const V: D3D12_DESCRIPTOR_HEAP_TYPE = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            const S: D3D12_DESCRIPTOR_HEAP_TYPE = D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER;
            let (hc, hv, hs) = (heap_de(d, V, 64, false)?, heap_de(d, V, 1_000_000, true)?, heap_de(d, S, 2048, true)?);
            assert!(heap_visivel(&hv).base_gpu == hv.GetGPUDescriptorHandleForHeapStart().ptr && hv.GetGPUDescriptorHandleForHeapStart().ptr != 0);
            let em = |h: &ID3D12DescriptorHeap, t, i: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: h.GetCPUDescriptorHandleForHeapStart().ptr + (i * d.GetDescriptorHandleIncrementSize(t)) as usize };
            let mapa = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
            let srv = |i, r: Option<&ID3D12Resource>, f, dim, mapa, a| d.CreateShaderResourceView(r, Some(&D3D12_SHADER_RESOURCE_VIEW_DESC { Format: f, ViewDimension: dim, Shader4ComponentMapping: mapa, Anonymous: a }), em(&hc, V, i));
            type A = D3D12_SHADER_RESOURCE_VIEW_DESC_0;
            let buf = |primeiro, n, passo, cru| A { Buffer: D3D12_BUFFER_SRV { FirstElement: primeiro, NumElements: n, StructureByteStride: passo, Flags: if cru { D3D12_BUFFER_SRV_FLAG_RAW } else { D3D12_BUFFER_SRV_FLAG_NONE } } };
            let nada = DXGI_FORMAT_UNKNOWN;
            let um = A { Texture2D: D3D12_TEX2D_SRV { MipLevels: u32::MAX, ..Default::default() } };
            srv(0, Some(&ida), DXGI_FORMAT_R32_TYPELESS, D3D12_SRV_DIMENSION_BUFFER, mapa, buf(4, 16, 0, true));
            srv(1, Some(&ida), nada, D3D12_SRV_DIMENSION_BUFFER, mapa, buf(4, 8, 12, false));
            srv(2, Some(&ida), RGBA, D3D12_SRV_DIMENSION_BUFFER, mapa, buf(256, 2, 0, false));
            d.CreateConstantBufferView(Some(&D3D12_CONSTANT_BUFFER_VIEW_DESC { BufferLocation: ida.GetGPUVirtualAddress() + 4096, SizeInBytes: 256 }), em(&hc, V, 3));
            srv(4, Some(&tex), RGBA, D3D12_SRV_DIMENSION_TEXTURE2D, mapa, um);
            srv(6, None, RGBA, D3D12_SRV_DIMENSION_TEXTURE2D, mapa, um);
            srv(7, None, DXGI_FORMAT_R32_TYPELESS, D3D12_SRV_DIMENSION_BUFFER, mapa, buf(0, 4, 0, true));
            srv(9, None, nada, D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE, mapa, A { RaytracingAccelerationStructure: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_SRV { Location: topo.em } });
            // X lê o alfa e W é sempre um.
            srv(10, Some(&tex), RGBA, D3D12_SRV_DIMENSION_TEXTURE2D, 3 | 1 << 3 | 2 << 6 | 5 << 9 | 1 << 12, um);
            srv(11, Some(&cubo), RGBA, D3D12_SRV_DIMENSION_TEXTURECUBE, mapa, A { TextureCube: D3D12_TEXCUBE_SRV { MipLevels: 1, ..Default::default() } });
            srv(12, Some(&volume), RGBA, D3D12_SRV_DIMENSION_TEXTURE3D, mapa, A { Texture3D: D3D12_TEX3D_SRV { MipLevels: 1, ..Default::default() } });
            let uav = |i, r: Option<&ID3D12Resource>, f, dim, a| d.CreateUnorderedAccessView(r, None::<&ID3D12Resource>, Some(&D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: f, ViewDimension: dim, Anonymous: a }), em(&hc, V, i));
            type B = D3D12_UNORDERED_ACCESS_VIEW_DESC_0;
            let bufu = |primeiro, n, passo, cru| B { Buffer: D3D12_BUFFER_UAV { FirstElement: primeiro, NumElements: n, StructureByteStride: passo, CounterOffsetInBytes: 0, Flags: if cru { D3D12_BUFFER_UAV_FLAG_RAW } else { D3D12_BUFFER_UAV_FLAG_NONE } } };
            uav(5, Some(&rw), RGBA, D3D12_UAV_DIMENSION_TEXTURE2D, B { Texture2D: D3D12_TEX2D_UAV::default() });
            uav(8, Some(&fora), DXGI_FORMAT_R32_UINT, D3D12_UAV_DIMENSION_BUFFER, bufu(1024, 16, 0, false));
            uav(13, Some(&fora), nada, D3D12_UAV_DIMENSION_BUFFER, bufu(700, 8, 12, false));
            uav(14, Some(&fora), DXGI_FORMAT_R32_TYPELESS, D3D12_UAV_DIMENSION_BUFFER, bufu(0, 64, 0, true));
            uav(15, None, RGBA, D3D12_UAV_DIMENSION_TEXTURE2D, B { Texture2D: D3D12_TEX2D_UAV::default() });
            srv(20, Some(&cubo), RGBA, D3D12_SRV_DIMENSION_TEXTURE2DARRAY, mapa, A { Texture2DArray: D3D12_TEX2D_ARRAY_SRV { MipLevels: 1, FirstArraySlice: 2, ArraySize: 1, ..Default::default() } });
            // 16 posições em duas faixas de destino, uma de origem.
            d.CopyDescriptors(2, [em(&hv, V, 900_000), em(&hv, V, 900_005)].as_ptr(), Some([5, 11].as_ptr()), 1, [em(&hc, V, 0)].as_ptr(), Some([16].as_ptr()), V);
            d.CopyDescriptorsSimple(1, em(&hv, V, 501), em(&hc, V, 4), V);
            let borda = D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_ANISOTROPIC, AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP, AddressV: D3D12_TEXTURE_ADDRESS_MODE_BORDER, AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP, MaxAnisotropy: 8, ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER, MaxLOD: f32::MAX, ..Default::default() };
            d.CreateSampler(&borda, em(&hs, S, 0));
            d.CreateSampler(&D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_MAXIMUM_MIN_MAG_MIP_LINEAR, ..borda }, em(&hs, S, 1));
            d.CreateSampler(&D3D12_SAMPLER_DESC { Filter: D3D12_FILTER_COMPARISON_MIN_MAG_MIP_LINEAR, ComparisonFunc: D3D12_COMPARISON_FUNC_LESS, ..borda }, em(&hs, S, 2));

            let faixa = D3D12_DESCRIPTOR_RANGE1 { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 2, BaseShaderRegister: 0, RegisterSpace: 3, Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE, OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND };
            let params = [
                D3D12_ROOT_PARAMETER1 { ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, Anonymous: D3D12_ROOT_PARAMETER1_0 { Constants: D3D12_ROOT_CONSTANTS { Num32BitValues: 2, ..Default::default() } }, ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
                D3D12_ROOT_PARAMETER1 { ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, Anonymous: D3D12_ROOT_PARAMETER1_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 { NumDescriptorRanges: 1, pDescriptorRanges: &faixa } }, ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL },
            ];
            let fixo = D3D12_STATIC_SAMPLER_DESC { Filter: D3D12_FILTER_MIN_MAG_MIP_POINT, AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP, AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP, AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            let f = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED;
            let a = assina(d, &params, &[fixo], f)?;
            assert!(a == assina(d, &params, &[fixo], f)?, "iguais são a mesma");
            let cs = include_bytes!("criador.cs.dxil");
            let mut q = D3D12_COMPUTE_PIPELINE_STATE_DESC { pRootSignature: ManuallyDrop::new(Some(a.clone())), CS: curta(cs), ..Default::default() };
            let ini = std::time::Instant::now();
            let primeiro: ID3D12PipelineState = d.CreateComputePipelineState(&q)?;
            let novo = ini.elapsed();
            // O guardado refaz o pipeline; estragado ou de outra placa, é recusado.
            let b = primeiro.GetCachedBlob()?;
            let mut v = std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()).to_vec();
            assert!(v.len() > 1000 && primeiro.GetCachedBlob()?.GetBufferSize() == 56);
            q.CachedPSO = D3D12_CACHED_PIPELINE_STATE { pCachedBlob: v.as_ptr().cast(), CachedBlobSizeInBytes: v.len() };
            let ini = std::time::Instant::now();
            let ps: ID3D12PipelineState = d.CreateComputePipelineState(&q)?;
            println!("pipeline: {novo:?} novo, {:?} do guardado de {} bytes", ini.elapsed(), v.len());
            v[100] ^= 1;
            assert_eq!(d.CreateComputePipelineState::<ID3D12PipelineState>(&q).unwrap_err().code(), E_INVALIDARG);
            v[100] ^= 1;
            v[33] ^= 1;
            assert_eq!(d.CreateComputePipelineState::<ID3D12PipelineState>(&q).unwrap_err().code(), D3D12_ERROR_DRIVER_VERSION_MISMATCH);
            ManuallyDrop::drop(&mut q.pRootSignature);

            // O segundo pipeline usa a assinatura que está no próprio shader.
            let emb = include_bytes!("criador.rs.dxil");
            let soma: ID3D12PipelineState = d.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC { CS: curta(emb), ..Default::default() })?;
            let asoma: ID3D12RootSignature = d.CreateRootSignature(0, emb)?;
            let arg = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
            let mut ind: Option<ID3D12CommandSignature> = None;
            d.CreateCommandSignature(&D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &arg, NodeMask: 0 }, None, &mut ind)?;
            p.add(8192).cast::<[u32; 3]>().write([5, 1, 1]);
            let mut hq: Option<ID3D12QueryHeap> = None;
            d.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut hq)?;
            let hq = hq.unwrap();
            t.roda(|l| {
                l.SetDescriptorHeaps(&[Some(hv.clone()), Some(hs.clone())]);
                l.EndQuery(&hq, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                l.SetComputeRootSignature(&a);
                l.SetPipelineState(&ps);
                l.SetComputeRoot32BitConstants(0, 2, [900_000u32, 900_014].as_ptr().cast(), 0);
                l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: hv.GetGPUDescriptorHandleForHeapStart().ptr + 500 * u64::from(d.GetDescriptorHandleIncrementSize(V)) });
                l.Dispatch(1, 1, 1);
                l.SetComputeRootSignature(&asoma);
                l.SetPipelineState(&soma);
                l.SetComputeRootUnorderedAccessView(0, fora.GetGPUVirtualAddress() + 256);
                l.SetComputeRoot32BitConstant(1, 3, 0);
                l.ExecuteIndirect(ind.as_ref().unwrap(), 1, &ida, 8192, None, 0);
                l.EndQuery(&hq, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                tudo_visivel(l);
                l.ResolveQueryData(&hq, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &volta, 32768);
                l.CopyBufferRegion(&volta, 0, &fora, 0, 16384);
                copia(l, no_buffer(&volta, 16384, 4, 1), sub(&rw, 0));
            })?;
            let v = dados(&volta);
            let u = |i: usize| v.cast::<u32>().add(i).read();
            let obtido: Vec<_> = (0..14).map(u).collect();
            // cru, estruturado (elemento 6: 1018 e 1020), texel, constante, mip 0, mip 1, nulos,
            // trocada (4 e 255), cubo -X, volume (fatia 3), tabela, raio que acerta e que erra.
            assert_eq!(obtido, [1005, 1018 * 100 + 1020, 60, 7, 10, 21, 0, 0, 4 | 255 << 8, 40, 103, 10, 42, 0]);
            assert_eq!(u(64), 15, "assinatura do shader, comando indireto e escrita por endereço");
            assert_eq!((u(1024 + 3), [u(701 * 3), u(701 * 3 + 1), u(701 * 3 + 2)]), (777, [11, 22, 33]));
            assert_eq!([u(1024 + 5), u(1024 + 6)], [3, 4], "escrita crua por uma view com formato");
            assert_eq!(v.add(16384 + 256 + 4).cast::<[u8; 4]>().read(), [255, 0, 255, 0]);
            assert_eq!(v.add(16384).cast::<u32>().read(), 0, "imagem de escrita nasce zerada");
            let h = v.add(32768).cast::<[u64; 2]>().read();
            assert!(h[1] >= h[0] && h[0] != 0);
            println!("shaders: todas as views, nulas, cópias de descritores, samplers, tabela, estrutura de raios, indireto, relógio");
            let _ = &topo.r;
            Ok(())
        }
    }

    unsafe fn desenho(t: &T) -> Result<()> {
        unsafe {
            let d = &t.d;
            let a = assina(d, &[], &[], D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT)?;
            let el = |n, i, f, slot, em, por: D3D12_INPUT_CLASSIFICATION| D3D12_INPUT_ELEMENT_DESC { SemanticName: n, SemanticIndex: i, Format: f, InputSlot: slot, AlignedByteOffset: em, InputSlotClass: por, InstanceDataStepRate: por.0 as u32 };
            let (vert, copias) = (D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA);
            // As duas linhas da matriz vêm separadas e na ordem trocada.
            let layout = [
                el(s!("POSICAO"), 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, vert),
                el(s!("GIRO"), 1, DXGI_FORMAT_R32G32_FLOAT, 0, D3D12_APPEND_ALIGNED_ELEMENT, vert),
                el(s!("COR"), 0, RGBA, 0, D3D12_APPEND_ALIGNED_ELEMENT, vert),
                el(s!("COPIA"), 0, DXGI_FORMAT_R32_FLOAT, 1, 0, copias),
                el(s!("GIRO"), 0, DXGI_FORMAT_R32G32_FLOAT, 0, D3D12_APPEND_ALIGNED_ELEMENT, vert),
            ];
            let (vs, ps) = (include_bytes!("criador.vs.dxil"), include_bytes!("criador.ps.dxil"));
            let alvo = D3D12_RENDER_TARGET_BLEND_DESC { RenderTargetWriteMask: 15, SrcBlend: D3D12_BLEND_ONE, DestBlend: D3D12_BLEND_ONE, BlendOp: D3D12_BLEND_OP_ADD, SrcBlendAlpha: D3D12_BLEND_ONE, DestBlendAlpha: D3D12_BLEND_ZERO, BlendOpAlpha: D3D12_BLEND_OP_ADD, BlendEnable: true.into(), ..Default::default() };
            let mut q = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: ManuallyDrop::new(Some(a.clone())), VS: curta(vs), PS: curta(ps), SampleMask: u32::MAX,
                BlendState: D3D12_BLEND_DESC { RenderTarget: [alvo; 8], ..Default::default() },
                RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, DepthClipEnable: true.into(), ..Default::default() },
                DepthStencilState: D3D12_DEPTH_STENCIL_DESC { DepthEnable: true.into(), DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL, DepthFunc: D3D12_COMPARISON_FUNC_LESS_EQUAL, ..Default::default() },
                InputLayout: D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: layout.as_ptr(), NumElements: layout.len() as u32 },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, NumRenderTargets: 1, DSVFormat: DXGI_FORMAT_D32_FLOAT, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, ..Default::default()
            };
            q.RTVFormats[0] = RGBA;
            let pso: ID3D12PipelineState = d.CreateGraphicsPipelineState(&q)?;
            ManuallyDrop::drop(&mut q.pRootSignature);
            fluxo(t, &q)?;

            let img = t.cria(D3D12_HEAP_TYPE_DEFAULT, &dtex(RGBA, 64, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET))?;
            let fundo = t.cria(D3D12_HEAP_TYPE_DEFAULT, &dtex(DXGI_FORMAT_R32_TYPELESS, 64, 1, 1, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL))?;
            let (hr, hd) = (heap_de(d, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 4, false)?, heap_de(d, D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1, false)?);
            let r0 = hr.GetCPUDescriptorHandleForHeapStart();
            let r1 = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: r0.ptr + d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize };
            d.CreateRenderTargetView(&img, None, r1);
            d.CopyDescriptorsSimple(1, r0, r1, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
            d.CreateRenderTargetView(None::<&ID3D12Resource>, Some(&D3D12_RENDER_TARGET_VIEW_DESC { Format: RGBA, ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D, ..Default::default() }), r1);
            assert!(larp_d3d::comum::alvo(r1).view == Default::default() && larp_d3d::comum::alvo(r0).tamanho.width == 64);
            let d1 = hd.GetCPUDescriptorHandleForHeapStart();
            d.CreateDepthStencilView(&fundo, Some(&D3D12_DEPTH_STENCIL_VIEW_DESC { Format: DXGI_FORMAT_D32_FLOAT, ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2D, ..Default::default() }), d1);
            let ida = t.cria(D3D12_HEAP_TYPE_UPLOAD, &dbuf(4096, NENHUMA))?;
            let volta = t.cria(D3D12_HEAP_TYPE_READBACK, &dbuf(65536, NENHUMA))?;
            // O quarto de cima à esquerda e a cópia ao lado, somando verde ao vermelho.
            // A matriz é a identidade: com as linhas trocadas, o quarto mudaria de lugar.
            #[repr(C)]
            struct Vert([f32; 2], [f32; 2], [u8; 4], [f32; 2]);
            for (i, p) in [[-1., 1.], [0., 1.], [-1., 0.], [0., 0.]].into_iter().enumerate() {
                dados(&ida).cast::<Vert>().add(i).write(Vert(p, [0., 1.], [0, 255, 0, 255], [1., 0.]));
            }
            dados(&ida).add(1024).cast::<[f32; 2]>().write([0., 1.]);
            let e = ida.GetGPUVirtualAddress();
            let n = size_of::<Vert>() as u32;
            let mut hq: Option<ID3D12QueryHeap> = None;
            d.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_OCCLUSION, Count: 1, NodeMask: 0 }, &mut hq)?;
            let hq = hq.unwrap();
            t.roda(|l| {
                l.ClearRenderTargetView(r0, &[1., 0., 0., 1.], None);
                l.ClearDepthStencilView(d1, D3D12_CLEAR_FLAG_DEPTH, 1., 0, None);
                l.OMSetRenderTargets(1, Some(&r0), false, Some(&d1));
                l.RSSetViewports(&[D3D12_VIEWPORT { Width: 64., Height: 64., MaxDepth: 1., ..Default::default() }]);
                l.RSSetScissorRects(&[RECT { right: 64, bottom: 64, ..Default::default() }]);
                l.SetGraphicsRootSignature(&a);
                l.SetPipelineState(&pso);
                l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                l.IASetVertexBuffers(0, Some(&[D3D12_VERTEX_BUFFER_VIEW { BufferLocation: e, SizeInBytes: 4 * n, StrideInBytes: n }, D3D12_VERTEX_BUFFER_VIEW { BufferLocation: e + 1024, SizeInBytes: 8, StrideInBytes: 4 }]));
                l.BeginQuery(&hq, D3D12_QUERY_TYPE_OCCLUSION, 0);
                l.DrawInstanced(4, 2, 0, 0);
                l.EndQuery(&hq, D3D12_QUERY_TYPE_OCCLUSION, 0);
                tudo_visivel(l);
                l.ResolveQueryData(&hq, D3D12_QUERY_TYPE_OCCLUSION, 0, 1, &volta, 32768);
                copia(l, no_buffer(&volta, 0, 64, 1), sub(&img, 0));
            })?;
            let v = dados(&volta);
            let px = |x: usize, y: usize| v.add(y * 256 + x * 4).cast::<[u8; 4]>().read();
            for y in 0..64 { for x in 0..64 {
                assert_eq!(px(x, y), if y < 32 { [255, 255, 0, 255] } else { [255, 0, 0, 255] }, "pixel {x} {y}");
            }}
            assert_eq!(v.add(32768).cast::<u64>().read(), 2048);
            println!("desenho: cinco atributos com matriz, passo dinâmico, instâncias, mistura, profundidade, alvos, oclusão");
            Ok(())
        }
    }

    /// Uma parte de um fluxo: o tipo e o dado, em múltiplos de 8.
    #[repr(C, align(8))]
    struct Parte<X>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, X);

    /// Um fluxo com malha, com as partes que o larp-gpu usa, e o guardado dele.
    unsafe fn fluxo(t: &T, q: &D3D12_GRAPHICS_PIPELINE_STATE_DESC) -> Result<()> {
        use D3D12_PIPELINE_STATE_SUBOBJECT_TYPE as P;
        unsafe {
            let faixa = D3D12_DESCRIPTOR_RANGE1 { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 2, BaseShaderRegister: 3, RegisterSpace: 2, ..Default::default() };
            let ps = D3D12_SHADER_VISIBILITY_PIXEL;
            let params = [
                D3D12_ROOT_PARAMETER1 { ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, Anonymous: D3D12_ROOT_PARAMETER1_0 { Constants: D3D12_ROOT_CONSTANTS { Num32BitValues: 5, ..Default::default() } }, ShaderVisibility: ps },
                D3D12_ROOT_PARAMETER1 { ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, Anonymous: D3D12_ROOT_PARAMETER1_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 { NumDescriptorRanges: 1, pDescriptorRanges: &faixa } }, ShaderVisibility: ps },
            ];
            let fixo = D3D12_STATIC_SAMPLER_DESC { AddressU: D3D12_TEXTURE_ADDRESS_MODE_WRAP, AddressV: D3D12_TEXTURE_ADDRESS_MODE_WRAP, AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP, ShaderVisibility: ps, ..Default::default() };
            let a = assina(&t.d, &params, &[fixo], D3D12_ROOT_SIGNATURE_FLAG_NONE)?;
            let (ms, px) = (include_bytes!("../../larp-vk/examples/cena.ms.dxil"), include_bytes!("../../larp-vk/examples/cena.ps.dxil"));
            let s = q.DepthStencilState;
            let fundo = D3D12_DEPTH_STENCIL_DESC1 { DepthEnable: true.into(), DepthWriteMask: s.DepthWriteMask, DepthFunc: s.DepthFunc, DepthBoundsTestEnable: true.into(), ..Default::default() };
            let mut formatos = D3D12_RT_FORMAT_ARRAY { NumRenderTargets: 1, ..Default::default() };
            formatos.RTFormats[0] = RGBA;
            #[repr(C)]
            struct F(Parte<*mut c_void>, Parte<D3D12_SHADER_BYTECODE>, Parte<D3D12_SHADER_BYTECODE>, Parte<D3D12_BLEND_DESC>, Parte<u32>, Parte<D3D12_RASTERIZER_DESC>, Parte<D3D12_DEPTH_STENCIL_DESC1>, Parte<D3D12_RT_FORMAT_ARRAY>, Parte<DXGI_FORMAT>, Parte<DXGI_SAMPLE_DESC>, Parte<D3D12_CACHED_PIPELINE_STATE>);
            let mut f = F(Parte(P(0), a.as_raw()), Parte(P(25), curta(ms)), Parte(P(2), curta(px)), Parte(P(8), q.BlendState), Parte(P(9), u32::MAX), Parte(P(10), q.RasterizerState), Parte(P(21), fundo), Parte(P(15), formatos), Parte(P(16), DXGI_FORMAT_D32_FLOAT), Parte(P(17), q.SampleDesc), Parte(P(19), Default::default()));
            let faz = |f: &mut F| t.d.CreatePipelineState::<ID3D12PipelineState>(&D3D12_PIPELINE_STATE_STREAM_DESC { SizeInBytes: size_of::<F>(), pPipelineStateSubobjectStream: (&raw mut *f).cast() });
            let p = faz(&mut f)?;
            assert!(pipeline(&p).malha && !pipeline(&p).compute);
            let b = p.GetCachedBlob()?;
            f.10.1 = D3D12_CACHED_PIPELINE_STATE { pCachedBlob: b.GetBufferPointer(), CachedBlobSizeInBytes: b.GetBufferSize() };
            faz(&mut f)?;
            // O mesmo guardado não serve a outro estado.
            f.4.1 = 1;
            assert!(faz(&mut f).is_err());
            println!("fluxo: malha, limites de profundidade e guardado");
            Ok(())
        }
    }

    /// Oito threads criam, procuram e soltam ao mesmo tempo.
    unsafe fn juntos(t: &T) -> Result<()> {
        struct Leva(ID3D12Device12);
        // SAFETY: o dispositivo se usa de qualquer thread.
        unsafe impl Send for Leva {}
        unsafe {
            let antes = larp_d3d::comum::placa().memoria.uso();
            let threads: Vec<_> = (0..8u64).map(|k| {
                let l = Leva(t.d.clone());
                std::thread::spawn(move || {
                    let l = l;
                    let d = &l.0;
                    let h = heap_de(d, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 64, false).unwrap();
                    let passo = d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
                    let em = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: h.GetCPUDescriptorHandleForHeapStart().ptr + i * passo };
                    let mut vivos = std::collections::VecDeque::new();
                    for i in 0..400u64 {
                        let q = if i % 3 == 0 { dtex(RGBA, 64, 1, 1, NENHUMA) } else { dbuf(70_000 * (1 + (i + k) % 5), UAV) };
                        let mut r: Option<ID3D12Resource> = None;
                        d.CreateCommittedResource(&heap(D3D12_HEAP_TYPE_DEFAULT), D3D12_HEAP_FLAG_NONE, &q, COMUM, None, &mut r).unwrap();
                        let r = r.unwrap();
                        d.CreateShaderResourceView(&r, None, em(i as usize % 64));
                        vivos.push_back((r, q.Width));
                        for (r, n) in &vivos {
                            let e = r.GetGPUVirtualAddress();
                            if e != 0 {
                                assert!(buffer_em(e).is_some_and(|x| x.1 == 0) && buffer_em(e + n - 4).is_some_and(|x| x.1 == n - 4));
                            }
                        }
                        if vivos.len() > 16 {
                            vivos.pop_front();
                        }
                    }
                })
            }).collect();
            threads.into_iter().for_each(|x| x.join().unwrap());
            t.roda(|_| ())?;
            let depois = larp_d3d::comum::placa().memoria.uso();
            println!("juntos: 3200 recursos em 8 threads; usado {} -> {} KB", antes.usado >> 10, depois.usado >> 10);
            assert!(depois.usado <= antes.usado + (1 << 20));
            Ok(())
        }
    }

    unsafe fn recusas(t: &T) -> Result<()> {
        unsafe {
            let d = &t.d;
            assert!(heap_de(d, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 1 << 21, true).is_err());
            assert!(d.CreateRootSignature::<ID3D12RootSignature>(0, b"nada").is_err());
            assert!(d.CreateStateObject::<ID3D12StateObject>(&Default::default()).is_err());
            // Mais memória do que existe: erro, não pânico.
            assert_eq!(t.cria(D3D12_HEAP_TYPE_DEFAULT, &dbuf(1 << 40, NENHUMA)).unwrap_err().code(), E_OUTOFMEMORY);
            println!("recusas: heap grande, assinatura ruim, pipelines de raios, memória demais");
            Ok(())
        }
    }
}
