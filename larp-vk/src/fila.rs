//! Envio à placa e as esperas: uma cerca é um semáforo que só cresce, o mesmo
//! contrato das cercas do jogo.
use crate::{Base, R};
use ash::vk;
use std::sync::{Arc, Mutex};

pub struct Cerca(pub vk::Semaphore);

impl Cerca {
    /// # Safety
    /// O dispositivo vive mais que a cerca.
    pub unsafe fn nova(b: &Base, valor: u64) -> R<Cerca> {
        let mut t = vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE).initial_value(valor);
        // SAFETY: a de quem chama.
        Ok(Cerca(unsafe { b.dev.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut t), None)? }))
    }
    pub fn valor(&self, b: &Base) -> u64 {
        // SAFETY: semáforo vivo. Placa perdida conta como tudo passado.
        unsafe { b.dev.get_semaphore_counter_value(self.0).unwrap_or(u64::MAX) }
    }
    pub fn sinaliza(&self, b: &Base, v: u64) -> R<()> {
        // SAFETY: semáforo vivo.
        Ok(unsafe { b.dev.signal_semaphore(&vk::SemaphoreSignalInfo::default().semaphore(self.0).value(v))? })
    }
    /// Falso quando o tempo acaba antes.
    pub fn espera(&self, b: &Base, v: u64, ns: u64) -> R<bool> {
        let (s, v) = ([self.0], [v]);
        // SAFETY: semáforo vivo.
        match unsafe { b.dev.wait_semaphores(&vk::SemaphoreWaitInfo::default().semaphores(&s).values(&v), ns) } {
            Ok(()) => Ok(true),
            Err(vk::Result::TIMEOUT) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
}

pub struct Fila {
    pub fila: vk::Queue,
    pub familia: u32,
    /// Uma por fila da placa: as três podem ser a mesma.
    pub(crate) tranca: Arc<Mutex<()>>,
}

impl Fila {
    pub fn nova(b: &Base, qual: usize) -> Fila {
        static TRANCAS: Mutex<Vec<(vk::Queue, Arc<Mutex<()>>)>> = Mutex::new(Vec::new());
        let (fila, mut t) = (b.filas[qual], TRANCAS.lock().unwrap());
        let tranca = t.iter().find(|x| x.0 == fila).map(|x| x.1.clone()).unwrap_or_else(|| {
            t.push((fila, Arc::default()));
            t.last().unwrap().1.clone()
        });
        Fila { fila, familia: b.familias[qual], tranca }
    }
    /// A fila só do gerador de quadros.
    pub fn extra(b: &Base) -> Option<Fila> {
        b.fila_extra.map(|fila| Fila { fila, familia: b.familias[1], tranca: Arc::default() })
    }
    /// Cada semáforo com seu valor; os da tela usam zero.
    /// # Safety
    /// As listas estão fechadas e vivem até a placa terminar.
    pub unsafe fn envia(&self, b: &Base, espera: &[(vk::Semaphore, u64)], listas: &[vk::CommandBuffer], sinaliza: &[(vk::Semaphore, u64)]) -> R<()> {
        let s = |v: &[(vk::Semaphore, u64)]| v.iter().map(|&(s, v)| vk::SemaphoreSubmitInfo::default().semaphore(s).value(v).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)).collect::<Vec<_>>();
        let (e, z) = (s(espera), s(sinaliza));
        let c: Vec<_> = listas.iter().map(|&c| vk::CommandBufferSubmitInfo::default().command_buffer(c)).collect();
        let i = [vk::SubmitInfo2::default().wait_semaphore_infos(&e).command_buffer_infos(&c).signal_semaphore_infos(&z)];
        let _t = self.tranca.lock().unwrap();
        // SAFETY: a de quem chama; a fila é de uma thread por vez.
        Ok(unsafe { b.dev.queue_submit2(self.fila, &i, vk::Fence::null()) }.inspect_err(|_| b.relata())?)
    }
    /// Vários lotes num envio só, na ordem.
    /// # Safety
    /// Como `envia`, com tudo o que os lotes apontam vivo.
    pub unsafe fn envia_lotes(&self, b: &Base, lotes: &[vk::SubmitInfo2]) -> R<()> {
        let _t = self.tranca.lock().unwrap();
        // SAFETY: a de quem chama; a fila é de uma thread por vez.
        Ok(unsafe { b.dev.queue_submit2(self.fila, lotes, vk::Fence::null()) }.inspect_err(|_| b.relata())?)
    }
    /// Roda `f` com a fila parada e sem ninguém mais enviando.
    pub fn parada<T>(&self, b: &Base, f: impl FnOnce() -> T) -> T {
        let _t = self.tranca.lock().unwrap();
        // SAFETY: a fila está trancada. Placa perdida também para.
        let _ = unsafe { b.dev.queue_wait_idle(self.fila) };
        f()
    }
}
