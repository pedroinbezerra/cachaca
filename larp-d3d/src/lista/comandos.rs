//! A lista de comandos do jogo, gravada direto no Vulkan.
use super::{alocador::{Piscina, alocador}, barreiras::{self, COPIA_ESCREVE, RAIOS_ESCREVE, RAIOS_LE, TUDO}, copias, extras, falta, qual_fila};
use crate::{comum::*, criador, criador::objeto::*};
use ash::vk::{self, AccessFlags2 as A, Handle, ImageAspectFlags as P, PipelineStageFlags2 as S};
use larp_vk::{lista::{Alvos, Limpo, Lista}, raios::Medida, raiz::{Param, Raiz, TODOS}};
use std::{cell::UnsafeCell, ffi::c_void, sync::OnceLock};
use windows::{
    Win32::{Foundation::{E_FAIL, E_INVALIDARG, RECT}, Graphics::{Direct3D::*, Direct3D12::*, Dxgi::Common::*}},
    core::{BOOL, GUID, IUnknown, Interface, PCWSTR, Ref, Result, implement},
};

#[implement(ID3D12GraphicsCommandList7)]
pub struct Comandos {
    dentro: UnsafeCell<Estado>,
    tipo: D3D12_COMMAND_LIST_TYPE,
    qual: usize,
    presos: Presos,
}
filho!(Comandos_Impl);

/// Um heap do jogo: onde começam os handles, o passo e quantos.
#[derive(Clone, Copy, Default)]
struct Tabela {
    base: u64,
    passo: u64,
    quantos: u64,
    endereco: u64,
}

struct Estado {
    l: Lista<'static>,
    aberta: bool,
    /// Alguma gravação falhou: `Close` diz.
    ruim: bool,
    aloc: Option<ID3D12CommandAllocator>,
    /// As consultas usadas aqui, zeradas numa lista que roda antes desta.
    usadas: Vec<(vk::QueryPool, u32, u32)>,
    zera: Option<vk::CommandBuffer>,
    heaps: [Tabela; 2],
    topo: Option<vk::PrimitiveTopology>,
    corta: bool,
    indices: Option<D3D12_INDEX_BUFFER_VIEW>,
    vertices: [D3D12_VERTEX_BUFFER_VIEW; 32],
}

pub fn nova(tipo: D3D12_COMMAND_LIST_TYPE, a: Option<&ID3D12CommandAllocator>) -> Result<ID3D12GraphicsCommandList7> {
    let e = Estado { l: Lista::nova(&placa().base), aberta: false, ruim: false, aloc: None, usadas: vec![], zera: None, heaps: Default::default(), topo: None, corta: false, indices: None, vertices: [D3D12_VERTEX_BUFFER_VIEW::default(); 32] };
    let c = Comandos { dentro: UnsafeCell::new(e), tipo, qual: qual_fila(tipo), presos: Presos::default() };
    if let Some(a) = a {
        c.abre(a)?;
    }
    Ok(c.into())
}
/// A lista fechada, e a que zera as consultas dela.
pub fn prontas(l: &ID3D12CommandList) -> Option<(Option<vk::CommandBuffer>, vk::CommandBuffer)> {
    let e = l.cast_object_ref::<Comandos>().ok()?.e();
    (!e.aberta && !e.ruim && e.l.c != vk::CommandBuffer::null()).then_some((e.zera, e.l.c))
}

/// Ver `copias::regioes`.
pub fn copia_regioes(l: &ID3D12GraphicsCommandList, para: &ID3D12Resource, de: &ID3D12Resource, r: &[vk::BufferCopy]) -> Result<()> {
    copias::regioes(l.cast_object_ref::<Comandos>()?.l(), criador::recurso(para), criador::recurso(de), r);
    Ok(())
}

/// Uma ampliação do DLSS nesta lista. Com outro `molde`, cria o recurso antes
/// e o devolve em `d`; o antigo tem de viver até as listas dele rodarem.
/// # Safety
/// O NGX está ligado e os recursos vivem até a lista rodar.
pub unsafe fn dlss(l: &ID3D12GraphicsCommandList, d: &mut Option<std::sync::Arc<larp_vk::dlss::Dlss>>, molde: larp_vk::dlss::Molde, q: &larp_vk::dlss::Quadro) -> std::result::Result<(), String> {
    let l = l.cast_object_ref::<Comandos>().map_err(|e| e.to_string())?.l();
    // SAFETY: a de quem chama.
    unsafe {
        let feito = match d {
            Some(x) if x.molde == molde => x,
            _ => d.insert(std::sync::Arc::new(larp_vk::dlss::Dlss::novo(l, molde)?)),
        };
        feito.amplia(l, q)
    }
}

/// Ver `copias::sobe`.
pub fn sobe_textura(l: &ID3D12GraphicsCommandList, para: &ID3D12Resource, de: &ID3D12Resource, lugares: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)]) -> Result<bool> {
    Ok(copias::sobe(l.cast_object_ref::<Comandos>()?.l(), criador::recurso(para), criador::recurso(de), lugares))
}

impl Comandos {
    /// Uma lista é de uma thread por vez, como no original.
    #[allow(clippy::mut_from_ref)]
    fn e(&self) -> &mut Estado {
        // SAFETY: o jogo grava cada lista de uma thread só, e nenhum método
        // daqui chama outro com a referência ainda em uso.
        unsafe { &mut *self.dentro.get() }
    }
    fn l(&self) -> &mut Lista<'static> {
        &mut self.e().l
    }
    fn abre(&self, a: &ID3D12CommandAllocator) -> Result<()> {
        let (e, dono) = (self.e(), alocador(a)?);
        if e.aberta {
            return Err(E_FAIL.into());
        }
        if dono.qual != self.qual {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: o alocador é desta lista enquanto ela grava.
        unsafe { e.l.comeca(dono.piscina().proximo()?, self.qual == 0, vk::CommandBufferUsageFlags::empty()) }.map_err(erro_r)?;
        e.aloc = Some(a.clone());
        (e.aberta, e.ruim, e.zera) = (true, false, None);
        e.usadas.clear();
        (e.heaps, e.topo, e.corta, e.indices) = (Default::default(), None, false, None);
        e.vertices = [D3D12_VERTEX_BUFFER_VIEW::default(); 32];
        if self.qual == 0 {
            // Um buffer que o pipeline espera e o jogo não pôs lê zeros.
            // SAFETY: a lista está aberta; `null_descriptor` está ligado.
            unsafe { e.l.vertices(0, &[vk::Buffer::null(); 32], &[0; 32], &[0; 32], &[0; 32]) };
        }
        if self.qual != 2 {
            e.l.heaps(extras().vazias);
        }
        Ok(())
    }
}

