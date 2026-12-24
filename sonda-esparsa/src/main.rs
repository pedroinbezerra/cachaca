//! Sonda: trocar o nível de detalhe de texturas BC7.
//! A = recriar a imagem e copiar os níveis mantidos. B = imagem esparsa fixa,
//! só liga/desliga páginas. Uso: sonda-esparsa info|verificar|trocas <dim> <k...>|quadros
use ash::vk;
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const PAG: u64 = 65536;
const RUIDO: u64 = 32 << 20;
const BC7: vk::Format = vk::Format::BC7_UNORM_BLOCK;

struct Fila { q: vk::Queue, fam: u32, nome: &'static str, trava: Mutex<()> }
struct Gpu {
    _e: ash::Entry, inst: ash::Instance, d: ash::Device, phys: vk::PhysicalDevice,
    mp: vk::PhysicalDeviceMemoryProperties, props: vk::PhysicalDeviceProperties,
    /// 0 gráfica, 1 segunda da família gráfica, 2 transferência, 3 compute
    filas: Vec<Fila>,
    ruido: vk::Buffer, ruido_p: usize,
}
type Local = (vk::DeviceMemory, u64);

/// Blocos grandes de VRAM já alocados; as imagens só pegam um pedaço.
struct Blocos { tipo: u32, livres: Vec<(vk::DeviceMemory, u64)> }
impl Blocos {
    const TAM: u64 = 256 << 20;
    fn pega(&mut self, g: &Gpu, tam: u64, al: u64) -> Local {
        if let Some((m, u)) = self.livres.last_mut() {
            let o = u.next_multiple_of(al);
            if o + tam <= Self::TAM { *u = o + tam; return (*m, o); }
        }
        let m = unsafe { g.d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(Self::TAM).memory_type_index(self.tipo), None).unwrap() };
        self.livres.push((m, tam));
        (m, 0)
    }
    fn solta(&mut self, g: &Gpu) { for (m, _) in self.livres.drain(..) { unsafe { g.d.free_memory(m, None) } } }
}

fn med(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() { return f64::NAN; }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * p).round() as usize]
}
fn us(d: Duration) -> f64 { d.as_secs_f64() * 1e6 }
fn blocos(dim: u32, l: u32) -> u64 { ((dim >> l).max(1) as u64).div_ceil(4) }
fn bytes(dim: u32, l: u32) -> u64 { blocos(dim, l).pow(2) * 16 }

impl Gpu {
    fn tipo(&self, bits: u32, quer: vk::MemoryPropertyFlags) -> u32 {
        (0..self.mp.memory_type_count).find(|&i| bits & (1 << i) != 0 && self.mp.memory_types[i as usize].property_flags.contains(quer)).unwrap()
    }
    fn buffer(&self, tam: u64, uso: vk::BufferUsageFlags, quer: vk::MemoryPropertyFlags) -> (vk::Buffer, vk::DeviceMemory, *mut u8) {
        unsafe {
            let b = self.d.create_buffer(&vk::BufferCreateInfo::default().size(tam).usage(uso), None).unwrap();
            let r = self.d.get_buffer_memory_requirements(b);
            let m = self.d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(r.size).memory_type_index(self.tipo(r.memory_type_bits, quer)), None).unwrap();
            self.d.bind_buffer_memory(b, m, 0).unwrap();
            (b, m, self.d.map_memory(m, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).unwrap() as *mut u8)
        }
    }
    fn vram(&self) -> u64 {
        let mut o = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut p = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut o);
        unsafe { self.inst.get_physical_device_memory_properties2(self.phys, &mut p) };
        let h = (0..self.mp.memory_heap_count as usize).filter(|&i| self.mp.memory_heaps[i].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL)).max_by_key(|&i| self.mp.memory_heaps[i].size).unwrap();
        o.heap_usage[h]
    }
    fn semaforo(&self) -> vk::Semaphore {
        let mut t = vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        unsafe { self.d.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut t), None).unwrap() }
    }
    fn info(dim: u32, mips: u32, esparsa: bool) -> vk::ImageCreateInfo<'static> {
        vk::ImageCreateInfo::default().image_type(vk::ImageType::TYPE_2D).format(BC7)
            .flags(if esparsa { vk::ImageCreateFlags::SPARSE_BINDING | vk::ImageCreateFlags::SPARSE_RESIDENCY } else { vk::ImageCreateFlags::empty() })
            .extent(vk::Extent3D { width: dim, height: dim, depth: 1 }).mip_levels(mips).array_layers(1).samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL).usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST)
    }
    fn vista(&self, i: vk::Image, mips: u32) -> vk::ImageView {
        let r = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: mips, base_array_layer: 0, layer_count: 1 };
        unsafe { self.d.create_image_view(&vk::ImageViewCreateInfo::default().image(i).view_type(vk::ImageViewType::TYPE_2D).format(BC7).subresource_range(r), None).unwrap() }
    }
}

