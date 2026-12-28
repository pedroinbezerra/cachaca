//! O gerador de quadros: entre dois quadros do jogo mostra um do meio, feito
//! pela placa (`larp_vk::entre`). Só existe com `VODKA_QUADROS=1`; desligado,
//! não há thread, imagem nem fila.
//!
//! O jogo só copia o quadro dele para uma das nossas imagens e segue. Uma
//! thread espera a cópia, faz o do meio, mostra, espera meio intervalo e mostra
//! o do jogo. Tudo isso roda numa fila de computação à parte: na do jogo, cada
//! quadro mostrado esperaria o próximo inteiro terminar.
use crate::comum::*;
use ash::vk::{self, AccessFlags2 as A, ImageLayout as L, PipelineStageFlags2 as S};
use larp_vk::{R, entre::{Entre, GUARDA}, fila::{Cerca, Fila}, tela::{IMAGENS, Tela, Vez}};
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, OnceLock, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use crate::lista::fila::Marca;

/// Acima disto os quadros não têm um meio: corte de cena, menu que abre.
const CORTE: f32 = 0.08;
/// Um intervalo maior é uma parada, não um ritmo.
const PARADA: Duration = Duration::from_millis(120);

/// Quanto o jogo esperou por uma imagem livre, em ns: só para o diagnóstico.
static ESPERADO: AtomicU64 = AtomicU64::new(0);

/// `VODKA_ESPERA_GERADOR=0`: a fila do jogo espera na placa, como antes.
fn espera_aqui() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| std::env::var("VODKA_ESPERA_GERADOR").map_or(true, |v| v.trim() != "0"))
}

struct Dentro {
    tela: Mutex<Tela>,
    fila: Fila,
    /// Quadro que o jogo terminou de copiar; e último que não usamos mais.
    prontos: Cerca,
    livres: Cerca,
    pedidos: Mutex<VecDeque<u64>>,
    chegou: Condvar,
    fecha: AtomicBool,
    refaz: AtomicBool,
    quebrou: AtomicBool,
}
pub struct Gerador {
    d: Arc<Dentro>,
    fio: Option<JoinHandle<Entre>>,
    quadros: [vk::Image; GUARDA],
    pub tamanho: vk::Extent2D,
    n: u64,
}

/// O número DXGI dos formatos que a nossa cadeia usa.
fn dxgi(f: vk::Format) -> Option<u32> {
    match f {
        vk::Format::B8G8R8A8_UNORM => Some(87),
        vk::Format::R8G8B8A8_UNORM => Some(28),
        vk::Format::A2B10G10R10_UNORM_PACK32 => Some(24),
        _ => None,
    }
}

