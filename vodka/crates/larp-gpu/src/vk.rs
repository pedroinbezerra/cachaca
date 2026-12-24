//! Vulkan beside D3D12, on one device. Under Proton the host's D3D12 is
//! vkd3d-proton, whose interop interface hands out its `VkDevice` and lets
//! Vulkan commands be recorded into an open D3D12 list. Passes move to Vulkan
//! one at a time this way, over the same memory (a D3D12 GPU address is a
//! Vulkan buffer device address), while the rest stays in D3D12.
//!
//! Without the interface (Windows' own D3D12) nothing here is made, and
//! each pass keeps its D3D12 form.

use ash::vk::{self, Handle};
use std::ffi::c_void;
use std::sync::OnceLock;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_RESOURCE_STATE_COPY_DEST,
    ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// `ID3D12DXVKInteropDevice1` of vkd3d-proton (`vkd3d_device_vkd3d_ext.idl`).
const INTEROP_DEVICE1: GUID = GUID::from_u128(0x902d8115_59eb_4406_9518_fe00f991ee65);
const GET_VULKAN_HANDLES: usize = 7;
const GET_VULKAN_IMAGE_LAYOUT: usize = 9;
const GET_VULKAN_RESOURCE_INFO1: usize = 13;
const BEGIN_COMMAND_BUFFER: usize = 16;
const END_COMMAND_BUFFER: usize = 17;

type GetHandles = unsafe extern "system" fn(*mut c_void, *mut u64, *mut u64, *mut u64) -> HRESULT;
/// The resource; then its handle, the offset in it, and its format.
type ResourceInfo = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u64, *mut u64, *mut i32) -> HRESULT;
/// The resource and its D3D12 state; then the layout the state stands for.
type ImageLayout = unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut i32);
type Begin = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut vk::CommandBuffer) -> HRESULT;
type End = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;

/// `VODKA_VULKAN=0` keeps every pass in D3D12.
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VODKA_VULKAN").map_or(true, |v| v.trim() != "0"))
}

/// The D3D12 device's Vulkan side.
struct Link {
    device: ash::Device,
    /// Holds the interop interface, and with it the device.
    interop: IUnknown,
    info: ResourceInfo,
    layout: ImageLayout,
    begin: Begin,
    end: End,
}

// SAFETY: the interop interface is the D3D12 device's, free-threaded as it is.
unsafe impl Send for Link {}
// SAFETY: as above.
unsafe impl Sync for Link {}

impl Link {
    /// `None` (logged) where the device has no interop.
    fn new(device: &ID3D12Device) -> Option<Self> {
        // The loaded library must outlive every function taken from it.
        static ENTRY: OnceLock<Option<ash::Entry>> = OnceLock::new();
        // SAFETY: the slots and signatures are the interface's, which the
        // query confirmed; the handles live as long as `interop`.
        unsafe {
            let mut raw = std::ptr::null_mut();
            if device.cast::<IUnknown>().ok()?.query(&INTEROP_DEVICE1, &mut raw).is_err() || raw.is_null() {
                tracing::info!("Vulkan: no interop on this D3D12, passes stay in D3D12");
                return None;
            }
            let interop = IUnknown::from_raw(raw);
            let slots = *raw.cast::<*const *const c_void>();
            let handles: GetHandles = std::mem::transmute(*slots.add(GET_VULKAN_HANDLES));
            let info: ResourceInfo = std::mem::transmute(*slots.add(GET_VULKAN_RESOURCE_INFO1));
            let layout: ImageLayout = std::mem::transmute(*slots.add(GET_VULKAN_IMAGE_LAYOUT));
            let begin: Begin = std::mem::transmute(*slots.add(BEGIN_COMMAND_BUFFER));
            let end: End = std::mem::transmute(*slots.add(END_COMMAND_BUFFER));
            let (mut instance, mut physical, mut logical) = (0, 0, 0);
            handles(raw, &mut instance, &mut physical, &mut logical).ok().ok()?;
            let entry = ENTRY.get_or_init(|| ash::Entry::load().ok()).as_ref()?;
            let instance = ash::Instance::load(entry.static_fn(), vk::Instance::from_raw(instance));
            let device = ash::Device::load(instance.fp_v1_0(), vk::Device::from_raw(logical));
            Some(Self { device, interop, info, layout, begin, end })
        }
    }

