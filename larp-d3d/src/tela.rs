//! A cadeia de imagens do jogo. Ele desenha sempre na mesma imagem, nossa, e
//! `Present` a leva para a que o sistema emprestar: assim a ordem dos índices
//! do jogo não depende da ordem do sistema, a janela pode ter outro tamanho ou
//! formato, e não há uma cópia do quadro por índice.
use crate::{gerador::Gerador, comum::*, criador::{self, objeto::*}, lista::fila::{Fila, fila}};
use ash::vk::{self, AccessFlags2 as A, ImageAspectFlags as P, ImageLayout as L, PipelineStageFlags2 as S};
use larp_vk::{formato::formato, tela::{Tela, Vez}};
use std::{ffi::c_void, sync::Mutex};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL, HANDLE, HWND, RECT, S_OK},
        Graphics::{Direct3D12::*, Dxgi::{Common::*, *}},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::GetClientRect,
    },
    core::{BOOL, GUID, HRESULT, IUnknown, Interface, OutRef, Ref, Result, implement},
};

/// Quadros nossos na placa ao mesmo tempo.
const VOO: usize = 3;
const ESCONDIDA: HRESULT = HRESULT(0x087A_0001);

#[implement(IDXGISwapChain4)]
pub struct Cadeia {
    fila: ID3D12CommandQueue,
    janela: isize,
    dentro: Mutex<Estado>,
    presos: Presos,
}

struct Estado {
    desc: DXGI_SWAP_CHAIN_DESC1,
    /// Onde o jogo desenha.
    quadro: ID3D12Resource,
    tela: Option<Tela>,
    /// Com o gerador de quadros ligado, a tela é dele.
    gerador: Option<Gerador>,
    /// O gerador foi pedido e não falhou.
    gera: bool,
    pool: vk::CommandPool,
    listas: Vec<vk::CommandBuffer>,
    /// O valor da fila em que cada lista termina.
    valores: [u64; VOO],
    vez: usize,
    atraso: u32,
    indice: u32,
    mostrados: u32,
    /// Como a cadeia atual foi feita: espera a tela, rasga.
    modo: (bool, bool),
    hdr: bool,
    brilho: Option<DXGI_HDR_METADATA_HDR10>,
    refaz: bool,
}
// SAFETY: as interfaces daqui são nossas, de qualquer thread.
unsafe impl Send for Estado {}

fn area(janela: isize) -> (u32, u32) {
    let mut r = RECT::default();
    // SAFETY: a janela é do jogo.
    let _ = unsafe { GetClientRect(HWND(janela as *mut c_void), &mut r) };
    ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
}

fn quadro(d: &DXGI_SWAP_CHAIN_DESC1) -> Result<ID3D12Resource> {
    let mut usos = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    if d.BufferUsage.contains(DXGI_USAGE_UNORDERED_ACCESS) {
        usos |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    }
    let r = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: d.Width.into(), Height: d.Height, DepthOrArraySize: 1, MipLevels: 1, Format: d.Format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: usos, ..Default::default() };
    let h = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut q = None;
    // SAFETY: descrições completas.
    unsafe { criador::dispositivo().CreateCommittedResource(&h, D3D12_HEAP_FLAG_NONE, &r, D3D12_RESOURCE_STATE_COMMON, None, &mut q)? };
    q.ok_or(E_INVALIDARG.into())
}

/// A cadeia de uma janela, mostrada pela fila dada.
pub fn cria_tela(q: &ID3D12CommandQueue, janela: HWND, d: &DXGI_SWAP_CHAIN_DESC1) -> Result<IDXGISwapChain3> {
    if formato(d.Format.0 as u32, false).is_none() || d.BufferCount < 2 {
        return Err(DXGI_ERROR_INVALID_CALL.into());
    }
    let (b, janela, mut desc) = (&placa().base, janela.0 as isize, *d);
    if desc.Width == 0 || desc.Height == 0 {
        (desc.Width, desc.Height) = area(janela);
    }
    let familia = placa().filas[fila(q)?.qual()].familia;
    let quadro = quadro(&desc)?;
    // SAFETY: criações simples, soltas com a cadeia.
    let (pool, listas) = unsafe {
        let i = vk::CommandPoolCreateInfo::default().queue_family_index(familia).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        let pool = b.dev.create_command_pool(&i, None).map_err(erro_vk)?;
        (pool, b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(VOO as u32)).map_err(erro_vk)?)
    };
    let mut e = Estado { desc, quadro, tela: None, gerador: None, gera: larp_vk::quer_quadros(), pool, listas, valores: [0; VOO], vez: 0, atraso: VOO as u32, indice: 0, mostrados: 0, modo: (true, false), hdr: false, brilho: None, refaz: false };
    // Uma janela minimizada ganha a cadeia quando aparecer.
    let feita = e.abre(janela);
    let c: IDXGISwapChain4 = Cadeia { fila: q.clone(), janela, dentro: Mutex::new(e), presos: Presos::default() }.into();
    if let Err(x) = feita {
        eprintln!("larp-d3d: a tela fica para depois: {x}");
    }
    c.cast()
}

