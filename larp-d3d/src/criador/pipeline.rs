//! Pipelines: descrições e fluxos do jogo, e o que se guarda em disco deles.
use super::{assinatura::{self, AssinaturaCom}, objeto::*};
use crate::comum::*;
use ash::vk;
use larp_vk::{binario::{Origem, Parte}, formato::{elemento, formato}, pipeline::{Face, Grafico, Mistura, Profundidade, Raster}, shader::{Ajustes, VERSAO, converte_com}};
use std::ffi::c_void;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{D3D12_ERROR_ADAPTER_NOT_FOUND, D3D12_ERROR_DRIVER_VERSION_MISMATCH, E_INVALIDARG};
use windows::Win32::Graphics::{Direct3D::ID3DBlob, Direct3D12::*, Dxgi::Common::*};
use windows::core::{BOOL, GUID, IUnknown, PCWSTR, Ref, Result, implement};

#[implement(ID3D12PipelineState)]
pub struct PipelineCom {
    pub dentro: Pipeline,
    marca: u64,
    /// O que `GetCachedBlob` entrega, até a primeira vez: depois está em disco,
    /// e não ocupa memória aqui.
    guardado: Mutex<Option<Guardado>>,
    _assinatura: ID3D12RootSignature,
    presos: Presos,
}
filho!(PipelineCom_Impl, ID3D12Pageable_Impl);
/// O que vai a disco: o binário da placa ou, na que não o entrega, os shaders
/// convertidos, e aí quem guarda o resto é o cache do driver.
struct Guardado {
    estagios: Vec<Estagio>,
    binario: Vec<Parte>,
    /// Dos estágios convertidos.
    soma: u64,
}
/// Binários de uma conversão anterior, até o pipeline ser pedido de novo sem
/// eles: `None` na soma é a versão 1, que não a guardava.
static ANTIGOS: Mutex<Option<HashMap<u64, (Option<u64>, Guardado)>>> = Mutex::new(None);

fn soma_dos(e: &[Estagio]) -> u64 {
    e.iter().fold(SEMENTE, |h, e| {
        let h = soma(soma(h, &e.qual.as_raw().to_le_bytes()), &e.onda.to_le_bytes());
        // SAFETY: palavras vistas como bytes.
        soma(h, unsafe { std::slice::from_raw_parts(e.spv.as_ptr().cast(), e.spv.len() * 4) })
    })
}
impl Drop for PipelineCom {
    fn drop(&mut self) {
        // SAFETY: a última referência saiu: nenhuma lista o usa.
        unsafe { placa().base.dev.destroy_pipeline(self.dentro.pipeline, None) };
    }
}
impl ID3D12PipelineState_Impl for PipelineCom_Impl {
    fn GetCachedBlob(&self) -> Result<ID3DBlob> {
        let g = self.guardado.lock().unwrap().take();
        let mut corpo = Vec::new();
        if let Some(g) = &g {
            if g.binario.is_empty() {
                corpo.push(0);
                escreve(&mut corpo, &g.estagios);
            } else {
                corpo.push(2);
                corpo.extend(VERSAO.to_le_bytes());
                corpo.extend(g.soma.to_le_bytes());
                escreve_binario(&mut corpo, g);
            }
        }
        Ok(Bytes(embrulha(self.marca, &corpo)).into())
    }
}

// ---- o que vai a disco ----

