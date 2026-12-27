//! Buffers com faixa de endereços própria, em que a memória entra e sai em
//! pedaços de 64 KB.
use crate::{Base, R, fila::Fila};
use ash::vk;

pub const PEDACO: u64 = 64 << 10;

impl Base {
    /// Só os endereços: nenhuma memória.
    /// # Safety
    /// Quem chama destrói o buffer depois do último uso.
    pub unsafe fn esparso(&self, tamanho: u64, uso: vk::BufferUsageFlags) -> R<(vk::Buffer, u64)> {
        use vk::BufferCreateFlags as C;
        // SAFETY: criação simples.
        unsafe {
            let q = self.unicas();
            let i = vk::BufferCreateInfo::default().flags(C::SPARSE_BINDING | C::SPARSE_RESIDENCY).size(tamanho.next_multiple_of(PEDACO)).usage(uso | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS).sharing_mode(if q.1 > 1 { vk::SharingMode::CONCURRENT } else { vk::SharingMode::EXCLUSIVE }).queue_family_indices(&q.0[..q.1]);
            let b = self.dev.create_buffer(&i, None)?;
            if self.dev.get_buffer_memory_requirements(b).alignment > PEDACO {
                self.dev.destroy_buffer(b, None);
                return Err("a placa pede pedaços maiores que 64 KB".into());
            }
            Ok((b, self.dev.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(b))))
        }
    }
}

impl Base {
    /// Endereços para estruturas de raios. O Vulkan as proíbe em buffers de
    /// residência parcial, então este tem sempre memória em toda parte: o que
    /// não está em uso aponta para um enchimento comum (`enche`).
    /// # Safety
    /// Como `esparso`; `enche` roda antes do primeiro uso.
    pub unsafe fn esparso_cheio(&self, tamanho: u64, uso: vk::BufferUsageFlags) -> R<(vk::Buffer, u64)> {
        use vk::BufferCreateFlags as C;
        let q = self.unicas();
        // SAFETY: criação simples.
        unsafe {
            let i = vk::BufferCreateInfo::default().flags(C::SPARSE_BINDING | C::SPARSE_ALIASED).size(tamanho.next_multiple_of(PEDACO)).usage(uso | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS).sharing_mode(if q.1 > 1 { vk::SharingMode::CONCURRENT } else { vk::SharingMode::EXCLUSIVE }).queue_family_indices(&q.0[..q.1]);
            let b = self.dev.create_buffer(&i, None)?;
            if self.dev.get_buffer_memory_requirements(b).alignment > PEDACO {
                self.dev.destroy_buffer(b, None);
                return Err("a placa pede pedaços maiores que 64 KB".into());
            }
            Ok((b, self.dev.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(b))))
        }
    }
}
/// As trocas que apontam `[de, de + n)` para o enchimento (memória, início, tamanho).
pub fn enche(b: vk::Buffer, de: u64, n: u64, com: (vk::DeviceMemory, u64, u64)) -> impl Iterator<Item = (vk::Buffer, vk::SparseMemoryBind)> {
    (de..de + n).step_by(com.2 as usize).map(move |i| (b, vk::SparseMemoryBind { resource_offset: i, size: com.2.min(de + n - i), memory: com.0, memory_offset: com.1, flags: vk::SparseMemoryBindFlags::empty() }))
}

/// (início no buffer, tamanho, memória e início nela; sem memória, desliga)
pub type Troca = (u64, u64, Option<(vk::DeviceMemory, u64)>);