impl Estado {
    fn abre(&mut self, janela: isize) -> Result<()> {
        // SAFETY: o módulo é o do próprio processo.
        let modulo = unsafe { GetModuleHandleW(None)? }.0 as isize;
        let t = vk::Extent2D { width: self.desc.Width, height: self.desc.Height };
        // SAFETY: a janela é do jogo e vive mais que a cadeia.
        self.tela = Some(unsafe { Tela::da_janela(&placa().base, janela, modulo, t, self.modo.0) }.map_err(erro_r)?);
        // A primeira cadeia é só um começo: a certa vem com o modo do quadro.
        self.refaz = true;
        Ok(())
    }
    fn ajusta(&mut self) {
        let Some(t) = self.tela.as_mut() else { return };
        t.quer_formato = if self.hdr { vk::Format::A2B10G10R10_UNORM_PACK32 } else { formato(self.desc.Format.0 as u32, false).unwrap_or_default() };
        (t.hdr, t.rasga) = (self.hdr, self.modo.1);
    }
    /// O gerador pronto para o próximo quadro, se ele está ligado e a janela
    /// está à mostra.
    fn com_gerador(&mut self, janela: isize) -> Result<bool> {
        if self.gerador.as_ref().is_some_and(|g| self.refaz || g.acabou()) {
            let g = self.gerador.take().unwrap();
            self.gera = !g.quebrou();
            self.tela = Some(g.fecha());
            self.refaz = true;
        }
        if !self.gera || self.gerador.is_some() {
            return Ok(self.gera);
        }
        if self.tela.is_none() && self.abre(janela).is_err() {
            return Err(ESCONDIDA.into());
        }
        self.ajusta();
        match Gerador::novo(self.tela.take().unwrap(), vk::Extent2D { width: self.desc.Width, height: self.desc.Height }) {
            Ok(g) => {
                eprintln!("larp-d3d: gerador de quadros ligado, {}x{}", g.tamanho.width, g.tamanho.height);
                self.gerador = Some(g);
                self.refaz = false;
                self.manda_brilho();
            }
            Err((t, e)) => {
                (self.tela, self.refaz) = (Some(t), true);
                if e.contains("minimizada") {
                    return Err(ESCONDIDA.into());
                }
                eprintln!("larp-d3d: sem gerador de quadros: {e}");
                self.gera = false;
            }
        }
        Ok(self.gera)
    }
    fn renova(&mut self, f: &Fila) -> Result<()> {
        self.ajusta();
        let (p, Some(t)) = (placa(), self.tela.as_mut()) else { return Err(E_INVALIDARG.into()) };
        let quer = vk::Extent2D { width: self.desc.Width, height: self.desc.Height };
        // SAFETY: só esta cadeia usa as imagens, sempre na fila dela.
        unsafe { t.refaz_na(&p.base, &p.filas[f.qual()], quer, self.modo.0) }.map_err(erro_r)?;
        self.refaz = false;
        self.manda_brilho();
        Ok(())
    }
    fn manda_brilho(&self) {
        let (Some(d), Some(m), true) = (&placa().base.brilho, &self.brilho, self.hdr) else { return };
        let xy = |p: [u16; 2]| vk::XYColorEXT { x: f32::from(p[0]) / 50000., y: f32::from(p[1]) / 50000. };
        let m = vk::HdrMetadataEXT::default()
            .display_primary_red(xy(m.RedPrimary)).display_primary_green(xy(m.GreenPrimary)).display_primary_blue(xy(m.BluePrimary)).white_point(xy(m.WhitePoint))
            .max_luminance(m.MaxMasteringLuminance as f32).min_luminance(m.MinMasteringLuminance as f32 * 1e-4)
            .max_content_light_level(m.MaxContentLightLevel.into()).max_frame_average_light_level(m.MaxFrameAverageLightLevel.into());
        match (&self.gerador, &self.tela) {
            (Some(g), _) => g.com_tela(|t| t.brilho(d, &m)),
            (_, Some(t)) => t.brilho(d, &m),
            _ => {}
        }
    }