pub const SEMENTE: u64 = 0x9e37_79b9_7f4a_7c15;
/// Uma soma rápida de bytes; não é para segurança.
pub fn soma(mut h: u64, b: &[u8]) -> u64 {
    let mut mistura = |x: u64| h = (h ^ x).wrapping_mul(0xff51_afd7_ed55_8ccd).rotate_left(29);
    let (oito, resto) = b.as_chunks::<8>();
    oito.iter().for_each(|x| mistura(u64::from_le_bytes(*x)));
    resto.iter().for_each(|&x| mistura(x.into()));
    mistura(b.len() as u64);
    h ^ h >> 32
}
/// 48 bytes que só mudam com a placa, o driver ou esta versão; nos 4 do meio
/// (12 a 16) vai a soma do resto.
fn cabeca() -> &'static [u8; 48] {
    static C: OnceLock<[u8; 48]> = OnceLock::new();
    C.get_or_init(|| {
        let b = &placa().base;
        // SAFETY: só pergunta.
        let p = unsafe { b.inst.get_physical_device_properties(b.fis) };
        let mut c = [0; 48];
        c[..4].copy_from_slice(b"LRP4");
        c[4..8].copy_from_slice(&p.vendor_id.to_le_bytes());
        c[8..12].copy_from_slice(&p.device_id.to_le_bytes());
        c[16..24].copy_from_slice(&1u64.to_le_bytes());
        c[24..32].copy_from_slice(&u64::from(p.driver_version).to_le_bytes());
        c[32..48].copy_from_slice(&p.pipeline_cache_uuid);
        c
    })
}
fn embrulha(marca: u64, corpo: &[u8]) -> Vec<u8> {
    let mut v = cabeca().to_vec();
    v.extend(marca.to_le_bytes());
    v.extend(corpo);
    let s = soma(SEMENTE, &v[48..]) as u32;
    v[12..16].copy_from_slice(&s.to_le_bytes());
    v
}
/// O corpo de um guardado desta placa e deste pipeline.
fn desembrulha(b: &[u8], marca: u64) -> Result<&[u8]> {
    let c = cabeca();
    if b.len() < 56 || b[..12] != c[..12] {
        return Err(if b.len() >= 56 && b[..4] == c[..4] { D3D12_ERROR_ADAPTER_NOT_FOUND } else { E_INVALIDARG }.into());
    }
    if b[16..48] != c[16..48] {
        return Err(D3D12_ERROR_DRIVER_VERSION_MISMATCH.into());
    }
    if b[12..16] != (soma(SEMENTE, &b[48..]) as u32).to_le_bytes() || b[48..56] != marca.to_le_bytes() {
        return Err(E_INVALIDARG.into());
    }
    Ok(&b[56..])
}

struct Estagio {
    qual: vk::ShaderStageFlags,
    spv: Vec<u32>,
    onda: u32,
}
/// As palavras com os bytes separados por posição, que assim repetem mais, e
/// comprimidas: um shader do jogo passa de 1 MB.
fn escreve(v: &mut Vec<u8>, e: &[Estagio]) {
    let mut w = vec![e.len() as u32];
    for e in e {
        w.extend([e.qual.as_raw(), e.onda, e.spv.len() as u32].iter().chain(&e.spv));
    }
    let separados: Vec<u8> = (0..4).flat_map(|k| w.iter().map(move |x| x.to_le_bytes()[k])).collect();
    v.extend(miniz_oxide::deflate::compress_to_vec(&separados, 6));
}
fn le(b: &[u8]) -> Option<Vec<Estagio>> {
    let b = miniz_oxide::inflate::decompress_to_vec(b).ok().filter(|b| b.len().is_multiple_of(4))?;
    let n = b.len() / 4;
    let w: Vec<u32> = (0..n).map(|i| u32::from_le_bytes([b[i], b[n + i], b[2 * n + i], b[3 * n + i]])).collect();
    let mut em = 0usize;
    let mut pega = |n: usize| {
        let r = w.get(em..em.checked_add(n)?)?;
        em += n;
        Some(r)
    };
    let n = pega(1)?[0];
    let mut v = Vec::new();
    for _ in 0..n {
        let &[qual, onda, n] = pega(3)? else { return None };
        v.push(Estagio { qual: vk::ShaderStageFlags::from_raw(qual), onda, spv: pega(n as usize)?.to_vec() });
    }
    Some(v)
}

/// Os estágios, sem o código, e as partes do binário.
fn escreve_binario(v: &mut Vec<u8>, g: &Guardado) {
    let mut p = |x: usize| v.extend((x as u32).to_le_bytes());
    p(g.estagios.len());
    g.estagios.iter().for_each(|e| {
        p(e.qual.as_raw() as usize);
        p(e.onda as usize);
    });
    p(g.binario.len());
    for b in &g.binario {
        let menor = b.solto.then(|| miniz_oxide::deflate::compress_to_vec(&b.dados, 6));
        v.push(b.solto.into());
        for parte in [&b.chave, menor.as_ref().unwrap_or(&b.dados)] {
            v.extend((parte.len() as u32).to_le_bytes());
            v.extend(parte);
        }
    }
}
/// O deflate cru que `escreve_binario` grava. `None`: cortado ou estragado.
fn infla(dados: &[u8]) -> Option<Vec<u8>> {
    let mut z = zlib_rs::Inflate::new(false, 15);
    let mut v = vec![0; dados.len().saturating_mul(4).max(4096)];
    loop {
        let (lidos, feitos) = (z.total_in() as usize, z.total_out() as usize);
        // Não coube: o dobro, e continua de onde parou.
        if feitos == v.len() {
            v.resize(v.len() * 2, 0);
        }
        match z.decompress(&dados[lidos..], &mut v[feitos..], zlib_rs::InflateFlush::NoFlush).ok()? {
            zlib_rs::Status::StreamEnd => {
                v.truncate(z.total_out() as usize);
                return Some(v);
            }
            _ if z.total_in() as usize == lidos && z.total_out() as usize == feitos => return None,
            _ => {}
        }
    }
}
fn le_binario(mut b: &[u8]) -> Option<Guardado> {
    fn bytes<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (r, resto) = b.split_at_checked(n)?;
        *b = resto;
        Some(r)
    }
    fn numero(b: &mut &[u8]) -> Option<u32> {
        Some(u32::from_le_bytes(bytes(b, 4)?.try_into().ok()?))
    }
    let mut g = Guardado { estagios: Vec::new(), binario: Vec::new(), soma: 0 };
    for _ in 0..numero(&mut b)? {
        g.estagios.push(Estagio { qual: vk::ShaderStageFlags::from_raw(numero(&mut b)?), onda: numero(&mut b)?, spv: Vec::new() });
    }
    for _ in 0..numero(&mut b)? {
        let solto = bytes(&mut b, 1)? == [1];
        let n = numero(&mut b)? as usize;
        let chave = bytes(&mut b, n)?.to_vec();
        let n = numero(&mut b)? as usize;
        let dados = bytes(&mut b, n)?;
        let dados = if solto { infla(dados)? } else { dados.to_vec() };
        g.binario.push(Parte { chave, dados, solto });
    }
    (!g.estagios.is_empty() && !g.binario.is_empty()).then_some(g)
}