fn buffer(r: Ref<ID3D12Resource>) -> Option<vk::Buffer> {
    match criador::recurso(r.as_ref()?).corpo {
        Corpo::Buffer { buffer, .. } => Some(buffer),
        _ => None,
    }
}
fn endereco(r: &Ref<ID3D12Resource>) -> u64 {
    match r.as_ref().map(|r| &criador::recurso(r).corpo) {
        Some(Corpo::Buffer { endereco, .. }) => *endereco,
        _ => 0,
    }
}
/// # Safety
/// `p`, se não nulo, tem `n` valores.
unsafe fn vista<'a, T>(p: *const T, n: u32) -> &'a [T] {
    // SAFETY: a de quem chama.
    if p.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(p, n as usize) } }
}
fn area(r: &RECT) -> vk::Rect2D {
    let (x, y) = (r.left.max(0), r.top.max(0));
    vk::Rect2D { offset: vk::Offset2D { x, y }, extent: vk::Extent2D { width: (r.right - x).max(0) as u32, height: (r.bottom - y).max(0) as u32 } }
}
/// As áreas de uma limpeza, dentro do alvo; nada para o alvo inteiro.
fn areas<'a>(r: &[RECT], t: vk::Extent2D, em: &'a mut Vec<vk::Rect2D>) -> Option<&'a [vk::Rect2D]> {
    if r.is_empty() {
        return None;
    }
    let dentro = |r: &RECT| area(&RECT { left: r.left, top: r.top, right: r.right.min(t.width as i32), bottom: r.bottom.min(t.height as i32) });
    em.extend(r.iter().map(dentro).filter(|a| a.extent.width != 0 && a.extent.height != 0));
    match &em[..] {
        [a] if a.offset == vk::Offset2D::default() && a.extent == t => None,
        _ => Some(em),
    }
}
/// A cor no tipo do alvo: inteiros não passam por ponto flutuante.
fn cor(f: vk::Format, c: [f32; 4]) -> vk::ClearColorValue {
    match f.as_raw() {
        13 | 20 | 41 | 48 | 55 | 62 | 68 | 74 | 81 | 88 | 95 | 98 | 101 | 104 | 107 => vk::ClearColorValue { uint32: c.map(|x| x as u32) },
        14 | 21 | 42 | 49 | 56 | 63 | 69 | 75 | 82 | 89 | 96 | 99 | 102 | 105 | 108 => vk::ClearColorValue { int32: c.map(|x| x as i32) },
        _ => vk::ClearColorValue { float32: c },
    }
}
fn limpo(a: &Alvo, partes: P) -> Limpo {
    Limpo { view: a.view, id: a.imagem.as_raw(), partes, tamanho: a.tamanho, camadas: a.faixa.layer_count.max(1) }
}

/// O shader que apaga os registros além da conta.
fn contador() -> Option<&'static (Raiz, vk::PipelineLayout, vk::Pipeline)> {
    static C: OnceLock<Option<(Raiz, vk::PipelineLayout, vk::Pipeline)>> = OnceLock::new();
    C.get_or_init(|| {
        let e = |classe, reg| (TODOS, Param::Endereco { classe, reg, espaco: 0 });
        let r = Raiz::nova(vec![e('t', 0), e('t', 1), e('u', 0), (TODOS, Param::Constantes { reg: 0, espaco: 0, palavras: 2 })], vec![]).ok()?;
        let b = &placa().base;
        // SAFETY: vivem com o processo; o SPIR-V sai do conversor.
        unsafe {
            let l = r.layout(b).ok()?;
            let s = larp_vk::shader::converte(include_bytes!("indireto.dxil"), &r, &[]).ok()?;
            let p = b.compute(larp_vk::binario::Origem::Compila, &s, l).ok()?;
            Some((r, l, p))
        }
    })
    .as_ref()
}

