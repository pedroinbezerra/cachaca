//! A interface do dispositivo: cada método entrega o trabalho ao seu módulo.
use super::{assinatura, capacidades, cerca, descritores, objeto::*, pipeline, raios, recurso::{self, Onde}, recurso_com};
use crate::{comum::*, lista};
use ash::vk;
use larp_vk::{Base, esparsa::PEDACO, fila::{Cerca, Fila}, memoria::Memoria};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, HANDLE, LUID};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::{Common::DXGI_FORMAT, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_UNSUPPORTED}};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::Threading::SetEvent;
use windows::core::{BOOL, Error, GUID, IUnknown, Interface, PCWSTR, Ref, Result, implement};

type P = *mut *mut c_void;
type G = *const GUID;

#[implement(ID3D12Device12)]
struct Dispositivo {
    /// Nunca sinalizado: serve para perguntar se a placa continua viva.
    vida: vk::Semaphore,
    luid: LUID,
    presos: Presos,
}
static UNICO: OnceLock<Livre<ID3D12Device12>> = OnceLock::new();

pub fn cria() -> Result<ID3D12Device> {
    static UMA: Mutex<()> = Mutex::new(());
    let _t = UMA.lock().unwrap();
    if UNICO.get().is_none() {
        // SAFETY: a base vive até o fim do processo.
        let d = unsafe {
            let base = Base::nova(descritores::TABELAS.0, descritores::TABELAS.1).map_err(|e| Error::new(DXGI_ERROR_UNSUPPORTED, e.to_string()))?;
            if base.passo.iter().any(|&p| p as usize > descritores::MAIOR_PASSO) {
                return Err(DXGI_ERROR_UNSUPPORTED.into());
            }
            let teto = base.mem.memory_heaps[..base.mem.memory_heap_count as usize].iter().filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL)).map(|h| h.size).max().unwrap_or(u64::MAX);
            let memoria = Memoria::nova(base.dev.clone(), base.mem, teto);
            let filas = [0, 1, 2].map(|i| Fila::nova(&base, i));
            let mut id = vk::PhysicalDeviceIDProperties::default();
            base.inst.get_physical_device_properties2(base.fis, &mut vk::PhysicalDeviceProperties2::default().push_next(&mut id));
            let l = id.device_luid;
            let luid = LUID { LowPart: u32::from_le_bytes([l[0], l[1], l[2], l[3]]), HighPart: i32::from_le_bytes([l[4], l[5], l[6], l[7]]) };
            let vida = Cerca::nova(&base, 0).map_err(erro_r)?.0;
            larp_vk::raiz::empurra_constantes(&base, super::regioes::resto_em);
            let _ = PLACA.set(Placa { base, memoria, filas });
            Dispositivo { vida, luid, presos: Presos::default() }
        };
        let _ = UNICO.set(Livre(d.into()));
    }
    super::dispositivo().cast()
}
pub fn unico() -> &'static ID3D12Device12 {
    &UNICO.get().expect("o dispositivo vem antes").0
}

/// # Safety
/// `p`, se não nulo, aponta para `n` itens do jogo.
unsafe fn itens<'a, T>(p: *const T, n: u32) -> &'a [T] {
    // SAFETY: a de quem chama.
    if p.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n as usize) } }
}
/// # Safety
/// `p` é uma descrição do jogo, ou nulo.
unsafe fn desc<'a, T>(p: *const T) -> Result<&'a T> {
    // SAFETY: a de quem chama.
    unsafe { p.as_ref() }.ok_or(Error::from(E_INVALIDARG))
}
/// # Safety
/// `riid` e `para` são do jogo.
unsafe fn novo(r: Result<impl Interface>, riid: G, para: P) -> Result<()> {
    // SAFETY: a de quem chama.
    unsafe {
        para.as_mut().into_iter().for_each(|p| *p = std::ptr::null_mut());
        entrega(&r?, riid, para)
    }
}

