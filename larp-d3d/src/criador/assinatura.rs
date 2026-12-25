//! Assinaturas: o recipiente RTS0, o mesmo que o compilador põe nos shaders.
use super::{descritores::Amostra, objeto::*};
use crate::comum::*;
use ash::vk;
use larp_vk::raiz::{Faixa, Fixo, Param, Raiz, TODOS};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;
use windows::Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_POINTER};
use windows::Win32::Graphics::{Direct3D::ID3DBlob, Direct3D12::*};
use windows::core::{Error, GUID, IUnknown, Interface, PCWSTR, Ref, Result, implement};

#[implement(ID3D12RootSignature)]
pub struct AssinaturaCom {
    pub dentro: Assinatura,
    /// O que a identifica, para os pipelines guardados.
    pub marca: u64,
    presos: Presos,
}
filho!(AssinaturaCom_Impl, ID3D12RootSignature_Impl);

struct Le<'a>(&'a [u8]);
impl Le<'_> {
    fn u(&self, em: usize) -> Result<u32> {
        self.0.get(em..em + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or(Error::from(E_INVALIDARG))
    }
    fn n<const N: usize>(&self, em: usize) -> Result<[u32; N]> {
        let mut v = [0; N];
        for (i, x) in v.iter_mut().enumerate() {
            *x = self.u(em + 4 * i)?;
        }
        Ok(v)
    }
}

/// A parte RTS0 do recipiente DXBC.
fn parte(b: &[u8]) -> Result<&[u8]> {
    let l = Le(b);
    if b.get(..4) != Some(b"DXBC") {
        return Err(E_INVALIDARG.into());
    }
    for i in 0..l.u(28)? as usize {
        let em = l.u(32 + 4 * i)? as usize;
        if b.get(em..em + 4) == Some(b"RTS0") {
            let n = l.u(em + 4)? as usize;
            return b.get(em + 8..em + 8 + n).ok_or(E_INVALIDARG.into());
        }
    }
    Err(E_INVALIDARG.into())
}

/// Um parâmetro como está escrito: tipo, visibilidade, e as faixas (tipo,
/// quantos, registro, espaço, opções, início) ou os três números.
struct Lido {
    tipo: u32,
    ve: u32,
    faixas: Vec<[u32; 6]>,
    outro: [u32; 3],
}
struct Tudo {
    params: Vec<Lido>,
    samplers: Vec<[u32; 13]>,
    opcoes: u32,
}
fn le(b: &[u8]) -> Result<Tudo> {
    let l = Le(parte(b)?);
    let [versao, np, op, ns, os, opcoes] = l.n(0)?;
    if !(1..=3).contains(&versao) || np > 64 {
        return Err(E_INVALIDARG.into());
    }
    let velha = versao == 1;
    let mut params = Vec::new();
    for i in 0..np as usize {
        let [tipo, ve, em] = l.n(op as usize + 12 * i)?;
        let em = em as usize;
        let (mut faixas, mut outro) = (Vec::new(), [0; 3]);
        match tipo {
            0 => {
                let [n, de] = l.n(em)?;
                for k in 0..n as usize {
                    faixas.push(if velha {
                        let [t, n, r, s, o] = l.n(de as usize + 20 * k)?;
                        [t, n, r, s, 0, o]
                    } else {
                        l.n(de as usize + 24 * k)?
                    });
                }
            }
            1 => outro = l.n(em)?,
            2..=4 => {
                let [r, s] = l.n(em)?;
                outro = [r, s, if velha { 0 } else { l.u(em + 8)? }];
            }
            _ => return Err(E_INVALIDARG.into()),
        }
        params.push(Lido { tipo, ve, faixas, outro });
    }
    let passo = if versao == 3 { 56 } else { 52 };
    let samplers = (0..ns as usize).map(|i| l.n(os as usize + passo * i)).collect::<Result<_>>()?;
    Ok(Tudo { params, samplers, opcoes })
}
/// A visibilidade do jogo nos estágios do dxil-spirv.
fn estagio(ve: u32) -> i32 {
    match ve {
        0 => TODOS,
        6 => 13,
        7 => 14,
        n => n as i32,
    }
}