// ---- o que o jogo descreve ----

/// Tudo o que uma descrição ou um fluxo pode trazer.
struct Pedido<'a> {
    assinatura: Option<&'a ID3D12RootSignature>,
    shaders: Vec<(vk::ShaderStageFlags, &'a [u8])>,
    mistura: D3D12_BLEND_DESC,
    mascara: u32,
    raster: D3D12_RASTERIZER_DESC,
    fundo: D3D12_DEPTH_STENCIL_DESC1,
    entrada: &'a [D3D12_INPUT_ELEMENT_DESC],
    corta: bool,
    topologia: i32,
    alvos: Vec<u32>,
    formato_fundo: u32,
    amostras: u32,
    guardado: &'a [u8],
}
impl Default for Pedido<'_> {
    fn default() -> Self {
        let m = D3D12_RENDER_TARGET_BLEND_DESC { SrcBlend: D3D12_BLEND_ONE, DestBlend: D3D12_BLEND_ZERO, BlendOp: D3D12_BLEND_OP_ADD, SrcBlendAlpha: D3D12_BLEND_ONE, DestBlendAlpha: D3D12_BLEND_ZERO, BlendOpAlpha: D3D12_BLEND_OP_ADD, RenderTargetWriteMask: 15, ..Default::default() };
        let f = D3D12_DEPTH_STENCILOP_DESC { StencilFailOp: D3D12_STENCIL_OP_KEEP, StencilDepthFailOp: D3D12_STENCIL_OP_KEEP, StencilPassOp: D3D12_STENCIL_OP_KEEP, StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS };
        Pedido {
            assinatura: None, shaders: Vec::new(), mascara: u32::MAX, entrada: &[], corta: false, topologia: 3, alvos: Vec::new(), formato_fundo: 0, amostras: 1, guardado: &[],
            mistura: D3D12_BLEND_DESC { RenderTarget: [m; 8], ..Default::default() },
            raster: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_BACK, DepthClipEnable: true.into(), ..Default::default() },
            fundo: D3D12_DEPTH_STENCIL_DESC1 { DepthEnable: true.into(), DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL, DepthFunc: D3D12_COMPARISON_FUNC_LESS, StencilReadMask: 255, StencilWriteMask: 255, FrontFace: f, BackFace: f, ..Default::default() },
        }
    }
}
/// # Safety
/// O shader e o guardado do jogo são válidos durante a chamada.
unsafe fn bytes<'a>(p: *const c_void, n: usize) -> &'a [u8] {
    // SAFETY: a de quem chama.
    if p.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p.cast(), n) } }
}
impl<'a> Pedido<'a> {
    fn shader(&mut self, e: vk::ShaderStageFlags, s: &D3D12_SHADER_BYTECODE) {
        // SAFETY: a de `bytes`.
        let b = unsafe { bytes(s.pShaderBytecode, s.BytecodeLength) };
        if !b.is_empty() {
            self.shaders.push((e, b));
        }
    }
}
fn sem_limites(d: &D3D12_DEPTH_STENCIL_DESC) -> D3D12_DEPTH_STENCIL_DESC1 {
    D3D12_DEPTH_STENCIL_DESC1 { DepthEnable: d.DepthEnable, DepthWriteMask: d.DepthWriteMask, DepthFunc: d.DepthFunc, StencilEnable: d.StencilEnable, StencilReadMask: d.StencilReadMask, StencilWriteMask: d.StencilWriteMask, FrontFace: d.FrontFace, BackFace: d.BackFace, DepthBoundsTestEnable: false.into() }
}
use vk::ShaderStageFlags as E;