fn iniciar() -> Gpu {
    unsafe {
        let e = ash::Entry::load().unwrap();
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let inst = e.create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None).unwrap();
        let phys = inst.enumerate_physical_devices().unwrap().into_iter()
            .find(|&p| inst.get_physical_device_properties(p).device_type == vk::PhysicalDeviceType::DISCRETE_GPU).unwrap();
        let fams = inst.get_physical_device_queue_family_properties(phys);
        use vk::QueueFlags as F;
        let acha = |sim: F, nao: F| fams.iter().position(|f| f.queue_flags.contains(sim | F::SPARSE_BINDING) && !f.queue_flags.intersects(nao)).unwrap() as u32;
        let (fg, ft, fc) = (acha(F::GRAPHICS, F::empty()), acha(F::TRANSFER, F::GRAPHICS | F::COMPUTE), acha(F::COMPUTE, F::GRAPHICS));
        let p2 = [1.0f32, 1.0]; let p1 = [1.0f32];
        let qs = [vk::DeviceQueueCreateInfo::default().queue_family_index(fg).queue_priorities(&p2),
            vk::DeviceQueueCreateInfo::default().queue_family_index(ft).queue_priorities(&p1),
            vk::DeviceQueueCreateInfo::default().queue_family_index(fc).queue_priorities(&p1)];
        let base = vk::PhysicalDeviceFeatures::default().sparse_binding(true).sparse_residency_image2_d(true).texture_compression_bc(true);
        let mut v12 = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true).host_query_reset(true);
        let mut v13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true).synchronization2(true);
        let exts = [ash::ext::memory_budget::NAME.as_ptr()];
        let d = inst.create_device(phys, &vk::DeviceCreateInfo::default().queue_create_infos(&qs).enabled_features(&base).enabled_extension_names(&exts).push_next(&mut v12).push_next(&mut v13), None).unwrap();
        let f = |fam, i, nome| Fila { q: d.get_device_queue(fam, i), fam, nome, trava: Mutex::new(()) };
        let filas = vec![f(fg, 0, "grafica(mesma)"), f(fg, 1, "grafica#2"), f(ft, 0, "transferencia"), f(fc, 0, "compute")];
        let mut g = Gpu { mp: inst.get_physical_device_memory_properties(phys), props: inst.get_physical_device_properties(phys), _e: e, inst, d, phys, filas, ruido: vk::Buffer::null(), ruido_p: 0 };
        let (b, _, p) = g.buffer(RUIDO, vk::BufferUsageFlags::TRANSFER_SRC, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_CACHED | vk::MemoryPropertyFlags::HOST_COHERENT);
        let mut x = 0x9E3779B97F4A7C15u64;
        for i in 0..RUIDO as usize / 8 { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (p as *mut u64).add(i).write(x) }
        g.ruido = b; g.ruido_p = p as usize;
        g
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Modo { Recriar, Junto, Separado, Espalhado }

struct Tex {
    img: vk::Image, vista: vk::ImageView,
    lugar: [Local; 2], // A: vaga reduzida, vaga cheia
    pags: Vec<Vec<Local>>, // B: por nível não-cauda
    sal: Vec<u64>, // que pedaço do ruído cada nível contém
    sem: vk::Semaphore, val: u64,
}
/// n texturas que trocam os k níveis do topo juntas, numa fila.
struct Conj<'a> {
    g: &'a Gpu, f: &'a Fila, modo: Modo, dim: u32, mips: u32, k: u32, gran: u32,
    tex: Vec<Tex>, cheia: bool, pool: vk::CommandPool, cmd: vk::CommandBuffer,
    sem: vk::Semaphore, val: u64, bl: Blocos, extra: Vec<vk::DeviceMemory>, sal: u64,
    bytes_tex: [u64; 2],
}

fn faixa(i: vk::Image, mips: u32, de: vk::ImageLayout) -> vk::ImageMemoryBarrier2<'static> {
    vk::ImageMemoryBarrier2::default().image(i).old_layout(de).new_layout(vk::ImageLayout::GENERAL)
        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
        .subresource_range(vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: mips, base_array_layer: 0, layer_count: 1 })
}
fn camada(l: u32) -> vk::ImageSubresourceLayers { vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: l, base_array_layer: 0, layer_count: 1 } }
fn ext(dim: u32, l: u32) -> vk::Extent3D { let s = (dim >> l).max(1); vk::Extent3D { width: s, height: s, depth: 1 } }