pub fn cria(b: &[u8]) -> Result<ID3D12RootSignature> {
    // Iguais são a mesma, como no original; os layouts ficam até o fim, porque
    // uma lista gravada pode ainda se referir a eles.
    static FEITAS: Mutex<Option<HashMap<Vec<u8>, ID3D12RootSignature>>> = Mutex::new(None);
    let rts = parte(b)?;
    let mut feitas = FEITAS.lock().unwrap();
    let feitas = feitas.get_or_insert_default();
    if let Some(a) = feitas.get(rts) {
        return Ok(a.clone());
    }
    let t = le(b)?;
    let params = t.params.iter().map(|p| {
        let q = match p.tipo {
            0 => {
                let mut fim = 0u32;
                Param::Tabela(p.faixas.iter().map(|&[t, quantos, reg, espaco, _, em]| {
                    let inicio = if em == D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND { fim } else { em };
                    fim = inicio.saturating_add(quantos);
                    Faixa { classe: ['t', 'u', 'b', 's'][(t as usize).min(3)], reg, espaco, quantos, inicio }
                }).collect())
            }
            1 => Param::Constantes { reg: p.outro[0], espaco: p.outro[1], palavras: p.outro[2] },
            n => Param::Endereco { classe: ['b', 't', 'u'][n as usize - 2], reg: p.outro[0], espaco: p.outro[1] },
        };
        (estagio(p.ve), q)
    }).collect();
    let mut samplers = Vec::new();
    let fixos = t.samplers.iter().map(|s| {
        // Transparente, preto e branco, e o preto e o branco inteiros, nos
        // números do Vulkan.
        let a = Amostra { filtro: s[0], bordas: [s[1], s[2], s[3]], desvio: s[4], aniso: s[5], compara: s[6], cor: [0, 2, 4, 3, 5][(s[7] as usize).min(4)], lod: [s[8], s[9]] };
        samplers.push(a.sampler()?);
        Ok(Fixo { estagio: estagio(s[12]), reg: s[10], espaco: s[11], desc: vk::SamplerCreateInfo::default() })
    }).collect::<Result<_>>()?;
    let raiz = Raiz::nova(params, fixos).map_err(erro)?;
    // SAFETY: o layout e os samplers nunca saem.
    let layout = unsafe { raiz.layout_com(&placa().base, &samplers) }.map_err(erro_r)?;
    let marca = super::pipeline::soma(super::pipeline::SEMENTE, rts);
    if let Some(p) = std::env::var_os("VODKA_TEMPOS") {
        let _ = std::fs::write(std::path::Path::new(&p).join(format!("{marca:016x}.raiz")), b);
    }
    let a: ID3D12RootSignature = AssinaturaCom { dentro: Assinatura { raiz: Box::leak(Box::new(raiz)), layout }, marca, presos: Presos::default() }.into();
    feitas.insert(rts.to_vec(), a.clone());
    Ok(a)
}

// ---- escrita ----

