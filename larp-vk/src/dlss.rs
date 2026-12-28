//! DLSS (NVIDIA) no lugar da ampliação do jogo, quando `VODKA_DLSS` pede um
//! nível. A parte que liga ao Vulkan vem no driver; o modelo
//! (`nvngx_dlss.dll`) é de quem o baixou, na pasta `VODKA_DLSS_PASTA`. Sem o
//! pedido nada aqui roda e a placa é criada como sempre.
use crate::{Base, lista::Lista};
use ash::vk;
use std::{ffi::{CStr, c_char, c_void}, ptr::{null, null_mut}, sync::{Mutex, MutexGuard, OnceLock}};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nivel {
    Dlaa,
    Qualidade,
    Equilibrado,
    Desempenho,
    Ultra,
}
impl Nivel {
    pub fn de(nome: &str) -> Option<Nivel> {
        Some(match nome.trim() {
            "dlaa" => Nivel::Dlaa,
            "qualidade" => Nivel::Qualidade,
            "equilibrado" => Nivel::Equilibrado,
            "desempenho" => Nivel::Desempenho,
            "ultra" => Nivel::Ultra,
            _ => return None,
        })
    }
    /// Em que tamanho o jogo desenha para esta saída: lados múltiplos de 16,
    /// como o jogo quer, menos no nativo.
    pub fn desenho(self, saida: [i32; 2]) -> [i32; 2] {
        let parte = match self {
            Nivel::Dlaa => return saida,
            Nivel::Qualidade => 2. / 3.,
            Nivel::Equilibrado => 0.58,
            Nivel::Desempenho => 0.5,
            Nivel::Ultra => 1. / 3.,
        };
        saida.map(|l| (((l as f32 * parte / 16.).round() as i32) * 16).clamp(16, l.max(16)))
    }
    /// `NVSDK_NGX_PerfQuality_Value`.
    fn valor(self) -> i32 {
        match self {
            Nivel::Desempenho => 0,
            Nivel::Equilibrado => 1,
            Nivel::Qualidade => 2,
            Nivel::Ultra => 3,
            Nivel::Dlaa => 5,
        }
    }
}

/// O nível pedido para esta partida.
pub fn pedido() -> Option<Nivel> {
    static P: OnceLock<Option<Nivel>> = OnceLock::new();
    *P.get_or_init(|| Nivel::de(&std::env::var("VODKA_DLSS").ok()?))
}

/// Uma imagem do quadro. Todas ficam em GENERAL.
#[derive(Clone, Copy)]
pub struct Imagem {
    pub view: vk::ImageView,
    pub imagem: vk::Image,
    pub faixa: vk::ImageSubresourceRange,
    pub formato: vk::Format,
    pub tamanho: [u32; 2],
    pub escreve: bool,
}

/// O que não muda enquanto o recurso viver.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Molde {
    pub desenho: [u32; 2],
    pub saida: [u32; 2],
    pub nivel: Nivel,
    pub hdr: bool,
    /// Os vetores de movimento têm o tamanho da saída.
    pub vetores_na_saida: bool,
    pub vetores_tremem: bool,
    pub fundo_invertido: bool,
    pub exposicao_sozinha: bool,
}
impl Molde {
    /// `NVSDK_NGX_DLSS_Feature_Flags`.
    fn opcoes(&self) -> i32 {
        i32::from(self.hdr) | i32::from(!self.vetores_na_saida) << 1 | i32::from(self.vetores_tremem) << 2 | i32::from(self.fundo_invertido) << 3 | i32::from(self.exposicao_sozinha) << 6
    }
}

/// Um quadro a ampliar.
pub struct Quadro {
    pub cor: Imagem,
    pub fundo: Imagem,
    pub vetores: Imagem,
    pub exposicao: Option<Imagem>,
    pub saida: Imagem,
    pub tremor: [f32; 2],
    pub escala: [f32; 2],
    pub desenho: [u32; 2],
    pub ms: f32,
    pub pre_exposicao: f32,
    /// A história não vale mais: corte de cena.
    pub recomeca: bool,
}