impl Gerador {
    /// Fica com a tela, que já não pode estar em uso; na falha, ela volta.
    pub fn novo(mut tela: Tela, quer: vk::Extent2D) -> std::result::Result<Gerador, (Tela, String)> {
        tela.rasga = false;
        let (p, erro) = (placa(), |t, e: &str| Err((t, e.to_string())));
        let Some(fila) = Fila::extra(&p.base) else { return erro(tela, "a placa não tem uma fila livre") };
        if !p.base.fila_medidor && std::env::var("MANGOHUD").is_ok_and(|v| v == "1") {
            return erro(tela, "o medidor usaria a fila do jogo");
        }
        if !tela.aceita_familia(&p.base, fila.familia) {
            return erro(tela, "a fila livre não mostra nesta janela");
        }
        // A cadeia nova é usada só pela nossa fila. Sem vsync: quem dá o ritmo
        // é a thread, e a tela pega sempre a imagem mais nova.
        // SAFETY: a placa terminou com as imagens antigas (a de quem chama).
        if let Err(e) = unsafe { tela.refaz_na(&p.base, &p.filas[0], quer, false) } {
            return erro(tela, &e.to_string());
        }
        let Some(f) = dxgi(tela.formato.format) else { return erro(tela, "formato de tela sem suporte") };
        let tamanho = tela.tamanho;
        let faz = || -> R<_> {
            // SAFETY: soltos em `fecha`.
            unsafe { Ok((Entre::novo(&p.base, &p.memoria, f, tamanho)?, Cerca::nova(&p.base, 0)?, Cerca::nova(&p.base, 0)?)) }
        };
        let (entre, prontos, livres) = match faz() {
            Ok(x) => x,
            Err(e) => return erro(tela, &e.to_string()),
        };
        let quadros = [0, 1, 2].map(|i| entre.quadros[i].imagem);
        let d = Arc::new(Dentro { tela: Mutex::new(tela), fila, prontos, livres, pedidos: Mutex::default(), chegou: Condvar::new(), fecha: false.into(), refaz: false.into(), quebrou: false.into() });
        let x = d.clone();
        let fio = std::thread::Builder::new().name("gerador de quadros".into()).spawn(move || trabalha(&x, entre)).expect("thread do gerador");
        Ok(Gerador { d, fio: Some(fio), quadros, tamanho, n: 0 })
    }
    pub fn com_tela<T>(&self, f: impl FnOnce(&mut Tela) -> T) -> T {
        f(&mut self.d.tela.lock().unwrap())
    }
    /// A janela mudou, ou algo falhou: é hora de fechar.
    pub fn acabou(&self) -> bool {
        self.d.refaz.load(Relaxed) || self.quebrou()
    }
    pub fn quebrou(&self) -> bool {
        self.d.quebrou.load(Relaxed)
    }
    /// Para onde vai o próximo quadro do jogo: a imagem, o que esperar antes de
    /// escrever nela, e o que sinalizar depois.
    pub fn proximo(&mut self) -> (vk::Image, Marca, Marca) {
        self.n += 1;
        // A imagem guardava o de três atrás, usado até o par seguinte sair.
        let antes = self.n.saturating_sub(GUARDA as u64 - 1);
        // Quem libera a imagem é a nossa thread. Com a espera na placa, a fila
        // do jogo ficaria presa a um sinal do processador, e com ela tudo o que
        // o driver recebe depois. O prazo é só para nunca parar o jogo aqui.
        if espera_aqui() {
            let b = &placa().base;
            if self.d.livres.valor(b) < antes {
                let t = Instant::now();
                let _ = self.d.livres.espera(b, antes, 2_000_000_000);
                ESPERADO.fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
            }
        }
        (self.quadros[self.n as usize % GUARDA], (self.d.livres.0, antes), (self.d.prontos.0, self.n))
    }
    /// A cópia do último `proximo` foi enviada.
    pub fn entrega(&self) {
        self.d.pedidos.lock().unwrap().push_back(self.n);
        self.d.chegou.notify_one();
    }
    /// Mostra o que falta e devolve a tela.
    pub fn fecha(mut self) -> Tela {
        self.d.fecha.store(true, Relaxed);
        self.d.chegou.notify_one();
        let p = placa();
        let entre = self.fio.take().unwrap().join();
        p.filas[0].parada(&p.base, || self.d.fila.parada(&p.base, || ()));
        // SAFETY: as duas filas pararam, e a thread terminou.
        unsafe {
            if let Ok(e) = entre {
                e.solta(&p.base, &p.memoria);
            }
            p.base.dev.destroy_semaphore(self.d.prontos.0, None);
            p.base.dev.destroy_semaphore(self.d.livres.0, None);
        }
        Arc::try_unwrap(self.d).ok().expect("a thread do gerador terminou").tela.into_inner().unwrap()
    }
}

struct Mostra<'a> {
    d: &'a Dentro,
    pool: vk::CommandPool,
    listas: Vec<vk::CommandBuffer>,
    cerca: Cerca,
    n: u64,
}
/// Dorme até perto da hora e espera o resto acordado: um atraso de 1 ms aqui
/// aparece como tremor.
fn ate(t: Instant) {
    let falta = t.saturating_duration_since(Instant::now());
    if falta > Duration::from_micros(1500) {
        std::thread::sleep(falta - Duration::from_micros(1200));
    }
    while Instant::now() < t {
        std::thread::yield_now();
    }
}