    /// # Safety
    ///
    /// `list` is open, on this device, and gets no D3D12 command until
    /// [`Self::close`].
    unsafe fn open(&self, list: &ID3D12GraphicsCommandList) -> vk::CommandBuffer {
        let mut buffer = vk::CommandBuffer::null();
        // SAFETY: the caller's contract.
        unsafe { (self.begin)(self.interop.as_raw(), list.as_raw(), &mut buffer) }
            .ok()
            .expect("vkd3d-proton opens the list to Vulkan");
        buffer
    }

    fn close(&self, list: &ID3D12GraphicsCommandList) {
        // SAFETY: `open` opened this list; D3D12 sets its state up again.
        let result = unsafe { (self.end)(self.interop.as_raw(), list.as_raw()) };
        if result.is_err() {
            tracing::error!(?result, "Vulkan: the D3D12 list did not take its commands back");
        }
    }
}

/// Buffer copies, many in one command: D3D12 has only one a call, each with
/// its own look for writes before it.
pub(crate) struct Copies(Link);

/// One copy: into, from (the raw resources) and the bytes.
pub(crate) type Region = (usize, usize, vk::BufferCopy);

pub(crate) fn region(to: usize, at: u64, from: usize, offset: u64, len: u64) -> Region {
    (to, from, vk::BufferCopy { src_offset: offset, dst_offset: at, size: len })
}

/// Copies from one buffer into one texture: both raw, and the places.
pub(crate) type Image = (usize, usize, Vec<vk::BufferImageCopy>);

/// A block's texels a side and bytes, for the color formats of one plane.
fn block(format: i32) -> Option<(u32, u32)> {
    Some(match format {
        70..=72 | 79..=81 => (4, 8),
        73..=78 | 82..=84 | 94..=99 => (4, 16),
        1..=4 => (1, 16),
        9..=19 => (1, 8),
        23..=39 | 41..=43 | 67 | 87..=93 => (1, 4),
        48..=54 | 56..=59 | 85 | 86 | 115 => (1, 2),
        60..=65 => (1, 1),
        _ => return None,
    })
}

/// The copy of `from` (a placed footprint) into subresource `sub` of a texture
/// of `desc`. `None` for what D3D12 has to copy.
pub(crate) fn image_region(desc: &D3D12_RESOURCE_DESC, sub: u32, from: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> Option<vk::BufferImageCopy> {
    let (side, bytes) = block(desc.Format.0)?;
    let pitch = from.Footprint.RowPitch;
    let mips = u32::from(desc.MipLevels);
    let volume = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    let (level, layer) = (sub % mips.max(1), sub / mips.max(1));
    let layers = if volume { 1 } else { u32::from(desc.DepthOrArraySize) };
    if mips == 0 || layer >= layers || desc.SampleDesc.Count != 1 || pitch % bytes != 0 || from.Offset % u64::from(bytes.max(4)) != 0 {
        return None;
    }
    let extent = vk::Extent3D {
        width: (u32::try_from(desc.Width).ok()? >> level).max(1),
        height: (desc.Height >> level).max(1),
        depth: if volume { (u32::from(desc.DepthOrArraySize) >> level).max(1) } else { 1 },
    };
    // A footprint of part of the level, or of another texture's.
    let whole = |have: u32, want: u32| have.next_multiple_of(side) == want.next_multiple_of(side);
    if !whole(from.Footprint.Width, extent.width) || !whole(from.Footprint.Height, extent.height) || from.Footprint.Depth != extent.depth {
        return None;
    }
    Some(vk::BufferImageCopy {
        buffer_offset: from.Offset,
        buffer_row_length: pitch / bytes * side,
        buffer_image_height: 0,
        image_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: level,
            base_array_layer: layer,
            layer_count: 1,
        },
        image_offset: vk::Offset3D::default(),
        image_extent: extent,
    })
}

