//! A ampliação do jogo feita pelo DLSS, quando o lançador pede um nível
//! (`VODKA_DLSS`). O jogo já sabe entregar cor, profundidade e movimento a um
//! ampliador de fora: chama quatro funções do FidelityFX, e são elas que
//! respondemos aqui. O nível vale a partida inteira.
use crate::object::This;
pub use larp_d3d::dlss::Nivel;
use larp_d3d::dlss::{Dlss, Molde, Quadro, pedido};
use std::{ffi::c_void, sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, Ordering::Relaxed}}};

// Os códigos de `ffx_api.h` e `ffx_upscale.h`.
const OK: u32 = 0;
const ERRO: u32 = 1;
const TIPO_DESCONHECIDO: u32 = 2;
const PARAMETRO: u32 = 6;
const CRIA: u64 = 0x10000;
const AMPLIA: u64 = 0x10001;
const FASES: u64 = 0x10004;
const TREMOR: u64 = 0x10005;
const MEMORIA: u64 = 0x10008;

struct Contexto {
    opcoes: u32,
    max: [u32; 2],
    feito: Mutex<Option<Arc<Dlss>>>,
}

static LIGADO: OnceLock<Nivel> = OnceLock::new();
/// O nível em uso; `None`, o jogo amplia do jeito dele.
pub fn ligado() -> Option<Nivel> {
    LIGADO.get().copied()
}
pub fn quer() -> bool {
    pedido().is_some()
}
/// Liga o DLSS à placa, que já existe. O erro diz por que não deu.
pub fn prepara() -> Result<Nivel, String> {
    let n = pedido().ok_or("não foi pedido")?;
    larp_d3d::prepara_dlss()?;
    Ok(*LIGADO.get_or_init(|| n))
}

fn le<T: Copy>(d: *const u8, em: usize) -> T {
    // SAFETY: um campo da descrição que o jogo passou, pela forma de `ffx_upscale.h`.
    unsafe { d.add(em).cast::<T>().read_unaligned() }
}
/// Dito uma vez só.
fn avisa(dito: &AtomicBool, o_que: impl FnOnce() -> String) {
    if !dito.swap(true, Relaxed) {
        tracing::warn!("DLSS: {}", o_que());
    }
}

/// `ffxCreateContext`. O jogo não olha a resposta: o contexto sai sempre.
pub extern "system" fn cria(contexto: *mut *mut c_void, d: *const u8, _: *const c_void) -> u32 {
    if contexto.is_null() || d.is_null() {
        return PARAMETRO;
    }
    if le::<u64>(d, 0) != CRIA {
        return TIPO_DESCONHECIDO;
    }
    let c = Contexto { opcoes: le(d, 0x10), max: [le(d, 0x14), le(d, 0x18)], feito: Mutex::default() };
    tracing::info!("DLSS: o jogo abriu o ampliador, desenho até {}x{}, saída até {}x{}, opções {:#x}", c.max[0], c.max[1], le::<u32>(d, 0x1c), le::<u32>(d, 0x20), c.opcoes);
    // SAFETY: o lugar que o jogo deu para o contexto.
    unsafe { contexto.write(Box::into_raw(Box::new(c)).cast()) };
    OK
}
/// `ffxDestroyContext`. As listas que ainda não rodaram seguram o DLSS.
pub extern "system" fn destroi(contexto: *mut *mut c_void, _: *const c_void) -> u32 {
    // SAFETY: o lugar do jogo, com o que `cria` pôs; ele o destrói uma vez.
    unsafe {
        if contexto.is_null() || contexto.read().is_null() {
            return PARAMETRO;
        }
        drop(Box::from_raw(contexto.read().cast::<Contexto>()));
        contexto.write(std::ptr::null_mut());
    }
    OK
}

/// A sequência de Halton, como o FSR a calcula.
fn halton(mut i: i32, base: i32) -> f32 {
    let (mut f, mut r) = (1f32, 0f32);
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}
/// `ffxQuery`: quantas posições de tremor há, cada uma delas, e a memória.
pub extern "system" fn pergunta(_: *mut *mut c_void, d: *mut u8) -> u32 {
    if d.is_null() {
        return PARAMETRO;
    }
    let d = d.cast_const();
    // SAFETY: os ponteiros de resposta são do jogo.
    unsafe {
        match le::<u64>(d, 0) {
            FASES => {
                let (desenho, saida, r) = (le::<u32>(d, 0x10), le::<u32>(d, 0x14), le::<*mut i32>(d, 0x18));
                if desenho == 0 || r.is_null() {
                    return PARAMETRO;
                }
                r.write((8. * (saida as f32 / desenho as f32).powi(2)) as i32);
            }
            TREMOR => {
                let (i, n, x, y) = (le::<i32>(d, 0x10), le::<i32>(d, 0x14), le::<*mut f32>(d, 0x18), le::<*mut f32>(d, 0x20));
                if n <= 0 || x.is_null() || y.is_null() {
                    return PARAMETRO;
                }
                let i = i.rem_euclid(n) + 1;
                x.write(halton(i, 2) - 0.5);
                y.write(halton(i, 3) - 0.5);
            }
            MEMORIA => {
                let r = le::<*mut [u64; 2]>(d, 0x10);
                if r.is_null() {
                    return PARAMETRO;
                }
                r.write_unaligned([0; 2]);
            }
            _ => return TIPO_DESCONHECIDO,
        }
    }
    OK
}