impl Mostra<'_> {
    fn grava(&mut self, espera: &[Marca], sinal: &[Marca], f: impl FnOnce(vk::CommandBuffer)) -> R<u64> {
        let (b, n) = (&placa().base, self.listas.len() as u64);
        self.cerca.espera(b, (self.n + 1).saturating_sub(n), u64::MAX)?;
        self.n += 1;
        let c = self.listas[(self.n % n) as usize];
        // SAFETY: a lista terminou.
        unsafe {
            b.dev.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            f(c);
            b.dev.end_command_buffer(c)?;
            let mut s = vec![(self.cerca.0, self.n)];
            s.extend_from_slice(sinal);
            self.d.fila.envia(b, espera, &[c], &s)?;
        }
        Ok(self.n)
    }
    fn termina(&self, n: u64) -> R<()> {
        self.cerca.espera(&placa().base, n, u64::MAX).map(drop)
    }
    /// Falso: a janela mudou.
    fn mostra(&mut self, q: vk::Image) -> R<bool> {
        let (b, d) = (&placa().base, self.d);
        let mut t = d.tela.lock().unwrap();
        // As imagens da tela só voltam depois de usadas: espera a mais antiga.
        self.termina(self.n.saturating_sub(u64::from(IMAGENS) - 1))?;
        // SAFETY: a imagem de tantas atrás terminou.
        let Vez::Imagem(i, pega, pronta) = (unsafe { t.proxima()? }) else { return Ok(false) };
        let (para, e) = (t.imagens[i as usize], t.tamanho);
        let faixa = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, level_count: 1, layer_count: 1, ..Default::default() };
        let camada = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, layer_count: 1, ..Default::default() };
        let muda = |a, z| vk::ImageMemoryBarrier2::default().image(para).subresource_range(faixa).old_layout(a).new_layout(z);
        self.grava(&[(pega, 0)], &[(pronta, 0)], |c| {
            let r = [vk::ImageCopy { src_subresource: camada, dst_subresource: camada, extent: vk::Extent3D { width: e.width, height: e.height, depth: 1 }, ..Default::default() }];
            // SAFETY: as duas têm o mesmo tamanho e formato.
            unsafe {
                let v = [muda(L::UNDEFINED, L::TRANSFER_DST_OPTIMAL).src_stage_mask(S::ALL_COMMANDS).dst_stage_mask(S::ALL_TRANSFER).dst_access_mask(A::TRANSFER_WRITE)];
                b.dev.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().image_memory_barriers(&v));
                b.dev.cmd_copy_image(c, q, L::GENERAL, para, L::TRANSFER_DST_OPTIMAL, &r);
                let v = [muda(L::TRANSFER_DST_OPTIMAL, L::PRESENT_SRC_KHR).src_stage_mask(S::ALL_TRANSFER).src_access_mask(A::TRANSFER_WRITE).dst_stage_mask(S::ALL_COMMANDS)];
                b.dev.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().image_memory_barriers(&v));
            }
        })?;
        // SAFETY: a lista deixa a imagem pronta para a tela.
        Ok(unsafe { t.mostra_na(&d.fila, i)? } || !t.mudou(b))
    }
}