impl Copies {
    /// Records `images`, every texture in the copy-destination state and left
    /// in it. False with nothing recorded where a resource has no handle.
    ///
    /// # Safety
    ///
    /// `list` is open, on this device, and has a D3D12 barrier of each texture
    /// (vkd3d-proton makes a new texture ready ahead of the lists that name
    /// it). The resources live until it has run, and no two regions write the
    /// same subresource.
    pub(crate) unsafe fn record_images(&self, list: &ID3D12GraphicsCommandList, images: &[Image]) -> bool {
        let mut found = Vec::with_capacity(images.len());
        for (texture, buffer, _) in images {
            let (mut image, mut offset, mut format, mut rest) = (0, 0, 0, 0);
            // SAFETY: the caller's contract: live resources, and the slots are
            // the interface's.
            unsafe {
                let raw = *texture as *mut c_void;
                if (self.0.info)(self.0.interop.as_raw(), raw, &mut image, &mut offset, &mut format).is_err() || image == 0 {
                    return false;
                }
                (self.0.layout)(self.0.interop.as_raw(), raw, D3D12_RESOURCE_STATE_COPY_DEST.0, &mut rest);
                let Some((source, at)) = self.buffer(*buffer) else { return false };
                found.push((vk::Image::from_raw(image), vk::ImageLayout::from_raw(rest), source, at));
            }
        }
        let (all, transfer) = (vk::PipelineStageFlags::ALL_COMMANDS, vk::PipelineStageFlags::TRANSFER);
        let (any, write) = (vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE, vk::AccessFlags::TRANSFER_WRITE);
        let memory = |from, to| [vk::MemoryBarrier::default().src_access_mask(from).dst_access_mask(to)];
        // Only a texture that does not rest in GENERAL changes its layout.
        let mut moved: Vec<_> = found.iter().filter(|f| f.1 != vk::ImageLayout::GENERAL).map(|f| (f.0, f.1)).collect();
        moved.sort_unstable();
        moved.dedup();
        let moves = |back: bool| -> Vec<vk::ImageMemoryBarrier<'static>> {
            let copy = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
            moved
                .iter()
                .map(|&(image, rest)| {
                    let (old, new) = if back { (copy, rest) } else { (rest, copy) };
                    vk::ImageMemoryBarrier::default()
                        .image(image)
                        .old_layout(old)
                        .new_layout(new)
                        .src_access_mask(if back { write } else { any })
                        .dst_access_mask(if back { any } else { write })
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: vk::REMAINING_MIP_LEVELS,
                            base_array_layer: 0,
                            layer_count: vk::REMAINING_ARRAY_LAYERS,
                        })
                })
                .collect()
        };
        let device = &self.0.device;
        let none = vk::DependencyFlags::empty();
        let mut regions = Vec::new();
        // SAFETY: the caller's contract, and the layouts are vkd3d-proton's own.
        unsafe {
            let buffer = self.0.open(list);
            device.cmd_pipeline_barrier(buffer, all, transfer, none, &memory(any, write), &[], &moves(false));
            for ((image, rest, source, at), (_, _, places)) in found.into_iter().zip(images) {
                regions.clear();
                regions.extend(places.iter().map(|r| vk::BufferImageCopy { buffer_offset: r.buffer_offset + at, ..*r }));
                let layout = if rest == vk::ImageLayout::GENERAL { rest } else { vk::ImageLayout::TRANSFER_DST_OPTIMAL };
                device.cmd_copy_buffer_to_image(buffer, source, image, layout, &regions);
            }
            device.cmd_pipeline_barrier(buffer, transfer, all, none, &memory(write, any), &[], &moves(true));
        }
        self.0.close(list);
        true
    }

    pub(crate) fn new(device: &ID3D12Device) -> Option<Self> {
        Link::new(device).map(Self)
    }

    /// Records `regions`, behind every copy recorded before and ahead of all
    /// after. False with nothing recorded where a resource has no buffer.
    ///
    /// # Safety
    ///
    /// `list` is open, on this device; the resources are live buffers until it
    /// has run, hold the regions, and no two regions write the same bytes.
    pub(crate) unsafe fn record(&self, list: &ID3D12GraphicsCommandList, regions: &mut [Region]) -> bool {
        regions.sort_unstable_by_key(|r| (r.0, r.1, r.2.dst_offset));
        let mut groups = Vec::new();
        let mut last = None;
        for group in regions.chunk_by_mut(|a, b| (a.0, a.1) == (b.0, b.1)) {
            let (to, from, _) = group[0];
            let into = match last {
                Some((resource, buffer)) if resource == to => buffer,
                _ => {
                    // SAFETY: a live resource.
                    let Some(buffer) = (unsafe { self.buffer(to) }) else { return false };
                    last = Some((to, buffer));
                    buffer
                }
            };
            // SAFETY: as above.
            let Some(source) = (unsafe { self.buffer(from) }) else { return false };
            groups.push((into, source, group));
        }
        let transfer = vk::PipelineStageFlags::TRANSFER;
        let wrote = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
        let mut copies = Vec::new();
        let device = &self.0.device;
        // SAFETY: the caller's contract. vkd3d-proton does not see these
        // copies, so the order it would keep is said here.
        unsafe {
            let buffer = self.0.open(list);
            let order = |before| {
                device.cmd_pipeline_barrier(buffer, transfer, before, vk::DependencyFlags::empty(), &wrote, &[], &[]);
            };
            order(transfer);
            for ((into, into_at), (source, source_at), group) in groups {
                copies.clear();
                copies.extend(group.iter().map(|(_, _, c)| vk::BufferCopy {
                    src_offset: c.src_offset + source_at,
                    dst_offset: c.dst_offset + into_at,
                    size: c.size,
                }));
                device.cmd_copy_buffer(buffer, source, into, &copies);
            }
            order(vk::PipelineStageFlags::ALL_COMMANDS);
        }
        self.0.close(list);
        true
    }

    /// # Safety
    ///
    /// `resource` is a live `ID3D12Resource`.
    unsafe fn buffer(&self, resource: usize) -> Option<(vk::Buffer, u64)> {
        let (mut handle, mut offset, mut format) = (0, 0, 0);
        // SAFETY: the caller's contract; the slot is the interface's.
        unsafe { (self.0.info)(self.0.interop.as_raw(), resource as *mut c_void, &mut handle, &mut offset, &mut format) }
            .ok()
            .ok()?;
        (handle != 0).then(|| (vk::Buffer::from_raw(handle), offset))
    }

    /// The same copies in D3D12, for where [`Self::record`] could not.
    ///
    /// # Safety
    ///
    /// As [`Self::record`].
    pub(crate) unsafe fn record_d3d12(list: &ID3D12GraphicsCommandList, regions: &[Region]) {
        for &(to, from, c) in regions {
            let (to, from) = (to as *mut c_void, from as *mut c_void);
            // SAFETY: the caller's contract: both are live resources.
            unsafe {
                let (Some(to), Some(from)) = (ID3D12Resource::from_raw_borrowed(&to), ID3D12Resource::from_raw_borrowed(&from))
                else {
                    continue;
                };
                list.CopyBufferRegion(to, c.dst_offset, from, c.src_offset, c.size);
            }
        }
    }
}

