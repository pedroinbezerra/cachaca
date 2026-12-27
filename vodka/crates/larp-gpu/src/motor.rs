//! Quem atende as chamadas de D3D12 da camada: o do sistema (no Linux, o
//! vkd3d-proton) ou o nosso, direto em Vulkan (`larp-d3d`), com
//! `VODKA_MOTOR=vulkan`. O resto da camada não sabe a diferença.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_VERSIONED_ROOT_SIGNATURE_DESC, D3D12CreateDevice, D3D12SerializeVersionedRootSignature, ID3D12Device,
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::IDXGIAdapter1;
use windows::core::{GUID, HRESULT, Interface, Result};

pub(crate) fn vulkan() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VODKA_MOTOR").is_ok_and(|v| v.trim().eq_ignore_ascii_case("vulkan"));
        tracing::info!(motor = if on { "Vulkan (larp-d3d)" } else { "D3D12 do sistema" }, "motor");
        on
    })
}

pub(crate) fn device(adapter: &IDXGIAdapter1) -> Result<ID3D12Device> {
    if vulkan() {
        return larp_d3d::criador::cria_dispositivo();
    }
    let mut device = None;
    // SAFETY: a live adapter; the device is written to a local.
    unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device) }?;
    device.ok_or_else(windows::core::Error::empty)
}

/// # Safety
/// As `D3D12SerializeVersionedRootSignature`.
pub(crate) unsafe fn serialize(
    desc: *const D3D12_VERSIONED_ROOT_SIGNATURE_DESC,
    blob: *mut Option<ID3DBlob>,
    error: Option<*mut Option<ID3DBlob>>,
) -> Result<()> {
    // SAFETY: the caller's.
    unsafe {
        if vulkan() {
            larp_d3d::criador::serializa(desc, blob, error)
        } else {
            D3D12SerializeVersionedRootSignature(desc, blob, error)
        }
    }
}

/// # Safety
/// As `D3D12CreateRootSignatureDeserializer`.
pub(crate) unsafe fn deserialize(blob: *const u8, size: usize, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: the caller's.
    unsafe { larp_d3d::criador::desserializa(blob.cast(), size, iid, out) }.into()
}

/// Records `regions` into `list`, a command a pair of buffers: ours alone
/// ([`vulkan`]).
///
/// # Safety
/// The list is open and the buffers live until it has run. No region writes
/// bytes another reads or writes.
pub(crate) unsafe fn copy_regions(list: &ID3D12GraphicsCommandList, regions: &mut [crate::vk::Region]) {
    regions.sort_by_key(|&(to, from, _)| (to, from));
    // The thread's, kept from one call to the next.
    thread_local! {
        static PLACES: std::cell::Cell<Vec<ash::vk::BufferCopy>> = const { std::cell::Cell::new(Vec::new()) };
    }
    let mut places = PLACES.take();
    for run in regions.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        places.clear();
        // (Vulkan takes no region of nothing.)
        places.extend(run.iter().map(|r| r.2).filter(|r| r.size != 0));
        let (to, from) = (run[0].0 as *mut c_void, run[0].1 as *mut c_void);
        // SAFETY: the caller's: both are live resources.
        let (to, from) = unsafe { (ID3D12Resource::from_raw_borrowed(&to), ID3D12Resource::from_raw_borrowed(&from)) };
        if let (Some(to), Some(from)) = (to, from) {
            larp_d3d::lista::copia_regioes(list, to, from, &places).expect("a list of our own");
        }
    }
    places.clear();
    PLACES.set(places);
}

/// Copies `places` of `buffer` into those subresources of `texture` in one
/// command. `false`, with nothing recorded, for what goes one by one.
///
/// # Safety
/// The list is open, and the resources live until it has run.
pub(crate) unsafe fn copy_places(
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
    buffer: &ID3D12Resource,
    places: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)],
) -> bool {
    larp_d3d::lista::sobe_textura(list, texture, buffer, places).unwrap_or(false)
}

/// As listas que esta thread entrega agora saem com o sinal que ela manda logo depois.
pub(crate) fn sinal_vem() {
    static LIGA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *LIGA.get_or_init(|| std::env::var("VODKA_JUNTA_SINAL").map_or(true, |v| v.trim() != "0")) {
        larp_d3d::lista::sinal_vem();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::*;

    /// Os shaders da camada saem do compilador antigo (5.1); o nosso motor os aceita.
    #[test]
    #[ignore = "needs a card and VODKA_MOTOR=vulkan"]
    fn old_compiler_shaders_run_on_our_engine() {
        const SOURCE: &str = "#define RS \"RootConstants(num32BitConstants=1,b0), SRV(t0), UAV(u0)\"\n\
            cbuffer C : register(b0) { uint k; }; ByteAddressBuffer a : register(t0); RWByteAddressBuffer b : register(u0);\n\
            [RootSignature(RS)] [numthreads(64,1,1)] void main(uint3 i : SV_DispatchThreadID) { uint was; b.Store(i.x * 4, a.Load(i.x * 4) * k); b.InterlockedAdd(1024, 1, was); }";
        // SAFETY: every object lives until the fence passes.
        unsafe {
            let device = larp_d3d::criador::cria_dispositivo().expect("device");
            let code = crate::host::compile(SOURCE, windows::core::s!("main"), windows::core::s!("cs_5_1")).expect("compiled");
            let bytes = &code[..];
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes).expect("root");
            let pso: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() },
                    ..Default::default()
                })
                .expect("pipeline");
            let buffer = |heap, flags| {
                use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
                let mut r: Option<ID3D12Resource> = None;
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: 4096, Height: 1, DepthOrArraySize: 1, MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, Flags: flags, ..Default::default()
                };
                let props = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
                device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut r).expect("buffer");
                r.expect("buffer")
            };
            let up = buffer(D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_FLAG_NONE);
            let card = buffer(D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
            let back = buffer(D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_FLAG_NONE);
            let mut p = std::ptr::null_mut();
            up.Map(0, None, Some(&mut p)).expect("map");
            for i in 0..64u32 {
                p.cast::<u32>().add(i as usize).write(i + 1);
            }
            let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() }).expect("queue");
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).expect("allocator");
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, kind, &allocator, None).expect("list");
            list.SetComputeRootSignature(&root);
            list.SetPipelineState(&pso);
            list.SetComputeRoot32BitConstant(0, 3, 0);
            list.SetComputeRootShaderResourceView(1, up.GetGPUVirtualAddress());
            list.SetComputeRootUnorderedAccessView(2, card.GetGPUVirtualAddress());
            list.Dispatch(1, 1, 1);
            let barrier = D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                        pResource: std::mem::transmute_copy(&card), Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                        StateBefore: D3D12_RESOURCE_STATE_UNORDERED_ACCESS, StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                    }),
                },
                ..Default::default()
            };
            list.ResourceBarrier(&[barrier]);
            list.CopyResource(&back, &card);
            list.Close().expect("close");
            queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&list).expect("list"))]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("fence");
            queue.Signal(&fence, 1).expect("signal");
            fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).expect("wait");
            back.Map(0, None, Some(&mut p)).expect("map");
            let got = std::slice::from_raw_parts(p.cast::<u32>(), 257);
            assert!((0..64).all(|i| got[i] == (i as u32 + 1) * 3), "{:?}", &got[..8]);
            assert_eq!(got[256], 64);
        }
    }
}