/// Memória para estruturas de raios: não pode ter residência parcial.
fn de_raios(d: &D3D12_RESOURCE_DESC, estado: D3D12_RESOURCE_STATES) -> bool {
    estado == D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE || d.Flags.contains(D3D12_RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE)
}
fn aloca(d: impl Iterator<Item = (D3D12_RESOURCE_DESC, &'static [DXGI_FORMAT])>, cada: *mut D3D12_RESOURCE_ALLOCATION_INFO1) -> D3D12_RESOURCE_ALLOCATION_INFO {
    let (mut fim, mut maior, mut ruim) = (0u64, 1, false);
    for (i, (d, casts)) in d.enumerate() {
        let (n, a) = recurso::mede(&d, casts).unwrap_or_else(|| {
            ruim = true;
            (0, PEDACO)
        });
        let em = fim.next_multiple_of(a);
        if !cada.is_null() {
            // SAFETY: o vetor do jogo tem uma posição por descrição.
            unsafe { cada.add(i).write(D3D12_RESOURCE_ALLOCATION_INFO1 { Offset: em, Alignment: a, SizeInBytes: if ruim { u64::MAX } else { n } }) };
        }
        (fim, maior) = (em + n, a.max(maior));
    }
    D3D12_RESOURCE_ALLOCATION_INFO { SizeInBytes: if ruim { u64::MAX } else { fim }, Alignment: maior }
}

impl ID3D12Object_Impl for Dispositivo_Impl {
    fn GetPrivateData(&self, g: G, n: *mut u32, p: *mut c_void) -> Result<()> {
        self.presos.le(g, n, p)
    }
    fn SetPrivateData(&self, g: G, n: u32, p: *const c_void) -> Result<()> {
        self.presos.bytes(g, n, p)
    }
    fn SetPrivateDataInterface(&self, g: G, i: Ref<IUnknown>) -> Result<()> {
        self.presos.interface(g, i)
    }
    fn SetName(&self, _nome: &PCWSTR) -> Result<()> {
        Ok(())
    }
}

// SAFETY de todos os blocos abaixo: os ponteiros são do jogo, válidos durante a
// chamada, como o contrato das interfaces exige.
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device_Impl for Dispositivo_Impl {
    fn GetNodeCount(&self) -> u32 {
        1
    }
    fn CreateCommandQueue(&self, d: *const D3D12_COMMAND_QUEUE_DESC, riid: G, para: P) -> Result<()> {
        unsafe { novo(lista::cria_fila(desc(d)?), riid, para) }
    }
    fn CreateCommandAllocator(&self, t: D3D12_COMMAND_LIST_TYPE, riid: G, para: P) -> Result<()> {
        unsafe { novo(lista::cria_alocador(t), riid, para) }
    }
    fn CreateGraphicsPipelineState(&self, d: *const D3D12_GRAPHICS_PIPELINE_STATE_DESC, riid: G, para: P) -> Result<()> {
        unsafe { novo(pipeline::grafico(desc(d)?), riid, para) }
    }
    fn CreateComputePipelineState(&self, d: *const D3D12_COMPUTE_PIPELINE_STATE_DESC, riid: G, para: P) -> Result<()> {
        unsafe { novo(pipeline::compute(desc(d)?), riid, para) }
    }
    fn CreateCommandList(&self, _no: u32, t: D3D12_COMMAND_LIST_TYPE, a: Ref<ID3D12CommandAllocator>, inicial: Ref<ID3D12PipelineState>, riid: G, para: P) -> Result<()> {
        let l = lista::cria_lista(t, Some(a.ok()?))?;
        unsafe {
            if let Some(p) = inicial.as_ref() {
                l.SetPipelineState(p);
            }
            novo(Ok(l), riid, para)
        }
    }
    fn CheckFeatureSupport(&self, f: D3D12_FEATURE, d: *mut c_void, n: u32) -> Result<()> {
        unsafe { capacidades::responde(f, d, n) }
    }
    fn CreateDescriptorHeap(&self, d: *const D3D12_DESCRIPTOR_HEAP_DESC, riid: G, para: P) -> Result<()> {
        unsafe { novo(descritores::cria_heap(desc(d)?), riid, para) }
    }
    fn GetDescriptorHandleIncrementSize(&self, t: D3D12_DESCRIPTOR_HEAP_TYPE) -> u32 {
        descritores::passo(t) as u32
    }
    fn CreateRootSignature(&self, _no: u32, b: *const c_void, n: usize, riid: G, para: P) -> Result<()> {
        if b.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe { novo(assinatura::cria(std::slice::from_raw_parts(b.cast(), n)), riid, para) }
    }
    fn CreateConstantBufferView(&self, d: *const D3D12_CONSTANT_BUFFER_VIEW_DESC, em: &D3D12_CPU_DESCRIPTOR_HANDLE) {
        descritores::cbv(d, *em);
    }
    fn CreateShaderResourceView(&self, r: Ref<ID3D12Resource>, d: *const D3D12_SHADER_RESOURCE_VIEW_DESC, em: &D3D12_CPU_DESCRIPTOR_HANDLE) {
        descritores::srv(r.as_ref().map(recurso_com), d, *em);
    }
    fn CreateUnorderedAccessView(&self, r: Ref<ID3D12Resource>, _contador: Ref<ID3D12Resource>, d: *const D3D12_UNORDERED_ACCESS_VIEW_DESC, em: &D3D12_CPU_DESCRIPTOR_HANDLE) {
        descritores::uav(r.as_ref().map(recurso_com), d, *em);
    }
    fn CreateRenderTargetView(&self, r: Ref<ID3D12Resource>, d: *const D3D12_RENDER_TARGET_VIEW_DESC, em: &D3D12_CPU_DESCRIPTOR_HANDLE) {
        descritores::rtv(r.as_ref().map(recurso_com), d, *em);
    }
    fn CreateDepthStencilView(&self, r: Ref<ID3D12Resource>, d: *const D3D12_DEPTH_STENCIL_VIEW_DESC, em: &D3D12_CPU_DESCRIPTOR_HANDLE) {
        descritores::dsv(r.as_ref().map(recurso_com), d, *em);
    }
    fn CreateSampler(&self, d: *const D3D12_SAMPLER_DESC, em: &D3D12_CPU_DESCRIPTOR_HANDLE) {
        descritores::sampler(d, *em);
    }
    fn CopyDescriptors(&self, np: u32, para: *const D3D12_CPU_DESCRIPTOR_HANDLE, tp: *const u32, nd: u32, de: *const D3D12_CPU_DESCRIPTOR_HANDLE, td: *const u32, t: D3D12_DESCRIPTOR_HEAP_TYPE) {
        unsafe { descritores::copia_faixas((np, para, tp), (nd, de, td), t) };
    }
    fn CopyDescriptorsSimple(&self, n: u32, para: &D3D12_CPU_DESCRIPTOR_HANDLE, de: &D3D12_CPU_DESCRIPTOR_HANDLE, t: D3D12_DESCRIPTOR_HEAP_TYPE) {
        unsafe { descritores::copia(n, *para, *de, t) };
    }
    fn GetResourceAllocationInfo(&self, _no: u32, n: u32, d: *const D3D12_RESOURCE_DESC) -> D3D12_RESOURCE_ALLOCATION_INFO {
        aloca(unsafe { itens(d, n) }.iter().map(|d| (*d, &[][..])), std::ptr::null_mut())
    }
    fn GetCustomHeapProperties(&self, _no: u32, t: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
        let (pagina, onde) = match t {
            D3D12_HEAP_TYPE_UPLOAD => (D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, D3D12_MEMORY_POOL_L0),
            D3D12_HEAP_TYPE_READBACK => (D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_MEMORY_POOL_L0),
            D3D12_HEAP_TYPE_GPU_UPLOAD => (D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, D3D12_MEMORY_POOL_L1),
            _ => (D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_MEMORY_POOL_L1),
        };
        D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_CUSTOM, CPUPageProperty: pagina, MemoryPoolPreference: onde, CreationNodeMask: 1, VisibleNodeMask: 1 }
    }
    fn CreateCommittedResource(&self, p: *const D3D12_HEAP_PROPERTIES, f: D3D12_HEAP_FLAGS, d: *const D3D12_RESOURCE_DESC, _e: D3D12_RESOURCE_STATES, _limpa: *const D3D12_CLEAR_VALUE, riid: G, para: P) -> Result<()> {
        unsafe { novo(recurso::cria(desc(d)?, Onde::Proprio(desc(p)?, f), &[]), riid, para) }
    }
    fn CreateHeap(&self, d: *const D3D12_HEAP_DESC, riid: G, para: P) -> Result<()> {
        unsafe { novo(recurso::cria_heap(desc(d)?), riid, para) }
    }
    fn CreatePlacedResource(&self, h: Ref<ID3D12Heap>, em: u64, d: *const D3D12_RESOURCE_DESC, _e: D3D12_RESOURCE_STATES, _limpa: *const D3D12_CLEAR_VALUE, riid: G, para: P) -> Result<()> {
        unsafe { novo(recurso::cria(desc(d)?, Onde::Heap(h.ok()?, em), &[]), riid, para) }
    }
    fn CreateReservedResource(&self, d: *const D3D12_RESOURCE_DESC, e: D3D12_RESOURCE_STATES, _limpa: *const D3D12_CLEAR_VALUE, riid: G, para: P) -> Result<()> {
        unsafe {
            let d = desc(d)?;
            novo(recurso::cria(d, Onde::Reservado { raios: de_raios(d, e) }, &[]), riid, para)
        }
    }
    fn CreateSharedHandle(&self, _o: Ref<ID3D12DeviceChild>, _a: *const SECURITY_ATTRIBUTES, _q: u32, _n: &PCWSTR) -> Result<HANDLE> {
        Err(E_NOTIMPL.into())
    }
    fn OpenSharedHandle(&self, _h: HANDLE, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OpenSharedHandleByName(&self, _n: &PCWSTR, _q: u32) -> Result<HANDLE> {
        Err(E_NOTIMPL.into())
    }
    // Quem move memória é o driver, pela prioridade de cada pedaço.
    fn MakeResident(&self, _n: u32, _o: *const Option<ID3D12Pageable>) -> Result<()> {
        Ok(())
    }
    fn Evict(&self, _n: u32, _o: *const Option<ID3D12Pageable>) -> Result<()> {
        Ok(())
    }
    fn CreateFence(&self, v: u64, f: D3D12_FENCE_FLAGS, riid: G, para: P) -> Result<()> {
        unsafe { novo(cerca::cria(v, f), riid, para) }
    }
    fn GetDeviceRemovedReason(&self) -> Result<()> {
        match unsafe { placa().base.dev.get_semaphore_counter_value(self.vida) } {
            Err(vk::Result::ERROR_DEVICE_LOST) => Err(DXGI_ERROR_DEVICE_HUNG.into()),
            _ => Ok(()),
        }
    }
    fn GetCopyableFootprints(&self, d: *const D3D12_RESOURCE_DESC, primeiro: u32, n: u32, base: u64, l: *mut D3D12_PLACED_SUBRESOURCE_FOOTPRINT, linhas: *mut u32, bytes: *mut u64, total: *mut u64) {
        unsafe {
            if let Some(d) = d.as_ref() {
                recurso::pegadas(d, primeiro, n, base, l, linhas, bytes, total);
            }
        }
    }
    fn CreateQueryHeap(&self, d: *const D3D12_QUERY_HEAP_DESC, riid: G, para: P) -> Result<()> {
        unsafe { novo(cerca::consultas(desc(d)?), riid, para) }
    }
    fn SetStablePowerState(&self, _l: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CreateCommandSignature(&self, d: *const D3D12_COMMAND_SIGNATURE_DESC, _a: Ref<ID3D12RootSignature>, riid: G, para: P) -> Result<()> {
        unsafe { novo(cerca::indireto(desc(d)?), riid, para) }
    }
    fn GetResourceTiling(&self, r: Ref<ID3D12Resource>, total: *mut u32, cauda: *mut D3D12_PACKED_MIP_INFO, forma: *mut D3D12_TILE_SHAPE, n: *mut u32, primeira: u32, partes: *mut D3D12_SUBRESOURCE_TILING) {
        unsafe {
            if let Some(r) = r.as_ref() {
                recurso::mostra_ladrilhos(r, total, cauda, forma, n, primeira, partes);
            }
        }
    }
    fn GetAdapterLuid(&self) -> LUID {
        self.luid
    }
}

#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device1_Impl for Dispositivo_Impl {
    fn CreatePipelineLibrary(&self, _b: *const c_void, _n: usize, _riid: G, _para: P) -> Result<()> {
        Err(DXGI_ERROR_UNSUPPORTED.into())
    }
    fn SetEventOnMultipleFenceCompletion(&self, c: *const Option<ID3D12Fence>, v: *const u64, n: u32, f: D3D12_MULTIPLE_FENCE_WAIT_FLAGS, evento: HANDLE) -> Result<()> {
        let todas = f.0 & D3D12_MULTIPLE_FENCE_WAIT_FLAG_ANY.0 == 0;
        let cercas = unsafe { itens(c, n).iter().zip(itens(v, n)) }.map(|(c, v)| Ok((c.as_ref().ok_or(Error::from(E_INVALIDARG))?.cast()?, *v))).collect::<Result<Vec<_>>>()?;
        if cercas.is_empty() {
            return Err(E_INVALIDARG.into());
        }
        if evento.is_invalid() {
            let (s, v): (Vec<_>, Vec<_>) = cercas.iter().map(|(c, v): &(ID3D12Fence1, u64)| (super::cerca(c).cerca.0, *v)).unzip();
            let i = vk::SemaphoreWaitInfo::default().flags(if todas { vk::SemaphoreWaitFlags::empty() } else { vk::SemaphoreWaitFlags::ANY }).semaphores(&s).values(&v);
            return unsafe { placa().base.dev.wait_semaphores(&i, u64::MAX) }.map_err(erro_vk);
        }
        cerca::espera(cerca::Pedido { cercas, todas, evento });
        Ok(())
    }
    fn SetResidencyPriority(&self, _n: u32, _o: *const Option<ID3D12Pageable>, _p: *const D3D12_RESIDENCY_PRIORITY) -> Result<()> {
        Ok(())
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device2_Impl for Dispositivo_Impl {
    fn CreatePipelineState(&self, d: *const D3D12_PIPELINE_STATE_STREAM_DESC, riid: G, para: P) -> Result<()> {
        unsafe { novo(pipeline::fluxo(desc(d)?), riid, para) }
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device3_Impl for Dispositivo_Impl {
    fn OpenExistingHeapFromAddress(&self, _e: *const c_void, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OpenExistingHeapFromFileMapping(&self, _h: HANDLE, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnqueueMakeResident(&self, _f: D3D12_RESIDENCY_FLAGS, _n: u32, _o: *const Option<ID3D12Pageable>, c: Ref<ID3D12Fence>, v: u64) -> Result<()> {
        // Tudo já está na placa quando é criado.
        unsafe { c.ok()?.Signal(v) }
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device4_Impl for Dispositivo_Impl {
    fn CreateCommandList1(&self, _no: u32, t: D3D12_COMMAND_LIST_TYPE, _f: D3D12_COMMAND_LIST_FLAGS, riid: G, para: P) -> Result<()> {
        unsafe { novo(lista::cria_lista(t, None), riid, para) }
    }
    fn CreateProtectedResourceSession(&self, _d: *const D3D12_PROTECTED_RESOURCE_SESSION_DESC, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CreateCommittedResource1(&self, p: *const D3D12_HEAP_PROPERTIES, f: D3D12_HEAP_FLAGS, d: *const D3D12_RESOURCE_DESC, e: D3D12_RESOURCE_STATES, l: *const D3D12_CLEAR_VALUE, _s: Ref<ID3D12ProtectedResourceSession>, riid: G, para: P) -> Result<()> {
        self.CreateCommittedResource(p, f, d, e, l, riid, para)
    }
    fn CreateHeap1(&self, d: *const D3D12_HEAP_DESC, _s: Ref<ID3D12ProtectedResourceSession>, riid: G, para: P) -> Result<()> {
        self.CreateHeap(d, riid, para)
    }
    fn CreateReservedResource1(&self, d: *const D3D12_RESOURCE_DESC, e: D3D12_RESOURCE_STATES, l: *const D3D12_CLEAR_VALUE, _s: Ref<ID3D12ProtectedResourceSession>, riid: G, para: P) -> Result<()> {
        self.CreateReservedResource(d, e, l, riid, para)
    }
    fn GetResourceAllocationInfo1(&self, _no: u32, n: u32, d: *const D3D12_RESOURCE_DESC, cada: *mut D3D12_RESOURCE_ALLOCATION_INFO1) -> D3D12_RESOURCE_ALLOCATION_INFO {
        aloca(unsafe { itens(d, n) }.iter().map(|d| (*d, &[][..])), cada)
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device5_Impl for Dispositivo_Impl {
    fn CreateLifetimeTracker(&self, _d: Ref<ID3D12LifetimeOwner>, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn RemoveDevice(&self) {}
    fn EnumerateMetaCommands(&self, n: *mut u32, _d: *mut D3D12_META_COMMAND_DESC) -> Result<()> {
        unsafe { n.as_mut() }.into_iter().for_each(|n| *n = 0);
        Ok(())
    }
    fn EnumerateMetaCommandParameters(&self, _c: G, _e: D3D12_META_COMMAND_PARAMETER_STAGE, _t: *mut u32, _n: *mut u32, _d: *mut D3D12_META_COMMAND_PARAMETER_DESC) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CreateMetaCommand(&self, _c: G, _no: u32, _d: *const c_void, _n: usize, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CreateStateObject(&self, _d: *const D3D12_STATE_OBJECT_DESC, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetRaytracingAccelerationStructurePrebuildInfo(&self, d: *const D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS, para: *mut D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO) {
        unsafe {
            if let (Some(d), Some(p)) = (d.as_ref(), para.as_mut()) {
                *p = raios::tamanhos(d);
            }
        }
    }
    fn CheckDriverMatchingIdentifier(&self, _t: D3D12_SERIALIZED_DATA_TYPE, _i: *const D3D12_SERIALIZED_DATA_DRIVER_MATCHING_IDENTIFIER) -> D3D12_DRIVER_MATCHING_IDENTIFIER_STATUS {
        D3D12_DRIVER_MATCHING_IDENTIFIER_UNRECOGNIZED
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device6_Impl for Dispositivo_Impl {
    fn SetBackgroundProcessingMode(&self, _m: D3D12_BACKGROUND_PROCESSING_MODE, _a: D3D12_MEASUREMENTS_ACTION, evento: HANDLE, mais: *mut BOOL) -> Result<()> {
        // O driver não trabalha escondido aqui: o que se pediria já acabou.
        unsafe {
            mais.as_mut().into_iter().for_each(|m| *m = false.into());
            if evento.is_invalid() { Ok(()) } else { SetEvent(evento) }
        }
    }
}
impl ID3D12Device7_Impl for Dispositivo_Impl {
    fn AddToStateObject(&self, _d: *const D3D12_STATE_OBJECT_DESC, _o: Ref<ID3D12StateObject>, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CreateProtectedResourceSession1(&self, _d: *const D3D12_PROTECTED_RESOURCE_SESSION_DESC1, _riid: G, _para: P) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device8_Impl for Dispositivo_Impl {
    fn GetResourceAllocationInfo2(&self, _no: u32, n: u32, d: *const D3D12_RESOURCE_DESC1, cada: *mut D3D12_RESOURCE_ALLOCATION_INFO1) -> D3D12_RESOURCE_ALLOCATION_INFO {
        aloca(unsafe { itens(d, n) }.iter().map(|d| (recurso::sem_desc1(d), &[][..])), cada)
    }
    fn CreateCommittedResource2(&self, p: *const D3D12_HEAP_PROPERTIES, f: D3D12_HEAP_FLAGS, d: *const D3D12_RESOURCE_DESC1, _e: D3D12_RESOURCE_STATES, _l: *const D3D12_CLEAR_VALUE, _s: Ref<ID3D12ProtectedResourceSession>, riid: G, para: P) -> Result<()> {
        unsafe { novo(recurso::cria(&recurso::sem_desc1(desc(d)?), Onde::Proprio(desc(p)?, f), &[]), riid, para) }
    }
    fn CreatePlacedResource1(&self, h: Ref<ID3D12Heap>, em: u64, d: *const D3D12_RESOURCE_DESC1, _e: D3D12_RESOURCE_STATES, _l: *const D3D12_CLEAR_VALUE, riid: G, para: P) -> Result<()> {
        unsafe { novo(recurso::cria(&recurso::sem_desc1(desc(d)?), Onde::Heap(h.ok()?, em), &[]), riid, para) }
    }
    fn CreateSamplerFeedbackUnorderedAccessView(&self, _t: Ref<ID3D12Resource>, _f: Ref<ID3D12Resource>, em: &D3D12_CPU_DESCRIPTOR_HANDLE) {
        descritores::uav(None, std::ptr::null(), *em);
    }
    fn GetCopyableFootprints1(&self, d: *const D3D12_RESOURCE_DESC1, primeiro: u32, n: u32, base: u64, l: *mut D3D12_PLACED_SUBRESOURCE_FOOTPRINT, linhas: *mut u32, bytes: *mut u64, total: *mut u64) {
        unsafe {
            if let Some(d) = d.as_ref() {
                recurso::pegadas(&recurso::sem_desc1(d), primeiro, n, base, l, linhas, bytes, total);
            }
        }
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device9_Impl for Dispositivo_Impl {
    fn CreateShaderCacheSession(&self, _d: *const D3D12_SHADER_CACHE_SESSION_DESC, _riid: G, _para: P) -> Result<()> {
        Err(DXGI_ERROR_UNSUPPORTED.into())
    }
    fn ShaderCacheControl(&self, _q: D3D12_SHADER_CACHE_KIND_FLAGS, _c: D3D12_SHADER_CACHE_CONTROL_FLAGS) -> Result<()> {
        Err(DXGI_ERROR_UNSUPPORTED.into())
    }
    fn CreateCommandQueue1(&self, d: *const D3D12_COMMAND_QUEUE_DESC, _quem: G, riid: G, para: P) -> Result<()> {
        self.CreateCommandQueue(d, riid, para)
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device10_Impl for Dispositivo_Impl {
    fn CreateCommittedResource3(&self, p: *const D3D12_HEAP_PROPERTIES, f: D3D12_HEAP_FLAGS, d: *const D3D12_RESOURCE_DESC1, _i: D3D12_BARRIER_LAYOUT, _l: *const D3D12_CLEAR_VALUE, _s: Ref<ID3D12ProtectedResourceSession>, n: u32, casts: *const DXGI_FORMAT, riid: G, para: P) -> Result<()> {
        unsafe { novo(recurso::cria(&recurso::sem_desc1(desc(d)?), Onde::Proprio(desc(p)?, f), itens(casts, n)), riid, para) }
    }
    fn CreatePlacedResource2(&self, h: Ref<ID3D12Heap>, em: u64, d: *const D3D12_RESOURCE_DESC1, _i: D3D12_BARRIER_LAYOUT, _l: *const D3D12_CLEAR_VALUE, n: u32, casts: *const DXGI_FORMAT, riid: G, para: P) -> Result<()> {
        unsafe { novo(recurso::cria(&recurso::sem_desc1(desc(d)?), Onde::Heap(h.ok()?, em), itens(casts, n)), riid, para) }
    }
    fn CreateReservedResource2(&self, d: *const D3D12_RESOURCE_DESC, _i: D3D12_BARRIER_LAYOUT, _l: *const D3D12_CLEAR_VALUE, _s: Ref<ID3D12ProtectedResourceSession>, n: u32, casts: *const DXGI_FORMAT, riid: G, para: P) -> Result<()> {
        unsafe {
            let d = desc(d)?;
            novo(recurso::cria(d, Onde::Reservado { raios: de_raios(d, D3D12_RESOURCE_STATE_COMMON) }, itens(casts, n)), riid, para)
        }
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device11_Impl for Dispositivo_Impl {
    fn CreateSampler2(&self, d: *const D3D12_SAMPLER_DESC2, em: &D3D12_CPU_DESCRIPTOR_HANDLE) {
        // Os primeiros campos são os mesmos.
        descritores::sampler(d.cast(), *em);
    }
}
#[allow(clippy::undocumented_unsafe_blocks)]
impl ID3D12Device12_Impl for Dispositivo_Impl {
    fn GetResourceAllocationInfo3(&self, _no: u32, n: u32, d: *const D3D12_RESOURCE_DESC1, nc: *const u32, c: *const *const DXGI_FORMAT, cada: *mut D3D12_RESOURCE_ALLOCATION_INFO1) -> D3D12_RESOURCE_ALLOCATION_INFO {
        unsafe { aloca(itens(d, n).iter().enumerate().map(|(i, d)| (recurso::sem_desc1(d), if nc.is_null() || c.is_null() { &[][..] } else { itens(*c.add(i), *nc.add(i)) })), cada) }
    }
}