impl<'a> Conj<'a> {
    fn novo(g: &'a Gpu, f: &'a Fila, modo: Modo, dim: u32, k: u32, n: usize) -> Self {
        unsafe {
            let mips = dim.ilog2() + 1;
            let pool = g.d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(f.fam), None).unwrap();
            let cmd = g.d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
            let mut c = Conj { g, f, modo, dim, mips, k, gran: 0, tex: vec![], cheia: true, pool, cmd, sem: g.semaforo(), val: 0, bl: Blocos { tipo: 0, livres: vec![] }, extra: vec![], sal: 1, bytes_tex: [0; 2] };
            let esp = modo != Modo::Recriar;
            let mut opacos = vec![];
            for _ in 0..n {
                let img = g.d.create_image(&Gpu::info(dim, mips, esp), None).unwrap();
                let r = g.d.get_image_memory_requirements(img);
                c.bl.tipo = g.tipo(r.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL);
                let mut lugar = [(vk::DeviceMemory::null(), 0); 2];
                let mut pags = vec![];
                if esp {
                    let s = g.d.get_image_sparse_memory_requirements(img)[0];
                    assert_eq!(r.alignment, PAG);
                    c.gran = s.format_properties.image_granularity.width;
                    for l in 0..s.image_mip_tail_first_lod {
                        let lado = (dim >> l).div_ceil(c.gran) as u64;
                        let (m, o) = c.bl.pega(g, lado * lado * PAG, PAG);
                        pags.push((0..lado * lado).map(|i| (m, o + i * PAG)).collect::<Vec<_>>());
                    }
                    let (m, o) = c.bl.pega(g, s.image_mip_tail_size, PAG);
                    opacos.push((img, [vk::SparseMemoryBind::default().resource_offset(s.image_mip_tail_offset).size(s.image_mip_tail_size).memory(m).memory_offset(o)]));
                    assert!(k <= s.image_mip_tail_first_lod);
                    let soma = |de: usize| pags[de..].iter().map(|p| p.len() as u64 * PAG).sum::<u64>() + s.image_mip_tail_size;
                    c.bytes_tex = [soma(k as usize), soma(0)];
                } else {
                    let ri = g.d.create_image(&Gpu::info(dim >> k, mips - k, false), None).unwrap();
                    let rr = g.d.get_image_memory_requirements(ri);
                    g.d.destroy_image(ri, None);
                    lugar = [c.bl.pega(g, rr.size, rr.alignment), c.bl.pega(g, r.size, r.alignment)];
                    c.bytes_tex = [rr.size, r.size];
                    g.d.bind_image_memory(img, lugar[1].0, lugar[1].1).unwrap();
                }
                c.tex.push(Tex { img, vista: vk::ImageView::null(), lugar, pags, sal: vec![0; mips as usize], sem: g.semaforo(), val: 0 });
            }
            if modo == Modo::Espalhado { c.embaralha(); }
            if esp {
                let ob: Vec<_> = opacos.iter().map(|(i, b)| vk::SparseImageOpaqueMemoryBindInfo::default().image(*i).binds(b)).collect();
                let _t = f.trava.lock().unwrap();
                g.d.queue_bind_sparse(f.q, &[vk::BindSparseInfo::default().image_opaque_binds(&ob)], vk::Fence::null()).unwrap();
                g.d.queue_wait_idle(f.q).unwrap();
                drop(_t);
                c.liga(0, mips, true);
            }
            for t in &mut c.tex { t.vista = g.vista(t.img, mips); }
            // Conteúdo inicial de todos os níveis.
            c.grava(|c| { c.barreira_novas(); c.sobe(0, c.mips); });
            c.envia(esp); c.espera();
            c
        }
    }
    /// Troca as páginas entre texturas e níveis, para nada ficar contíguo.
    fn embaralha(&mut self) {
        let mut todas: Vec<Local> = self.tex.iter().flat_map(|t| t.pags.iter().flatten().copied()).collect();
        let mut x = 88172645463325252u64;
        for i in (1..todas.len()).rev() { x ^= x << 13; x ^= x >> 7; x ^= x << 17; todas.swap(i, (x % (i as u64 + 1)) as usize) }
        let mut it = todas.into_iter();
        for p in self.tex.iter_mut().flat_map(|t| t.pags.iter_mut().flatten()) { *p = it.next().unwrap() }
    }
    fn grava(&mut self, f: impl FnOnce(&mut Self)) {
        unsafe {
            self.g.d.reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty()).unwrap();
            self.g.d.begin_command_buffer(self.cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).unwrap();
            f(self);
            self.g.d.end_command_buffer(self.cmd).unwrap();
        }
    }
    fn barreira_novas(&self) {
        let b: Vec<_> = self.tex.iter().map(|t| faixa(t.img, vk::REMAINING_MIP_LEVELS, vk::ImageLayout::UNDEFINED)).collect();
        unsafe { self.g.d.cmd_pipeline_barrier2(self.cmd, &vk::DependencyInfo::default().image_memory_barriers(&b)) }
    }
    fn fim(&self) {
        let m = [vk::MemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).src_access_mask(vk::AccessFlags2::MEMORY_WRITE).dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).dst_access_mask(vk::AccessFlags2::MEMORY_READ)];
        unsafe { self.g.d.cmd_pipeline_barrier2(self.cmd, &vk::DependencyInfo::default().memory_barriers(&m)) }
    }
    /// Copia do ruído para os níveis [de, ate); níveis contados na cadeia cheia.
    fn sobe(&mut self, de: u32, ate: u32) {
        for (i, t) in self.tex.iter_mut().enumerate() {
            let r: Vec<_> = (de..ate).map(|l| {
                self.sal += 1;
                let o = (self.sal * 7919 + i as u64 * 104729) * 16 % (RUIDO - bytes(self.dim, l)) / 16 * 16;
                t.sal[l as usize] = o;
                vk::BufferImageCopy::default().buffer_offset(o).image_subresource(camada(l)).image_extent(ext(self.dim, l))
            }).collect();
            unsafe { self.g.d.cmd_copy_buffer_to_image(self.cmd, self.g.ruido, t.img, vk::ImageLayout::GENERAL, &r) }
        }
    }
    /// Liga (ou desliga) os níveis [de, ate) de todas as texturas.
    fn liga(&mut self, de: u32, ate: u32, ligar: bool) {
        let mut b = Vec::with_capacity(self.tex.len() * 2);
        let mut fx = Vec::with_capacity(self.tex.len());
        for t in &self.tex {
            let ini = b.len();
            for l in de..ate.min(t.pags.len() as u32) {
                let sub = vk::ImageSubresource { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: l, array_layer: 0 };
                let p = &t.pags[l as usize];
                let mem = |x: Local| if ligar { x } else { (vk::DeviceMemory::null(), 0) };
                if self.modo == Modo::Espalhado {
                    let lado = (self.dim >> l).div_ceil(self.gran);
                    for (i, &x) in p.iter().enumerate() {
                        let (m, o) = mem(x);
                        let e = self.gran.min(self.dim >> l);
                        b.push(vk::SparseImageMemoryBind::default().subresource(sub).memory(m).memory_offset(o)
                            .offset(vk::Offset3D { x: (i as u32 % lado * self.gran) as i32, y: (i as u32 / lado * self.gran) as i32, z: 0 })
                            .extent(vk::Extent3D { width: e, height: e, depth: 1 }));
                    }
                } else {
                    let (m, o) = mem(p[0]);
                    b.push(vk::SparseImageMemoryBind::default().subresource(sub).extent(ext(self.dim, l)).memory(m).memory_offset(o));
                }
            }
            fx.push((t.img, ini..b.len()));
        }
        let ib: Vec<_> = fx.iter().map(|(i, r)| vk::SparseImageMemoryBindInfo::default().image(*i).binds(&b[r.clone()])).collect();
        let _t = self.f.trava.lock().unwrap();
        if self.modo == Modo::Separado {
            for (t, i) in self.tex.iter_mut().zip(&ib) {
                t.val += 1;
                let (s, v) = ([t.sem], [t.val]);
                let mut tl = vk::TimelineSemaphoreSubmitInfo::default().signal_semaphore_values(&v);
                let bi = vk::BindSparseInfo::default().image_binds(std::slice::from_ref(i)).signal_semaphores(&s).push_next(&mut tl);
                unsafe { self.g.d.queue_bind_sparse(self.f.q, &[bi], vk::Fence::null()).unwrap() }
            }
        } else {
            self.val += 1;
            let (s, v) = ([self.sem], [self.val]);
            let mut tl = vk::TimelineSemaphoreSubmitInfo::default().signal_semaphore_values(&v);
            let bi = vk::BindSparseInfo::default().image_binds(&ib).signal_semaphores(&s).push_next(&mut tl);
            unsafe { self.g.d.queue_bind_sparse(self.f.q, &[bi], vk::Fence::null()).unwrap() }
        }
    }
    fn esperas(&self) -> (Vec<vk::Semaphore>, Vec<u64>) {
        if self.modo == Modo::Separado { self.tex.iter().map(|t| (t.sem, t.val)).unzip() } else { (vec![self.sem], vec![self.val]) }
    }
    /// Envia o comando; com `depende`, só roda depois das ligações pendentes.
    fn envia(&mut self, depende: bool) {
        let (ws, wv) = if depende { self.esperas() } else { (vec![], vec![]) };
        self.val += 1;
        let (c, s, v) = ([self.cmd], [self.sem], [self.val]);
        let est = vec![vk::PipelineStageFlags::ALL_COMMANDS; ws.len()];
        let mut tl = vk::TimelineSemaphoreSubmitInfo::default().signal_semaphore_values(&v).wait_semaphore_values(&wv);
        let si = vk::SubmitInfo::default().command_buffers(&c).signal_semaphores(&s).wait_semaphores(&ws).wait_dst_stage_mask(&est).push_next(&mut tl);
        let _t = self.f.trava.lock().unwrap();
        unsafe { self.g.d.queue_submit(self.f.q, &[si], vk::Fence::null()).unwrap() }
    }
    fn espera(&self) {
        let (s, v) = ([self.sem], [self.val]);
        unsafe { self.g.d.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&s).values(&v), u64::MAX).unwrap() }
    }
    /// Uma troca de todas as texturas. Devolve (CPU total, tempo até pronto) em µs.
    fn troca(&mut self, subir: bool) -> (f64, f64) {
        let cheia = !self.cheia;
        self.cheia = cheia;
        let k = self.k;
        let t0 = Instant::now();
        if self.modo == Modo::Recriar {
            unsafe {
                let (dim, mips) = if cheia { (self.dim, self.mips) } else { (self.dim >> k, self.mips - k) };
                let velhas: Vec<_> = self.tex.iter_mut().map(|t| {
                    let v = (t.img, t.vista);
                    t.img = self.g.d.create_image(&Gpu::info(dim, mips, false), None).unwrap();
                    let r = self.g.d.get_image_memory_requirements(t.img);
                    debug_assert!(r.size <= self.bytes_tex[cheia as usize]);
                    let (m, o) = t.lugar[cheia as usize];
                    self.g.d.bind_image_memory(t.img, m, o).unwrap();
                    t.vista = self.g.vista(t.img, mips);
                    v
                }).collect();
                self.grava(|c| {
                    c.barreira_novas();
                    for (t, v) in c.tex.iter().zip(&velhas) {
                        let (ds, dd) = if cheia { (0, k) } else { (k, 0) };
                        let r: Vec<_> = (0..c.mips - k).map(|l| vk::ImageCopy::default().src_subresource(camada(l + ds)).dst_subresource(camada(l + dd)).extent(ext(c.dim, l + k))).collect();
                        c.g.d.cmd_copy_image(c.cmd, v.0, vk::ImageLayout::GENERAL, t.img, vk::ImageLayout::GENERAL, &r);
                    }
                    if subir && cheia { c.sobe(0, k) }
                    c.fim();
                });
                self.envia(false);
                let cpu = t0.elapsed();
                self.espera();
                let pronto = t0.elapsed();
                let t1 = Instant::now();
                for (i, v) in velhas { self.g.d.destroy_image_view(v, None); self.g.d.destroy_image(i, None); }
                return (us(cpu + t1.elapsed()), us(pronto));
            }
        }
        self.liga(0, k, cheia);
        let mut cpu = t0.elapsed();
        if subir && cheia {
            self.grava(|c| { c.sobe(0, k); c.fim(); });
            self.envia(true);
            cpu = t0.elapsed();
            self.espera();
        } else {
            let (s, v) = self.esperas();
            unsafe { self.g.d.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&s).values(&v), u64::MAX).unwrap() }
        }
        (us(cpu), us(t0.elapsed()))
    }
    /// Lê de volta e compara. (níveis comparados, níveis errados, níveis soltos lidos, soltos não-zero)
    fn confere(&mut self, ler_soltos: bool) -> [u64; 4] {
        let base = if self.cheia { 0 } else { self.k };
        let esp = self.modo != Modo::Recriar;
        let por = (0..self.mips).map(|l| bytes(self.dim, l).next_multiple_of(256)).sum::<u64>();
        let lote = 16usize;
        let (b, m, p) = self.g.buffer(por * lote as u64, vk::BufferUsageFlags::TRANSFER_DST, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_CACHED | vk::MemoryPropertyFlags::HOST_COHERENT);
        let mut r = [0u64; 4];
        for ini in (0..self.tex.len()).step_by(lote) {
            let fim = (ini + lote).min(self.tex.len());
            let mut mapa = vec![];
            unsafe { std::ptr::write_bytes(p, 0xCD, (por * lote as u64) as usize) };
            self.grava(|c| {
                let mut o = 0;
                for i in ini..fim {
                    let l0 = if esp && ler_soltos { 0 } else { base };
                    let regs: Vec<_> = (l0..c.mips).map(|l| {
                        mapa.push((i, l, o));
                        let q = vk::BufferImageCopy::default().buffer_offset(o).image_subresource(camada(if esp { l } else { l - base })).image_extent(ext(c.dim, l));
                        o += bytes(c.dim, l).next_multiple_of(256);
                        q
                    }).collect();
                    unsafe { c.g.d.cmd_copy_image_to_buffer(c.cmd, c.tex[i].img, vk::ImageLayout::GENERAL, b, &regs) }
                }
                let mb = [vk::MemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS).src_access_mask(vk::AccessFlags2::MEMORY_WRITE).dst_stage_mask(vk::PipelineStageFlags2::HOST).dst_access_mask(vk::AccessFlags2::HOST_READ)];
                unsafe { c.g.d.cmd_pipeline_barrier2(c.cmd, &vk::DependencyInfo::default().memory_barriers(&mb)) }
            });
            self.envia(false); self.espera();
            for (i, l, o) in mapa {
                let n = bytes(self.dim, l) as usize;
                let lido = unsafe { std::slice::from_raw_parts(p.add(o as usize), n) };
                if l >= base {
                    let quer = unsafe { std::slice::from_raw_parts((self.g.ruido_p as *const u8).add(self.tex[i].sal[l as usize] as usize), n) };
                    r[0] += 1; r[1] += (lido != quer) as u64;
                } else { r[2] += 1; r[3] += lido.iter().any(|&x| x != 0) as u64; }
            }
        }
        unsafe { self.g.d.destroy_buffer(b, None); self.g.d.free_memory(m, None) }
        r
    }
}
impl Drop for Conj<'_> {
    fn drop(&mut self) {
        unsafe {
            { let _t = self.f.trava.lock().unwrap(); self.g.d.queue_wait_idle(self.f.q).unwrap(); }
            for t in &self.tex { self.g.d.destroy_image_view(t.vista, None); self.g.d.destroy_image(t.img, None); self.g.d.destroy_semaphore(t.sem, None); }
            self.g.d.destroy_semaphore(self.sem, None); self.g.d.destroy_command_pool(self.pool, None);
            for m in self.extra.drain(..) { self.g.d.free_memory(m, None) }
        }
        let g = self.g; self.bl.solta(g);
    }
}

