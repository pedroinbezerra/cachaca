//! A assinatura do jogo (o que cada desenho entrega aos shaders) em push
//! constants: os endereços primeiro (8 bytes), depois as palavras (tabelas,
//! pelo índice no heap, e constantes). Cabe sempre: as 64 palavras da
//! assinatura são os 256 bytes que as placas oferecem.
use crate::{Base, R};
use ash::vk;
use std::sync::{OnceLock, atomic::{AtomicU64, Ordering::{Acquire, Release}}};

/// De um endereço ao buffer que o cobre: qual, onde, e quanto resta dele.
pub type Acha = fn(u64) -> Option<(vk::Buffer, u64, u64)>;
static EMPURRA: OnceLock<Acha> = OnceLock::new();
/// Na NVIDIA um bloco de constantes entregue por endereço é lido como memória
/// comum; como descritor, passa pelo caminho próprio de constantes, bem mais
/// rápido. Chamar antes da primeira assinatura: vale para todas as seguintes.
pub fn empurra_constantes(b: &Base, acha: Acha) {
    if b.empurra.is_some() {
        let _ = EMPURRA.set(acha);
    }
}
/// Muda a cada buffer que sai: o que se achou antes pode não valer mais.
static VEZ: AtomicU64 = AtomicU64::new(0);
pub fn buffer_saiu() {
    VEZ.fetch_add(1, Release);
}
pub(crate) fn vez() -> u64 {
    VEZ.load(Acquire)
}

/// O último buffer achado por uma lista, numa das posições de bloco.
#[derive(Clone, Copy, Default)]
pub(crate) struct Visto {
    de: u64,
    n: u64,
    buffer: vk::Buffer,
    vez: u64,
}
impl Visto {
    /// Como `acha_buffer`, sem procurar de novo o que cai na mesma faixa.
    /// `vez`: a de [`vez`], lida antes. `VODKA_AUD_BUFFER=0` sempre procura.
    pub(crate) fn acha(&mut self, e: u64, vez: u64, procura: impl FnOnce(u64) -> Option<(vk::Buffer, u64, u64)>) -> Option<(vk::Buffer, u64, u64)> {
        let em = e.wrapping_sub(self.de);
        if self.vez == vez && em < self.n {
            return Some((self.buffer, em, self.n - em));
        }
        let r = procura(e);
        static GUARDA: OnceLock<bool> = OnceLock::new();
        if let Some((buffer, em, resta)) = r && *GUARDA.get_or_init(|| std::env::var("VODKA_AUD_BUFFER").map_or(true, |v| v != "0")) {
            *self = Visto { de: e - em, n: em + resta, buffer, vez };
        }
        r
    }
}
pub(crate) fn acha_buffer(e: u64) -> Option<(vk::Buffer, u64, u64)> {
    EMPURRA.get().and_then(|f| f(e))
}

