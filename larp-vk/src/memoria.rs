//! A memória da placa, em blocos divididos entre muitos recursos.
//!
//! Três regras mantêm o uso perto do que o jogo precisa: um pedido grande tem
//! memória só dele; um pedido pequeno vai para o buraco que sobra menos; e um
//! bloco vazio volta para a placa na hora, menos um por tipo, que evita pedir
//! e devolver a cada quadro. Blocos pequenos, para o que sobra neles (e o bloco
//! vazio guardado por tipo e classe) pesar pouco.
use ash::vk;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Condvar, Mutex, MutexGuard, atomic::{AtomicBool, Ordering::Relaxed}};

/// Os pedaços livres e usados de um bloco, sem falar com a placa.
#[derive(Debug, Default)]
pub struct Pedacos {
    /// Início -> tamanho.
    livres: BTreeMap<u64, u64>,
    /// (tamanho, início), para achar o menor que serve.
    por_tamanho: BTreeSet<(u64, u64)>,
    usados: BTreeMap<u64, u64>,
}

impl Pedacos {
    pub fn novo(tamanho: u64) -> Self {
        let mut p = Self::default();
        p.poe(0, tamanho);
        p
    }
    fn poe(&mut self, i: u64, n: u64) {
        if n != 0 {
            self.livres.insert(i, n);
            self.por_tamanho.insert((n, i));
        }
    }
    fn tira(&mut self, i: u64) -> u64 {
        let n = self.livres.remove(&i).expect("pedaço livre");
        self.por_tamanho.remove(&(n, i));
        n
    }
    pub fn pega(&mut self, tamanho: u64, alinha: u64) -> Option<u64> {
        let (n, i, a) = self.por_tamanho.range((tamanho, 0)..).find_map(|&(n, i)| {
            let a = i.next_multiple_of(alinha);
            (a + tamanho <= i + n).then_some((n, i, a))
        })?;
        self.tira(i);
        self.poe(i, a - i);
        self.poe(a + tamanho, i + n - a - tamanho);
        self.usados.insert(a, tamanho);
        Some(a)
    }
    /// Devolve o tamanho, com o pedaço junto dos vizinhos livres.
    pub fn solta(&mut self, i: u64) -> u64 {
        let n = self.usados.remove(&i).expect("pedaço em uso");
        let (mut de, mut ate) = (i, i + n);
        if let Some((&a, &t)) = self.livres.range(..i).next_back()
            && a + t == i
        {
            self.tira(a);
            de = a;
        }
        if self.livres.contains_key(&ate) {
            ate += self.tira(ate);
        }
        self.poe(de, ate - de);
        n
    }
    pub fn vazio(&self) -> bool {
        self.usados.is_empty()
    }
}

struct Bloco {
    memoria: vk::DeviceMemory,
    dados: usize,
    tamanho: u64,
    pedacos: Pedacos,
    /// Até onde já houve algo.
    alto: u64,
}

/// Imagens e buffers não dividem bloco: assim não há distância mínima entre eles.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Classe {
    Buffer,
    Imagem,
}

#[derive(Debug)]
pub struct Pedaco {
    pub memoria: vk::DeviceMemory,
    pub inicio: u64,
    pub tamanho: u64,
    /// Endereço na CPU, ou zero.
    pub dados: usize,
    /// Nada nosso esteve aqui antes, e é memória do PC, que o sistema entrega
    /// zerada. Da memória da placa o Vulkan não promete isso: nunca é `novo`.
    pub novo: bool,
    chave: (u32, Classe),
    sozinho: bool,
}

impl Pedaco {
    pub fn tipo(&self) -> u32 {
        self.chave.0
    }
}

fn sobe_na_placa() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("VODKA_SUBIDA_NA_PLACA").map_or(true, |v| v != "0"))
}

/// Onde a memória deve ficar, na ordem do que o jogo pede.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lugar {
    Placa,
    /// Escrita pela CPU e lida pela placa.
    Subida,
    /// Com cache, para a CPU ler.
    Leitura,
    /// Na placa, e a CPU escreve direto.
    SubidaPlaca,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Uso {
    /// Pedido à placa e, disso, em uso por recursos.
    pub reservado: u64,
    pub usado: u64,
    pub blocos: u32,
    pub sozinhos: u32,
}