fn info(g: &Gpu) {
    unsafe {
        println!("GPU {:?}  driver {:#x}", CStr::from_ptr(g.props.device_name.as_ptr()), g.props.driver_version);
        let f = g.inst.get_physical_device_features(g.phys);
        println!("sparseBinding={} residencyImage2D={} aliased={} shaderResourceResidency={} shaderResourceMinLod={}", f.sparse_binding, f.sparse_residency_image2_d, f.sparse_residency_aliased, f.shader_resource_residency, f.shader_resource_min_lod);
        println!("sparseAddressSpaceSize = {} ({:.2} TiB)", g.props.limits.sparse_address_space_size, g.props.limits.sparse_address_space_size as f64 / (1u64 << 40) as f64);
        println!("{:?}", g.props.sparse_properties);
        for (i, q) in g.inst.get_physical_device_queue_family_properties(g.phys).iter().enumerate() { println!("familia {i}: {} filas {:?}", q.queue_count, q.queue_flags) }
        for (n, fmt) in [("BC1", vk::Format::BC1_RGBA_UNORM_BLOCK), ("BC3", vk::Format::BC3_UNORM_BLOCK), ("BC5", vk::Format::BC5_UNORM_BLOCK), ("BC7", BC7)] {
            for dim in [1024u32, 2048] {
                let mips = dim.ilog2() + 1;
                let mut ci = Gpu::info(dim, mips, true); ci.format = fmt;
                let a = g.inst.get_physical_device_sparse_image_format_properties(g.phys, fmt, vk::ImageType::TYPE_2D, vk::SampleCountFlags::TYPE_1, ci.usage, vk::ImageTiling::OPTIMAL);
                if a.is_empty() { println!("{n} {dim}: SEM suporte esparso"); continue }
                let i = g.d.create_image(&ci, None).unwrap();
                let r = g.d.get_image_memory_requirements(i);
                let s = g.d.get_image_sparse_memory_requirements(i)[0];
                ci.flags = vk::ImageCreateFlags::empty();
                let j = g.d.create_image(&ci, None).unwrap();
                let rj = g.d.get_image_memory_requirements(j);
                let e = s.format_properties.image_granularity;
                println!("{n} {dim}: pagina {}x{} align={} | cauda desde nivel {} ({} px) tam={} off={:#x} flags={:?} | esparsa total={} | comum total={} align={}", e.width, e.height, r.alignment, s.image_mip_tail_first_lod, dim >> s.image_mip_tail_first_lod, s.image_mip_tail_size, s.image_mip_tail_offset, s.format_properties.flags, r.size, rj.size, rj.alignment);
                g.d.destroy_image(i, None); g.d.destroy_image(j, None);
            }
        }
        println!("\nVRAM por textura (bytes) para os mesmos niveis");
        for dim in [1024, 2048] { for k in [0, 1, 2] {
            let a = Conj::novo(g, &g.filas[2], Modo::Recriar, dim, k, 1).bytes_tex[0];
            let b = Conj::novo(g, &g.filas[2], Modo::Junto, dim, k, 1).bytes_tex[0];
            println!("  {dim} sem {k} niveis do topo: A={a} B={b} ({:+.1}%)", (b as f64 / a as f64 - 1.0) * 100.0);
        } }
        // Custo escondido de imagens esparsas vazias (tabelas de páginas).
        let v0 = g.vram();
        let imgs: Vec<_> = (0..4096).map(|_| g.d.create_image(&Gpu::info(2048, 12, true), None).unwrap()).collect();
        println!("4096 imagens esparsas 2048 vazias: uso do heap {:+} KiB", (g.vram() as i64 - v0 as i64) / 1024);
        for i in imgs { g.d.destroy_image(i, None) }
        let c = Conj::novo(g, &g.filas[2], Modo::Recriar, 2048, 1, 1);
        let mut v: Vec<f64> = (0..5000).map(|_| { let t = Instant::now(); let x = g.vista(c.tex[0].img, 12); g.d.destroy_image_view(x, None); us(t.elapsed()) }).collect();
        println!("criar+destruir so a ImageView: {:.2} us mediana", med(&mut v, 0.5));
        drop(c);
        // Ligação que espera um semáforo ainda não sinalizado: a chamada trava a CPU?
        for f in &g.filas {
            let mut c = Conj::novo(g, f, Modo::Junto, 2048, 1, 1);
            let mut v = vec![]; let mut dep = vec![];
            for _ in 0..20 {
                let porta = g.semaforo();
                let sub = vk::ImageSubresource { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, array_layer: 0 };
                let b = [vk::SparseImageMemoryBind::default().subresource(sub).extent(ext(2048, 0))];
                let ib = [vk::SparseImageMemoryBindInfo::default().image(c.tex[0].img).binds(&b)];
                c.val += 1;
                let (ws, wv, ss, sv) = ([porta], [1u64], [c.sem], [c.val]);
                let mut tl = vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&wv).signal_semaphore_values(&sv);
                let bi = vk::BindSparseInfo::default().wait_semaphores(&ws).signal_semaphores(&ss).image_binds(&ib).push_next(&mut tl);
                let solto = std::thread::scope(|s| {
                    let h = s.spawn(|| { std::thread::sleep(Duration::from_millis(10)); g.d.signal_semaphore(&vk::SemaphoreSignalInfo::default().semaphore(porta).value(1)).unwrap(); Instant::now() });
                    let t = Instant::now();
                    g.d.queue_bind_sparse(f.q, &[bi], vk::Fence::null()).unwrap();
                    v.push(us(t.elapsed()));
                    c.espera();
                    let fim = Instant::now();
                    fim.saturating_duration_since(h.join().unwrap())
                });
                dep.push(us(solto));
                g.d.destroy_semaphore(porta, None);
            }
            println!("ligacao esperando semaforo por 10 ms, fila {}: chamada {:.0} us mediana (max {:.0}); pronta {:.0} us depois do sinal", f.nome, med(&mut v, 0.5), med(&mut v, 1.0), med(&mut dep, 0.5));
        }
    }
}