impl Estado {
    fn piscina(&self) -> &mut Piscina {
        // SAFETY: a lista está aberta: o alocador é dela.
        unsafe { self.aloc.as_ref().and_then(|a| alocador(a).ok()).expect("lista aberta").piscina() }
    }
    /// Tudo o que um desenho precisa já veio.
    fn desenha(&mut self) -> bool {
        self.l.pronta(false)
    }
    /// A consulta vai ser escrita: antes disso ela é zerada, fora daqui na
    /// primeira vez, e na própria lista se já foi usada nela.
    fn zera(&mut self, q: vk::QueryPool, i: u32) {
        if self.usadas.iter().any(|u| u.0 == q && (u.1..u.2).contains(&i)) {
            let (d, c) = self.l.crua();
            // SAFETY: fora de um passe; a consulta é do jogo.
            unsafe { d.cmd_reset_query_pool(c, q, i, 1) };
            return;
        }
        match self.usadas.iter_mut().find(|u| u.0 == q && (u.2 == i || u.1 == i + 1)) {
            Some(u) => *u = (q, u.1.min(i), u.2.max(i + 1)),
            None => self.usadas.push((q, i, i + 1)),
        }
    }
    fn fecha(&mut self) -> Result<()> {
        // SAFETY: a lista está aberta.
        unsafe { self.l.termina() }.map_err(erro_r)?;
        if !self.usadas.is_empty() {
            let (c, d) = (self.piscina().proximo()?, &placa().base.dev);
            // SAFETY: `c` é nova neste alocador.
            unsafe {
                d.begin_command_buffer(c, &Default::default()).map_err(erro_vk)?;
                self.usadas.iter().for_each(|u| d.cmd_reset_query_pool(c, u.0, u.1, u.2 - u.1));
                d.end_command_buffer(c).map_err(erro_vk)?;
            }
            self.zera = Some(c);
        }
        Ok(())
    }
    fn tabela(&mut self, compute: bool, param: u32, h: u64) {
        let acha = |t: &&Tabela| h >= t.base && h < t.base + t.quantos * t.passo;
        if let Some(t) = self.heaps.iter().find(acha) {
            self.l.tabela(compute, param, ((h - t.base) / t.passo) as u32);
        }
    }
    /// Os tamanhos compactados das estruturas, em `para`.
    fn tamanhos(&mut self, para: u64, de: &[u64]) -> Result<()> {
        let (Some((b, mut em)), tipo) = (criador::buffer_em(para), vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR) else { return Ok(()) };
        let mut v = Vec::with_capacity(de.len());
        v.extend(de.iter().filter_map(|&a| criador::estrutura_em(a)));
        if v.len() != de.len() {
            return Err(E_INVALIDARG.into());
        }
        let mut resto = &v[..];
        // O destino estava em uso por shaders.
        self.l.barreira((S::COMPUTE_SHADER | S::ACCELERATION_STRUCTURE_BUILD_KHR, A::SHADER_WRITE), COPIA_ESCREVE);
        while !resto.is_empty() {
            let (q, i, n) = self.piscina().tamanhos(resto.len() as u32)?;
            let (d, c) = self.l.crua();
            // SAFETY: consultas só desta lista, e estruturas vivas do jogo.
            unsafe {
                d.cmd_reset_query_pool(c, q, i, n);
                placa().base.raios.cmd_write_acceleration_structures_properties(c, &resto[..n as usize], tipo, q, i);
                d.cmd_copy_query_pool_results(c, q, i, n, b, em, 8, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT);
            }
            resto = &resto[n as usize..];
            em += u64::from(n) * 8;
        }
        self.l.barreira(COPIA_ESCREVE, TUDO);
        Ok(())
    }
    /// Um dispatch indireto com conta: os registros passam pelo nosso shader.
    fn computa_contada(&mut self, a: u64, n: u64, max: u32, passo: u32) -> Result<()> {
        let (r, layout, p) = contador().ok_or(windows::core::Error::from(E_FAIL))?;
        let (b, em, e) = self.piscina().rascunho(u64::from(max) * 12)?;
        let (le, escreve) = ((S::DRAW_INDIRECT, A::INDIRECT_COMMAND_READ), (S::COMPUTE_SHADER, A::SHADER_READ | A::SHADER_WRITE));
        self.l.fecha_passe();
        self.l.barreira(le, (S::COMPUTE_SHADER, A::SHADER_READ));
        let mut w = [0u32; 8];
        for (k, x) in [a, n, e].into_iter().enumerate() {
            let o = r.onde[k] as usize;
            (w[o], w[o + 1]) = (x as u32, (x >> 32) as u32);
        }
        (w[6], w[7]) = (passo, max);
        // SAFETY: o pipeline é deste layout; os endereços são vivos.
        unsafe {
            self.l.computa_nossa(*p, *layout, &w, max.div_ceil(32));
            self.l.barreira(escreve, le);
            (0..max).for_each(|i| self.l.computa_indireto(b, em + u64::from(i) * 12));
        }
        Ok(())
    }
    fn guarda(&mut self, r: Result<()>) {
        if let Err(e) = r {
            eprintln!("larp-d3d: na lista: {e}");
            self.ruim = true;
        }
    }
}