fn trabalha(d: &Dentro, mut entre: Entre) -> Entre {
    let b = &placa().base;
    let prepara = || -> R<_> {
        // SAFETY: criações simples, soltas no fim.
        unsafe {
            let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(d.fila.familia).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None)?;
            let listas = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(6))?;
            Ok(Mostra { d, pool, listas, cerca: Cerca::nova(b, 0)?, n: 0 })
        }
    };
    let falhou = |onde: &str, e: &dyn std::fmt::Display| {
        if !d.quebrou.swap(true, Relaxed) {
            eprintln!("larp-d3d: gerador de quadros desligado: {onde}: {e}");
        }
    };
    let mut m = match prepara() {
        Ok(m) => Some(m),
        Err(e) => {
            falhou("início", &e);
            None
        }
    };
    if let Some(m) = &mut m {
        // SAFETY: ninguém usou as imagens ainda; os quadros são preparados por
        // quem os copia.
        if let Err(e) = m.grava(&[], &[], |c| unsafe { entre.prepara(b, c) }).and_then(|n| m.termina(n)) {
            falhou("imagens", &e);
        }
    }
    let (mut ritmo, mut chegada, mut ultimo) = (Duration::ZERO, None::<Instant>, Instant::now());
    let (mut feitos, mut pulados, mut contado) = (0u32, 0u32, Instant::now());
    loop {
        let n = {
            let mut p = d.pedidos.lock().unwrap();
            loop {
                if let Some(n) = p.pop_front() {
                    break n;
                }
                if d.fecha.load(Relaxed) {
                    drop(p);
                    if let Some(m) = m {
                        let _ = m.termina(m.n);
                        d.fila.parada(b, || ());
                        // SAFETY: a fila parou.
                        unsafe {
                            b.dev.destroy_command_pool(m.pool, None);
                            b.dev.destroy_semaphore(m.cerca.0, None);
                        }
                    }
                    return entre;
                }
                p = d.chegou.wait(p).unwrap();
            }
        };
        let mut um = || -> R<()> {
            d.prontos.espera(b, n, u64::MAX)?;
            // Fechando ou quebrado: só devolve a imagem.
            let Some(m) = m.as_mut().filter(|_| !d.fecha.load(Relaxed) && !d.quebrou.load(Relaxed) && !d.refaz.load(Relaxed)) else { return Ok(()) };
            let agora = Instant::now();
            let passou = chegada.replace(agora).map_or(PARADA, |c| agora - c);
            ritmo = if passou >= PARADA { Duration::ZERO } else if ritmo.is_zero() { passou } else { (ritmo * 3 + passou) / 4 };
            let (velho, novo) = ((n as usize + GUARDA - 1) % GUARDA, n as usize % GUARDA);
            let mut tem = false;
            // SAFETY: a conta anterior terminou, e os dois quadros são nossos.
            let v = m.grava(&[], &[], |c| tem = unsafe { entre.grava(b, c, velho, novo) })?;
            m.termina(v)?;
            let meio = tem && !ritmo.is_zero() && entre.discorda() < CORTE;
            let atrasado = || !d.pedidos.lock().unwrap().is_empty();
            let mut ok = true;
            if meio {
                // Metade do ritmo desde o último, sem segurar mais que isso.
                if !atrasado() {
                    ate((ultimo + ritmo * 9 / 20).min(agora + ritmo / 4));
                }
                ok = m.mostra(entre.novo.imagem)?;
                ultimo = Instant::now();
                ate(ultimo + ritmo / 2);
                feitos += 1;
            } else {
                pulados += 1;
            }
            ok = ok && m.mostra(entre.quadros[novo].imagem)?;
            ultimo = Instant::now();
            m.termina(m.n)?;
            if !ok {
                d.refaz.store(true, Relaxed);
            }
            if diagnostico::ligado() && contado.elapsed().as_secs() >= 30 {
                eprintln!("larp-d3d: gerador: {feitos} quadros do meio, {pulados} sem, ritmo do jogo {:.1} ms, espera de imagem {:.1} ms por segundo", ritmo.as_secs_f64() * 1e3, ESPERADO.swap(0, Relaxed) as f64 / 1e6 / contado.elapsed().as_secs_f64());
                (feitos, pulados, contado) = (0, 0, Instant::now());
            }
            Ok(())
        };
        if let Err(e) = um() {
            falhou("quadro", &e);
        }
        // Sempre: a fila do jogo espera por isto para usar a imagem de novo.
        // Depois do par n, o quadro n-1 não é mais lido.
        if let Err(e) = d.livres.sinaliza(b, n) {
            falhou("sinal", &e);
        }
    }
}