    /// Leva o quadro à tela. Falso quando não há onde mostrar.
    fn mostra(&mut self, janela: isize, f: &Fila) -> Result<bool> {
        let p = placa();
        match self.com_gerador(janela) {
            Ok(true) => return self.entrega(f),
            Ok(false) => {}
            Err(_) => return Ok(false),
        }
        if self.tela.is_none() && self.abre(janela).is_err() {
            return Ok(false);
        }
        let antes = (self.vez + VOO - (self.atraso as usize).clamp(1, VOO)) % VOO;
        f.espera(self.valores[antes])?;
        f.espera(self.valores[self.vez])?;
        let mut pega = None;
        for _ in 0..2 {
            if self.refaz && self.renova(f).is_err() {
                return Ok(false);
            }
            // SAFETY: o quadro de `VOO` atrás já terminou.
            match unsafe { self.tela.as_mut().unwrap().proxima() }.map_err(erro_r)? {
                Vez::Imagem(i, espera, sinal) => {
                    pega = Some((i, espera, sinal));
                    break;
                }
                Vez::Refazer => self.refaz = true,
            }
        }
        let Some((i, espera, sinal)) = pega else { return Ok(false) };
        let c = self.listas[self.vez];
        // SAFETY: a lista terminou, e a imagem é nossa até ser mostrada.
        unsafe { self.grava(c, self.tela.as_ref().unwrap().imagens[i as usize], self.tela.as_ref().unwrap().tamanho, L::PRESENT_SRC_KHR) }.map_err(erro_vk)?;
        self.valores[self.vez] = f.envia_nossa(c, (espera, 0), (sinal, 0))?;
        self.vez = (self.vez + 1) % VOO;
        let t = self.tela.as_ref().unwrap();
        // SAFETY: a lista deixa a imagem pronta para a tela.
        if !unsafe { t.mostra_na(&p.filas[f.qual()], i) }.map_err(erro_r)? && t.mudou(&p.base) {
            self.refaz = true;
        }
        Ok(true)
    }
    /// Deixa o quadro com o gerador, que o mostra na hora dele.
    fn entrega(&mut self, f: &Fila) -> Result<bool> {
        let antes = (self.vez + VOO - (self.atraso as usize).clamp(1, VOO)) % VOO;
        f.espera(self.valores[antes])?;
        f.espera(self.valores[self.vez])?;
        let g = self.gerador.as_mut().unwrap();
        let (tamanho, (imagem, espera, sinal), c) = (g.tamanho, g.proximo(), self.listas[self.vez]);
        // SAFETY: a lista terminou, e a placa espera a imagem ficar livre.
        unsafe { self.grava(c, imagem, tamanho, L::GENERAL) }.map_err(erro_vk)?;
        self.valores[self.vez] = f.envia_nossa(c, espera, sinal)?;
        self.vez = (self.vez + 1) % VOO;
        self.gerador.as_ref().unwrap().entrega();
        Ok(true)
    }
    /// Copia o quadro para `para`, que termina em `fim`.
    /// # Safety
    /// `c` não está em uso, e `para` está livre quando ela rodar.
    unsafe fn grava(&self, c: vk::CommandBuffer, para: vk::Image, tamanho: vk::Extent2D, fim: L) -> std::result::Result<(), vk::Result> {
        let d = &placa().base.dev;
        let Corpo::Imagem(q) = &criador::recurso(&self.quadro).corpo else { return Err(vk::Result::ERROR_UNKNOWN) };
        let de = vk::Extent2D { width: self.desc.Width, height: self.desc.Height };
        let faixa = vk::ImageSubresourceRange { aspect_mask: P::COLOR, level_count: 1, layer_count: 1, ..Default::default() };
        let muda = |a, b| vk::ImageMemoryBarrier2::default().image(para).subresource_range(faixa).old_layout(a).new_layout(b);
        let camada = vk::ImageSubresourceLayers { aspect_mask: P::COLOR, layer_count: 1, ..Default::default() };
        let ate = |e: vk::Extent2D| [vk::Offset3D::default(), vk::Offset3D { x: e.width as i32, y: e.height as i32, z: 1 }];
        let r = [vk::ImageBlit { src_subresource: camada, src_offsets: ate(de), dst_subresource: camada, dst_offsets: ate(tamanho) }];
        // SAFETY: a de quem chama.
        unsafe {
            d.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            let m = [vk::MemoryBarrier2::default().src_stage_mask(S::ALL_COMMANDS).src_access_mask(A::MEMORY_WRITE).dst_stage_mask(S::ALL_TRANSFER).dst_access_mask(A::TRANSFER_READ)];
            let v = [muda(L::UNDEFINED, L::TRANSFER_DST_OPTIMAL).src_stage_mask(S::ALL_COMMANDS).dst_stage_mask(S::ALL_TRANSFER).dst_access_mask(A::TRANSFER_WRITE)];
            d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&m).image_memory_barriers(&v));
            let filtro = if de == tamanho { vk::Filter::NEAREST } else { vk::Filter::LINEAR };
            d.cmd_blit_image(c, q.imagem, L::GENERAL, para, L::TRANSFER_DST_OPTIMAL, &r, filtro);
            // O próximo quadro usa a mesma imagem: espera esta leitura.
            let m = [vk::MemoryBarrier2::default().src_stage_mask(S::ALL_TRANSFER).dst_stage_mask(S::ALL_COMMANDS)];
            let v = [muda(L::TRANSFER_DST_OPTIMAL, fim).src_stage_mask(S::ALL_TRANSFER).src_access_mask(A::TRANSFER_WRITE).dst_stage_mask(S::ALL_COMMANDS)];
            d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&m).image_memory_barriers(&v));
            d.end_command_buffer(c)
        }
    }
    fn para(&self, f: &Fila) {
        let _ = f.espera(self.valores.into_iter().max().unwrap_or(0));
    }
}