/// `NVSDK_NGX_Resource_VK` com uma imagem.
#[repr(C)]
struct RecursoNgx {
    view: vk::ImageView,
    imagem: vk::Image,
    faixa: vk::ImageSubresourceRange,
    formato: vk::Format,
    largura: u32,
    altura: u32,
    tipo: i32,
    escreve: bool,
}
const _: () = assert!(size_of::<RecursoNgx>() == 56);
impl RecursoNgx {
    fn novo(i: &Imagem) -> Self {
        RecursoNgx { view: i.view, imagem: i.imagem, faixa: i.faixa, formato: i.formato, largura: i.tamanho[0], altura: i.tamanho[1], tipo: 0, escreve: i.escreve }
    }
}

/// `NVSDK_NGX_FeatureCommonInfo`.
#[repr(C)]
struct Comum {
    pastas: *const *const u16,
    n: u32,
    interno: *mut c_void,
    log: Option<unsafe extern "C" fn(*const c_char, u32, i32)>,
    nivel_do_log: u32,
    so_este_log: bool,
}

fn deu(r: u32) -> bool {
    r & 0xfff0_0000 != 0xbad0_0000
}

/// `NVSDK_NGX_Parameter`: um objeto C++, a tabela de funções primeiro. O
/// compilador da Microsoft põe as versões de `Set` na ordem inversa da
/// declaração (conferido em `prepara`).
#[repr(C)]
struct Parametros {
    tabela: *const usize,
}
#[derive(Clone, Copy)]
struct Mapa(*mut Parametros);
macro_rules! poe {
    ($nome:ident, $i:literal, $t:ty) => {
        fn $nome(self, nome: &CStr, v: $t) {
            // SAFETY: um mapa vivo do NGX, e a posição é a desta versão.
            unsafe {
                let f: unsafe extern "C" fn(*mut Parametros, *const c_char, $t) = std::mem::transmute((*self.0).tabela.add($i).read());
                f(self.0, nome.as_ptr(), v);
            }
        }
    };
}
impl Mapa {
    poe!(ponteiro, 0, *const c_void);
    poe!(inteiro, 3, i32);
    poe!(natural, 4, u32);
    poe!(real, 6, f32);
    fn le(self, i: usize, nome: &CStr) -> Option<u64> {
        let mut v = 0u64;
        // SAFETY: como `poe`; toda versão de `Get` escreve no máximo 8 bytes.
        let r = unsafe {
            let f: unsafe extern "C" fn(*const Parametros, *const c_char, *mut u64) -> u32 = std::mem::transmute((*self.0).tabela.add(i).read());
            f(self.0, nome.as_ptr(), &mut v)
        };
        deu(r).then_some(v)
    }
    fn le_inteiro(self, nome: &CStr) -> Option<i32> {
        self.le(11, nome).map(|v| v as u32 as i32)
    }
}

type Aloca = unsafe extern "C" fn(*mut *mut Parametros) -> u32;
type Solta = unsafe extern "C" fn(*mut Parametros) -> u32;
type Cria = unsafe extern "C" fn(vk::Device, vk::CommandBuffer, i32, *mut Parametros, *mut *mut c_void) -> u32;
type Avalia = unsafe extern "C" fn(vk::CommandBuffer, *const c_void, *const Parametros, *const c_void) -> u32;
type Larga = unsafe extern "C" fn(*mut c_void) -> u32;
type Extensoes = unsafe extern "C" fn(*mut u32, *mut *const *const c_char, *mut u32, *mut *const *const c_char) -> u32;
type Inicia = unsafe extern "C" fn(*const c_char, i32, *const c_char, *const u16, vk::Instance, vk::PhysicalDevice, vk::Device, vk::PFN_vkGetInstanceProcAddr, vk::PFN_vkGetDeviceProcAddr, u32, *const Comum) -> u32;