impl ID3D12CommandList_Impl for Comandos_Impl {
    fn GetType(&self) -> D3D12_COMMAND_LIST_TYPE {
        self.tipo
    }
}
impl ID3D12GraphicsCommandList_Impl for Comandos_Impl {
    fn Close(&self) -> Result<()> {
        let e = self.e();
        if !e.aberta {
            return Err(E_FAIL.into());
        }
        e.aberta = false;
        let r = e.fecha();
        e.ruim |= r.is_err();
        r?;
        if e.ruim { Err(E_FAIL.into()) } else { Ok(()) }
    }
    fn Reset(&self, a: Ref<ID3D12CommandAllocator>, p: Ref<ID3D12PipelineState>) -> Result<()> {
        self.abre(a.ok()?)?;
        if p.is_some() {
            self.SetPipelineState(p);
        }
        Ok(())
    }
    fn ClearState(&self, _p: Ref<ID3D12PipelineState>) {
        falta("ClearState");
    }
    fn DrawInstanced(&self, n: u32, copias: u32, v0: u32, c0: u32) {
        let e = self.e();
        if e.desenha() {
            // SAFETY: pipeline e assinatura estão postos.
            unsafe { e.l.desenha(n, copias, v0, c0) };
        }
    }
    fn DrawIndexedInstanced(&self, n: u32, copias: u32, i0: u32, v0: i32, c0: u32) {
        let e = self.e();
        if e.indices.is_some() && e.desenha() {
            // SAFETY: pipeline, assinatura e índices estão postos.
            unsafe { e.l.desenha_indices(n, copias, i0, v0, c0) };
        }
    }
    fn Dispatch(&self, x: u32, y: u32, z: u32) {
        let l = self.l();
        if l.pronta(true) {
            // SAFETY: pipeline e assinatura estão postos.
            unsafe { l.computa(x, y, z) };
        }
    }
    fn CopyBufferRegion(&self, para: Ref<ID3D12Resource>, em: u64, de: Ref<ID3D12Resource>, ini: u64, n: u64) {
        if let (Some(p), Some(d)) = (para.as_ref(), de.as_ref()) {
            copias::de_buffer(self.l(), criador::recurso(p), em, criador::recurso(d), ini, n);
        }
    }
    fn CopyTextureRegion(&self, para: *const D3D12_TEXTURE_COPY_LOCATION, x: u32, y: u32, z: u32, de: *const D3D12_TEXTURE_COPY_LOCATION, b: *const D3D12_BOX) {
        // SAFETY: ponteiros do jogo.
        unsafe { copias::regiao(self.l(), &*para, [x, y, z], &*de, b.as_ref()) };
    }
    fn CopyResource(&self, para: Ref<ID3D12Resource>, de: Ref<ID3D12Resource>) {
        if let (Some(p), Some(d)) = (para.as_ref(), de.as_ref()) {
            copias::inteiro(self.l(), criador::recurso(p), criador::recurso(d));
        }
    }
    fn CopyTiles(&self, _r: Ref<ID3D12Resource>, _de: *const D3D12_TILED_RESOURCE_COORDINATE, _n: *const D3D12_TILE_REGION_SIZE, _b: Ref<ID3D12Resource>, _em: u64, _f: D3D12_TILE_COPY_FLAGS) {
        falta("CopyTiles");
    }
    fn ResolveSubresource(&self, para: Ref<ID3D12Resource>, sp: u32, de: Ref<ID3D12Resource>, sd: u32, f: DXGI_FORMAT) {
        self.ResolveSubresourceRegion(para, sp, 0, 0, de, sd, std::ptr::null(), f, D3D12_RESOLVE_MODE_AVERAGE);
    }
    fn IASetPrimitiveTopology(&self, t: D3D_PRIMITIVE_TOPOLOGY) {
        use vk::PrimitiveTopology as T;
        let e = self.e();
        e.topo = match t {
            D3D_PRIMITIVE_TOPOLOGY_POINTLIST => Some(T::POINT_LIST),
            D3D_PRIMITIVE_TOPOLOGY_LINELIST => Some(T::LINE_LIST),
            D3D_PRIMITIVE_TOPOLOGY_LINESTRIP => Some(T::LINE_STRIP),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST => Some(T::TRIANGLE_LIST),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP => Some(T::TRIANGLE_STRIP),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLEFAN => Some(T::TRIANGLE_FAN),
            D3D_PRIMITIVE_TOPOLOGY_LINELIST_ADJ => Some(T::LINE_LIST_WITH_ADJACENCY),
            D3D_PRIMITIVE_TOPOLOGY_LINESTRIP_ADJ => Some(T::LINE_STRIP_WITH_ADJACENCY),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST_ADJ => Some(T::TRIANGLE_LIST_WITH_ADJACENCY),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP_ADJ => Some(T::TRIANGLE_STRIP_WITH_ADJACENCY),
            t if t.0 >= 33 => Some(T::PATCH_LIST),
            _ => None,
        };
        if let Some(t) = e.topo {
            e.l.topologia(t, e.corta);
        }
    }
    fn RSSetViewports(&self, n: u32, p: *const D3D12_VIEWPORT) {
        let mut v = [vk::Viewport::default(); 16];
        // SAFETY: `n` viewports do jogo.
        let q = unsafe { vista(p, n.min(16)) };
        for (v, q) in v.iter_mut().zip(q) {
            *v = vk::Viewport { x: q.TopLeftX, y: q.TopLeftY, width: q.Width, height: q.Height, min_depth: q.MinDepth, max_depth: q.MaxDepth };
        }
        self.l().vistas(&v[..q.len()]);
    }
    fn RSSetScissorRects(&self, n: u32, p: *const RECT) {
        let mut v = [vk::Rect2D::default(); 16];
        // SAFETY: `n` recortes do jogo.
        let q = unsafe { vista(p, n.min(16)) };
        v.iter_mut().zip(q).for_each(|(v, q)| *v = area(q));
        self.l().recortes(&v[..q.len()]);
    }
    fn OMSetBlendFactor(&self, p: *const f32) {
        // SAFETY: quatro valores do jogo; nulo quer dizer um.
        let v = unsafe { p.cast::<[f32; 4]>().as_ref() }.copied().unwrap_or([1.; 4]);
        self.l().mistura(v);
    }
    fn OMSetStencilRef(&self, v: u32) {
        self.l().estencil(v);
    }
    fn SetPipelineState(&self, p: Ref<ID3D12PipelineState>) {
        let Some(p) = p.as_ref().map(criador::pipeline) else { return };
        let e = self.e();
        // SAFETY: o jogo põe a assinatura do pipeline antes de usá-lo.
        unsafe { e.l.pipeline(p.compute, p.pipeline) };
        if !p.compute {
            e.l.de_malha(p.malha);
            e.corta = p.corta_faixa;
            if let Some(t) = e.topo {
                e.l.topologia(t, e.corta);
            }
        }
    }
    fn ResourceBarrier(&self, n: u32, p: *const D3D12_RESOURCE_BARRIER) {
        // SAFETY: `n` barreiras do jogo.
        unsafe { barreiras::antigas(self.l(), self.qual, vista(p, n)) };
    }
    fn ExecuteBundle(&self, _l: Ref<ID3D12GraphicsCommandList>) {
        falta("ExecuteBundle");
    }
    fn SetDescriptorHeaps(&self, n: u32, p: *const Option<ID3D12DescriptorHeap>) {
        let e = self.e();
        e.heaps = Default::default();
        // SAFETY: `n` heaps do jogo.
        for h in unsafe { vista(p, n) }.iter().flatten().map(criador::heap_visivel) {
            e.heaps[usize::from(h.samplers)] = Tabela { base: h.base_gpu, passo: h.passo.max(1), quantos: h.quantos.into(), endereco: h.endereco };
        }
        let vazias = extras().vazias;
        e.l.heaps(std::array::from_fn(|i| if e.heaps[i].endereco != 0 { e.heaps[i].endereco } else { vazias[i] }));
    }
    fn SetComputeRootSignature(&self, a: Ref<ID3D12RootSignature>) {
        if let Some(a) = a.as_ref().map(criador::assinatura) {
            self.l().raiz(true, a.raiz, a.layout);
        }
    }
    fn SetGraphicsRootSignature(&self, a: Ref<ID3D12RootSignature>) {
        if let Some(a) = a.as_ref().map(criador::assinatura) {
            self.l().raiz(false, a.raiz, a.layout);
        }
    }
    fn SetComputeRootDescriptorTable(&self, i: u32, h: &D3D12_GPU_DESCRIPTOR_HANDLE) {
        self.e().tabela(true, i, h.ptr);
    }
    fn SetGraphicsRootDescriptorTable(&self, i: u32, h: &D3D12_GPU_DESCRIPTOR_HANDLE) {
        self.e().tabela(false, i, h.ptr);
    }
    fn SetComputeRoot32BitConstant(&self, i: u32, v: u32, em: u32) {
        self.l().constantes(true, i, em, &[v]);
    }
    fn SetGraphicsRoot32BitConstant(&self, i: u32, v: u32, em: u32) {
        self.l().constantes(false, i, em, &[v]);
    }
    fn SetComputeRoot32BitConstants(&self, i: u32, n: u32, p: *const c_void, em: u32) {
        // SAFETY: `n` palavras do jogo.
        self.l().constantes(true, i, em, unsafe { vista(p.cast(), n) });
    }
    fn SetGraphicsRoot32BitConstants(&self, i: u32, n: u32, p: *const c_void, em: u32) {
        // SAFETY: `n` palavras do jogo.
        self.l().constantes(false, i, em, unsafe { vista(p.cast(), n) });
    }
    fn SetComputeRootConstantBufferView(&self, i: u32, e: u64) {
        self.l().endereco(true, i, e);
    }
    fn SetGraphicsRootConstantBufferView(&self, i: u32, e: u64) {
        self.l().endereco(false, i, e);
    }
    fn SetComputeRootShaderResourceView(&self, i: u32, e: u64) {
        self.l().endereco(true, i, e);
    }
    fn SetGraphicsRootShaderResourceView(&self, i: u32, e: u64) {
        self.l().endereco(false, i, e);
    }
    fn SetComputeRootUnorderedAccessView(&self, i: u32, e: u64) {
        self.l().endereco(true, i, e);
    }
    fn SetGraphicsRootUnorderedAccessView(&self, i: u32, e: u64) {
        self.l().endereco(false, i, e);
    }
    fn IASetIndexBuffer(&self, p: *const D3D12_INDEX_BUFFER_VIEW) {
        let e = self.e();
        // SAFETY: do jogo, ou nulo.
        let v = unsafe { p.as_ref() }.filter(|v| v.BufferLocation != 0 && v.SizeInBytes != 0).copied();
        if v == e.indices {
            return;
        }
        e.indices = None;
        let Some((v, (b, em))) = v.and_then(|v| Some((v, criador::buffer_em(v.BufferLocation)?))) else { return };
        let (tipo, n) = if v.Format == DXGI_FORMAT_R16_UINT { (vk::IndexType::UINT16, 2) } else { (vk::IndexType::UINT32, 4) };
        e.indices = Some(v);
        // SAFETY: o buffer vive até a lista rodar.
        unsafe { extras().indices.cmd_bind_index_buffer2(e.l.solta().1, b, em, u64::from(v.SizeInBytes / n * n), tipo) };
    }
    fn IASetVertexBuffers(&self, de: u32, n: u32, p: *const D3D12_VERTEX_BUFFER_VIEW) {
        let e = self.e();
        let (de, n) = (de.min(32) as usize, n.min(32 - de.min(32)) as usize);
        static NENHUMA: [D3D12_VERTEX_BUFFER_VIEW; 32] = [D3D12_VERTEX_BUFFER_VIEW { BufferLocation: 0, SizeInBytes: 0, StrideInBytes: 0 }; 32];
        // SAFETY: `n` vistas do jogo; nulo tira todas.
        let v = match unsafe { vista(p, n as u32) } {
            [] => &NENHUMA[..n],
            q => q,
        };
        if n == 0 || e.vertices[de..de + n] == *v {
            return;
        }
        e.vertices[de..de + n].copy_from_slice(v);
        let (mut b, mut em, mut tam, mut passo) = ([vk::Buffer::null(); 32], [0; 32], [0; 32], [0; 32]);
        for (i, v) in v.iter().enumerate().filter(|x| x.1.BufferLocation != 0 && x.1.SizeInBytes != 0) {
            if let Some(a) = criador::buffer_em(v.BufferLocation) {
                (b[i], em[i], tam[i], passo[i]) = (a.0, a.1, v.SizeInBytes.into(), v.StrideInBytes.into());
            }
        }
        // SAFETY: os buffers vivem até a lista rodar.
        unsafe { e.l.vertices(de as u32, &b[..n], &em[..n], &tam[..n], &passo[..n]) };
    }
    fn SOSetTargets(&self, _i: u32, _n: u32, _p: *const D3D12_STREAM_OUTPUT_BUFFER_VIEW) {
        falta("SOSetTargets");
    }
    fn OMSetRenderTargets(&self, n: u32, p: *const D3D12_CPU_DESCRIPTOR_HANDLE, juntos: BOOL, fundo: *const D3D12_CPU_DESCRIPTOR_HANDLE) {
        let n = n.min(8) as usize;
        let (mut a, mut ids) = (Alvos { quantos: n, tamanho: vk::Extent2D { width: u32::MAX, height: u32::MAX }, ..Default::default() }, [0; 9]);
        let mut camadas = u32::MAX;
        let mut soma = |a: &mut Alvos, x: &Alvo| {
            a.tamanho = vk::Extent2D { width: a.tamanho.width.min(x.tamanho.width), height: a.tamanho.height.min(x.tamanho.height) };
            camadas = camadas.min(x.faixa.layer_count.max(1));
        };
        // SAFETY: handles do jogo, de heaps vivos.
        unsafe {
            for i in 0..if p.is_null() { 0 } else { n } {
                let h = if juntos.as_bool() { D3D12_CPU_DESCRIPTOR_HANDLE { ptr: (*p).ptr + i * size_of::<Alvo>() } } else { *p.add(i) };
                if h.ptr != 0 && let x = alvo(h) && x.view != vk::ImageView::null() {
                    (a.cores[i], ids[i]) = (x.view, x.imagem.as_raw());
                    soma(&mut a, &x);
                }
            }
            if let Some(h) = fundo.as_ref().filter(|h| h.ptr != 0) && let x = alvo(*h) && x.view != vk::ImageView::null() {
                (a.fundo, a.estencil, ids[8]) = (x.view, x.partes.contains(P::STENCIL), x.imagem.as_raw());
                soma(&mut a, &x);
            }
        }
        if camadas == u32::MAX {
            // Sem alvos, só os recortes limitam.
            (a.tamanho, camadas) = (vk::Extent2D { width: 16384, height: 16384 }, 1);
        }
        self.l().alvos_de(a, ids, camadas);
    }
    fn ClearDepthStencilView(&self, h: &D3D12_CPU_DESCRIPTOR_HANDLE, f: D3D12_CLEAR_FLAGS, fundo: f32, est: u8, n: u32, p: *const RECT) {
        // SAFETY: handle e áreas do jogo.
        let (a, r) = unsafe { (alvo(*h), vista(p, n)) };
        let mut partes = P::empty();
        partes |= if f.contains(D3D12_CLEAR_FLAG_DEPTH) { P::DEPTH } else { partes };
        partes |= if f.contains(D3D12_CLEAR_FLAG_STENCIL) { P::STENCIL } else { partes };
        let partes = partes & a.partes;
        if a.view == vk::ImageView::null() || partes.is_empty() {
            return;
        }
        let v = vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: fundo.clamp(0., 1.), stencil: est.into() } };
        let mut em = Vec::new();
        let r = areas(r, a.tamanho, &mut em);
        if r.is_none_or(|r| !r.is_empty()) {
            // SAFETY: a view vive até a lista rodar.
            unsafe { self.l().limpa_alvo(limpo(&a, partes), v, r) };
        }
    }
    fn ClearRenderTargetView(&self, h: &D3D12_CPU_DESCRIPTOR_HANDLE, c: *const f32, n: u32, p: *const RECT) {
        // SAFETY: handle, cor e áreas do jogo.
        let (a, c, r) = unsafe { (alvo(*h), *c.cast::<[f32; 4]>(), vista(p, n)) };
        if a.view == vk::ImageView::null() {
            return;
        }
        let mut em = Vec::new();
        let r = areas(r, a.tamanho, &mut em);
        if r.is_none_or(|r| !r.is_empty()) {
            // SAFETY: a view vive até a lista rodar.
            unsafe { self.l().limpa_alvo(limpo(&a, P::COLOR), vk::ClearValue { color: cor(a.formato, c) }, r) };
        }
    }
    fn ClearUnorderedAccessViewUint(&self, _g: &D3D12_GPU_DESCRIPTOR_HANDLE, _c: &D3D12_CPU_DESCRIPTOR_HANDLE, r: Ref<ID3D12Resource>, v: *const u32, n: u32, _p: *const RECT) {
        // SAFETY: quatro valores do jogo.
        let v = unsafe { *v.cast::<[u32; 4]>() };
        limpa_escrita(self.l(), r, vk::ClearColorValue { uint32: v }, n);
    }
    fn ClearUnorderedAccessViewFloat(&self, _g: &D3D12_GPU_DESCRIPTOR_HANDLE, _c: &D3D12_CPU_DESCRIPTOR_HANDLE, r: Ref<ID3D12Resource>, v: *const f32, n: u32, _p: *const RECT) {
        // SAFETY: quatro valores do jogo.
        let v = unsafe { *v.cast::<[f32; 4]>() };
        limpa_escrita(self.l(), r, vk::ClearColorValue { float32: v }, n);
    }
    // O conteúdo pode ficar como está.
    fn DiscardResource(&self, _r: Ref<ID3D12Resource>, _p: *const D3D12_DISCARD_REGION) {}
    fn BeginQuery(&self, q: Ref<ID3D12QueryHeap>, tipo: D3D12_QUERY_TYPE, i: u32) {
        let (e, Some(q)) = (self.e(), q.as_ref().map(criador::consultas)) else { return };
        if tipo != D3D12_QUERY_TYPE_OCCLUSION && tipo != D3D12_QUERY_TYPE_BINARY_OCCLUSION {
            return falta("consultas além de tempo e oclusão");
        }
        e.zera(q.pool, i);
        // SAFETY: zerada antes.
        unsafe { e.l.comeca_conta(q.pool, i, tipo == D3D12_QUERY_TYPE_OCCLUSION) };
    }
    fn EndQuery(&self, q: Ref<ID3D12QueryHeap>, tipo: D3D12_QUERY_TYPE, i: u32) {
        let (e, Some(q)) = (self.e(), q.as_ref().map(criador::consultas)) else { return };
        match tipo {
            D3D12_QUERY_TYPE_TIMESTAMP => {
                e.zera(q.pool, i);
                // SAFETY: zerada antes.
                unsafe { e.l.hora(q.pool, i) };
            }
            // SAFETY: começou nesta lista.
            D3D12_QUERY_TYPE_OCCLUSION | D3D12_QUERY_TYPE_BINARY_OCCLUSION => unsafe { e.l.termina_conta(q.pool, i) },
            _ => {}
        }
    }
    fn ResolveQueryData(&self, q: Ref<ID3D12QueryHeap>, _t: D3D12_QUERY_TYPE, de: u32, n: u32, para: Ref<ID3D12Resource>, em: u64) {
        if let (Some(q), Some(b)) = (q.as_ref().map(criador::consultas), buffer(para))
            && n != 0
        {
            let (d, c) = self.l().crua();
            // SAFETY: as consultas terminaram antes nesta fila.
            unsafe { d.cmd_copy_query_pool_results(c, q.pool, de, n, b, em, 8, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT) };
        }
    }
    fn SetPredication(&self, b: Ref<ID3D12Resource>, _em: u64, _op: D3D12_PREDICATION_OP) {
        if b.is_some() {
            falta("SetPredication");
        }
    }
    fn SetMarker(&self, _m: u32, _p: *const c_void, _n: u32) {}
    fn BeginEvent(&self, _m: u32, _p: *const c_void, _n: u32) {}
    fn EndEvent(&self) {}
    fn ExecuteIndirect(&self, s: Ref<ID3D12CommandSignature>, max: u32, a: Ref<ID3D12Resource>, em: u64, n: Ref<ID3D12Resource>, em_n: u64) {
        let registros = endereco(&a);
        let (e, Some(s), Some(b)) = (self.e(), s.as_ref().map(criador::indireto), buffer(a)) else { return };
        let contas = endereco(&n);
        let n = buffer(n).map(|b| (b, em_n));
        let compute = s.tipo == D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH;
        if max == 0 || !e.l.pronta(compute) {
            return;
        }
        // SAFETY: pipeline e assinatura estão postos, e os registros são do jogo.
        unsafe {
            match s.tipo {
                D3D12_INDIRECT_ARGUMENT_TYPE_DRAW => e.l.desenha_indireta(false, (b, em), n, max, s.passo),
                D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED if e.indices.is_some() => e.l.desenha_indireta(true, (b, em), n, max, s.passo),
                D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED => {}
                D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH => e.l.malha_indireta((b, em), n, max, s.passo),
                D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH => match n {
                    None => (0..max).for_each(|i| e.l.computa_indireto(b, em + u64::from(i) * u64::from(s.passo))),
                    Some(_) => {
                        let r = e.computa_contada(registros + em, contas + em_n, max, s.passo);
                        e.guarda(r);
                    }
                },
                _ => falta("um tipo de comando indireto"),
            }
        }
    }
}