/// # Safety
/// A descrição do jogo é válida.
pub unsafe fn grafico(d: &D3D12_GRAPHICS_PIPELINE_STATE_DESC) -> Result<ID3D12PipelineState> {
    let mut p = Pedido { assinatura: d.pRootSignature.as_ref(), mistura: d.BlendState, mascara: d.SampleMask, raster: d.RasterizerState, fundo: sem_limites(&d.DepthStencilState), corta: d.IBStripCutValue.0 != 0, topologia: d.PrimitiveTopologyType.0, formato_fundo: d.DSVFormat.0 as u32, amostras: d.SampleDesc.Count, ..Default::default() };
    p.alvos = d.RTVFormats[..(d.NumRenderTargets as usize).min(8)].iter().map(|f| f.0 as u32).collect();
    [(E::VERTEX, &d.VS), (E::TESSELLATION_CONTROL, &d.HS), (E::TESSELLATION_EVALUATION, &d.DS), (E::GEOMETRY, &d.GS), (E::FRAGMENT, &d.PS)].into_iter().for_each(|(e, s)| p.shader(e, s));
    // SAFETY: a de quem chama.
    unsafe {
        if !d.InputLayout.pInputElementDescs.is_null() {
            p.entrada = std::slice::from_raw_parts(d.InputLayout.pInputElementDescs, d.InputLayout.NumElements as usize);
        }
        p.guardado = bytes(d.CachedPSO.pCachedBlob, d.CachedPSO.CachedBlobSizeInBytes);
    }
    p.cria()
}
/// # Safety
/// A descrição do jogo é válida.
pub unsafe fn compute(d: &D3D12_COMPUTE_PIPELINE_STATE_DESC) -> Result<ID3D12PipelineState> {
    // SAFETY: a de quem chama.
    let mut p = Pedido { assinatura: d.pRootSignature.as_ref(), guardado: unsafe { bytes(d.CachedPSO.pCachedBlob, d.CachedPSO.CachedBlobSizeInBytes) }, ..Default::default() };
    p.shader(E::COMPUTE, &d.CS);
    p.cria()
}
/// # Safety
/// O fluxo do jogo é válido: tipo, alinhamento do dado, dado, e tudo em
/// múltiplos de um ponteiro.
pub unsafe fn fluxo(d: &D3D12_PIPELINE_STATE_STREAM_DESC) -> Result<ID3D12PipelineState> {
    let (mut p, mut em, ini) = (Pedido::default(), 0usize, d.pPipelineStateSubobjectStream as usize);
    while em + 4 <= d.SizeInBytes {
        // SAFETY: dentro do fluxo.
        let tipo = unsafe { *((ini + em) as *const i32) };
        macro_rules! dado {
            ($t:ty) => {{
                let i = (em + 4).next_multiple_of(align_of::<$t>());
                em = (i + size_of::<$t>()).next_multiple_of(align_of::<usize>());
                if i + size_of::<$t>() > d.SizeInBytes {
                    return Err(E_INVALIDARG.into());
                }
                // SAFETY: a de quem chama: o tipo diz o que vem.
                unsafe { &*((ini + i) as *const $t) }
            }};
        }
        match tipo {
            0 => p.assinatura = dado!(Option<ID3D12RootSignature>).as_ref(),
            1 => p.shader(E::VERTEX, dado!(D3D12_SHADER_BYTECODE)),
            2 => p.shader(E::FRAGMENT, dado!(D3D12_SHADER_BYTECODE)),
            3 => p.shader(E::TESSELLATION_EVALUATION, dado!(D3D12_SHADER_BYTECODE)),
            4 => p.shader(E::TESSELLATION_CONTROL, dado!(D3D12_SHADER_BYTECODE)),
            5 => p.shader(E::GEOMETRY, dado!(D3D12_SHADER_BYTECODE)),
            6 => p.shader(E::COMPUTE, dado!(D3D12_SHADER_BYTECODE)),
            7 => _ = dado!(D3D12_STREAM_OUTPUT_DESC),
            8 => p.mistura = *dado!(D3D12_BLEND_DESC),
            9 => p.mascara = *dado!(u32),
            10 => p.raster = *dado!(D3D12_RASTERIZER_DESC),
            11 => p.fundo = sem_limites(dado!(D3D12_DEPTH_STENCIL_DESC)),
            12 => {
                let l = dado!(D3D12_INPUT_LAYOUT_DESC);
                // SAFETY: a de quem chama.
                p.entrada = if l.pInputElementDescs.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(l.pInputElementDescs, l.NumElements as usize) } };
            }
            13 => p.corta = dado!(D3D12_INDEX_BUFFER_STRIP_CUT_VALUE).0 != 0,
            14 => p.topologia = dado!(D3D12_PRIMITIVE_TOPOLOGY_TYPE).0,
            15 => {
                let a = dado!(D3D12_RT_FORMAT_ARRAY);
                p.alvos = a.RTFormats[..(a.NumRenderTargets as usize).min(8)].iter().map(|f| f.0 as u32).collect();
            }
            16 => p.formato_fundo = dado!(DXGI_FORMAT).0 as u32,
            17 => p.amostras = dado!(DXGI_SAMPLE_DESC).Count,
            18 | 20 => _ = dado!(u32),
            19 => {
                let c = dado!(D3D12_CACHED_PIPELINE_STATE);
                // SAFETY: a de quem chama.
                p.guardado = unsafe { bytes(c.pCachedBlob, c.CachedBlobSizeInBytes) };
            }
            21 => p.fundo = *dado!(D3D12_DEPTH_STENCIL_DESC1),
            24 => p.shader(E::TASK_EXT, dado!(D3D12_SHADER_BYTECODE)),
            25 => p.shader(E::MESH_EXT, dado!(D3D12_SHADER_BYTECODE)),
            n => return Err(erro(format!("parte {n} num fluxo de pipeline"))),
        }
    }
    p.cria()
}

