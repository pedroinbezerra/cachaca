//! Só para medir (`VODKA_RELOGIO=<arquivo>;<segundos>`): a hora na placa em cada
//! espera e em cada começo e fim de lista, a partir dos segundos dados, até a
//! tabela encher. Sem a variável nada disto existe.
use crate::Base;
use ash::vk::{self, Handle};
use std::io::Write;
use std::sync::{Mutex, OnceLock, atomic::{AtomicU32, Ordering::Relaxed}};
use std::time::Instant;

const TOTAL: u32 = 1 << 18;
pub struct Marca {
    i: u32,
    lista: u64,
    que: char,
    de: u64,
    para: u64,
    desenhos: u32,
    calculos: u32,
    grupos: u64,
    pipeline: u64,
    trocas: u32,
    cortes: u32,
}
struct Relogio {
    arquivo: String,
    desde: u64,
    nasceu: Instant,
    piscina: OnceLock<vk::QueryPool>,
    n: AtomicU32,
    marcas: Mutex<Vec<Marca>>,
    nomes: Mutex<Vec<(u64, u64)>>,
}
fn relogio() -> Option<&'static Relogio> {
    static R: OnceLock<Option<Relogio>> = OnceLock::new();
    R.get_or_init(|| {
        let v = std::env::var("VODKA_RELOGIO").ok()?;
        let (a, s) = v.rsplit_once(';')?;
        Some(Relogio { arquivo: a.into(), desde: s.parse().ok()?, nasceu: Instant::now(), piscina: OnceLock::new(), n: AtomicU32::new(0), marcas: Mutex::default(), nomes: Mutex::default() })
    }).as_ref()
}
/// Também a cada troca de pipeline num passe (`VODKA_RELOGIO_FINO`).
pub(crate) fn fino() -> bool {
    static F: OnceLock<bool> = OnceLock::new();
    *F.get_or_init(|| std::env::var_os("VODKA_RELOGIO_FINO").is_some())
}
/// Desenha só num ponto (`VODKA_RELOGIO_SEM_PIXELS`): sobra o custo dos vértices.
pub(crate) fn sem_pixels() -> bool {
    static F: OnceLock<bool> = OnceLock::new();
    *F.get_or_init(|| relogio().is_some() && std::env::var_os("VODKA_RELOGIO_SEM_PIXELS").is_some())
}
/// Dá nome a um pipeline.
pub fn nome(p: vk::Pipeline, n: impl FnOnce() -> u64) {
    if let Some(r) = relogio() {
        r.nomes.lock().unwrap().push((p.as_raw(), n()));
    }
}
/// O que rodou desde a última marca.
#[derive(Clone, Copy, Default)]
pub struct Conta {
    pub desenhos: u32,
    pub calculos: u32,
    pub grupos: u64,
    /// Passagens de desenho a cálculo ou de volta.
    pub trocas: u32,
    /// Passes fechados sem nenhuma espera pedida.
    pub cortes: u32,
    pub ultimo: u8,
}
impl Conta {
    pub(crate) fn passa(&mut self, a: u8) {
        self.trocas += u32::from(self.ultimo != 0 && self.ultimo != a);
        self.ultimo = a;
    }
}
/// Se este shader deve ser gravado, para se ver o que ele faz.
pub fn salva(n: u64, dxil: &[u8]) {
    static Q: OnceLock<Vec<u64>> = OnceLock::new();
    let q = Q.get_or_init(|| std::env::var("VODKA_RELOGIO_SALVA").unwrap_or_default().split(',').filter_map(|x| u64::from_str_radix(x.trim(), 16).ok()).collect());
    if let Some(r) = relogio().filter(|_| q.contains(&n)) {
        let _ = std::fs::write(format!("{}.{n:016x}.dxil", r.arquivo), dxil);
    }
}
pub(crate) fn marca(b: &Base, c: vk::CommandBuffer, que: char, de: u64, para: u64, t: &mut Conta, pipeline: vk::Pipeline) {
    let Some(r) = relogio().filter(|r| r.nasceu.elapsed().as_secs() >= r.desde) else { return };
    if r.n.load(Relaxed) >= TOTAL {
        return;
    }
    let q = *r.piscina.get_or_init(|| {
        // SAFETY: criação simples, zerada antes de qualquer uso.
        let q = unsafe {
            let q = b.dev.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(TOTAL), None).unwrap();
            b.dev.reset_query_pool(q, 0, TOTAL);
            q
        };
        let (d, ns) = (b.dev.clone(), unsafe { b.inst.get_physical_device_properties(b.fis) }.limits.timestamp_period);
        std::thread::spawn(move || {
            while r.n.load(Relaxed) < TOTAL {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            std::thread::sleep(std::time::Duration::from_secs(3));
            let mut v = vec![[0u64; 2]; TOTAL as usize];
            // SAFETY: lê o que ficou pronto.
            let _ = unsafe { d.get_query_pool_results(q, 0, &mut v, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY) };
            let mut s = String::new();
            for m in r.marcas.lock().unwrap().iter() {
                let [t, ok] = v[m.i as usize];
                if ok != 0 {
                    s += &format!("{} {:x} {} {:x} {:x} {} {} {} {:x} {} {}\n", (t as f64 * f64::from(ns)) as u64, m.lista, m.que, m.de, m.para, m.desenhos, m.calculos, m.grupos, m.pipeline, m.trocas, m.cortes);
                }
            }
            for (p, n) in r.nomes.lock().unwrap().iter() {
                s += &format!("nome {p:x} {n:016x}\n");
            }
            s += &contagem(&d);
            let _ = std::fs::File::create(&r.arquivo).and_then(|mut f| f.write_all(s.as_bytes()));
            eprintln!("larp-vk: relógio gravado");
        });
        q
    });
    let i = r.n.fetch_add(1, Relaxed);
    if i >= TOTAL {
        return;
    }
    let x = std::mem::take(t);
    // SAFETY: a lista está gravando, e cada posição é usada uma vez.
    unsafe { b.dev.cmd_write_timestamp2(c, if que == '(' { vk::PipelineStageFlags2::TOP_OF_PIPE } else { vk::PipelineStageFlags2::ALL_COMMANDS }, q, i) };
    r.marcas.lock().unwrap().push(Marca { i, lista: c.as_raw(), que, de, para, desenhos: x.desenhos, calculos: x.calculos, grupos: x.grupos, pipeline: pipeline.as_raw(), trocas: x.trocas, cortes: x.cortes });
}