/// Trocas aleatórias com páginas passando de uma textura para outra, sem espera
/// da CPU entre ligar e escrever; tudo lido de volta em cada rodada.
fn verificar(g: &Gpu) {
    let mut mal = 0;
    for f in &g.filas { for dim in [1024, 2048] { for k in [1, 2] { for modo in [Modo::Recriar, Modo::Junto, Modo::Separado, Modo::Espalhado] {
        let mut c = Conj::novo(g, f, modo, dim, k, 32);
        let mut s = c.confere(false);
        for rodada in 0..6 {
            c.troca(true);
            if !c.cheia {
                if modo == Modo::Espalhado {
                    // Só os níveis soltos trocam de dono.
                    let mut l: Vec<Local> = c.tex.iter().flat_map(|t| t.pags[..k as usize].iter().flatten().copied()).collect();
                    let n = l.len(); l.rotate_left(n / 3 + rodada * 7 + 1); l.reverse();
                    let mut it = l.into_iter();
                    for t in &mut c.tex { for p in t.pags[..k as usize].iter_mut().flatten() { *p = it.next().unwrap() } }
                } else if modo != Modo::Recriar {
                    let v: Vec<_> = c.tex.iter().map(|t| t.pags[..k as usize].to_vec()).collect();
                    let n = v.len();
                    for (i, t) in c.tex.iter_mut().enumerate() { t.pags[..k as usize].clone_from_slice(&v[(i + 5) % n]) }
                }
            }
            let r = c.confere(true);
            for i in 0..4 { s[i] += r[i] }
        }
        mal += s[1] + s[3];
        println!("{:15} {dim} k={k} {modo:?}: {} niveis comparados, {} errados | {} niveis soltos lidos, {} nao-zero", f.nome, s[0], s[1], s[2], s[3]);
    } } } }
    println!("TOTAL com erro: {mal}");
}