/// A compute pipeline that takes everything through push constants.
pub(crate) struct Pass {
    link: Link,
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
}

impl Pass {
    /// `None` (logged) where the device has no interop or refuses the shader.
    pub(crate) fn new(device: &ID3D12Device, spirv: &[u8], push: u32) -> Option<Self> {
        let link = Link::new(device)?;
        // SAFETY: a live device.
        match unsafe { pipeline(&link.device, spirv, push) } {
            Ok((pipeline, layout)) => Some(Self { link, pipeline, layout }),
            Err(error) => {
                tracing::warn!(%error, "Vulkan: pipeline refused, the pass stays in D3D12");
                None
            }
        }
    }

    /// Opens `list` for this pass's Vulkan commands until the result drops.
    ///
    /// # Safety
    ///
    /// `list` is open, on this pass's device, and gets no D3D12 command
    /// while the result lives.
    pub(crate) unsafe fn begin<'a>(&'a self, list: &'a ID3D12GraphicsCommandList) -> Commands<'a> {
        // SAFETY: the caller's contract; the pipeline belongs to the device.
        let buffer = unsafe {
            let buffer = self.link.open(list);
            self.link.device.cmd_bind_pipeline(buffer, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            buffer
        };
        Commands { pass: self, list, buffer }
    }
}

/// A D3D12 list open for Vulkan commands.
pub(crate) struct Commands<'a> {
    pass: &'a Pass,
    list: &'a ID3D12GraphicsCommandList,
    buffer: vk::CommandBuffer,
}