/// A imagem que está no lugar de uma textura do jogo, pronta para `estado`.
fn imagem(list: &crate::host::HostList, t: This, escreve: bool) -> Option<larp_d3d::dlss::Imagem> {
    if t.is_null() {
        return None;
    }
    if !escreve && let Some(fonte) = crate::resource::alias_of(t) {
        crate::texture::alias(list, t, fonte);
    }
    crate::list::uses(list, t, if escreve { 0x8 } else { 0x40 });
    let r = crate::resource::host_resource(t)?;
    list.keep(r);
    larp_d3d::criador::para_dlss(r, escreve)
}

/// `ffxDispatch`: o quadro, ampliado no ponto em que está a lista do jogo.
pub extern "system" fn amplia(contexto: *mut *mut c_void, d: *const u8) -> u32 {
    if contexto.is_null() || d.is_null() {
        return PARAMETRO;
    }
    if le::<u64>(d, 0) != AMPLIA {
        return TIPO_DESCONHECIDO;
    }
    // SAFETY: o que `cria` pôs, vivo até o jogo destruir.
    let Some(ctx) = (unsafe { contexto.read().cast::<Contexto>().as_ref() }) else { return PARAMETRO };
    let Some(nivel) = ligado() else { return ERRO };
    let textura = |em| le::<usize>(d, em) as This;
    let (desenho, saida): ([u32; 2], [u32; 2]) = (le(d, 0x178), le(d, 0x180));
    let mut r = ERRO;
    crate::list::with_state(textura(0x10), |list, state| {
        let exposicao = imagem(list, textura(0xa8), false);
        let (Some(cor), Some(fundo), Some(vetores), Some(final_)) = (imagem(list, textura(0x18), false), imagem(list, textura(0x48), false), imagem(list, textura(0x78), false), imagem(list, textura(0x138), true)) else {
            static DITO: AtomicBool = AtomicBool::new(false);
            avisa(&DITO, || "um quadro veio sem uma das imagens, e a saída ficou como estava".into());
            return;
        };
        // As barreiras que o jogo já pediu vêm antes do que gravamos.
        list.note_gpu_commands(|| false);
        let opcao = |b: u32| ctx.opcoes & 1 << b != 0;
        let molde = Molde {
            desenho: std::array::from_fn(|i| ctx.max[i].min(saida[i]).max(desenho[i])),
            saida,
            nivel,
            hdr: opcao(0),
            vetores_na_saida: opcao(1),
            vetores_tremem: opcao(2),
            fundo_invertido: opcao(3),
            exposicao_sozinha: opcao(5) || exposicao.is_none(),
        };
        let q = Quadro { cor, fundo, vetores, exposicao, saida: final_, tremor: le(d, 0x168), escala: le(d, 0x170), desenho, ms: le(d, 0x190), pre_exposicao: le(d, 0x194), recomeca: le::<u8>(d, 0x198) != 0 };
        let mut feito = ctx.feito.lock().unwrap_or_else(|e| e.into_inner());
        let antes = feito.as_ref().map(|f| f.molde);
        // SAFETY: a lista está aberta, e segura as imagens e o DLSS até rodar.
        let deu = unsafe { larp_d3d::lista::dlss(&list.list, &mut feito, molde, &q) };
        // (O nosso motor repõe o que o jogo tinha posto; a tradução só não
        // pode contar com o pipeline de computação dela.)
        state.host_compute_lost();
        if let Some(f) = &*feito {
            list.hold(Box::new(f.clone()));
        }
        drop(feito);
        match deu {
            Ok(()) => {
                r = OK;
                if antes != Some(molde) {
                    tracing::info!("DLSS: {nivel:?}, {}x{} para {}x{}; {molde:?}; movimento {:?}, formatos {:?}", desenho[0], desenho[1], saida[0], saida[1], q.escala, [q.cor.formato, q.fundo.formato, q.vetores.formato, q.saida.formato]);
                }
            }
            Err(e) => {
                static DITO: AtomicBool = AtomicBool::new(false);
                avisa(&DITO, || e);
            }
        }
    });
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_tremor_e_o_do_fsr() {
        let (mut n, mut x, mut y) = (0i32, 0f32, 0f32);
        let mut d = [0u8; 0x28];
        d[..8].copy_from_slice(&FASES.to_le_bytes());
        d[0x10..0x14].copy_from_slice(&1280u32.to_le_bytes());
        d[0x14..0x18].copy_from_slice(&1920u32.to_le_bytes());
        d[0x18..0x20].copy_from_slice(&(&raw mut n as usize).to_le_bytes());
        assert_eq!(pergunta(std::ptr::null_mut(), d.as_mut_ptr()), OK);
        assert_eq!(n, 18);
        d[..8].copy_from_slice(&TREMOR.to_le_bytes());
        d[0x10..0x14].copy_from_slice(&18i32.to_le_bytes());
        d[0x14..0x18].copy_from_slice(&18i32.to_le_bytes());
        d[0x18..0x20].copy_from_slice(&(&raw mut x as usize).to_le_bytes());
        d[0x20..0x28].copy_from_slice(&(&raw mut y as usize).to_le_bytes());
        assert_eq!(pergunta(std::ptr::null_mut(), d.as_mut_ptr()), OK);
        // A 18ª volta à primeira: 1/2 e 1/3.
        assert!((x - 0.0).abs() < 1e-6 && (y - (1. / 3. - 0.5)).abs() < 1e-6);
    }
}