fn trocas(g: &Gpu, dim: u32, ks: &[u32]) {
    println!("fila transferencia, {dim}x{dim} BC7. CPU por troca e tempo do lote ate pronto (us). 'sobe' inclui enviar os niveis novos.");
    println!("{:9} k lote sentido | cpu/troca med   p95 | pronto med      p95 | pronto+sobe med      p95 | n", "modo");
    // Aquecer o relógio da GPU.
    { let mut c = Conj::novo(g, &g.filas[2], Modo::Recriar, dim, 1, 32); let t = Instant::now(); while t.elapsed().as_millis() < 700 { c.troca(true); } }
    let mut errados = 0; let mut lidos = 0;
    for &k in ks { for n in [1usize, 8, 32, 128] { for modo in [Modo::Recriar, Modo::Junto, Modo::Separado, Modo::Espalhado] {
        let mut c = Conj::novo(g, &g.filas[2], modo, dim, k, n);
        let mut r: [[Vec<f64>; 3]; 2] = Default::default();
        for subir in [false, true] {
            for _ in 0..4 { c.troca(true); }
            let t = Instant::now();
            while t.elapsed().as_millis() < 500 || r[1][if subir { 2 } else { 1 }].len() < 40 {
                for s in 0..2 {
                    let (cpu, p) = c.troca(subir);
                    if subir { r[s][2].push(p) } else { r[s][0].push(cpu / n as f64); r[s][1].push(p) }
                }
            }
        }
        // Último passo subiu conteúdo novo; em A os níveis mantidos passaram por todas as cópias.
        let v = c.confere(false); lidos += v[0]; errados += v[1];
        for (s, nome) in [(1, "soma"), (0, "tira")] {
            let q = &mut r[s]; let cont = q[1].len();
            println!("{:9} {k} {n:4} {nome}    | {:9.2} {:9.2} | {:9.0} {:9.0} | {:12.0} {:12.0} | {cont}", format!("{modo:?}"), med(&mut q[0], 0.5), med(&mut q[0], 0.95), med(&mut q[1], 0.5), med(&mut q[1], 0.95),
                if s == 1 { med(&mut q[2], 0.5) } else { f64::NAN }, if s == 1 { med(&mut q[2], 0.95) } else { f64::NAN });
        }
    } } }
    println!("conferencia no fim de cada linha: {lidos} niveis lidos, {errados} errados");
}