impl Fila {
    /// Todas as trocas de vários buffers num envio só.
    /// # Safety
    /// A placa não usa as faixas enquanto a troca não termina (`sinaliza`).
    pub unsafe fn liga(&self, b: &Base, trocas: &[(vk::Buffer, Vec<Troca>)], espera: &[(vk::Semaphore, u64)], sinaliza: &[(vk::Semaphore, u64)]) -> R<()> {
        let l: Vec<Vec<_>> = trocas.iter().map(|(_, v)| v.iter().map(|&(o, n, m)| {
            let (memory, memory_offset) = m.unwrap_or_default();
            vk::SparseMemoryBind { resource_offset: o, size: n, memory, memory_offset, flags: vk::SparseMemoryBindFlags::empty() }
        }).collect()).collect();
        let bufs: Vec<_> = trocas.iter().zip(&l).map(|((b, _), l)| vk::SparseBufferMemoryBindInfo::default().buffer(*b).binds(l)).collect();
        let (es, ev): (Vec<_>, Vec<_>) = espera.iter().copied().unzip();
        let (ss, sv): (Vec<_>, Vec<_>) = sinaliza.iter().copied().unzip();
        let mut t = vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&ev).signal_semaphore_values(&sv);
        let i = [vk::BindSparseInfo::default().buffer_binds(&bufs).wait_semaphores(&es).signal_semaphores(&ss).push_next(&mut t)];
        let _t = self.tranca.lock().unwrap();
        // SAFETY: a de quem chama; a fila é de uma thread por vez.
        Ok(unsafe { b.dev.queue_bind_sparse(self.fila, &i, vk::Fence::null())? })
    }
}

/// Trocas de buffers e de imagens para um envio só.
#[derive(Default)]
pub struct Trocas {
    pub buffers: Vec<(vk::Buffer, vk::SparseMemoryBind)>,
    /// A cauda de mips e as partes sem ladrilho próprio.
    pub opacas: Vec<(vk::Image, vk::SparseMemoryBind)>,
    pub imagens: Vec<(vk::Image, vk::SparseImageMemoryBind)>,
}

/// Só a última troca de cada pedaço: num envio só, a placa não promete ordem.
/// As de um buffer ficam em ordem de endereço.
fn ultimas(v: &[(vk::Buffer, vk::SparseMemoryBind)]) -> Vec<(vk::Buffer, vk::SparseMemoryBind)> {
    use ash::vk::Handle;
    if v.len() < 2 {
        return v.to_vec();
    }
    let mut i: Vec<_> = (0..v.len()).collect();
    // O próprio índice desempata: a mesma ordem de uma ordenação estável.
    i.sort_unstable_by_key(|&i| (v[i].0.as_raw(), v[i].1.resource_offset, i));
    let fim = |b: &vk::SparseMemoryBind| b.resource_offset + b.size;
    // O caso comum: nada se cruza.
    let (mut b, mut ate, mut cruza) = (vk::Buffer::null(), 0, false);
    for &k in &i {
        let (x, t) = &v[k];
        cruza |= *x == b && t.resource_offset < ate;
        ate = if *x == b { ate.max(fim(t)) } else { fim(t) };
        b = *x;
    }
    if !cruza {
        return i.into_iter().map(|k| v[k]).collect();
    }
    let mut r = Vec::with_capacity(v.len());
    for g in i.chunk_by(|&a, &b| v[a].0 == v[b].0) {
        // De trás para a frente: cada troca só fica com o que ninguém depois dela mudou.
        let mut g = g.to_vec();
        g.sort_unstable_by(|a, b| b.cmp(a));
        let mut feitas: std::collections::BTreeMap<u64, u64> = Default::default();
        for k in g {
            let (x, t) = v[k];
            let mut de = t.resource_offset;
            while de < fim(&t) {
                let dentro = feitas.range(..=de).next_back().map(|(_, &f)| f).filter(|&f| f > de);
                if let Some(f) = dentro {
                    de = f;
                    continue;
                }
                let ate = feitas.range(de..).next().map_or(fim(&t), |(&i, _)| i.min(fim(&t)));
                let anda = de - t.resource_offset;
                r.push((x, vk::SparseMemoryBind { resource_offset: de, size: ate - de, memory_offset: if t.memory == vk::DeviceMemory::null() { 0 } else { t.memory_offset + anda }, ..t }));
                feitas.insert(de, ate);
                de = ate;
            }
        }
    }
    r
}
/// O mesmo para imagens, em que as trocas de um lugar são sempre iguais em forma.
fn ultimas_por<T: Copy, C: std::hash::Hash + Eq>(v: &[T], chave: impl Fn(&T) -> C) -> Vec<T> {
    if v.len() < 2 {
        return v.to_vec();
    }
    let mut vistas = std::collections::HashSet::with_capacity(v.len());
    let mut r: Vec<T> = v.iter().rev().filter(|x| vistas.insert(chave(x))).copied().collect();
    r.reverse();
    r
}