#[derive(Default)]
struct Dentro {
    blocos: BTreeMap<(u32, Classe), Vec<Bloco>>,
    /// Os pedidos com memória só deles.
    grandes: BTreeMap<u64, (u32, Classe, u64)>,
    uso: Uso,
    /// Da conta em `uso.reservado`, o que está sendo devolvido.
    soltando: u64,
}

pub struct Memoria {
    dev: ash::Device,
    tipos: vk::PhysicalDeviceMemoryProperties,
    /// O teto na memória da placa, em bytes.
    teto: u64,
    /// Mais de 8 GB na placa.
    folga: bool,
    /// `sobe_direto`, perguntado uma vez.
    direto: bool,
    dentro: Mutex<Dentro>,
    /// Quem faz um bloco novo (antes de `dentro`, nunca depois).
    crescendo: Mutex<()>,
    soltou: Condvar,
    serie: Option<Mutex<()>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Falta {
    /// Passaria do teto: quem pede solta o que puder e tenta de novo.
    Teto,
    Placa(vk::Result),
}

/// Bytes por bloco, em qualquer placa: acima da metade, o pedido tem memória
/// só dele, do tamanho exato.
const BLOCO: u64 = 32 << 20;

/// Memória da placa a respeitar, quando menor que a dela (0: a dela): uma placa grande se porta como uma pequena.
pub static LIMITE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn tem_folga(placa: u64, limite: u64) -> bool {
    (if limite == 0 { placa } else { placa.min(limite) }) > 9 << 30
}

impl Memoria {
    pub fn nova(dev: ash::Device, tipos: vk::PhysicalDeviceMemoryProperties, teto: u64) -> Self {
        let limite = LIMITE.load(std::sync::atomic::Ordering::Relaxed);
        let folga = tipos.memory_heaps[..tipos.memory_heap_count as usize].iter().any(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL) && tem_folga(h.size, limite));
        let serie = std::env::var("VODKA_AUD_MEMORIA").is_ok_and(|v| v == "0").then(Mutex::default);
        let mut m = Memoria { dev, tipos, teto, folga, direto: false, dentro: Mutex::default(), crescendo: Mutex::default(), soltou: Condvar::new(), serie };
        m.direto = m.sobe_direto();
        m
    }
    fn na_placa(&self, tipo: u32) -> bool {
        self.tipos.memory_types[tipo as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
    }
    pub fn uso(&self) -> Uso {
        self.dentro.lock().unwrap().uso
    }
    /// Os pedidos sozinhos na placa, do maior ao menor, em MB.
    pub fn maiores(&self, quantos: usize) -> Vec<(Classe, u64)> {
        let d = self.dentro.lock().unwrap();
        let mut v: Vec<_> = d.grandes.values().filter(|g| self.na_placa(g.0)).map(|g| (g.1, g.2 >> 20)).collect();
        v.sort_unstable_by_key(|g| std::cmp::Reverse(g.1));
        v.truncate(quantos);
        v
    }
    /// Por tipo de memória e classe: blocos, bytes reservados e bytes em uso neles.
    pub fn por_classe(&self) -> Vec<(u32, Classe, usize, u64, u64)> {
        let d = self.dentro.lock().unwrap();
        d.blocos.iter().map(|(&(t, c), v)| (t, c, v.len(), v.iter().map(|b| b.tamanho).sum(), v.iter().map(|b| b.pedacos.usados.values().sum::<u64>()).sum())).collect()
    }

    /// Pede à placa sem segurar a trava (`d` é solta): a conta fica
    /// reservada antes, e o teto vale para todos os pedidos ao mesmo tempo.
    /// # Safety
    /// O dispositivo está vivo, e `tipo` é um tipo de memória dele.
    unsafe fn da_placa<'a>(&'a self, mut d: MutexGuard<'a, Dentro>, tipo: u32, n: u64, prioridade: f32) -> Result<(vk::DeviceMemory, usize), Falta> {
        let conta = if self.na_placa(tipo) { n } else { 0 };
        // O que outra thread está devolvendo ainda conta: se é só o que falta,
        // esperar por ela.
        while d.uso.reservado + conta > self.teto && d.soltando != 0 && d.uso.reservado - d.soltando + conta <= self.teto {
            d = self.soltou.wait(d).unwrap();
        }
        if d.uso.reservado + conta > self.teto {
            return Err(Falta::Teto);
        }
        // Pedir mais do que o heap inteiro é uso inválido, não só recusa.
        if n > self.tipos.memory_heaps[self.tipos.memory_types[tipo as usize].heap_index as usize].size {
            return Err(Falta::Placa(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY));
        }
        d.uso.reservado += conta;
        drop(d);
        // SAFETY: a de quem chama.
        let mut feito = unsafe { self.aloca(tipo, n, prioridade) };
        if feito.is_err() {
            // A placa recusou com devoluções a caminho: de novo, depois delas.
            let mut d = self.dentro.lock().unwrap();
            if d.soltando != 0 {
                while d.soltando != 0 {
                    d = self.soltou.wait(d).unwrap();
                }
                drop(d);
                // SAFETY: a de quem chama.
                feito = unsafe { self.aloca(tipo, n, prioridade) };
            }
        }
        if feito.is_err() {
            self.dentro.lock().unwrap().uso.reservado -= conta;
        }
        feito
    }
    /// # Safety
    /// Como `da_placa`.
    unsafe fn aloca(&self, tipo: u32, n: u64, prioridade: f32) -> Result<(vk::DeviceMemory, usize), Falta> {
        let mut f = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let mut p = vk::MemoryPriorityAllocateInfoEXT::default().priority(prioridade);
        let i = vk::MemoryAllocateInfo::default().allocation_size(n).memory_type_index(tipo).push_next(&mut f).push_next(&mut p);
        // SAFETY: a de quem chama.
        unsafe {
            let m = self.dev.allocate_memory(&i, None).map_err(Falta::Placa)?;
            let visivel = self.tipos.memory_types[tipo as usize].property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE);
            let dados = if visivel {
                self.dev.map_memory(m, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).map_err(|e| {
                    self.dev.free_memory(m, None);
                    Falta::Placa(e)
                })? as usize
            } else {
                0
            };
            Ok((m, dados))
        }
    }
    /// Anota, com a trava presa, que `n` bytes vão voltar (`devolve`).
    fn a_devolver(&self, d: &mut Dentro, tipo: u32, n: u64) {
        d.soltando += if self.na_placa(tipo) { n } else { 0 };
    }
    /// Sem a trava; a conta só baixa depois de a placa receber.
    /// # Safety
    /// Nada mais usa a memória, fora da tabela e anotada em `a_devolver`.
    unsafe fn devolve(&self, tipo: u32, m: vk::DeviceMemory, n: u64) {
        // SAFETY: a de quem chama; liberar também desfaz o mapeamento.
        unsafe { self.dev.free_memory(m, None) };
        let conta = if self.na_placa(tipo) { n } else { 0 };
        let mut d = self.dentro.lock().unwrap();
        d.uso.reservado -= conta;
        d.soltando -= conta;
        drop(d);
        self.soltou.notify_all();
    }
    /// `VODKA_AUD_MEMORIA=0`: um pedido ou devolução de cada vez, com a placa
    /// no meio, como antes.
    fn em_serie(&self) -> Option<MutexGuard<'_, ()>> {
        self.serie.as_ref().map(|s| s.lock().unwrap())
    }

    /// Os tipos que servem, do melhor ao pior. O último recurso de `Placa` é a
    /// memória do PC: lento, mas o jogo segue numa placa cheia.
    fn ordem(&self, bits: u32, lugar: Lugar) -> [Option<u32>; 3] {
        use vk::MemoryPropertyFlags as M;
        let nunca = M::PROTECTED | M::LAZILY_ALLOCATED | M::DEVICE_COHERENT_AMD | M::DEVICE_UNCACHED_AMD | M::RDMA_CAPABLE_NV;
        let t = &self.tipos.memory_types[..self.tipos.memory_type_count as usize];
        let acha = |quer: M, evita: M| t.iter().enumerate().position(|(i, t)| bits & 1 << i != 0 && t.property_flags.contains(quer) && !t.property_flags.intersects(evita | nunca)).map(|i| i as u32);
        let (n, l, h, c) = (M::empty(), M::DEVICE_LOCAL, M::HOST_VISIBLE | M::HOST_COHERENT, M::HOST_CACHED);
        match lugar {
            Lugar::Placa => [acha(l, h).or(acha(l, n)), acha(n, l | h), acha(n, l)],
            // Um dado que a CPU escreve e os shaders leem do PC os deixa parados,
            // esperando o barramento a cada leitura. Custa uns 350 MB: só com folga.
            Lugar::Subida if self.folga && sobe_na_placa() && self.direto => [acha(h | l, c), acha(h, l | c), acha(h, l)],
            Lugar::Subida => [acha(h, l | c), acha(h, l), acha(h, n)],
            Lugar::Leitura => [acha(h | c, l), acha(h | c, n), acha(h, n)],
            Lugar::SubidaPlaca => [acha(h | l, n), acha(h, l | c), acha(h, l)],
        }
    }
    /// O tipo preferido para o lugar.
    pub fn tipo(&self, bits: u32, lugar: Lugar) -> Option<u32> {
        self.ordem(bits, lugar).into_iter().flatten().next()
    }
    /// Se a placa cheia deixa a CPU escrever em toda ela.
    pub fn sobe_direto(&self) -> bool {
        let maior = self.tipos.memory_heaps[..self.tipos.memory_heap_count as usize].iter().filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL)).map(|h| h.size).max().unwrap_or(0);
        self.tipo(u32::MAX, Lugar::SubidaPlaca).is_some_and(|t| self.na_placa(t) && self.tipos.memory_heaps[self.tipos.memory_types[t as usize].heap_index as usize].size >= maior / 2)
    }
    /// `pega` no melhor lugar que tiver espaço; antes de sair da placa, devolve
    /// os blocos vazios e tenta de novo.
    /// # Safety
    /// O dispositivo está vivo; `bits` são tipos de memória dele.
    pub unsafe fn pega_em(&self, bits: u32, lugar: Lugar, classe: Classe, tamanho: u64, alinha: u64, prioridade: f32) -> Result<Pedaco, Falta> {
        let mut falta = Falta::Placa(vk::Result::ERROR_FORMAT_NOT_SUPPORTED);
        for (i, t) in self.ordem(bits, lugar).into_iter().enumerate() {
            let Some(t) = t else { continue };
            // SAFETY: a de quem chama.
            unsafe {
                match self.pega(t, classe, tamanho, alinha, prioridade) {
                    Ok(p) => {
                        static DITO: AtomicBool = AtomicBool::new(false);
                        // Fora da placa os quadros caem muito: dito uma vez.
                        if lugar == Lugar::Placa && !self.na_placa(t) && !DITO.swap(true, Relaxed) {
                            eprintln!("larp-vk: placa cheia, {tamanho} bytes foram para a memória do PC ({:?})", self.uso());
                        }
                        return Ok(p);
                    }
                    Err(e) => falta = e,
                }
                if i == 0 {
                    self.enxuga();
                    if let Ok(p) = self.pega(t, classe, tamanho, alinha, prioridade) {
                        return Ok(p);
                    }
                }
            }
        }
        Err(falta)
    }

    /// # Safety
    /// O dispositivo está vivo, e `tipo` é um tipo de memória dele.
    pub unsafe fn pega(&self, tipo: u32, classe: Classe, tamanho: u64, alinha: u64, prioridade: f32) -> Result<Pedaco, Falta> {
        if tamanho > BLOCO / 2 {
            // SAFETY: a de quem chama.
            return unsafe { self.pega_sozinho(tipo, classe, tamanho, prioridade) };
        }
        let _serie = self.em_serie();
        let chave = (tipo, classe);
        let na_placa = self.na_placa(tipo);
        let conta = if na_placa { tamanho } else { 0 };
        let feito = |b: &mut Bloco| {
            let i = b.pedacos.pega(tamanho, alinha)?;
            let dados = if b.dados == 0 { 0 } else { b.dados + i as usize };
            let novo = !na_placa && i >= b.alto;
            b.alto = b.alto.max(i + tamanho);
            Some(Pedaco { memoria: b.memoria, inicio: i, tamanho, dados, novo, chave, sozinho: false })
        };
        // Os mais antigos primeiro: os novos esvaziam e voltam para a placa.
        let cabe = |d: &mut Dentro| {
            let p = d.blocos.entry(chave).or_default().iter_mut().find_map(feito)?;
            d.uso.usado += conta;
            Some(p)
        };
        if let Some(p) = cabe(&mut self.dentro.lock().unwrap()) {
            return Ok(p);
        }
        // Um bloco novo por vez: quem chega junto usa o que o primeiro fez.
        let _um = self.crescendo.lock().unwrap();
        let mut d = self.dentro.lock().unwrap();
        if let Some(p) = cabe(&mut d) {
            return Ok(p);
        }
        // SAFETY: a de quem chama.
        let (memoria, dados) = unsafe { self.da_placa(d, tipo, BLOCO, prioridade)? };
        let mut b = Bloco { memoria, dados, tamanho: BLOCO, pedacos: Pedacos::novo(BLOCO), alto: 0 };
        let p = feito(&mut b).expect("um bloco novo serve");
        let mut d = self.dentro.lock().unwrap();
        d.blocos.entry(chave).or_default().push(b);
        d.uso.blocos += 1;
        d.uso.usado += conta;
        Ok(p)
    }

    /// Memória só deste pedido, de qualquer tamanho: volta para a placa assim que ele a solta, e o mapeamento dela é
    /// inteiro de quem pediu.
    /// # Safety
    /// O dispositivo está vivo, e `tipo` é um tipo de memória dele.
    pub unsafe fn pega_sozinho(&self, tipo: u32, classe: Classe, tamanho: u64, prioridade: f32) -> Result<Pedaco, Falta> {
        let _serie = self.em_serie();
        let na_placa = self.na_placa(tipo);
        // SAFETY: a de quem chama.
        let (memoria, dados) = unsafe { self.da_placa(self.dentro.lock().unwrap(), tipo, tamanho, prioridade)? };
        let mut d = self.dentro.lock().unwrap();
        d.uso.usado += if na_placa { tamanho } else { 0 };
        d.uso.sozinhos += 1;
        d.grandes.insert(vk::Handle::as_raw(memoria), (tipo, classe, tamanho));
        Ok(Pedaco { memoria, inicio: 0, tamanho, dados, novo: !na_placa, chave: (tipo, classe), sozinho: true })
    }

    /// # Safety
    /// A placa não usa mais o pedaço, e o recurso nele já foi destruído.
    pub unsafe fn solta(&self, p: Pedaco) {
        let _serie = self.em_serie();
        let mut d = self.dentro.lock().unwrap();
        let tipo = p.chave.0;
        d.uso.usado -= if self.na_placa(tipo) { p.tamanho } else { 0 };
        // SAFETY: a de quem chama.
        unsafe {
            if p.sozinho {
                d.uso.sozinhos -= 1;
                d.grandes.remove(&vk::Handle::as_raw(p.memoria));
                self.a_devolver(&mut d, tipo, p.tamanho);
                drop(d);
                return self.devolve(tipo, p.memoria, p.tamanho);
            }
            let v = d.blocos.get_mut(&p.chave).expect("os blocos do pedaço");
            let i = v.iter().position(|b| b.memoria == p.memoria).expect("o bloco do pedaço");
            v[i].pedacos.solta(p.inicio);
            if v[i].pedacos.vazio() && v.iter().filter(|b| b.pedacos.vazio()).nth(1).is_some() {
                let b = v.remove(i);
                d.uso.blocos -= 1;
                self.a_devolver(&mut d, tipo, b.tamanho);
                drop(d);
                self.devolve(tipo, b.memoria, b.tamanho);
            }
        }
    }

    /// Devolve também os blocos vazios guardados: quando a memória aperta.
    /// # Safety
    /// O dispositivo está vivo.
    pub unsafe fn enxuga(&self) {
        let _serie = self.em_serie();
        let mut d = self.dentro.lock().unwrap();
        let mut fora = Vec::new();
        for (&(tipo, _), v) in &mut d.blocos {
            fora.extend(v.extract_if(.., |b| b.pedacos.vazio()).map(|b| (tipo, b.memoria, b.tamanho)));
        }
        for &(tipo, _, n) in &fora {
            d.uso.blocos -= 1;
            self.a_devolver(&mut d, tipo, n);
        }
        drop(d);
        for (tipo, m, n) in fora {
            // SAFETY: o bloco está vazio, e fora da tabela.
            unsafe { self.devolve(tipo, m, n) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acaso(s: &mut u64) -> u64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    }

    #[test]
    fn pedacos_nunca_se_cruzam_e_tudo_volta_a_ser_um_so() {
        let (mut s, total) = (0x9e37_79b9u64, 64 << 20);
        let mut p = Pedacos::novo(total);
        let mut vivos: Vec<(u64, u64)> = Vec::new();
        for _ in 0..40_000 {
            if acaso(&mut s) % 5 < 3 {
                let (n, a) = (1 + acaso(&mut s) % 300_000, 1 << (acaso(&mut s) % 17));
                if let Some(i) = p.pega(n, a) {
                    assert!(i % a == 0 && i + n <= total);
                    vivos.push((i, n));
                }
            } else if !vivos.is_empty() {
                let (i, n) = vivos.swap_remove(acaso(&mut s) as usize % vivos.len());
                assert_eq!(p.solta(i), n);
            }
        }
        vivos.sort_unstable();
        assert!(vivos.len() > 50 && vivos.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0));
        let livre: u64 = p.livres.values().sum();
        assert_eq!(livre + vivos.iter().map(|v| v.1).sum::<u64>(), total);
        vivos.into_iter().for_each(|(i, _)| { p.solta(i); });
        assert!(p.vazio() && p.livres == BTreeMap::from([(0, total)]) && p.por_tamanho.len() == 1);
    }

    #[test]
    fn o_limite_faz_a_placa_grande_ficar_sem_folga() {
        let g = 1 << 30;
        assert!(tem_folga(16 * g, 0) && tem_folga(16 * g, 12 * g));
        assert!(!tem_folga(16 * g, 8 * g) && !tem_folga(8 * g, 0) && !tem_folga(8 * g, 12 * g));
    }

    /// Na placa de verdade, com o teto de uma de 8 GB em escala menor.
    #[test]
    fn a_placa_recebe_de_volta_o_que_esvazia_e_o_teto_segura() {
        // SAFETY: tudo é solto antes do fim, e a placa não usa nada disso.
        unsafe {
            let b = crate::Base::nova(1024, 64).expect("placa");
            let m = Memoria::nova(b.dev.clone(), b.mem, 512 << 20);
            let t = b.tipo_mem(u32::MAX, vk::MemoryPropertyFlags::DEVICE_LOCAL).unwrap();
            let mut s = 7;
            let mut v = Vec::new();
            let falta = loop {
                let n = 65_536 * (1 + acaso(&mut s) % 40);
                match m.pega(t, Classe::Imagem, n, 65_536, 0.5) {
                    Ok(p) => v.push(p),
                    Err(e) => break e,
                }
            };
            let cheio = m.uso();
            println!("cheio: {cheio:?}, aproveitado {:.1}%", cheio.usado as f64 * 100. / cheio.reservado as f64);
            assert_eq!(falta, Falta::Teto);
            assert!(cheio.reservado <= 512 << 20 && cheio.usado * 100 >= cheio.reservado * 95);
            let grande = m.pega(t, Classe::Buffer, 40 << 20, 256, 0.5);
            assert_eq!(grande.unwrap_err(), Falta::Teto);
            v.drain(..).for_each(|p| m.solta(p));
            assert_eq!(m.uso(), Uso { reservado: 32 << 20, usado: 0, blocos: 1, sozinhos: 0 });
            m.enxuga();
            assert_eq!(m.uso(), Uso::default());
        }
    }
}