/// Os estágios, com os números do dxil-spirv; `TODOS` é visível em qualquer um.
pub const TODOS: i32 = 0;
pub const VS: i32 = 1;
pub const PS: i32 = 5;
pub const CS: i32 = 6;
pub const MS: i32 = 14;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Faixa {
    /// 't', 'u', 'b' ou 's'.
    pub classe: char,
    pub reg: u32,
    pub espaco: u32,
    pub quantos: u32,
    /// Posição na tabela.
    pub inicio: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Param {
    Endereco { classe: char, reg: u32, espaco: u32 },
    Constantes { reg: u32, espaco: u32, palavras: u32 },
    Tabela(Vec<Faixa>),
}

#[derive(Clone)]
pub struct Fixo {
    pub estagio: i32,
    pub reg: u32,
    pub espaco: u32,
    pub desc: vk::SamplerCreateInfo<'static>,
}

pub enum Achado {
    /// O n-ésimo endereço.
    Endereco(u32),
    /// A palavra do índice da tabela, e a distância dentro dela.
    Tabela(u32, u32),
    Constantes(u32),
    /// O n-ésimo bloco de constantes entregue como descritor.
    Bloco(u32),
}

#[derive(Clone, Default)]
pub struct Raiz {
    pub params: Vec<(i32, Param)>,
    /// A palavra de cada parâmetro, contada do início das push constants.
    pub onde: Vec<u32>,
    pub enderecos: u32,
    /// Palavras depois dos endereços.
    pub palavras: u32,
    /// Blocos de constantes que vão como descritores: os endereços deles ficam
    /// depois das push constants, e não são enviados com elas.
    pub blocos: u32,
    pub fixos: Vec<Fixo>,
}

impl Raiz {
    pub fn nova(params: Vec<(i32, Param)>, fixos: Vec<Fixo>) -> R<Raiz> {
        let bloco = |p: &Param| EMPURRA.get().is_some() && matches!(p, Param::Endereco { classe: 'b', .. });
        let blocos = params.iter().filter(|p| bloco(&p.1)).count() as u32;
        let enderecos = params.iter().filter(|p| matches!(p.1, Param::Endereco { .. })).count() as u32 - blocos;
        let soltas: u32 = params.iter().map(|p| match &p.1 {
            Param::Endereco { .. } => 0,
            Param::Tabela(_) => 1,
            Param::Constantes { palavras, .. } => *palavras,
        }).sum();
        let (mut e, mut p, mut c, mut onde) = (0, 2 * enderecos, 2 * enderecos + soltas, Vec::new());
        for (_, q) in &params {
            let (a, n) = match q {
                q if bloco(q) => (&mut c, 2),
                Param::Endereco { .. } => (&mut e, 2),
                Param::Tabela(_) => (&mut p, 1),
                Param::Constantes { palavras, .. } => (&mut p, *palavras),
            };
            onde.push(*a);
            *a += n;
        }
        if c > 64 {
            return Err(format!("assinatura de {c} palavras").into());
        }
        Ok(Raiz { params, onde, enderecos, palavras: soltas, blocos, fixos })
    }

    /// Quantas palavras vão nas push constants.
    pub fn enviadas(&self) -> u32 {
        2 * self.enderecos + self.palavras
    }
    /// O conjunto dos blocos de constantes: o último.
    pub fn conjunto_dos_blocos(&self) -> u32 {
        2 + u32::from(!self.fixos.is_empty())
    }
    pub fn acha(&self, estagio: i32, classe: char, reg: u32, espaco: u32) -> Option<Achado> {
        let (base, fim) = (2 * self.enderecos, self.enviadas());
        self.params.iter().zip(&self.onde).filter(|((e, _), _)| *e == TODOS || *e == estagio).find_map(|((_, p), &o)| match p {
            Param::Endereco { classe: c, reg: r, espaco: s } => ((*c, *r, *s) == (classe, reg, espaco)).then_some(if self.blocos > 0 && o >= fim { Achado::Bloco((o - fim) / 2) } else { Achado::Endereco(o / 2) }),
            Param::Constantes { reg: r, espaco: s, .. } => (('b', *r, *s) == (classe, reg, espaco)).then_some(Achado::Constantes(o - base)),
            Param::Tabela(f) => f.iter().find(|f| (f.classe, f.espaco) == (classe, espaco) && reg >= f.reg && reg - f.reg < f.quantos).map(|f| Achado::Tabela(o - base, f.inicio + reg - f.reg)),
        })
    }
    pub fn fixo(&self, estagio: i32, reg: u32, espaco: u32) -> Option<u32> {
        self.fixos.iter().position(|f| (f.estagio == TODOS || f.estagio == estagio) && (f.reg, f.espaco) == (reg, espaco)).map(|i| i as u32)
    }

    /// # Safety
    /// O layout devolvido vive até o último pipeline e lista que o usam.
    pub unsafe fn layout(&self, b: &Base) -> R<vk::PipelineLayout> {
        // SAFETY: criação simples; os samplers vivem tanto quanto o layout.
        unsafe {
            let s = self.fixos.iter().map(|f| b.dev.create_sampler(&f.desc, None)).collect::<Result<Vec<_>, _>>()?;
            self.layout_com(b, &s)
        }
    }
    /// Com os samplers fixos já feitos, na ordem deles.
    /// # Safety
    /// Os samplers e o layout vivem até o último pipeline e lista que os usam.
    pub unsafe fn layout_com(&self, b: &Base, s: &[vk::Sampler]) -> R<vk::PipelineLayout> {
        // SAFETY: a de quem chama.
        unsafe {
            let mut conjuntos = b.conjuntos.to_vec();
            if !s.is_empty() {
                let l: Vec<_> = (0..s.len()).map(|i| vk::DescriptorSetLayoutBinding::default().binding(i as u32).descriptor_type(vk::DescriptorType::SAMPLER).stage_flags(vk::ShaderStageFlags::ALL).immutable_samplers(std::slice::from_ref(&s[i]))).collect();
                let f = vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT | vk::DescriptorSetLayoutCreateFlags::EMBEDDED_IMMUTABLE_SAMPLERS_EXT;
                conjuntos.push(b.dev.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&l).flags(f), None)?);
            }
            if self.blocos > 0 {
                let l: Vec<_> = (0..self.blocos).map(|i| vk::DescriptorSetLayoutBinding::default().binding(i).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).descriptor_count(1).stage_flags(vk::ShaderStageFlags::ALL)).collect();
                let f = vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT | vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR_KHR;
                conjuntos.push(b.dev.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&l).flags(f), None)?);
            }
            let faixa = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::ALL).size(4 * self.enviadas())];
            let faixa = if faixa[0].size == 0 { &[][..] } else { &faixa };
            Ok(b.dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&conjuntos).push_constant_ranges(faixa), None)?)
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use ash::vk::Handle;

    #[test]
    fn o_ultimo_achado_vale_ate_um_buffer_sair() {
        let mut v = Visto::default();
        let b = vk::Buffer::from_raw(7);
        assert_eq!(v.acha(1100, 0, |_| Some((b, 100, 900))), Some((b, 100, 900)));
        assert_eq!(v.acha(1999, 0, |_| panic!("na faixa")), Some((b, 999, 1)));
        assert_eq!(v.acha(2000, 0, |_| None), None);
        assert_eq!(v.acha(999, 0, |_| None), None);
        assert_eq!(v.acha(1100, 1, |_| None), None, "um buffer saiu");
    }
}