/// Desenho pesado em tela cheia: 8 envios por quadro, 2 quadros em voo.
struct Quadros<'a> { g: &'a Gpu, pipe: vk::Pipeline, lay: vk::PipelineLayout, set: vk::DescriptorSet, alvo: vk::Image, vista: vk::ImageView, pool: vk::CommandPool, qp: vk::QueryPool, sem: vk::Semaphore, val: u64, voltas: u32, _tex: Conj<'a> }
const ENVIOS: u32 = 8;
#[derive(Default)]
struct Medida { intervalo: Vec<f64>, ocupado: Vec<f64>, buraco: Vec<f64>, envio: Vec<f64> }
impl<'a> Quadros<'a> {
    fn novo(g: &'a Gpu) -> Self { unsafe {
        let d = &g.d; let tex = Conj::novo(g, &g.filas[0], Modo::Recriar, 2048, 1, 1);
        let sam = d.create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::LINEAR).min_filter(vk::Filter::LINEAR).max_lod(16.0), None).unwrap();
        let b = [vk::DescriptorSetLayoutBinding::default().descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        let sl = [d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&b), None).unwrap()];
        let ps = [vk::DescriptorPoolSize { ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER, descriptor_count: 1 }];
        let dp = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&ps), None).unwrap();
        let set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(dp).set_layouts(&sl)).unwrap()[0];
        let ii = [vk::DescriptorImageInfo { sampler: sam, image_view: tex.tex[0].vista, image_layout: vk::ImageLayout::GENERAL }];
        d.update_descriptor_sets(&[vk::WriteDescriptorSet::default().dst_set(set).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&ii)], &[]);
        let pc = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::FRAGMENT, offset: 0, size: 4 }];
        let lay = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sl).push_constant_ranges(&pc), None).unwrap();
        let m = |b: &[u8]| { let w: Vec<u32> = b.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect(); d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&w), None).unwrap() };
        let (vs, fs) = (m(include_bytes!("../shaders/vert.spv")), m(include_bytes!("../shaders/frag.spv")));
        let st = [vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(c"main"), vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fs).name(c"main")];
        let ext2 = vk::Extent2D { width: 1920, height: 1080 };
        let (vp, sc) = ([vk::Viewport { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0, min_depth: 0.0, max_depth: 1.0 }], [vk::Rect2D { offset: Default::default(), extent: ext2 }]);
        let vi = vk::PipelineVertexInputStateCreateInfo::default(); let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let vps = vk::PipelineViewportStateCreateInfo::default().viewports(&vp).scissors(&sc);
        let rs = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0); let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let at = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)]; let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&at);
        let fm = [vk::Format::R8G8B8A8_UNORM]; let mut pr = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&fm);
        let pipe = d.create_graphics_pipelines(vk::PipelineCache::null(), &[vk::GraphicsPipelineCreateInfo::default().stages(&st).vertex_input_state(&vi).input_assembly_state(&ia).viewport_state(&vps).rasterization_state(&rs).multisample_state(&ms).color_blend_state(&cb).layout(lay).push_next(&mut pr)], None).unwrap()[0];
        let mut ci = Gpu::info(1920, 1, false); ci.format = fm[0]; ci.extent.height = 1080; ci.usage = vk::ImageUsageFlags::COLOR_ATTACHMENT;
        let alvo = d.create_image(&ci, None).unwrap(); let r = d.get_image_memory_requirements(alvo);
        let mem = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(r.size).memory_type_index(g.tipo(r.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)), None).unwrap();
        d.bind_image_memory(alvo, mem, 0).unwrap();
        let vista = d.create_image_view(&vk::ImageViewCreateInfo::default().image(alvo).view_type(vk::ImageViewType::TYPE_2D).format(fm[0]).subresource_range(vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 }), None).unwrap();
        let pool = d.create_command_pool(&vk::CommandPoolCreateInfo::default().flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER).queue_family_index(g.filas[0].fam), None).unwrap();
        let qp = d.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(ENVIOS * 2 * 2), None).unwrap();
        let mut q = Quadros { g, pipe, lay, set, alvo, vista, pool, qp, sem: g.semaforo(), val: 0, voltas: 64, _tex: tex };
        q.roda(Duration::from_millis(700));
        let m = med(&mut q.roda(Duration::from_millis(300)).ocupado, 0.5);
        q.voltas = (64.0 * 8000.0 / m) as u32;
        q
    } }
    fn roda(&mut self, dur: Duration) -> Medida { unsafe {
        let d = &self.g.d; let per = self.g.props.limits.timestamp_period as f64 / 1000.0;
        let cmds = d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(self.pool).command_buffer_count(ENVIOS * 2)).unwrap();
        for (i, &c) in cmds.iter().enumerate() {
            let i = i as u32;
            d.begin_command_buffer(c, &Default::default()).unwrap();
            d.cmd_reset_query_pool(c, self.qp, i * 2, 2);
            d.cmd_write_timestamp2(c, vk::PipelineStageFlags2::ALL_COMMANDS, self.qp, i * 2);
            d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().image_memory_barriers(&[faixa(self.alvo, 1, vk::ImageLayout::UNDEFINED)]));
            let at = [vk::RenderingAttachmentInfo::default().image_view(self.vista).image_layout(vk::ImageLayout::GENERAL).load_op(vk::AttachmentLoadOp::CLEAR).store_op(vk::AttachmentStoreOp::STORE)];
            d.cmd_begin_rendering(c, &vk::RenderingInfo::default().render_area(vk::Rect2D { offset: Default::default(), extent: vk::Extent2D { width: 1920, height: 1080 } }).layer_count(1).color_attachments(&at));
            d.cmd_bind_pipeline(c, vk::PipelineBindPoint::GRAPHICS, self.pipe);
            d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::GRAPHICS, self.lay, 0, &[self.set], &[]);
            d.cmd_push_constants(c, self.lay, vk::ShaderStageFlags::FRAGMENT, 0, &self.voltas.to_le_bytes());
            d.cmd_draw(c, 3, 1, 0, 0);
            d.cmd_end_rendering(c);
            d.cmd_write_timestamp2(c, vk::PipelineStageFlags2::ALL_COMMANDS, self.qp, i * 2 + 1);
            d.end_command_buffer(c).unwrap();
        }
        let mut m = Medida::default(); let ini = Instant::now(); let v0 = self.val; let mut ult = 0u64; let mut n = 0u64;
        let espera = |v: u64| d.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&[self.sem]).values(&[v]), u64::MAX).unwrap();
        let mut le = |par: u64| {
            let mut ts = [0u64; ENVIOS as usize * 2];
            d.get_query_pool_results(self.qp, par as u32 * ENVIOS * 2, &mut ts, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT).unwrap();
            let fim = ts[15];
            if ult != 0 { m.intervalo.push((fim - ult) as f64 * per) }
            let mut b = if ult != 0 { ts[0].saturating_sub(ult) } else { 0 };
            for i in 0..7 { b = b.max(ts[i * 2 + 2].saturating_sub(ts[i * 2 + 1])) }
            m.buraco.push(b as f64 * per);
            m.ocupado.push((0..8).map(|i| ts[i * 2 + 1] - ts[i * 2]).sum::<u64>() as f64 * per);
            ult = fim;
        };
        let mut envio = vec![];
        while ini.elapsed() < dur {
            if n >= 2 { espera(v0 + n - 1); le(n % 2); }
            for i in 0..ENVIOS {
                let c = [cmds[((n % 2) as u32 * ENVIOS + i) as usize]];
                let s = [self.sem]; let v = [v0 + n + 1];
                let mut tl = vk::TimelineSemaphoreSubmitInfo::default().signal_semaphore_values(&v);
                let mut si = vk::SubmitInfo::default().command_buffers(&c);
                if i == ENVIOS - 1 { si = si.signal_semaphores(&s).push_next(&mut tl) }
                let t = Instant::now();
                { let _t = self.g.filas[0].trava.lock().unwrap(); d.queue_submit(self.g.filas[0].q, &[si], vk::Fence::null()).unwrap(); }
                envio.push(us(t.elapsed()));
            }
            n += 1;
        }
        self.val = v0 + n; espera(self.val);
        d.free_command_buffers(self.pool, &cmds);
        m.envio = envio; m
    } }
}