impl Drop for Cadeia {
    fn drop(&mut self) {
        let (p, e) = (placa(), self.dentro.get_mut().unwrap());
        let Ok(f) = fila(&self.fila) else { return };
        e.para(f);
        // SAFETY: a placa terminou as nossas listas; a fila para antes de a
        // cadeia sair.
        unsafe {
            if let Some(t) = e.gerador.take().map(Gerador::fecha).or(e.tela.take()) {
                t.solta_na(&p.base, &p.filas[f.qual()]);
            }
            p.base.dev.destroy_command_pool(e.pool, None);
        }
    }
}

impl IDXGIObject_Impl for Cadeia_Impl {
    fn SetPrivateData(&self, g: *const GUID, n: u32, p: *const c_void) -> Result<()> {
        self.presos.bytes(g, n, p)
    }
    fn SetPrivateDataInterface(&self, g: *const GUID, i: Ref<IUnknown>) -> Result<()> {
        self.presos.interface(g, i)
    }
    fn GetPrivateData(&self, g: *const GUID, n: *mut u32, p: *mut c_void) -> Result<()> {
        self.presos.le(g, n, p)
    }
    fn GetParent(&self, _r: *const GUID, _p: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl IDXGIDeviceSubObject_Impl for Cadeia_Impl {
    fn GetDevice(&self, r: *const GUID, p: *mut *mut c_void) -> Result<()> {
        // SAFETY: o ponteiro é do jogo.
        unsafe { entrega(criador::dispositivo(), r, p) }
    }
}
impl IDXGISwapChain_Impl for Cadeia_Impl {
    fn Present(&self, espera: u32, f: DXGI_PRESENT) -> HRESULT {
        if f.contains(DXGI_PRESENT_TEST) {
            return S_OK;
        }
        let r = || {
            let mut e = self.dentro.lock().unwrap();
            let fila = fila(&self.fila)?;
            let modo = (espera != 0, espera == 0 && f.contains(DXGI_PRESENT_ALLOW_TEARING));
            if modo != e.modo {
                e.modo = modo;
                // O gerador tem o ritmo dele.
                e.refaz |= e.gerador.is_none();
            }
            // O que o jogo entregou roda mesmo sem janela onde mostrar.
            fila.despeja()?;
            let visto = e.mostra(self.janela, fila)?;
            e.indice = (e.indice + 1) % e.desc.BufferCount;
            e.mostrados += 1;
            Ok::<_, windows::core::Error>(visto)
        };
        match r() {
            Ok(true) => S_OK,
            Ok(false) => ESCONDIDA,
            Err(e) => {
                eprintln!("larp-d3d: Present: {e}");
                e.code()
            }
        }
    }
    fn GetBuffer(&self, i: u32, r: *const GUID, p: *mut *mut c_void) -> Result<()> {
        let e = self.dentro.lock().unwrap();
        if i >= e.desc.BufferCount {
            return Err(DXGI_ERROR_INVALID_CALL.into());
        }
        // SAFETY: o ponteiro é do jogo.
        unsafe { entrega(&e.quadro, r, p) }
    }
    fn SetFullscreenState(&self, sim: BOOL, _o: Ref<IDXGIOutput>) -> Result<()> {
        // A janela sem borda faz o mesmo, e é o que o jogo usa.
        if sim.as_bool() { Err(DXGI_ERROR_NOT_CURRENTLY_AVAILABLE.into()) } else { Ok(()) }
    }
    fn GetFullscreenState(&self, sim: *mut BOOL, o: OutRef<IDXGIOutput>) -> Result<()> {
        // SAFETY: ponteiro do jogo, ou nulo.
        unsafe { sim.as_mut() }.into_iter().for_each(|s| *s = false.into());
        if !o.is_null() {
            o.write(None)?;
        }
        Ok(())
    }
    fn GetDesc(&self) -> Result<DXGI_SWAP_CHAIN_DESC> {
        let d = self.dentro.lock().unwrap().desc;
        Ok(DXGI_SWAP_CHAIN_DESC { BufferDesc: DXGI_MODE_DESC { Width: d.Width, Height: d.Height, Format: d.Format, ..Default::default() }, SampleDesc: d.SampleDesc, BufferUsage: d.BufferUsage, BufferCount: d.BufferCount, OutputWindow: HWND(self.janela as *mut c_void), Windowed: true.into(), SwapEffect: d.SwapEffect, Flags: d.Flags })
    }
    fn ResizeBuffers(&self, n: u32, w: u32, h: u32, f: DXGI_FORMAT, flags: &DXGI_SWAP_CHAIN_FLAG) -> Result<()> {
        let mut e = self.dentro.lock().unwrap();
        let mut d = e.desc;
        let (lw, lh) = area(self.janela);
        (d.Width, d.Height) = (if w == 0 { lw } else { w }, if h == 0 { lh } else { h });
        d.BufferCount = if n == 0 { d.BufferCount } else { n };
        d.Format = if f == DXGI_FORMAT_UNKNOWN { d.Format } else { f };
        d.Flags = flags.0 as u32;
        if formato(d.Format.0 as u32, false).is_none() {
            return Err(DXGI_ERROR_INVALID_CALL.into());
        }
        if (d.Width, d.Height, d.Format) != (e.desc.Width, e.desc.Height, e.desc.Format) {
            e.para(fila(&self.fila)?);
            e.quadro = quadro(&d)?;
            e.refaz = true;
        }
        e.desc = d;
        e.indice = 0;
        Ok(())
    }
    fn ResizeTarget(&self, _m: *const DXGI_MODE_DESC) -> Result<()> {
        Ok(())
    }
    fn GetContainingOutput(&self) -> Result<IDXGIOutput> {
        Err(E_NOTIMPL.into())
    }
    fn GetFrameStatistics(&self, _s: *mut DXGI_FRAME_STATISTICS) -> Result<()> {
        Err(DXGI_ERROR_FRAME_STATISTICS_DISJOINT.into())
    }
    fn GetLastPresentCount(&self) -> Result<u32> {
        Ok(self.dentro.lock().unwrap().mostrados)
    }
}
impl IDXGISwapChain1_Impl for Cadeia_Impl {
    fn GetDesc1(&self) -> Result<DXGI_SWAP_CHAIN_DESC1> {
        Ok(self.dentro.lock().unwrap().desc)
    }
    fn GetFullscreenDesc(&self) -> Result<DXGI_SWAP_CHAIN_FULLSCREEN_DESC> {
        Ok(DXGI_SWAP_CHAIN_FULLSCREEN_DESC { Windowed: true.into(), ..Default::default() })
    }
    fn GetHwnd(&self) -> Result<HWND> {
        Ok(HWND(self.janela as *mut c_void))
    }
    fn GetCoreWindow(&self, _r: *const GUID, _p: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Present1(&self, n: u32, f: DXGI_PRESENT, _p: *const DXGI_PRESENT_PARAMETERS) -> HRESULT {
        self.Present(n, f)
    }
    fn IsTemporaryMonoSupported(&self) -> BOOL {
        false.into()
    }
    fn GetRestrictToOutput(&self) -> Result<IDXGIOutput> {
        Err(E_NOTIMPL.into())
    }
    fn SetBackgroundColor(&self, _c: *const DXGI_RGBA) -> Result<()> {
        Ok(())
    }
    fn GetBackgroundColor(&self) -> Result<DXGI_RGBA> {
        Ok(DXGI_RGBA::default())
    }
    fn SetRotation(&self, _r: DXGI_MODE_ROTATION) -> Result<()> {
        Err(DXGI_ERROR_INVALID_CALL.into())
    }
    fn GetRotation(&self) -> Result<DXGI_MODE_ROTATION> {
        Ok(DXGI_MODE_ROTATION_IDENTITY)
    }
}
impl IDXGISwapChain2_Impl for Cadeia_Impl {
    fn SetSourceSize(&self, _w: u32, _h: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetSourceSize(&self, w: *mut u32, h: *mut u32) -> Result<()> {
        let d = self.dentro.lock().unwrap().desc;
        // SAFETY: ponteiros do jogo, ou nulos.
        unsafe {
            w.as_mut().into_iter().for_each(|w| *w = d.Width);
            h.as_mut().into_iter().for_each(|h| *h = d.Height);
        }
        Ok(())
    }
    fn SetMaximumFrameLatency(&self, n: u32) -> Result<()> {
        self.dentro.lock().unwrap().atraso = n;
        Ok(())
    }
    fn GetMaximumFrameLatency(&self) -> Result<u32> {
        Ok(self.dentro.lock().unwrap().atraso)
    }
    fn GetFrameLatencyWaitableObject(&self) -> HANDLE {
        HANDLE::default()
    }
    fn SetMatrixTransform(&self, _m: *const DXGI_MATRIX_3X2_F) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetMatrixTransform(&self, _m: *mut DXGI_MATRIX_3X2_F) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl IDXGISwapChain3_Impl for Cadeia_Impl {
    fn GetCurrentBackBufferIndex(&self) -> u32 {
        self.dentro.lock().unwrap().indice
    }
    fn CheckColorSpaceSupport(&self, c: DXGI_COLOR_SPACE_TYPE) -> Result<u32> {
        let sim = match c {
            DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709 => true,
            DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 => {
                let (e, b) = (self.dentro.lock().unwrap(), &placa().base);
                e.gerador.as_ref().map_or_else(|| e.tela.as_ref().is_some_and(|t| t.tem_hdr(b)), |g| g.com_tela(|t| t.tem_hdr(b)))
            },
            _ => false,
        };
        Ok(if sim { DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG_PRESENT.0 as u32 } else { 0 })
    }
    fn SetColorSpace1(&self, c: DXGI_COLOR_SPACE_TYPE) -> Result<()> {
        if self.CheckColorSpaceSupport(c)? == 0 {
            return Err(DXGI_ERROR_INVALID_CALL.into());
        }
        let (mut e, hdr) = (self.dentro.lock().unwrap(), c == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
        e.refaz |= e.hdr != hdr;
        e.hdr = hdr;
        Ok(())
    }
    fn ResizeBuffers1(&self, n: u32, w: u32, h: u32, f: DXGI_FORMAT, flags: &DXGI_SWAP_CHAIN_FLAG, _nos: *const u32, _filas: *const Option<IUnknown>) -> Result<()> {
        self.ResizeBuffers(n, w, h, f, flags)
    }
}
impl IDXGISwapChain4_Impl for Cadeia_Impl {
    fn SetHDRMetaData(&self, t: DXGI_HDR_METADATA_TYPE, n: u32, p: *const c_void) -> Result<()> {
        let mut e = self.dentro.lock().unwrap();
        e.brilho = match t {
            DXGI_HDR_METADATA_TYPE_NONE => None,
            // SAFETY: o tipo e o tamanho dizem o que há em `p`.
            DXGI_HDR_METADATA_TYPE_HDR10 if n as usize == size_of::<DXGI_HDR_METADATA_HDR10>() && !p.is_null() => Some(unsafe { p.cast::<DXGI_HDR_METADATA_HDR10>().read_unaligned() }),
            _ => return Err(E_INVALIDARG.into()),
        };
        e.manda_brilho();
        Ok(())
    }
}