struct Ngx {
    aloca: Aloca,
    solta: Solta,
    cria: Cria,
    avalia: Avalia,
    larga: Larga,
    /// `NVSDK_NGX_DLSS_Hint_Render_Preset`; 0 deixa o que a NVIDIA escolhe.
    modelo: u32,
}
static NGX: OnceLock<Ngx> = OnceLock::new();
/// O NGX não aceita duas chamadas ao mesmo tempo.
fn vez() -> MutexGuard<'static, ()> {
    static V: Mutex<()> = Mutex::new(());
    V.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(windows)]
mod nucleo {
    use super::*;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(nome: *const u16) -> *mut c_void;
        fn GetProcAddress(m: *mut c_void, nome: *const c_char) -> *const c_void;
    }
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(raiz: isize, chave: *const u16, valor: *const u16, tipos: u32, tipo: *mut u32, dado: *mut u16, n: *mut u32) -> i32;
    }
    /// A pasta em que o driver diz ter posto o NGX.
    fn pasta() -> Option<String> {
        let (c, v, mut s) = (larga(r"SOFTWARE\NVIDIA Corporation\Global\NGXCore"), larga("FullPath"), [0u16; 1024]);
        let mut n = size_of_val(&s) as u32;
        // SAFETY: textos terminados e um espaço de `n` bytes; HKEY_LOCAL_MACHINE, só texto.
        let r = unsafe { RegGetValueW(0x8000_0002u32 as i32 as isize, c.as_ptr(), v.as_ptr(), 2, null_mut(), s.as_mut_ptr(), &mut n) };
        (r == 0).then(|| String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]))
    }
    pub fn modulo() -> Option<usize> {
        static M: OnceLock<usize> = OnceLock::new();
        let m = *M.get_or_init(|| {
            let do_driver = pasta().map(|p| format!(r"{}\_nvngx.dll", p.trim_end_matches('\\')));
            // SAFETY: caminhos terminados.
            do_driver.into_iter().chain(["_nvngx.dll".into(), "nvngx.dll".into()]).map(|n| unsafe { LoadLibraryW(larga(&n).as_ptr()) } as usize).find(|m| *m != 0).unwrap_or(0)
        });
        (m != 0).then_some(m)
    }
    pub fn funcao(nome: &CStr) -> Result<*const c_void, String> {
        let m = modulo().ok_or("o driver não trouxe o NGX")?;
        // SAFETY: módulo carregado e nome terminado.
        let f = unsafe { GetProcAddress(m as _, nome.as_ptr()) };
        if f.is_null() { Err(format!("o NGX do driver não tem {}", nome.to_string_lossy())) } else { Ok(f) }
    }
}
#[cfg(not(windows))]
mod nucleo {
    use super::*;
    pub fn funcao(_: &CStr) -> Result<*const c_void, String> {
        Err("só no Windows ou no Proton".into())
    }
}