impl Commands<'_> {
    /// # Safety
    ///
    /// The addresses in `push` are valid for what the shader does with them
    /// until the list has run.
    pub(crate) unsafe fn dispatch(&self, push: &[u8], x: u32, y: u32, z: u32) {
        let Pass { link: Link { device, .. }, layout, .. } = self.pass;
        // SAFETY: the buffer is open and the pipeline bound (`begin`).
        unsafe {
            device.cmd_push_constants(self.buffer, *layout, vk::ShaderStageFlags::COMPUTE, 0, push);
            device.cmd_dispatch(self.buffer, x, y, z);
        }
    }

    /// Runs one group of `pass` with nothing of the queue beside it: after
    /// all before it, and before all after it.
    ///
    /// # Safety
    ///
    /// As [`Self::dispatch`]; no dispatch of this pass may follow.
    pub(crate) unsafe fn alone(&self, pass: &Pass, push: &[u8]) {
        let all = vk::PipelineStageFlags::ALL_COMMANDS;
        let memory = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
        let Pass { link: Link { device, .. }, layout, pipeline } = pass;
        // SAFETY: the buffer is open, and both passes are one device's.
        unsafe {
            let barrier = || device.cmd_pipeline_barrier(self.buffer, all, all, vk::DependencyFlags::empty(), &memory, &[], &[]);
            barrier();
            device.cmd_bind_pipeline(self.buffer, vk::PipelineBindPoint::COMPUTE, *pipeline);
            device.cmd_push_constants(self.buffer, *layout, vk::ShaderStageFlags::COMPUTE, 0, push);
            device.cmd_dispatch(self.buffer, 1, 1, 1);
            barrier();
        }
    }
}

impl Drop for Commands<'_> {
    fn drop(&mut self) {
        self.pass.link.close(self.list);
    }
}

