//! Só para achar defeitos (`VODKA_FALHA=<pasta>`): um marco na placa antes de
//! cada comando e, se ela cair, o que rodava, com quais parâmetros e que
//! endereço faltou. Sem a variável nada disto existe.
use crate::{Base, raiz::Raiz};
use ash::{ext, nv, vk::{self, Handle}};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, Ordering::Relaxed}};

pub fn pasta() -> Option<&'static PathBuf> {
    static P: OnceLock<Option<PathBuf>> = OnceLock::new();
    P.get_or_init(|| std::env::var_os("VODKA_FALHA").map(PathBuf::from)).as_ref()
}

pub(crate) struct Diag {
    pub marca: nv::device_diagnostic_checkpoints::Device,
    pub falha: ext::device_fault::Device,
}
type Codigo = Vec<(vk::ShaderStageFlags, Vec<u8>)>;
static CODIGOS: Mutex<Option<HashMap<u64, Arc<Codigo>>>> = Mutex::new(None);
/// Endereço, tamanho e se ainda vive.
static BUFFERS: Mutex<Vec<(u64, u64, bool)>> = Mutex::new(Vec::new());

struct Marco {
    que: String,
    pipeline: u64,
    raiz: Option<Arc<Raiz>>,
    palavras: [u32; 64],
}

pub fn registra(p: vk::Pipeline, c: impl FnOnce() -> Codigo) {
    if pasta().is_some() {
        CODIGOS.lock().unwrap().get_or_insert_default().insert(p.as_raw(), Arc::new(c()));
    }
}
pub fn buffer(em: u64, n: u64, vive: bool) {
    if pasta().is_some() && em != 0 {
        let mut b = BUFFERS.lock().unwrap();
        if vive { b.push((em, n, true)) } else if let Some(x) = b.iter_mut().rev().find(|x| x.0 == em && x.2) { x.2 = false }
    }
}

impl Base {
    pub(crate) fn marca(&self, c: vk::CommandBuffer, pipeline: vk::Pipeline, raiz: Option<&Arc<Raiz>>, palavras: &[u32; 64], que: impl FnOnce() -> String) {
        if let Some(d) = &self.diag {
            // De propósito nunca é solto: a placa pode apontá-lo a qualquer momento.
            let m = Box::leak(Box::new(Marco { que: que(), pipeline: pipeline.as_raw(), raiz: raiz.cloned(), palavras: *palavras }));
            // SAFETY: o marco vive para sempre.
            unsafe { d.marca.cmd_set_checkpoint(c, (m as *const Marco).cast()) };
        }
    }

    /// Diz uma vez por que a placa caiu.
    pub fn relata(&self) {
        static JA: AtomicBool = AtomicBool::new(false);
        let (Some(d), Some(pasta)) = (&self.diag, pasta()) else { return };
        if JA.swap(true, Relaxed) {
            return;
        }
        // SAFETY: a placa caiu, e as duas extensões existem para esta hora.
        unsafe {
            let f = d.falha.fp().get_device_fault_info_ext;
            let mut n = vk::DeviceFaultCountsEXT::default();
            let r = f(self.dev.handle(), &mut n, std::ptr::null_mut());
            let mut a = vec![vk::DeviceFaultAddressInfoEXT::default(); n.address_info_count as usize];
            let mut v = vec![vk::DeviceFaultVendorInfoEXT::default(); n.vendor_info_count as usize];
            n.vendor_binary_size = 0;
            let mut i = vk::DeviceFaultInfoEXT { p_address_infos: a.as_mut_ptr(), p_vendor_infos: v.as_mut_ptr(), ..Default::default() };
            let r2 = f(self.dev.handle(), &mut n, &mut i);
            eprintln!("FALHA: {r:?} {r2:?} {:?}", std::ffi::CStr::from_ptr(i.description.as_ptr()));
            for a in &a {
                let b = BUFFERS.lock().unwrap();
                let em = a.reported_address;
                let perto = b.iter().filter(|b| em >= b.0 && em < b.0 + b.1).map(|b| format!("{:#x}+{:#x} vivo={}", b.0, b.1, b.2)).collect::<Vec<_>>();
                let antes = b.iter().filter(|b| b.0 + b.1 <= em).max_by_key(|b| b.0 + b.1).map(|b| format!("{:#x}+{:#x} vivo={}", b.0, b.1, b.2));
                eprintln!("FALHA endereço: {:?} {em:#x} precisão {:#x}; dentro de {perto:?}; antes dele {antes:?}", a.address_type, a.address_precision);
            }
            for v in &v {
                eprintln!("FALHA placa: {:?} {:#x} {:#x}", std::ffi::CStr::from_ptr(v.description.as_ptr()), v.vendor_fault_code, v.vendor_fault_data);
            }
            for (k, &q) in self.filas.iter().enumerate() {
                let f = d.marca.fp().get_queue_checkpoint_data_nv;
                let mut n = 0;
                f(q, &mut n, std::ptr::null_mut());
                let mut m = vec![vk::CheckpointDataNV::default(); n as usize];
                f(q, &mut n, m.as_mut_ptr());
                for m in &m {
                    let Some(x) = m.p_checkpoint_marker.cast::<Marco>().as_ref() else { continue };
                    let c = CODIGOS.lock().unwrap().as_ref().and_then(|c| c.get(&x.pipeline).cloned());
                    eprintln!("FALHA fila {k} {:?}: {} pipeline {:#x} estágios {:?}", m.stage, x.que, x.pipeline, c.iter().flat_map(|c| c.iter().map(|c| (c.0, c.1.len()))).collect::<Vec<_>>());
                    if let Some(r) = &x.raiz {
                        for ((e, p), &o) in r.params.iter().zip(&r.onde) {
                            let o = o as usize;
                            match p {
                                crate::raiz::Param::Endereco { classe, reg, espaco } => {
                                    let em = u64::from(x.palavras[o]) | u64::from(x.palavras[o + 1]) << 32;
                                    let b = BUFFERS.lock().unwrap();
                                    let em_b: Vec<_> = b.iter().filter(|b| em >= b.0 && em < b.0 + b.1).map(|b| format!("resta {:#x} vivo={}", b.0 + b.1 - em, b.2)).collect();
                                    eprintln!("    {classe}{reg} s{espaco} e{e}: {em:#x} {em_b:?}");
                                }
                                crate::raiz::Param::Tabela(f) => eprintln!("    tabela e{e}: {} {f:?}", x.palavras[o]),
                                crate::raiz::Param::Constantes { reg, espaco, palavras } => eprintln!("    b{reg} s{espaco} e{e}: {:x?}", &x.palavras[o..o + *palavras as usize]),
                            }
                        }
                    }
                    for (e, d) in c.iter().flat_map(|c| c.iter()) {
                        let _ = std::fs::write(pasta.join(format!("fila{k}-{:?}-{:#x}-{e:?}.dxil", m.stage, x.pipeline)), d);
                    }
                }
            }
        }
    }
}