fn larga(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// As extensões que o NGX quer na instância e na placa. Vazias sem o pedido.
pub(crate) fn extensoes() -> [Vec<&'static CStr>; 2] {
    if pedido().is_none() {
        return Default::default();
    }
    let Ok(f) = nucleo::funcao(c"NVSDK_NGX_VULKAN_RequiredExtensions") else { return Default::default() };
    let (mut ni, mut nd, mut i, mut d) = (0, 0, null(), null());
    // SAFETY: a assinatura de `nvsdk_ngx_vk.h`; as listas são textos do NGX, que fica carregado.
    unsafe {
        let r = std::mem::transmute::<*const c_void, Extensoes>(f)(&mut ni, &mut i, &mut nd, &mut d);
        let lista = |n: u32, p: *const *const c_char| if !deu(r) || p.is_null() { Vec::new() } else { std::slice::from_raw_parts(p, n as usize).iter().map(|&t| CStr::from_ptr::<'static>(t)).collect() };
        [lista(ni, i), lista(nd, d)]
    }
}
/// As que faltam pedir: a placa tem, e ainda não estão na lista. A dos
/// endereços de buffer é a versão antiga da que o Vulkan 1.2 já liga, e as
/// duas juntas não valem.
pub(crate) fn que_faltam(quer: Vec<&'static CStr>, tem: &[vk::ExtensionProperties], ja: &[*const c_char]) -> Vec<*const c_char> {
    quer.into_iter()
        .filter(|n| *n != ash::ext::buffer_device_address::NAME && tem.iter().any(|e| e.extension_name_as_c_str() == Ok(*n)))
        // SAFETY: nomes terminados.
        .filter(|n| !ja.iter().any(|j| unsafe { CStr::from_ptr(*j) } == *n))
        .map(CStr::as_ptr)
        .collect()
}

unsafe extern "C" fn escuta(t: *const c_char, _: u32, _: i32) {
    if !t.is_null() {
        // SAFETY: um texto terminado, vivo durante a chamada.
        eprintln!("ngx: {}", unsafe { CStr::from_ptr(t) }.to_string_lossy().trim_end());
    }
}

/// Liga o NGX a esta placa e confere que o DLSS está lá.
/// # Safety
/// `b` vive com o processo.
pub unsafe fn prepara(b: &'static Base) -> Result<(), String> {
    if NGX.get().is_some() {
        return Ok(());
    }
    // SAFETY: assinaturas de `nvsdk_ngx_vk.h`; os textos e a descrição vivem para sempre.
    unsafe {
        if b.inst.get_physical_device_properties(b.fis).vendor_id != 0x10de {
            return Err("a placa não é NVIDIA".into());
        }
        use nucleo::funcao as f;
        use std::mem::transmute as t;
        let inicia: Inicia = t(f(c"NVSDK_NGX_VULKAN_Init_ProjectID_Ext")?);
        let capacidades: Aloca = t(f(c"NVSDK_NGX_VULKAN_GetCapabilityParameters")?);
        let ngx = Ngx {
            aloca: t::<*const c_void, Aloca>(f(c"NVSDK_NGX_VULKAN_AllocateParameters")?),
            solta: t::<*const c_void, Solta>(f(c"NVSDK_NGX_VULKAN_DestroyParameters")?),
            cria: t::<*const c_void, Cria>(f(c"NVSDK_NGX_VULKAN_CreateFeature1")?),
            avalia: t::<*const c_void, Avalia>(f(c"NVSDK_NGX_VULKAN_EvaluateFeature")?),
            larga: t::<*const c_void, Larga>(f(c"NVSDK_NGX_VULKAN_ReleaseFeature")?),
            modelo: std::env::var("VODKA_DLSS_MODELO").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0),
        };
        let pasta = std::env::var("VODKA_DLSS_PASTA").map_err(|_| "falta a pasta do DLSS")?;
        let pastas: &'static [*const u16] = Box::leak(Box::new([Box::leak(larga(&pasta).into_boxed_slice()).as_ptr()]));
        let fala = std::env::var("VODKA_DLSS_LOG").is_ok_and(|v| v.trim() == "1");
        let info: &'static Comum = Box::leak(Box::new(Comum { pastas: pastas.as_ptr(), n: 1, interno: null_mut(), log: fala.then_some(escuta as _), nivel_do_log: u32::from(fala), so_este_log: fala }));
        let _v = vez();
        // Um identificador de projeto nosso, motor "próprio", SDK 1.5.
        let r = inicia(c"6e0c1f52-5b0a-4c1e-9d63-2f1a7c9b4d10".as_ptr(), 0, c"1.0".as_ptr(), larga(&std::env::temp_dir().to_string_lossy()).as_ptr(), b.inst.handle(), b.fis, b.dev.handle(), b.entry.static_fn().get_instance_proc_addr, b.inst.fp_v1_0().get_device_proc_addr, 0x15, info);
        if !deu(r) {
            return Err(format!("o NGX recusou iniciar ({r:#x})"));
        }
        let mut p = null_mut();
        let r = capacidades(&mut p);
        if !deu(r) || p.is_null() {
            return Err(format!("o NGX não disse o que tem ({r:#x})"));
        }
        let m = Mapa(p);
        // As posições das funções: o que se escreve tem de voltar igual.
        (m.natural(c"cachaca.n", 0x1234_5678), m.real(c"cachaca.r", 2.5));
        let certo = m.le(12, c"cachaca.n").map(|v| v as u32) == Some(0x1234_5678) && m.le(14, c"cachaca.r").map(|v| v as u32) == Some(2.5f32.to_bits());
        let (tem, velho, motivo) = (m.le_inteiro(c"SuperSampling.Available"), m.le_inteiro(c"SuperSampling.NeedsUpdatedDriver"), m.le_inteiro(c"SuperSampling.FeatureInitResult"));
        (ngx.solta)(p);
        if !certo {
            return Err("o NGX deste driver tem outra forma".into());
        }
        if velho.is_some_and(|v| v != 0) {
            return Err("o DLSS pede um driver mais novo".into());
        }
        if tem != Some(1) {
            return Err(format!("o DLSS não está disponível ({:#x})", motivo.unwrap_or(0)));
        }
        let _ = NGX.set(ngx);
        Ok(())
    }
}

/// O DLSS criado para um molde. Só pode sair depois que a placa terminou a
/// última lista que o usou.
pub struct Dlss {
    pub molde: Molde,
    punho: *mut c_void,
    mapa: Mapa,
}
// SAFETY: dois ponteiros do NGX, usados só na `vez`.
unsafe impl Send for Dlss {}
// SAFETY: como acima.
unsafe impl Sync for Dlss {}
impl Drop for Dlss {
    fn drop(&mut self) {
        if let Some(n) = NGX.get() {
            let _v = vez();
            // SAFETY: são nossos, e a placa não os usa mais.
            unsafe {
                (n.larga)(self.punho);
                (n.solta)(self.mapa.0);
            }
        }
    }
}
impl Dlss {
    /// # Safety
    /// A lista está aberta, numa fila que computa.
    pub unsafe fn novo(l: &mut Lista, molde: Molde) -> Result<Dlss, String> {
        let n = NGX.get().ok_or("o NGX não foi ligado")?;
        // SAFETY: a de quem chama; o mapa é solto se a criação falha.
        unsafe {
            let (dev, c) = l.crua();
            let _v = vez();
            let mut p = null_mut();
            let r = (n.aloca)(&mut p);
            if !deu(r) || p.is_null() {
                return Err(format!("sem mapa de parâmetros ({r:#x})"));
            }
            let m = Mapa(p);
            (m.natural(c"CreationNodeMask", 1), m.natural(c"VisibilityNodeMask", 1));
            (m.natural(c"Width", molde.desenho[0]), m.natural(c"Height", molde.desenho[1]));
            (m.natural(c"OutWidth", molde.saida[0]), m.natural(c"OutHeight", molde.saida[1]));
            m.inteiro(c"PerfQualityValue", molde.nivel.valor());
            m.inteiro(c"DLSS.Feature.Create.Flags", molde.opcoes());
            m.inteiro(c"DLSS.Enable.Output.Subrects", 0);
            m.inteiro(c"FreeMemOnReleaseFeature", 1);
            if n.modelo != 0 {
                for nome in [c"DLSS.Hint.Render.Preset.DLAA", c"DLSS.Hint.Render.Preset.Quality", c"DLSS.Hint.Render.Preset.Balanced", c"DLSS.Hint.Render.Preset.Performance", c"DLSS.Hint.Render.Preset.UltraPerformance"] {
                    m.natural(nome, n.modelo);
                }
            }
            let mut punho = null_mut();
            let r = (n.cria)(dev.handle(), c, 1, p, &mut punho);
            l.estrangeira();
            if !deu(r) || punho.is_null() {
                (n.solta)(p);
                return Err(format!("o NGX não criou o DLSS ({r:#x})"));
            }
            Ok(Dlss { molde, punho, mapa: m })
        }
    }
    /// # Safety
    /// Como `novo`; as imagens vivem até a lista rodar.
    pub unsafe fn amplia(&self, l: &mut Lista, q: &Quadro) -> Result<(), String> {
        let n = NGX.get().ok_or("o NGX não foi ligado")?;
        let (cor, fundo, vetores, saida) = (RecursoNgx::novo(&q.cor), RecursoNgx::novo(&q.fundo), RecursoNgx::novo(&q.vetores), RecursoNgx::novo(&q.saida));
        let exposicao = q.exposicao.as_ref().map(RecursoNgx::novo);
        let p = |r: &RecursoNgx| std::ptr::from_ref(r).cast::<c_void>();
        l.tudo_espera();
        let (_, c) = l.crua();
        let _v = vez();
        let m = self.mapa;
        (m.ponteiro(c"Color", p(&cor)), m.ponteiro(c"Depth", p(&fundo)), m.ponteiro(c"MotionVectors", p(&vetores)), m.ponteiro(c"Output", p(&saida)));
        m.ponteiro(c"ExposureTexture", exposicao.as_ref().map_or(null(), p));
        (m.real(c"Jitter.Offset.X", q.tremor[0]), m.real(c"Jitter.Offset.Y", q.tremor[1]));
        let escala = q.escala.map(|e| if e == 0. { 1. } else { e });
        (m.real(c"MV.Scale.X", escala[0]), m.real(c"MV.Scale.Y", escala[1]));
        (m.inteiro(c"Reset", i32::from(q.recomeca)), m.real(c"Sharpness", 0.));
        (m.natural(c"DLSS.Render.Subrect.Dimensions.Width", q.desenho[0]), m.natural(c"DLSS.Render.Subrect.Dimensions.Height", q.desenho[1]));
        // Um valor inválido apagaria a imagem.
        m.real(c"DLSS.Pre.Exposure", if q.pre_exposicao.is_finite() && q.pre_exposicao > 0. { q.pre_exposicao } else { 1. });
        (m.real(c"DLSS.Exposure.Scale", 1.), m.real(c"FrameTimeDeltaInMsec", q.ms));
        // SAFETY: a de quem chama; os recursos vivem durante a chamada, que os lê.
        let r = unsafe { (n.avalia)(c, self.punho, m.0, null()) };
        l.estrangeira();
        l.tudo_espera();
        if deu(r) { Ok(()) } else { Err(format!("o DLSS recusou o quadro ({r:#x})")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_nivel_tem_o_seu_tamanho() {
        let t = |n: &str| Nivel::de(n).unwrap().desenho([1920, 1080]);
        assert_eq!(t("dlaa"), [1920, 1080]);
        assert_eq!(t("qualidade"), [1280, 720]);
        assert_eq!(t("equilibrado"), [1120, 624]);
        assert_eq!(t("desempenho"), [960, 544]);
        assert_eq!(t("ultra"), [640, 368]);
        assert_eq!(Nivel::de("0"), None);
    }
    #[test]
    fn as_opcoes_sao_as_da_nvidia() {
        let m = Molde { desenho: [1; 2], saida: [1; 2], nivel: Nivel::Dlaa, hdr: true, vetores_na_saida: false, vetores_tremem: false, fundo_invertido: true, exposicao_sozinha: false };
        assert_eq!(m.opcoes(), 0b1011);
        assert_eq!(Molde { exposicao_sozinha: true, vetores_na_saida: true, ..m }.opcoes(), 0b100_1001);
    }
}