/// Com `VODKA_ENXUGA=pasta`: grava cada shader de malha antes e depois do corte,
/// e o de pixels, para o validador.
fn prova(antes: &[u32], depois: &[u32], pixels: Option<&[u32]>) {
    static PASTA: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    let Some(p) = PASTA.get_or_init(|| std::env::var_os("VODKA_ENXUGA")) else { return };
    // Uma amostra basta, e cabe no disco.
    static QUANTOS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if QUANTOS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 4000 {
        return;
    }
    let cru = |s: &[u32]| s.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    let n = soma(soma(SEMENTE, &cru(depois)), &cru(pixels.unwrap_or(&[])));
    for (fim, s) in [("a", Some(antes)), ("d", Some(depois)), ("p", pixels)] {
        let _ = s.map(|s| std::fs::write(std::path::Path::new(p).join(format!("{n:016x}.{fim}.spv")), cru(s)));
    }
}

impl Pedido<'_> {
    fn cria(&self) -> Result<ID3D12PipelineState> {
        let b = &placa().base;
        let Some(&(primeiro, dxil)) = self.shaders.first() else { return Err(erro("pipeline sem shaders")) };
        if self.shaders.iter().any(|s| s.0.intersects(E::TESSELLATION_CONTROL | E::TESSELLATION_EVALUATION)) {
            return Err(erro("tesselação não é usada pelo jogo"));
        }
        // Sem assinatura vale a que está dentro do shader.
        let raiz = match self.assinatura {
            Some(a) => a.clone(),
            None => assinatura::cria(dxil)?,
        };
        let a: &AssinaturaCom = super::assinatura_com(&raiz);
        let compute = primeiro == E::COMPUTE;
        let marca = self.marca(a.marca, compute);
        let corpo = if self.guardado.is_empty() { None } else { Some(desembrulha(self.guardado, marca)?) };
        let layout = a.dentro.layout;
        // SAFETY: o SPIR-V saiu do nosso conversor, com esta assinatura, e os
        // binários desta placa, para este mesmo pipeline (`marca`).
        let faz = |g: &Guardado, o: Origem| unsafe {
            if compute { b.compute_onda(o, &g.estagios[0].spv, layout, g.estagios[0].onda) } else { self.grafico(g, layout, o) }
        };
        let t0 = diagnostico::Relogio::agora();
        let pronto = match corpo {
            Some([2, c @ ..]) if c.starts_with(&VERSAO.to_le_bytes()) => c.get(12..).and_then(le_binario).and_then(|g| {
                let p = b.prontos(&g.binario).and_then(|p| faz(&g, Origem::Prontos(&p)));
                if let Err(e) = &p {
                    eprintln!("larp-d3d: binário recusado: {e}; {} partes", g.binario.len());
                }
                Some((p.ok()?, g))
            }),
            _ => None,
        };
        // De outra conversão: o chamador pede de novo sem ele, e grava o que sair.
        let antigo = match corpo {
            Some([1, c @ ..]) => le_binario(c).map(|g| (None, g)),
            Some([2, c @ ..]) if pronto.is_none() => c.get(4..12).and_then(|s| Some((Some(u64::from_le_bytes(s.try_into().ok()?)), le_binario(&c[12..])?))),
            _ => None,
        };
        if let Some(x) = antigo {
            ANTIGOS.lock().unwrap().get_or_insert_default().insert(marca, x);
            return Err(D3D12_ERROR_DRIVER_VERSION_MISMATCH.into());
        }
        // Estragado: assim o chamador o troca, e não o compila a cada abertura.
        if pronto.is_none() && matches!(corpo, Some([1 | 2, ..])) {
            return Err(D3D12_ERROR_DRIVER_VERSION_MISMATCH.into());
        }
        let veio_pronto = pronto.is_some();
        let (pipeline, g, t1) = if let Some((p, g)) = pronto {
            (p, g, t0)
        } else {
            let lido = if let Some([0, c @ ..]) = corpo { le(c) } else { None };
            let estagios = match lido {
                Some(e) => e,
                None => self.converte(a, false)?,
            };
            let mut soma = soma_dos(&estagios);
            // Os blocos de constantes mudaram de lugar no layout, que o binário
            // guardado supõe, mesmo quando o shader não os lê.
            if a.dentro.raiz.blocos > 0 {
                soma = self::soma(soma, b"blocos");
            }
            let mut g = Guardado { estagios, binario: Vec::new(), soma };
            let t1 = diagnostico::Relogio::agora();
            let antigo = ANTIGOS.lock().unwrap().as_mut().and_then(|m| m.remove(&marca));
            let igual = antigo.filter(|(s, _)| soma == s.unwrap_or_else(|| self.converte(a, true).map_or(0, |e| soma_dos(&e))));
            let p = igual.and_then(|(_, x)| {
                let p = b.prontos(&x.binario).and_then(|p| faz(&x, Origem::Prontos(&p))).ok()?;
                g.binario = x.binario;
                Some(p)
            });
            let captura = b.tem_binarios();
            let p = if let Some(p) = p { p } else {
            let p = faz(&g, if captura { Origem::Captura } else { Origem::Compila }).map_err(erro_r)?;
            if captura {
                // SAFETY: acabou de ser criado para isso.
                g.binario = unsafe { b.binarios(p) }.unwrap_or_default();
            }
            p
            };
            (p, g, t1)
        };
        larp_vk::relogio::nome(pipeline, || {
            let n = soma(SEMENTE, dxil);
            larp_vk::relogio::salva(n, dxil);
            n
        });
        larp_vk::falha::registra(pipeline, || self.shaders.iter().map(|s| (s.0, s.1.to_vec())).collect());
        tempos::anota(veio_pronto, t1 - t0, t1.elapsed(), &self.shaders, &g.estagios, a.marca, g.binario.iter().map(|p| p.dados.len()).sum());
        let dentro = Pipeline { pipeline, compute, malha: self.shaders.iter().any(|s| s.0 == E::MESH_EXT), corta_faixa: self.corta, layout };
        Ok(PipelineCom { dentro, marca, guardado: Mutex::new((!veio_pronto && self.guardado.is_empty()).then_some(g)), _assinatura: raiz, presos: Presos::default() }.into())
    }

    /// Tudo o que decide o pipeline.
    fn marca(&self, raiz: u64, compute: bool) -> u64 {
        let mut h = soma(SEMENTE, &raiz.to_le_bytes());
        for (e, s) in &self.shaders {
            h = soma(soma(h, &e.as_raw().to_le_bytes()), s);
        }
        if compute {
            return h;
        }
        let mut t = format!("{:?}{}{:?}{:?}{}{}{:?}{}{}", self.mistura, self.mascara, self.raster, self.fundo, self.corta, self.topologia, self.alvos, self.formato_fundo, self.amostras);
        for e in self.entrada {
            // SAFETY: o nome é um texto C do jogo.
            let nome = unsafe { e.SemanticName.to_string() }.unwrap_or_default();
            t += &format!("{nome}{} {} {} {} {} {}", e.SemanticIndex, e.Format.0, e.InputSlot, e.AlignedByteOffset, e.InputSlotClass.0, e.InstanceDataStepRate);
            // Os guardados de antes repetiam a cada instância.
            t += if repete(e) { "r" } else { "" };
        }
        soma(h, t.as_bytes())
    }

    /// O atributo de cada posição: por semântica e índice, para as linhas de
    /// uma matriz ficarem juntas mesmo que o jogo as descreva separadas.
    fn ordem(&self) -> Vec<usize> {
        let mut v: Vec<_> = (0..self.entrada.len()).collect();
        // SAFETY: o nome é um texto C do jogo.
        v.sort_by_cached_key(|&i| (unsafe { self.entrada[i].SemanticName.to_string() }.unwrap_or_default().to_ascii_uppercase(), self.entrada[i].SemanticIndex));
        v
    }

    fn converte(&self, a: &AssinaturaCom, versao_1: bool) -> Result<Vec<Estagio>> {
        // SAFETY: o nome é um texto C do jogo.
        let entradas: Vec<_> = self.ordem().into_iter().map(|i| &self.entrada[i]).map(|e| (unsafe { e.SemanticName.to_string() }.unwrap_or_default(), e.SemanticIndex)).collect();
        let m = &self.mistura.RenderTarget[0];
        let segunda = |x: D3D12_BLEND| (16..=19).contains(&x.0);
        let com_duas = Ajustes { duas_fontes: m.BlendEnable.as_bool() && [m.SrcBlend, m.DestBlend, m.SrcBlendAlpha, m.DestBlendAlpha].into_iter().any(segunda), versao_1 };
        let mut v = self.shaders.iter().map(|&(qual, s)| {
            // Só no de pixel: nos outros, o conversor descartaria as saídas da linha 2 em diante.
            let ajustes = if qual == E::FRAGMENT { com_duas } else { Ajustes { versao_1, ..Default::default() } };
            let c = converte_com(s, &a.dentro.raiz, if qual == E::VERTEX { &entradas } else { &[] }, ajustes).map_err(|e| erro(format!("dxil-spirv: erro {e} em {qual:?}")))?;
            Ok(Estagio { qual, spv: c.spv, onda: c.onda })
        }).collect::<Result<Vec<_>>>()?;
        if let Some(m) = v.iter().position(|e| e.qual == E::MESH_EXT).filter(|_| !versao_1) {
            let pixels = v.iter().find(|e| e.qual == E::FRAGMENT).map(|e| &e.spv[..]);
            if let Some(s) = larp_vk::enxuga::enxuga(&v[m].spv, pixels) {
                prova(&v[m].spv, &s, pixels);
                v[m].spv = s;
            }
        }
        Ok(v)
    }

    /// # Safety
    /// Os estágios combinam com o layout.
    unsafe fn grafico(&self, g: &Guardado, layout: vk::PipelineLayout, origem: Origem) -> larp_vk::R<vk::Pipeline> {
        let estagios: Vec<_> = g.estagios.iter().map(|e| (e.qual, &e.spv[..])).collect();
        let liga = |b: BOOL| b.as_bool();
        let mistura: [Mistura; 8] = std::array::from_fn(|i| {
            let m = &self.mistura.RenderTarget[if liga(self.mistura.IndependentBlendEnable) { i } else { 0 }];
            Mistura { liga: liga(m.BlendEnable), cor: [m.SrcBlend.0 as u32, m.DestBlend.0 as u32, m.BlendOp.0 as u32], alfa: [m.SrcBlendAlpha.0 as u32, m.DestBlendAlpha.0 as u32, m.BlendOpAlpha.0 as u32], canais: m.RenderTargetWriteMask.into() }
        });
        let d = &self.fundo;
        let face = |f: &D3D12_DEPTH_STENCILOP_DESC| Face { ops: [f.StencilFailOp.0 as u32, f.StencilDepthFailOp.0 as u32, f.StencilPassOp.0 as u32, f.StencilFunc.0 as u32], le: d.StencilReadMask.into(), escreve: d.StencilWriteMask.into() };
        // Sem alvo de profundidade os testes não existem.
        let tem = self.formato_fundo != 0;
        let profundidade = Profundidade { liga: tem && liga(d.DepthEnable), escreve: d.DepthWriteMask == D3D12_DEPTH_WRITE_MASK_ALL, compara: d.DepthFunc.0 as u32, limites: tem && liga(d.DepthBoundsTestEnable), estencil: tem && liga(d.StencilEnable), faces: [face(&d.FrontFace), face(&d.BackFace)] };
        let r = &self.raster;
        let raster = Raster { linhas: r.FillMode == D3D12_FILL_MODE_WIREFRAME, corte: r.CullMode.0 as u32, frente_anti: liga(r.FrontCounterClockwise), desvio: [r.DepthBias as f32, r.DepthBiasClamp, r.SlopeScaledDepthBias], recorta: liga(r.DepthClipEnable) };
        // Só os atributos que cabem em formatos conhecidos; cada um depois do outro.
        let mut buffers: Vec<vk::VertexInputBindingDescription> = Vec::new();
        let mut vezes = Vec::new();
        let mut fim = [0u32; 32];
        let mut atributos = Vec::new();
        if estagios.iter().any(|e| e.0 == E::VERTEX) {
            let ordem = self.ordem();
            for (i, e) in self.entrada.iter().enumerate() {
                let f = formato(e.Format.0 as u32, false).ok_or("formato de vértice")?;
                let (n, s) = (elemento(f).0, e.InputSlot.min(31) as usize);
                let offset = if e.AlignedByteOffset == D3D12_APPEND_ALIGNED_ELEMENT { fim[s].next_multiple_of(n.min(4)) } else { e.AlignedByteOffset };
                fim[s] = offset + n;
                atributos.push(vk::VertexInputAttributeDescription { location: ordem.iter().position(|&o| o == i).unwrap_or(0) as u32, binding: e.InputSlot, format: f, offset });
                if !buffers.iter().any(|b| b.binding == e.InputSlot) {
                    let porque = if e.InputSlotClass == D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA { vk::VertexInputRate::INSTANCE } else { vk::VertexInputRate::VERTEX };
                    if repete(e) {
                        vezes.push(vk::VertexInputBindingDivisorDescriptionKHR { binding: e.InputSlot, divisor: e.InstanceDataStepRate });
                    }
                    buffers.push(vk::VertexInputBindingDescription { binding: e.InputSlot, stride: 0, input_rate: porque });
                }
            }
        }
        let topologia = match self.topologia {
            1 => vk::PrimitiveTopology::POINT_LIST,
            2 => vk::PrimitiveTopology::LINE_LIST,
            _ => vk::PrimitiveTopology::TRIANGLE_LIST,
        };
        let q = Grafico { estagios: &estagios, layout, alvos: &self.alvos, fundo: self.formato_fundo, mistura: &mistura, alfa_cobre: liga(self.mistura.AlphaToCoverageEnable), profundidade, raster, amostras: self.amostras, mascara: self.mascara, topologia, atributos: &atributos, buffers: &buffers, repete: &vezes };
        // SAFETY: a de quem chama.
        unsafe { placa().base.grafico(origem, &q) }
    }
}