fn quadros(g: &Gpu, repeticoes: usize) {
    let mut q = Quadros::novo(g);
    // (modo, fila, lote, intervalo ms; 0 = sem parar, com envio dos níveis)
    let cen: Vec<Option<(Modo, usize, usize, u64, bool)>> = vec![None,
        Some((Modo::Junto, 2, 8, 16, false)), Some((Modo::Separado, 2, 8, 16, false)), Some((Modo::Espalhado, 2, 8, 16, false)),
        Some((Modo::Junto, 3, 8, 16, false)), Some((Modo::Junto, 1, 8, 16, false)), Some((Modo::Junto, 0, 8, 16, false)),
        Some((Modo::Recriar, 2, 8, 16, false)), Some((Modo::Recriar, 0, 8, 16, false)),
        Some((Modo::Junto, 2, 32, 0, false)), Some((Modo::Separado, 2, 32, 0, false)), Some((Modo::Recriar, 2, 32, 0, false)),
        Some((Modo::Junto, 2, 8, 16, true)), Some((Modo::Recriar, 2, 8, 16, true)), None];
    println!("quadro de 8 envios, 2 em voo, GPU cheia; trocas de 1 nivel em 2048 (4 MiB). us");
    println!("{:46} | quadro med   p95   p99   max | desenho med | maior buraco med  p95   max | submit med p95  max | trocas/s cpu/troca med p95 | lote pronto med p95", "cenario");
    for _ in 0..repeticoes { for c in &cen {
        let parar = AtomicBool::new(false);
        let mut conj = c.map(|(m, f, n, _, _)| Conj::novo(g, &g.filas[f], m, 2048, 1, n));
        let (mut m, w) = std::thread::scope(|s| {
            let h = conj.as_mut().map(|cj| {
                let (_, _, n, ms, sobe) = c.unwrap(); let p = &parar;
                s.spawn(move || {
                    let (mut cpu, mut pr) = (vec![], vec![]); let t0 = Instant::now(); let mut prox = t0;
                    while !p.load(Ordering::Relaxed) || !cj.cheia {
                        let (a, b) = cj.troca(sobe); cpu.push(a / n as f64); pr.push(b);
                        if ms > 0 { prox += Duration::from_millis(ms); std::thread::sleep(prox.saturating_duration_since(Instant::now())) }
                    }
                    (cpu.len() as f64 * n as f64 / t0.elapsed().as_secs_f64(), cpu, pr)
                })
            });
            let m = q.roda(Duration::from_millis(1800));
            parar.store(true, Ordering::Relaxed);
            (m, h.map(|h| h.join().unwrap()))
        });
        let nome = match c { None => "nada (referencia)".to_string(), Some((m, f, n, ms, u)) => format!("{m:?} fila {} lote {n} {}{}", g.filas[*f].nome, if *ms > 0 { format!("a cada {ms}ms") } else { "sem parar".into() }, if *u { " +sobe" } else { "" }) };
        print!("{nome:46} | {:7.0} {:6.0} {:6.0} {:6.0} | {:7.0} | {:6.1} {:6.1} {:6.0} | {:5.1} {:5.1} {:6.0}", med(&mut m.intervalo, 0.5), med(&mut m.intervalo, 0.95), med(&mut m.intervalo, 0.99), med(&mut m.intervalo, 1.0), med(&mut m.ocupado, 0.5), med(&mut m.buraco, 0.5), med(&mut m.buraco, 0.95), med(&mut m.buraco, 1.0), med(&mut m.envio, 0.5), med(&mut m.envio, 0.95), med(&mut m.envio, 1.0));
        if let Some((taxa, mut cpu, mut pr)) = w { print!(" | {taxa:7.0} {:7.1} {:7.1} | {:7.0} {:7.0}", med(&mut cpu, 0.5), med(&mut cpu, 0.95), med(&mut pr, 0.5), med(&mut pr, 0.95)) }
        if c.is_some_and(|c| c.4) { let r = conj.as_mut().unwrap().confere(false); print!(" | conferido {} niveis, {} errados", r[0], r[1]) }
        println!();
    } }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let g = iniciar();
    match a.get(1).map(|s| s.as_str()) {
        Some("info") => info(&g),
        Some("verificar") => verificar(&g),
        Some("trocas") => trocas(&g, a[2].parse().unwrap(), &a[3..].iter().map(|k| k.parse().unwrap()).collect::<Vec<_>>()),
        Some("quadros") => quadros(&g, 1),
        _ => println!("uso: info | verificar | trocas <dim> <k...> | quadros"),
    }
}