const DESENHOS: u32 = 1 << 16;
struct Contagem {
    piscina: vk::QueryPool,
    n: AtomicU32,
    de: Mutex<Vec<(u32, u64)>>,
}
static CONTAGEM: OnceLock<Option<Contagem>> = OnceLock::new();
/// Conta o que cada desenho de malha gerou (`VODKA_RELOGIO_CONTA`).
pub(crate) fn comeca(b: &Base, c: vk::CommandBuffer) -> Option<u32> {
    let r = relogio()?;
    let k = CONTAGEM.get_or_init(|| {
        std::env::var_os("VODKA_RELOGIO_CONTA")?;
        use vk::QueryPipelineStatisticFlags as F;
        let i = vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::PIPELINE_STATISTICS).query_count(DESENHOS)
            .pipeline_statistics(F::CLIPPING_INVOCATIONS | F::CLIPPING_PRIMITIVES | F::FRAGMENT_SHADER_INVOCATIONS | F::MESH_SHADER_INVOCATIONS_EXT);
        // SAFETY: criação simples, zerada antes de qualquer uso.
        let piscina = unsafe {
            let q = b.dev.create_query_pool(&i, None).ok()?;
            b.dev.reset_query_pool(q, 0, DESENHOS);
            q
        };
        Some(Contagem { piscina, n: AtomicU32::new(0), de: Mutex::default() })
    }).as_ref()?;
    if r.nasceu.elapsed().as_secs() < r.desde || k.n.load(Relaxed) >= DESENHOS {
        return None;
    }
    let i = k.n.fetch_add(1, Relaxed);
    if i >= DESENHOS {
        return None;
    }
    // SAFETY: lista gravando, e cada posição é usada uma vez.
    unsafe { b.dev.cmd_begin_query(c, k.piscina, i, vk::QueryControlFlags::empty()) };
    Some(i)
}
pub(crate) fn acaba(b: &Base, c: vk::CommandBuffer, q: Option<u32>, p: vk::Pipeline) {
    let (Some(i), Some(Some(k))) = (q, CONTAGEM.get()) else { return };
    // SAFETY: `comeca` abriu esta posição na mesma lista.
    unsafe { b.dev.cmd_end_query(c, k.piscina, i) };
    k.de.lock().unwrap().push((i, p.as_raw()));
}
fn contagem(d: &ash::Device) -> String {
    let Some(Some(k)) = CONTAGEM.get() else { return String::new() };
    let n = k.n.load(Relaxed).min(DESENHOS);
    let mut v = vec![[0u64; 5]; n as usize];
    // SAFETY: lê o que ficou pronto.
    let _ = unsafe { d.get_query_pool_results(k.piscina, 0, &mut v, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY) };
    k.de.lock().unwrap().iter().filter(|(i, _)| *i < n && v[*i as usize][4] != 0).map(|(i, p)| {
        let [entra, sai, pixels, malha, _] = v[*i as usize];
        format!("conta {p:x} {entra} {sai} {pixels} {malha}\n")
    }).collect()
}