fn grupos<T: Copy, V: Copy>(v: &[(T, V)], igual: impl Fn(&T, &T) -> bool) -> (Vec<V>, Vec<(T, std::ops::Range<usize>)>) {
    let mut g: Vec<(T, std::ops::Range<usize>)> = Vec::new();
    for (i, (t, _)) in v.iter().enumerate() {
        match g.last_mut() {
            Some((u, r)) if igual(u, t) => r.end = i + 1,
            _ => g.push((*t, i..i + 1)),
        }
    }
    (v.iter().map(|x| x.1).collect(), g)
}

impl Fila {
    /// Todas as trocas num envio só, entre as esperas e os sinais.
    /// # Safety
    /// A placa não usa as faixas enquanto a troca não termina (`sinaliza`).
    pub unsafe fn troca(&self, b: &Base, t: &Trocas, espera: &[(vk::Semaphore, u64)], sinaliza: &[(vk::Semaphore, u64)]) -> R<()> {
        let (bv, bg) = grupos(&ultimas(&t.buffers), |a, b| a == b);
        let (ov, og) = grupos(&ultimas_por(&t.opacas, |(i, b)| (*i, b.resource_offset, b.size)), |a, b| a == b);
        let (iv, ig) = grupos(&ultimas_por(&t.imagens, |(i, b)| (*i, b.subresource.mip_level, b.subresource.array_layer, b.offset.x, b.offset.y, b.offset.z, b.extent.width)), |a, b| a == b);
        let bufs: Vec<_> = bg.into_iter().map(|(x, r)| vk::SparseBufferMemoryBindInfo::default().buffer(x).binds(&bv[r])).collect();
        let opacas: Vec<_> = og.into_iter().map(|(x, r)| vk::SparseImageOpaqueMemoryBindInfo::default().image(x).binds(&ov[r])).collect();
        let imagens: Vec<_> = ig.into_iter().map(|(x, r)| vk::SparseImageMemoryBindInfo::default().image(x).binds(&iv[r])).collect();
        let (es, ev): (Vec<_>, Vec<_>) = espera.iter().copied().unzip();
        let (ss, sv): (Vec<_>, Vec<_>) = sinaliza.iter().copied().unzip();
        let mut n = vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&ev).signal_semaphore_values(&sv);
        let i = [vk::BindSparseInfo::default().buffer_binds(&bufs).image_opaque_binds(&opacas).image_binds(&imagens).wait_semaphores(&es).signal_semaphores(&ss).push_next(&mut n)];
        let _t = self.tranca.lock().unwrap();
        // SAFETY: a de quem chama; a fila é de uma thread por vez.
        Ok(unsafe { b.dev.queue_bind_sparse(self.fila, &i, vk::Fence::null())? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;

    /// Contra o jeito simples: um mapa com a memória de cada pedaço, em ordem.
    #[test]
    fn a_ultima_troca_vale() {
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut sorte = |n: u64| {
            (s ^= s << 13, s ^= s >> 7, s ^= s << 17);
            s % n
        };
        for _ in 0..2000 {
            let v: Vec<_> = (0..sorte(12)).map(|_| {
                let m = vk::DeviceMemory::from_raw(sorte(3));
                let o = if m.is_null() { 0 } else { sorte(9) * 100 };
                (vk::Buffer::from_raw(1 + sorte(2)), vk::SparseMemoryBind { resource_offset: sorte(20), size: 1 + sorte(8), memory: m, memory_offset: o, ..Default::default() })
            }).collect();
            let pinta = |v: &[(vk::Buffer, vk::SparseMemoryBind)], uma: bool| {
                let mut p = std::collections::BTreeMap::new();
                for (b, t) in v {
                    for i in 0..t.size {
                        let m = if t.memory.is_null() { (0, 0) } else { (t.memory.as_raw(), t.memory_offset + i) };
                        let antes = p.insert((b.as_raw(), t.resource_offset + i), m);
                        assert!(!uma || antes.is_none());
                    }
                }
                p
            };
            assert_eq!(pinta(&v, false), pinta(&ultimas(&v), true));
        }
    }
}