/// O lugar de `D3D12SerializeVersionedRootSignature`, com os mesmos parâmetros.
/// # Safety
/// Como a original: a descrição e os ponteiros dela são válidos.
pub unsafe fn serializa(d: *const D3D12_VERSIONED_ROOT_SIGNATURE_DESC, para: *mut Option<ID3DBlob>, falha: Option<*mut Option<ID3DBlob>>) -> Result<()> {
    // SAFETY: a de quem chama.
    unsafe {
        let r = d.as_ref().ok_or_else(|| erro("sem descrição")).and_then(|d| escreve(d));
        match r {
            Ok(b) => {
                if !para.is_null() {
                    para.write(Some(Bytes(b).into()));
                }
                Ok(())
            }
            Err(e) => {
                if let Some(f) = falha.filter(|f| !f.is_null()) {
                    f.write(Some(Bytes(format!("{}\0", e.message()).into_bytes()).into()));
                }
                Err(e)
            }
        }
    }
}
fn lista<'a, T>(p: *const T, n: u32) -> &'a [T] {
    // SAFETY: `serializa` exige vetores válidos.
    if n == 0 || p.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(p, n as usize) } }
}
/// # Safety
/// A versão diz qual parte da união vale.
unsafe fn escreve(d: &D3D12_VERSIONED_ROOT_SIGNATURE_DESC) -> Result<Vec<u8>> {
    let v = d.Version.0 as u32;
    let mut params = Vec::new();
    // SAFETY: a de quem chama; o tipo do parâmetro escolhe a parte da união.
    let (samplers, opcoes): (Vec<Vec<u32>>, u32) = unsafe {
        let fixo = |s: &D3D12_STATIC_SAMPLER_DESC| vec![s.Filter.0 as u32, s.AddressU.0 as u32, s.AddressV.0 as u32, s.AddressW.0 as u32, s.MipLODBias.to_bits(), s.MaxAnisotropy, s.ComparisonFunc.0 as u32, s.BorderColor.0 as u32, s.MinLOD.to_bits(), s.MaxLOD.to_bits(), s.ShaderRegister, s.RegisterSpace, s.ShaderVisibility.0 as u32];
        let novos = |v: &[D3D12_ROOT_PARAMETER1]| v.iter().map(|p| {
            let (a, t) = (&p.Anonymous, p.ParameterType.0 as u32);
            let faixas = if t == 0 { lista(a.DescriptorTable.pDescriptorRanges, a.DescriptorTable.NumDescriptorRanges).iter().map(|f| [f.RangeType.0 as u32, f.NumDescriptors, f.BaseShaderRegister, f.RegisterSpace, f.Flags.0 as u32, f.OffsetInDescriptorsFromTableStart]).collect() } else { Vec::new() };
            let outro = match t {
                0 => [0; 3],
                1 => [a.Constants.ShaderRegister, a.Constants.RegisterSpace, a.Constants.Num32BitValues],
                _ => [a.Descriptor.ShaderRegister, a.Descriptor.RegisterSpace, a.Descriptor.Flags.0 as u32],
            };
            Lido { tipo: t, ve: p.ShaderVisibility.0 as u32, faixas, outro }
        }).collect::<Vec<_>>();
        match v {
            1 => {
                let q = &d.Anonymous.Desc_1_0;
                params.extend(lista(q.pParameters, q.NumParameters).iter().map(|p| {
                    let (a, t) = (&p.Anonymous, p.ParameterType.0 as u32);
                    let faixas = if t == 0 { lista(a.DescriptorTable.pDescriptorRanges, a.DescriptorTable.NumDescriptorRanges).iter().map(|f| [f.RangeType.0 as u32, f.NumDescriptors, f.BaseShaderRegister, f.RegisterSpace, 0, f.OffsetInDescriptorsFromTableStart]).collect() } else { Vec::new() };
                    let outro = match t {
                        0 => [0; 3],
                        1 => [a.Constants.ShaderRegister, a.Constants.RegisterSpace, a.Constants.Num32BitValues],
                        _ => [a.Descriptor.ShaderRegister, a.Descriptor.RegisterSpace, 0],
                    };
                    Lido { tipo: t, ve: p.ShaderVisibility.0 as u32, faixas, outro }
                }));
                (lista(q.pStaticSamplers, q.NumStaticSamplers).iter().map(fixo).collect(), q.Flags.0 as u32)
            }
            2 => {
                let q = &d.Anonymous.Desc_1_1;
                params = novos(lista(q.pParameters, q.NumParameters));
                (lista(q.pStaticSamplers, q.NumStaticSamplers).iter().map(fixo).collect(), q.Flags.0 as u32)
            }
            3 => {
                let q = &d.Anonymous.Desc_1_2;
                params = novos(lista(q.pParameters, q.NumParameters));
                // Os treze primeiros campos são os mesmos.
                (lista(q.pStaticSamplers, q.NumStaticSamplers).iter().map(|s| {
                    let mut w = fixo(&*std::ptr::from_ref(s).cast());
                    w.push(s.Flags.0 as u32);
                    w
                }).collect(), q.Flags.0 as u32)
            }
            _ => return Err(erro(format!("versão {v} de assinatura"))),
        }
    };
    let custo: u32 = params.iter().map(|p| match p.tipo { 0 => 1, 1 => p.outro[2], _ => 2 }).sum();
    if custo > 64 {
        return Err(erro(format!("a assinatura usa {custo} palavras de 64")));
    }
    if let Some(p) = params.iter().find(|p| p.tipo > 4 || p.ve > 7) {
        return Err(erro(format!("parâmetro de tipo {} e visibilidade {}", p.tipo, p.ve)));
    }
    // Cabeçalho, parâmetros, o que cada um aponta, e os samplers.
    let mut w = vec![v, params.len() as u32, 24, samplers.len() as u32, 0, opcoes];
    w.resize(6 + 3 * params.len(), 0);
    for (i, p) in params.iter().enumerate() {
        let em = 4 * w.len() as u32;
        w[6 + 3 * i..9 + 3 * i].copy_from_slice(&[p.tipo, p.ve, em]);
        match p.tipo {
            0 => {
                w.extend([p.faixas.len() as u32, em + 8]);
                p.faixas.iter().for_each(|f| if v == 1 { w.extend([f[0], f[1], f[2], f[3], f[5]]) } else { w.extend(f) });
            }
            1 => w.extend(p.outro),
            _ => w.extend(&p.outro[..if v == 1 { 2 } else { 3 }]),
        }
    }
    w[4] = 4 * w.len() as u32;
    w.extend(samplers.iter().flatten());
    let rts = 4 * w.len() as u32;
    let mut b = b"DXBC".to_vec();
    b.extend([0; 16]);
    [1, 44 + rts, 1, 36].into_iter().for_each(|x: u32| b.extend(x.to_le_bytes()));
    b.extend(b"RTS0");
    b.extend(rts.to_le_bytes());
    w.iter().for_each(|x| b.extend(x.to_le_bytes()));
    Ok(b)
}