/// O dado não troca a cada instância.
fn repete(e: &D3D12_INPUT_ELEMENT_DESC) -> bool {
    e.InputSlotClass == D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA && e.InstanceDataStepRate != 1
}

/// Com `VODKA_TEMPOS=pasta`: quanto levam o nosso conversor e o driver, e
/// os SPIR-V que mais demoram no driver.
mod tempos {
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Default)]
    struct Soma { n: u32, prontos: u32, conversor: Duration, driver: Duration, pior: Duration, bytes: usize }
    static SOMA: Mutex<Option<Soma>> = Mutex::new(None);

    pub fn anota(pronto: bool, conversor: Duration, driver: Duration, shaders: &[(ash::vk::ShaderStageFlags, &[u8])], estagios: &[super::Estagio], raiz: u64, bytes: usize) {
        static PASTA: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
        let Some(pasta) = PASTA.get_or_init(|| std::env::var_os("VODKA_TEMPOS")) else { return };
        let mut t = SOMA.lock().unwrap_or_else(|e| e.into_inner());
        let t = t.get_or_insert_with(Soma::default);
        t.n += 1;
        t.prontos += u32::from(pronto);
        t.conversor += conversor;
        t.driver += driver;
        t.bytes += bytes;
        if driver > t.pior {
            t.pior = driver;
            for (e, (_, dxil)) in estagios.iter().zip(shaders) {
                let b: Vec<u8> = e.spv.iter().flat_map(|p| p.to_le_bytes()).collect();
                let f = std::path::Path::new(pasta).join(format!("{:05}-{:?}-{raiz:016x}", driver.as_millis(), e.qual));
                let _ = std::fs::write(f.with_extension("spv"), b);
                let _ = std::fs::write(f.with_extension("dxil"), dxil);
            }
        }
        if t.n % 50 == 0 {
            eprintln!("larp-d3d tempos: {} pipelines, {} prontos; conversor {:.1} ms, driver {:.1} ms cada; pior {} ms; binários {} KB", t.n, t.prontos, t.conversor.as_secs_f64() * 1e3 / 50., t.driver.as_secs_f64() * 1e3 / 50., t.pior.as_millis(), t.bytes >> 10);
            (t.conversor, t.driver) = Default::default();
        }
    }
}