unsafe fn pipeline(
    device: &ash::Device,
    spirv: &[u8],
    push: u32,
) -> Result<(vk::Pipeline, vk::PipelineLayout), vk::Result> {
    let code: Vec<u32> = spirv.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
    let stage = vk::ShaderStageFlags::COMPUTE;
    let ranges = [vk::PushConstantRange::default().stage_flags(stage).size(push)];
    // SAFETY: a live device, and descriptions that outlive their calls.
    unsafe {
        let layout =
            device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&ranges), None)?;
        let module = match device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None) {
            Ok(module) => module,
            Err(error) => {
                device.destroy_pipeline_layout(layout, None);
                return Err(error);
            }
        };
        let stage = vk::PipelineShaderStageCreateInfo::default().stage(stage).module(module).name(c"main");
        let info = vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout);
        let made = device.create_compute_pipelines(vk::PipelineCache::null(), &[info], None);
        device.destroy_shader_module(module, None);
        match made {
            Ok(pipelines) => Ok((pipelines[0], layout)),
            Err((_, error)) => {
                device.destroy_pipeline_layout(layout, None);
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

    const SIZE: u64 = 4 << 20;
    const TILE: u64 = 64 << 10;

    fn desc(size: u64) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        }
    }

    unsafe fn committed(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, size: u64, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let mut out = None;
        let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
        // SAFETY: a live device and descriptions that outlive the call.
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc(size), state, None, &mut out) }.expect("buffer");
        out.expect("buffer")
    }

    /// Disjoint pieces of [0, SIZE), with sources elsewhere, in no order.
    fn pieces(seed: &mut u32, step: u64) -> Vec<(u64, u64, u64)> {
        let mut next = |n: u64| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            u64::from(*seed) % n
        };
        let mut all = Vec::new();
        let mut at = next(64);
        while at + step < SIZE {
            let len = 1 + next(step);
            all.push((at, next(SIZE - len), len));
            at += len + next(3) * next(32);
        }
        for i in (1..all.len()).rev() {
            all.swap(i, next(i as u64 + 1) as usize);
        }
        all
    }

    /// Every level of textures of each block size, sent up by D3D12 and by Vulkan.
    #[test]
    #[ignore = "needs a card and vkd3d-proton"]
    fn textures_hold_what_was_sent() {
        use windows::Win32::Graphics::Dxgi::Common::*;
        // SAFETY: each object lives until the fence says the card is done.
        unsafe {
            let mut device = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).expect("D3D12 device");
            let device: ID3D12Device = device.expect("D3D12 device");
            let copies = Copies::new(&device).expect("Vulkan copies");
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .expect("queue");
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("fence");
            let event = CreateEventW(None, false, false, None).expect("event");
            let mut mark = 0;
            let mut seed = 0x1234_5678u32;
            for (format, dimension, w, h, depth, mips) in [
                (DXGI_FORMAT_BC7_UNORM, D3D12_RESOURCE_DIMENSION_TEXTURE2D, 1024, 512, 1, 11),
                (DXGI_FORMAT_BC1_UNORM_SRGB, D3D12_RESOURCE_DIMENSION_TEXTURE2D, 260, 132, 3, 9),
                (DXGI_FORMAT_R8G8B8A8_UNORM, D3D12_RESOURCE_DIMENSION_TEXTURE2D, 300, 77, 4, 9),
                (DXGI_FORMAT_R16G16B16A16_UINT, D3D12_RESOURCE_DIMENSION_TEXTURE2D, 65, 33, 1, 7),
                (DXGI_FORMAT_R8_UNORM, D3D12_RESOURCE_DIMENSION_TEXTURE3D, 64, 48, 20, 7),
            ] {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: dimension,
                    Width: w,
                    Height: h,
                    DepthOrArraySize: depth,
                    MipLevels: mips,
                    Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    ..Default::default()
                };
                let volume = dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
                let n = u32::from(mips) * if volume { 1 } else { u32::from(depth) };
                let mut prints = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); n as usize];
                let (mut rows, mut row_bytes, mut size) = (vec![0u32; n as usize], vec![0u64; n as usize], 0u64);
                device.GetCopyableFootprints(
                    &desc, 0, n, 0, Some(prints.as_mut_ptr()), Some(rows.as_mut_ptr()), Some(row_bytes.as_mut_ptr()), Some(&mut size),
                );
                let up = committed(&device, D3D12_HEAP_TYPE_UPLOAD, size, D3D12_RESOURCE_STATE_GENERIC_READ);
                let map = |b: &ID3D12Resource| {
                    let mut at = std::ptr::null_mut();
                    b.Map(0, None, Some(&mut at)).expect("mapped");
                    std::slice::from_raw_parts_mut(at.cast::<u8>(), size as usize)
                };
                let sent = map(&up);
                for byte in sent.iter_mut() {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *byte = (seed >> 24) as u8;
                }
                for vulkan in [false, true] {
                    let back = committed(&device, D3D12_HEAP_TYPE_READBACK, size, D3D12_RESOURCE_STATE_COPY_DEST);
                    let mut texture: Option<ID3D12Resource> = None;
                    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                    device
                        .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut texture)
                        .expect("texture");
                    let texture = texture.expect("texture");
                    let allocator: ID3D12CommandAllocator =
                        device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("allocator");
                    let list: ID3D12GraphicsCommandList =
                        device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).expect("list");
                    let place = |b: &ID3D12Resource, i: usize| D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(b),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: prints[i] },
                    };
                    let level = |i: usize| D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::transmute_copy(&texture),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i as u32 },
                    };
                    if vulkan {
                        let regions = (0..n).map(|i| image_region(&desc, i, &prints[i as usize]).expect("a region")).collect();
                        assert!(copies.record_images(&list, &[(texture.as_raw() as usize, up.as_raw() as usize, regions)]));
                    } else {
                        for i in 0..n as usize {
                            list.CopyTextureRegion(&level(i), 0, 0, 0, &place(&up, i), None);
                        }
                    }
                    list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                        Anonymous: D3D12_RESOURCE_BARRIER_0 {
                            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                                pResource: std::mem::transmute_copy(&texture),
                                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                                StateBefore: D3D12_RESOURCE_STATE_COPY_DEST,
                                StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                            }),
                        },
                    }]);
                    for i in 0..n as usize {
                        list.CopyTextureRegion(&place(&back, i), 0, 0, 0, &level(i), None);
                    }
                    list.Close().expect("closed");
                    queue.ExecuteCommandLists(&[Some(list.cast().expect("list"))]);
                    mark += 1;
                    queue.Signal(&fence, mark).expect("signal");
                    fence.SetEventOnCompletion(mark, event).expect("event");
                    WaitForSingleObject(event, INFINITE);
                    let got = map(&back);
                    for i in 0..n as usize {
                        let p = &prints[i];
                        for z in 0..p.Footprint.Depth as usize {
                            for y in 0..rows[i] as usize {
                                let at = p.Offset as usize + (z * rows[i] as usize + y) * p.Footprint.RowPitch as usize;
                                let line = at..at + row_bytes[i] as usize;
                                assert!(got[line.clone()] == sent[line], "{format:?} vulkan={vulkan} level {i} slice {z} row {y}");
                            }
                        }
                    }
                }
                println!("{format:?}: {n} levels the same");
            }
            CloseHandle(event).expect("event closed");
        }
    }

    /// Every byte of three kinds of buffer, by D3D12 and by Vulkan.
    #[test]
    #[ignore = "needs a card and vkd3d-proton"]
    fn copies_reach_every_kind_of_buffer_in_order() {
        // SAFETY: each object lives until the fence says the card is done.
        unsafe {
            let mut device = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).expect("D3D12 device");
            let device: ID3D12Device = device.expect("D3D12 device");
            let copies = Copies::new(&device).expect("Vulkan copies");
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() })
                .expect("copy queue");
            let direct: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .expect("queue");
            let heap = |size| {
                let mut heap: Option<ID3D12Heap> = None;
                let desc = D3D12_HEAP_DESC {
                    SizeInBytes: size,
                    Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                    Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                    ..Default::default()
                };
                device.CreateHeap(&desc, &mut heap).expect("heap");
                heap.expect("heap")
            };
            let common = D3D12_RESOURCE_STATE_COMMON;
            let (placed_in, tiles_in) = (heap(SIZE + TILE), heap(SIZE));
            let (mut placed, mut reserved): (Option<ID3D12Resource>, Option<ID3D12Resource>) = (None, None);
            device.CreatePlacedResource(&placed_in, TILE, &desc(SIZE), common, None, &mut placed).expect("placed");
            device.CreateReservedResource(&desc(SIZE), common, None, &mut reserved).expect("reserved");
            let reserved = reserved.expect("reserved");
            let (fence, event): (ID3D12Fence, _) =
                (device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("fence"), CreateEventW(None, false, false, None).expect("event"));
            // The tiles backwards, so that an address taken for the heap's shows.
            let count = (SIZE / TILE) as u32;
            let starts: Vec<u32> = (0..count).rev().collect();
            let ones = vec![1u32; count as usize];
            let flags = vec![D3D12_TILE_RANGE_FLAG_NONE; count as usize];
            direct.UpdateTileMappings(
                &reserved, 1, Some(&D3D12_TILED_RESOURCE_COORDINATE::default()),
                Some(&D3D12_TILE_REGION_SIZE { NumTiles: count, ..Default::default() }),
                &tiles_in, count, Some(flags.as_ptr()), Some(starts.as_ptr()), Some(ones.as_ptr()), D3D12_TILE_MAPPING_FLAG_NONE,
            );
            direct.Signal(&fence, 1).expect("signal");
            queue.Wait(&fence, 1).expect("wait");
            let mut mark = 1;
            let source = committed(&device, D3D12_HEAP_TYPE_UPLOAD, SIZE, D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut data = std::ptr::null_mut();
            source.Map(0, None, Some(&mut data)).expect("map");
            let bytes: Vec<u8> = (0..SIZE as u32).map(|i| (i.wrapping_mul(0x9e37_79b1) >> 24) as u8).collect();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast(), bytes.len());
            let back = committed(&device, D3D12_HEAP_TYPE_READBACK, SIZE, D3D12_RESOURCE_STATE_COPY_DEST);
            let plain = committed(&device, D3D12_HEAP_TYPE_DEFAULT, SIZE, common);
            let mut seed = 0x1234_5678;
            for (name, to) in [("committed", &plain), ("placed", &placed.expect("placed")), ("reserved", &reserved)] {
                for vulkan in [false, true] {
                    // The whole, then two rounds over each other's bytes.
                    let rounds = [vec![(0, 0, SIZE)], pieces(&mut seed, 8192), pieces(&mut seed, 1024)];
                    let mut expected = vec![0u8; SIZE as usize];
                    let mut took = Vec::new();
                    let mut run = |lists: &[&dyn Fn(&ID3D12GraphicsCommandList)]| {
                        let allocator: ID3D12CommandAllocator =
                            device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).expect("allocator");
                        for record in lists {
                            let list: ID3D12GraphicsCommandList =
                                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None).expect("list");
                            record(&list);
                            list.Close().expect("closed");
                            queue.ExecuteCommandLists(&[Some(list.cast().expect("list"))]);
                            mark += 1;
                            queue.Signal(&fence, mark).expect("signal");
                            fence.SetEventOnCompletion(mark, event).expect("event");
                            WaitForSingleObject(event, INFINITE);
                        }
                    };
                    for round in &rounds {
                        for &(at, from, len) in round {
                            let (at, from, len) = (at as usize, from as usize, len as usize);
                            expected[at..at + len].copy_from_slice(&bytes[from..from + len]);
                        }
                    }
                    let timed = std::cell::RefCell::new(&mut took);
                    let write = |list: &ID3D12GraphicsCommandList| {
                        for round in &rounds {
                            let mut regions: Vec<Region> = round
                                .iter()
                                .map(|&(at, from, len)| region(to.as_raw() as usize, at, source.as_raw() as usize, from, len))
                                .collect();
                            let start = std::time::Instant::now();
                            if vulkan {
                                assert!(copies.record(list, &mut regions));
                            } else {
                                Copies::record_d3d12(list, &regions);
                            }
                            timed.borrow_mut().push((regions.len(), start.elapsed().as_secs_f64() * 1e6));
                        }
                    };
                    let read = |list: &ID3D12GraphicsCommandList| list.CopyBufferRegion(&back, 0, to, 0, SIZE);
                    run(&[&write, &read]);
                    let mut got = std::ptr::null_mut();
                    back.Map(0, None, Some(&mut got)).expect("map back");
                    let got = std::slice::from_raw_parts(got.cast::<u8>(), SIZE as usize);
                    let wrong = got.iter().zip(&expected).position(|(a, b)| a != b);
                    back.Unmap(0, None);
                    println!("{name} vulkan={vulkan}: {took:.0?} us");
                    assert_eq!(wrong, None, "{name} vulkan={vulkan}: first wrong byte");
                }
            }
            CloseHandle(event).expect("event closed");
            device.GetDeviceRemovedReason().expect("device kept");
        }
    }
}