/// A descrição lida de volta, com tudo o que ela aponta.
#[implement(ID3D12RootSignatureDeserializer)]
struct Leitor {
    desc: Box<D3D12_ROOT_SIGNATURE_DESC>,
    _params: Vec<D3D12_ROOT_PARAMETER>,
    _faixas: Vec<Vec<D3D12_DESCRIPTOR_RANGE>>,
    _samplers: Vec<D3D12_STATIC_SAMPLER_DESC>,
}
impl ID3D12RootSignatureDeserializer_Impl for Leitor_Impl {
    fn GetRootSignatureDesc(&self) -> *mut D3D12_ROOT_SIGNATURE_DESC {
        std::ptr::from_ref(&*self.desc).cast_mut()
    }
}
/// O lugar de `D3D12CreateRootSignatureDeserializer`.
/// # Safety
/// `n` bytes em `b`; `para` aceita um ponteiro.
pub unsafe fn desserializa(b: *const c_void, n: usize, riid: *const GUID, para: *mut *mut c_void) -> Result<()> {
    if b.is_null() || riid.is_null() || para.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: a de quem chama; os números vieram destas mesmas enumerações.
    unsafe {
        let t = le(std::slice::from_raw_parts(b.cast(), n))?;
        let faixas: Vec<Vec<_>> = t.params.iter().map(|p| p.faixas.iter().map(|f| D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE(f[0] as i32), NumDescriptors: f[1], BaseShaderRegister: f[2], RegisterSpace: f[3], OffsetInDescriptorsFromTableStart: f[5] }).collect()).collect();
        let params: Vec<_> = t.params.iter().zip(&faixas).map(|(p, f)| D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE(p.tipo as i32),
            Anonymous: match p.tipo {
                0 => D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: f.len() as u32, pDescriptorRanges: f.as_ptr() } },
                1 => D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: p.outro[0], RegisterSpace: p.outro[1], Num32BitValues: p.outro[2] } },
                _ => D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: p.outro[0], RegisterSpace: p.outro[1] } },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY(p.ve as i32),
        }).collect();
        // Treze números de 32 bits, na ordem dos campos.
        let samplers: Vec<D3D12_STATIC_SAMPLER_DESC> = t.samplers.iter().map(|s| std::mem::transmute::<[u32; 13], D3D12_STATIC_SAMPLER_DESC>(*s)).collect();
        let desc = Box::new(D3D12_ROOT_SIGNATURE_DESC { NumParameters: params.len() as u32, pParameters: params.as_ptr(), NumStaticSamplers: samplers.len() as u32, pStaticSamplers: samplers.as_ptr(), Flags: D3D12_ROOT_SIGNATURE_FLAGS(t.opcoes as i32) });
        let o: ID3D12RootSignatureDeserializer = Leitor { desc, _params: params, _faixas: faixas, _samplers: samplers }.into();
        if o.query(riid, para).is_ok() { Ok(()) } else { Err(E_NOINTERFACE.into()) }
    }
}