/// Só o caso sem dúvida: a imagem inteira. O descritor não diz que parte é.
fn limpa_escrita(l: &mut Lista<'static>, r: Ref<ID3D12Resource>, v: vk::ClearColorValue, areas: u32) {
    let Some(r) = r.as_ref().map(criador::recurso) else { return };
    let Corpo::Imagem(i) = &r.corpo else { return falta("ClearUnorderedAccessView num buffer") };
    if areas != 0 || r.desc.MipLevels > 1 {
        return falta("ClearUnorderedAccessView de uma parte");
    }
    let f = vk::ImageSubresourceRange { aspect_mask: P::COLOR, level_count: 1, layer_count: vk::REMAINING_ARRAY_LAYERS, ..Default::default() };
    let (d, c) = l.crua();
    // SAFETY: a imagem vive e está em GENERAL.
    unsafe { d.cmd_clear_color_image(c, i.imagem, vk::ImageLayout::GENERAL, &v, &[f]) };
}

impl ID3D12GraphicsCommandList1_Impl for Comandos_Impl {
    fn AtomicCopyBufferUINT(&self, p: Ref<ID3D12Resource>, em: u64, d: Ref<ID3D12Resource>, ini: u64, _n: u32, _r: *const Option<ID3D12Resource>, _f: *const D3D12_SUBRESOURCE_RANGE_UINT64) {
        self.CopyBufferRegion(p, em, d, ini, 4);
    }
    fn AtomicCopyBufferUINT64(&self, p: Ref<ID3D12Resource>, em: u64, d: Ref<ID3D12Resource>, ini: u64, _n: u32, _r: *const Option<ID3D12Resource>, _f: *const D3D12_SUBRESOURCE_RANGE_UINT64) {
        self.CopyBufferRegion(p, em, d, ini, 8);
    }
    fn OMSetDepthBounds(&self, min: f32, max: f32) {
        self.l().limites(min.clamp(0., 1.), max.clamp(0., 1.));
    }
    fn SetSamplePositions(&self, n: u32, _p: u32, _v: *const D3D12_SAMPLE_POSITION) {
        if n != 0 {
            falta("SetSamplePositions");
        }
    }
    fn ResolveSubresourceRegion(&self, para: Ref<ID3D12Resource>, sp: u32, x: u32, y: u32, de: Ref<ID3D12Resource>, sd: u32, r: *const RECT, _f: DXGI_FORMAT, modo: D3D12_RESOLVE_MODE) {
        let (e, Some(p), Some(d)) = (self.e(), para.as_ref(), de.as_ref()) else { return };
        let Some(a) = e.aloc.clone() else { return };
        // SAFETY: o alocador é desta lista; os recursos e as views vivem até
        // ela rodar.
        let r = unsafe { copias::resolve(&mut e.l, &mut alocador(&a).expect("é nosso").piscina().views, (criador::recurso(p), sp), [x, y], (criador::recurso(d), sd), r.as_ref(), modo) };
        e.guarda(r);
    }
    fn SetViewInstanceMask(&self, _m: u32) {}
}
impl ID3D12GraphicsCommandList2_Impl for Comandos_Impl {
    fn WriteBufferImmediate(&self, n: u32, p: *const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER, m: *const D3D12_WRITEBUFFERIMMEDIATE_MODE) {
        // SAFETY: `n` valores do jogo; os modos podem faltar.
        let (v, m) = unsafe { (vista(p, n), vista(m, n)) };
        let l = self.l();
        if m.contains(&D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT) {
            l.barreira(TUDO, COPIA_ESCREVE);
        }
        let (d, c) = l.crua();
        let mut i = 0;
        while i < v.len() {
            // As vizinhas vão juntas.
            let mut w = [0u32; 64];
            let mut k = 0;
            while k < 64 && i + k < v.len() && v[i + k].Dest == v[i].Dest + k as u64 * 4 {
                w[k] = v[i + k].Value;
                k += 1;
            }
            if let Some((b, em)) = criador::buffer_em(v[i].Dest) {
                // SAFETY: o buffer vive, e a lista está fora de um passe.
                unsafe { d.cmd_update_buffer(c, b, em, std::slice::from_raw_parts(w.as_ptr().cast(), k * 4)) };
            }
            i += k;
        }
    }
}
impl ID3D12GraphicsCommandList3_Impl for Comandos_Impl {
    fn SetProtectedResourceSession(&self, _s: Ref<ID3D12ProtectedResourceSession>) {}
}
impl ID3D12GraphicsCommandList4_Impl for Comandos_Impl {
    fn BeginRenderPass(&self, _n: u32, _p: *const D3D12_RENDER_PASS_RENDER_TARGET_DESC, _d: *const D3D12_RENDER_PASS_DEPTH_STENCIL_DESC, _f: D3D12_RENDER_PASS_FLAGS) {
        falta("BeginRenderPass");
    }
    fn EndRenderPass(&self) {}
    fn InitializeMetaCommand(&self, _m: Ref<ID3D12MetaCommand>, _p: *const c_void, _n: usize) {}
    fn ExecuteMetaCommand(&self, _m: Ref<ID3D12MetaCommand>, _p: *const c_void, _n: usize) {
        falta("ExecuteMetaCommand");
    }
    fn BuildRaytracingAccelerationStructure(&self, p: *const D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC, n: u32, info: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC) {
        let e = self.e();
        // SAFETY: a descrição do jogo é válida.
        let (p, info) = unsafe { (&*p, vista(info, n)) };
        let atualiza = p.Inputs.Flags.contains(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PERFORM_UPDATE);
        let Some(para) = criador::estrutura_em(p.DestAccelerationStructureData) else { return e.guarda(Err(E_INVALIDARG.into())) };
        let de = if atualiza { criador::estrutura_em(p.SourceAccelerationStructureData) } else { None };
        // SAFETY: a mesma; os endereços vivem até a lista rodar.
        unsafe {
            let (g, op) = criador::geometrias(&p.Inputs);
            // Um só tamanho pedido vai junto da construção, sem separá-la das outras.
            let medida = match info {
                [i] if i.InfoType == D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_COMPACTED_SIZE => criador::buffer_em(i.DestBuffer).and_then(|(b, em)| {
                    let (consultas, i, _) = e.piscina().tamanhos(1).ok()?;
                    Some(Medida { consultas, i, para: b, em })
                }),
                _ => None,
            };
            e.l.constroi(&g, op, para, de, p.ScratchAccelerationStructureData, medida);
            if !info.is_empty() && medida.is_none() {
                e.l.barreira(RAIOS_ESCREVE, RAIOS_LE);
                info.iter().for_each(|i| emite(e, i, &[p.DestAccelerationStructureData]));
            }
        }
    }
    fn EmitRaytracingAccelerationStructurePostbuildInfo(&self, p: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC, n: u32, v: *const u64) {
        // SAFETY: a descrição e os `n` endereços do jogo.
        unsafe { emite(self.e(), &*p, vista(v, n)) };
    }
    fn CopyRaytracingAccelerationStructure(&self, para: u64, de: u64, modo: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE) {
        let e = self.e();
        let compacta = modo == D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT;
        if !compacta && modo != D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_CLONE {
            return falta("serializar estruturas de raios");
        }
        match (criador::estrutura_em(de), criador::estrutura_em(para)) {
            // SAFETY: as duas vivem, e o jogo dá o espaço certo.
            (Some(d), Some(p)) => unsafe { e.l.copia_estrutura(d, p, compacta) },
            _ => e.guarda(Err(E_INVALIDARG.into())),
        }
    }
    fn SetPipelineState1(&self, _o: Ref<ID3D12StateObject>) {
        falta("SetPipelineState1");
    }
    fn DispatchRays(&self, _p: *const D3D12_DISPATCH_RAYS_DESC) {
        falta("DispatchRays");
    }
}
fn emite(e: &mut Estado, i: &D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC, de: &[u64]) {
    if i.InfoType != D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_COMPACTED_SIZE {
        return falta("informações de estruturas além do tamanho compactado");
    }
    let r = e.tamanhos(i.DestBuffer, de);
    e.guarda(r);
}
impl ID3D12GraphicsCommandList5_Impl for Comandos_Impl {
    fn RSSetShadingRate(&self, r: D3D12_SHADING_RATE, _c: *const D3D12_SHADING_RATE_COMBINER) {
        if r != D3D12_SHADING_RATE_1X1 {
            falta("RSSetShadingRate");
        }
    }
    fn RSSetShadingRateImage(&self, i: Ref<ID3D12Resource>) {
        if i.is_some() {
            falta("RSSetShadingRateImage");
        }
    }
}
impl ID3D12GraphicsCommandList6_Impl for Comandos_Impl {
    fn DispatchMesh(&self, x: u32, y: u32, z: u32) {
        let e = self.e();
        if e.desenha() {
            // SAFETY: pipeline de malha e assinatura estão postos.
            unsafe { e.l.malha(x, y, z) };
        }
    }
}
impl ID3D12GraphicsCommandList7_Impl for Comandos_Impl {
    fn Barrier(&self, n: u32, p: *const D3D12_BARRIER_GROUP) {
        // SAFETY: `n` grupos do jogo.
        unsafe { barreiras::novas(self.l(), self.qual, vista(p, n)) };
    }
}
