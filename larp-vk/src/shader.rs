//! DXIL -> SPIR-V pelo dxil-spirv. Push constants: os endereços dos root
//! descriptors (8 bytes cada, na ordem dada), depois as constantes.
#![allow(long_running_const_eval)]
use crate::raiz::{Achado, Raiz};
use std::ffi::{c_char, c_void};

#[repr(C)]
struct D3d {
    stage: i32, kind: i32, resource_index: u32, space: u32, reg: u32, range: u32, align: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Vk {
    set: u32, binding: u32, root: u32, heap_offset: u32, use_heap: u8, tipo: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Cbv {
    vulkan: Vk, push: u8,
}
#[repr(C)]
struct Spirv {
    data: *const u32, size: usize,
}
#[repr(C)]
struct Opcao {
    tipo: i32, valor: [u32; 2],
}
#[repr(C)]
struct Entrada {
    semantica: *const c_char, indice: u32, linha: u32, linhas: u32,
}
/// Leituras e escritas de buffers pela extensão da NVIDIA, que diz ao driver o
/// alinhamento e o limite de cada uma: ele junta as vizinhas num acesso só.
static CRU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn liga_cru() {
    CRU.store(true, std::sync::atomic::Ordering::Relaxed);
}
fn cru() -> bool {
    CRU.load(std::sync::atomic::Ordering::Relaxed)
}
const BDA: i32 = 3;
type P = *mut c_void;
unsafe extern "C" {
    fn dxil_spv_parse_dxil_blob(d: *const u8, n: usize, b: *mut P) -> i32;
    fn dxil_spv_parsed_blob_free(b: P);
    fn dxil_spv_create_converter(b: P, c: *mut P) -> i32;
    fn dxil_spv_converter_free(c: P);
    fn dxil_spv_converter_set_srv_remapper(c: P, f: unsafe extern "C" fn(P, *const D3d, *mut [Vk; 2]) -> u8, u: P);
    fn dxil_spv_converter_set_cbv_remapper(c: P, f: unsafe extern "C" fn(P, *const D3d, *mut Cbv) -> u8, u: P);
    fn dxil_spv_converter_set_uav_remapper(c: P, f: unsafe extern "C" fn(P, *const D3d, *mut [Vk; 3]) -> u8, u: P);
    fn dxil_spv_converter_set_sampler_remapper(c: P, f: unsafe extern "C" fn(P, *const D3d, *mut Vk) -> u8, u: P);
    fn dxil_spv_converter_set_vertex_input_remapper(c: P, f: unsafe extern "C" fn(P, *const Entrada, *mut u32) -> u8, u: P);
    fn dxil_spv_converter_set_root_constant_word_count(c: P, n: u32);
    fn dxil_spv_converter_set_root_descriptor_count(c: P, n: u32);
    fn dxil_spv_converter_add_option(c: P, o: *const Opcao) -> i32;
    fn dxil_spv_converter_run(c: P) -> i32;
    fn dxil_spv_converter_get_compute_required_wave_size(c: P, n: *mut u32) -> i32;
    fn dxil_spv_converter_get_compiled_spirv(c: P, s: *mut Spirv) -> i32;
}

/// De onde vem um recurso do shader: o heap inteiro, um endereço ou uma tabela
/// da assinatura. Todos os tipos ocupam a mesma posição; raw e structured são SSBO.
/// Menos o raw de escrita, que é um buffer de R32_UINT: há shaders que leem uma
/// view com formato e somam nela como raw, pelo mesmo descritor.
/// 6 é um SSBO que só promete o alinhamento de um escalar.
fn de_onde(u: P, d: &D3d, classe: char) -> Option<Vk> {
    // SAFETY: `converte` passa a assinatura e a mantém viva.
    let raiz = unsafe { &*u.cast::<Raiz>() };
    let set = u32::from(classe == 's');
    let tipo = if d.kind == 12 && classe != 's' || d.kind == 11 && classe == 't' { if cru() { 6 } else { 1 } } else { 0 };
    if d.reg == u32::MAX && d.space == u32::MAX {
        return Some(Vk { set, use_heap: 1, tipo, ..Default::default() });
    }
    match raiz.acha(d.stage, classe, d.reg, d.space)? {
        Achado::Endereco(root) => Some(Vk { root, tipo: BDA, ..Default::default() }),
        Achado::Tabela(root, heap_offset) => Some(Vk { set, root, heap_offset, use_heap: 1, tipo, ..Default::default() }),
        Achado::Bloco(binding) => Some(Vk { set: raiz.conjunto_dos_blocos(), binding, ..Default::default() }),
        Achado::Constantes(_) => None,
    }
}
unsafe extern "C" fn srv(u: P, d: *const D3d, v: *mut [Vk; 2]) -> u8 {
    // SAFETY: ponteiros vivos do conversor.
    unsafe { de_onde(u, &*d, 't').map(|b| *v = [b, Vk::default()]).is_some().into() }
}
unsafe extern "C" fn uav(u: P, d: *const D3d, v: *mut [Vk; 3]) -> u8 {
    // SAFETY: ponteiros vivos do conversor.
    unsafe { de_onde(u, &*d, 'u').map(|b| *v = [b, Vk::default(), Vk::default()]).is_some().into() }
}
unsafe extern "C" fn sampler(u: P, d: *const D3d, v: *mut Vk) -> u8 {
    // SAFETY: ponteiros vivos do conversor.
    unsafe {
        let d = &*d;
        let fixo = (*u.cast::<Raiz>()).fixo(d.stage, d.reg, d.space).map(|binding| Vk { set: 2, binding, ..Default::default() });
        fixo.or_else(|| de_onde(u, d, 's')).map(|b| *v = b).is_some().into()
    }
}
unsafe extern "C" fn cbv(u: P, d: *const D3d, v: *mut Cbv) -> u8 {
    // SAFETY: ponteiros vivos do conversor.
    unsafe {
        let d = &*d;
        // O primeiro campo de `vulkan` é também o deslocamento da push constant.
        let c = match (*u.cast::<Raiz>()).acha(d.stage, 'b', d.reg, d.space) {
            Some(Achado::Constantes(set)) => Some(Cbv { vulkan: Vk { set, ..Default::default() }, push: 1 }),
            _ => de_onde(u, d, 'b').map(|vulkan| Cbv { vulkan, push: 0 }),
        };
        c.map(|c| *v = c).is_some().into()
    }
}
unsafe extern "C" fn vertice(u: P, d: *const Entrada, v: *mut u32) -> u8 {
    // SAFETY: a semântica é um texto C do conversor.
    unsafe {
        let nome = std::ffi::CStr::from_ptr((*d).semantica).to_string_lossy();
        let l = (*u.cast::<&[(String, u32)]>()).iter().position(|(n, i)| n.eq_ignore_ascii_case(&nome) && *i == (*d).indice);
        // `linha` é o registro na assinatura, não uma distância: uma matriz é
        // uma variável só, e segue pelas posições seguintes.
        l.map(|l| *v = l as u32).is_some().into()
    }
}

/// O que muda na conversão de um pipeline para outro.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ajustes {
    /// A mistura usa a segunda saída do pixel.
    pub duas_fontes: bool,
    /// Como a versão 1 convertia, para reconhecer o que ela guardou.
    pub versao_1: bool,
}
pub struct Convertido {
    pub spv: Vec<u32>,
    /// O tamanho de grupo que a computação exige, ou zero.
    pub onda: u32,
}

/// As opções fixas. Os descritores de buffer começam em qualquer múltiplo de 4,
/// mesmo onde a placa anuncia 16: as leituras não supõem mais que isso.
const OPCOES: [(i32, [u32; 2]); 13] = [
    (1, [1, 0]),  // pixels descartados viram auxiliares
    (7, [1, 0]),  // endereços
    (9, [1, 0]),  // alinhamento dos SSBO
    (10, [1, 0]), // lê imagens de escrita em qualquer formato
    (14, [1, 0]), // 16 bits entre estágios
    (16, [0, 0]), // precisão mínima fica em 32 bits
    (17, [1, 0]), // produtos de 8 bits
    (20, [1, 0]), // blocos escalares
    (21, [1, 0]), // baricêntricas
    (26, [1, 0]), // denormais de 16 bits
    (56, [1, 0]), // vetores só onde o passo garante
    // Um índice calculado que passa dos 64 KB de um bloco de constantes lê zero,
    // como no hardware: o endereço é cru, e sem isto a placa cai.
    (42, [6, 0]),
    (42, [3, 0]),
];

/// A versão da conversão: AUMENTAR ao mudar algo que decide o SPIR-V. O que
/// está em disco é então convertido de novo, e só compila o que saiu diferente.
/// (Layouts e estado dos pipelines: a versão de `cabeca`, no larp-d3d.)
pub const VERSAO: u32 = 5;

/// `entradas`: semântica e índice de cada atributo de vértice, na ordem deles;
/// as linhas de uma matriz ficam juntas e em ordem.
/// Com `VODKA_RASTRO=pasta`: o shader em conversão fica num arquivo, que some
/// quando ela acaba. O conversor aborta o processo no que não entende.
struct Rastro(Option<std::path::PathBuf>);
impl Rastro {
    fn novo(dxil: &[u8]) -> Rastro {
        static PASTA: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
        Rastro(PASTA.get_or_init(|| std::env::var_os("VODKA_RASTRO")).as_ref().and_then(|p| {
            let f = std::path::Path::new(p).join(format!("{:?}.dxil", std::thread::current().id()).replace(['(', ')'], "_"));
            std::fs::write(&f, dxil).ok().map(|()| f)
        }))
    }
}
impl Drop for Rastro {
    fn drop(&mut self) {
        if let Some(f) = &self.0 {
            let _ = std::fs::remove_file(f);
        }
    }
}

pub fn converte(dxil: &[u8], raiz: &Raiz, entradas: &[(String, u32)]) -> Result<Vec<u32>, i32> {
    converte_com(dxil, raiz, entradas, Ajustes::default()).map(|c| c.spv)
}
pub fn converte_com(dxil: &[u8], raiz: &Raiz, entradas: &[(String, u32)], ajustes: Ajustes) -> Result<Convertido, i32> {
    let _aqui = Rastro::novo(dxil);
    let ok = |r| if r == 0 { Ok(()) } else { Err(r) };
    // SAFETY: a interface C do dxil-spirv; `u` e `e` vivem até o fim de `run`.
    unsafe {
        let u: P = std::ptr::from_ref(raiz).cast_mut().cast();
        let e: P = (&raw const entradas).cast_mut().cast();
        let (mut b, mut c) = (std::ptr::null_mut(), std::ptr::null_mut());
        ok(dxil_spv_parse_dxil_blob(dxil.as_ptr(), dxil.len(), &mut b))?;
        let r = (|| {
            ok(dxil_spv_create_converter(b, &mut c))?;
            dxil_spv_converter_set_srv_remapper(c, srv, u);
            dxil_spv_converter_set_cbv_remapper(c, cbv, u);
            dxil_spv_converter_set_uav_remapper(c, uav, u);
            dxil_spv_converter_set_sampler_remapper(c, sampler, u);
            if !entradas.is_empty() {
                dxil_spv_converter_set_vertex_input_remapper(c, vertice, e);
            }
            dxil_spv_converter_set_root_constant_word_count(c, raiz.palavras);
            dxil_spv_converter_set_root_descriptor_count(c, raiz.enderecos);
            for (tipo, valor) in OPCOES.into_iter().filter(|o| !(ajustes.versao_1 && o.0 == 42)).chain([(2, [u32::from(ajustes.duas_fontes), 0]), (38, [u32::from(cru()), 0])]) {
                ok(dxil_spv_converter_add_option(c, &Opcao { tipo, valor }))?;
            }
            ok(dxil_spv_converter_run(c))?;
            let mut s = Spirv { data: std::ptr::null(), size: 0 };
            ok(dxil_spv_converter_get_compiled_spirv(c, &mut s))?;
            let mut onda = 0;
            // Uma faixa de tamanhos dá erro aqui: qualquer um dela serve.
            dxil_spv_converter_get_compute_required_wave_size(c, &mut onda);
            Ok(Convertido { spv: std::slice::from_raw_parts(s.data, s.size / 4).to_vec(), onda })
        })();
        if !c.is_null() {
            dxil_spv_converter_free(c);
        }
        dxil_spv_parsed_blob_free(b);
        r
    }
}
