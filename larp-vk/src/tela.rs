//! A janela do jogo: as imagens que o sistema mostra.
use crate::{Base, R, fila::Fila};
use ash::{ext, khr, vk};

pub const IMAGENS: u32 = 3;
/// Uma janela escondida pode não devolver imagens: o jogo não trava por ela.
const PACIENCIA: u64 = 1_000_000_000;

pub struct Tela {
    inst: khr::surface::Instance,
    pub sup: vk::SurfaceKHR,
    dev: khr::swapchain::Device,
    pub cadeia: vk::SwapchainKHR,
    pub imagens: Vec<vk::Image>,
    pub formato: vk::SurfaceFormatKHR,
    pub tamanho: vk::Extent2D,
    pub modo: vk::PresentModeKHR,
    /// Uma por quadro em voo, e uma por imagem da cadeia.
    pegas: Vec<vk::Semaphore>,
    pub prontas: Vec<vk::Semaphore>,
    vez: usize,
    /// O que a próxima `refaz` procura: o formato do quadro, HDR10, e se pode
    /// rasgar a imagem quando não espera a tela.
    pub quer_formato: vk::Format,
    pub hdr: bool,
    pub rasga: bool,
}

pub enum Vez {
    /// A imagem, o que esperar antes de escrever nela e o que sinalizar depois.
    Imagem(u32, vk::Semaphore, vk::Semaphore),
    /// A janela mudou: `refaz` antes de tentar de novo.
    Refazer,
}

impl Tela {
    /// # Safety
    /// `hwnd` é uma janela viva deste processo.
    #[cfg(windows)]
    pub unsafe fn da_janela(b: &Base, hwnd: isize, modulo: isize, tamanho: vk::Extent2D, vsync: bool) -> R<Tela> {
        // SAFETY: a de quem chama.
        unsafe {
            let w = khr::win32_surface::Instance::new(&b.entry, &b.inst);
            let sup = w.create_win32_surface(&vk::Win32SurfaceCreateInfoKHR::default().hinstance(modulo).hwnd(hwnd), None)?;
            Tela::da_superficie(b, sup, tamanho, vsync)
        }
    }

    /// # Safety
    /// A superfície é desta instância; a tela passa a ser dona dela.
    pub unsafe fn da_superficie(b: &Base, sup: vk::SurfaceKHR, tamanho: vk::Extent2D, vsync: bool) -> R<Tela> {
        // SAFETY: a de quem chama.
        unsafe {
            let inst = khr::surface::Instance::new(&b.entry, &b.inst);
            if !inst.get_physical_device_surface_support(b.fis, b.familias[0], sup)? {
                return Err("a fila gráfica não mostra nesta janela".into());
            }
            let nada = Vec::new;
            let mut t = Tela { inst, sup, dev: khr::swapchain::Device::new(&b.inst, &b.dev), cadeia: vk::SwapchainKHR::null(), imagens: nada(), formato: Default::default(), tamanho, modo: vk::PresentModeKHR::FIFO, pegas: vec![], prontas: vec![], vez: 0, quer_formato: vk::Format::A2B10G10R10_UNORM_PACK32, hdr: false, rasga: true };
            // Sem esperar a placa: nada usou esta tela ainda, e outras threads
            // podem estar enviando, o que `device_wait_idle` não permite.
            if let Err(e) = t.refaz_parada(b, tamanho, vsync) {
                t.solta_parada(b);
                return Err(e);
            }
            Ok(t)
        }
    }

    /// # Safety
    /// Nada mais grava nas imagens antigas, e ninguém envia a nenhuma fila.
    pub unsafe fn refaz(&mut self, b: &Base, quer: vk::Extent2D, vsync: bool) -> R<()> {
        // SAFETY: a placa termina tudo antes de a cadeia antiga sair.
        unsafe {
            b.dev.device_wait_idle()?;
            self.refaz_parada(b, quer, vsync)
        }
    }
    /// Como `refaz`, com as outras threads usando a placa: só a fila que mostra
    /// para (`Fila::parada`).
    /// # Safety
    /// Só `fila` usa as imagens antigas.
    pub unsafe fn refaz_na(&mut self, b: &Base, fila: &Fila, quer: vk::Extent2D, vsync: bool) -> R<()> {
        // SAFETY: a de quem chama.
        fila.parada(b, || unsafe { self.refaz_parada(b, quer, vsync) })
    }
    unsafe fn refaz_parada(&mut self, b: &Base, quer: vk::Extent2D, vsync: bool) -> R<()> {
        use vk::PresentModeKHR as P;
        // SAFETY: nada mais usa a cadeia antiga.
        unsafe {
            let c = self.inst.get_physical_device_surface_capabilities(b.fis, self.sup)?;
            let fs = self.inst.get_physical_device_surface_formats(b.fis, self.sup)?;
            let ms = self.inst.get_physical_device_surface_present_modes(b.fis, self.sup)?;
            let pref = [self.quer_formato, vk::Format::A2B10G10R10_UNORM_PACK32, vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM];
            let acha = |cor| pref.iter().find_map(|p| fs.iter().find(|f| f.format == *p && f.color_space == cor));
            let hdr = if self.hdr { acha(vk::ColorSpaceKHR::HDR10_ST2084_EXT) } else { None };
            self.formato = hdr.or_else(|| acha(vk::ColorSpaceKHR::SRGB_NONLINEAR)).or(fs.first()).copied().ok_or("sem formato de tela")?;
            // Sem vsync: mostra na hora; se não houver, troca pela mais nova.
            let quer_modo: &[P] = match (vsync, self.rasga) {
                (true, _) => &[P::FIFO],
                (_, true) => &[P::IMMEDIATE, P::MAILBOX, P::FIFO],
                _ => &[P::MAILBOX, P::IMMEDIATE, P::FIFO],
            };
            self.modo = *quer_modo.iter().find(|m| ms.contains(m)).unwrap_or(&P::FIFO);
            self.tamanho = if c.current_extent.width != u32::MAX { c.current_extent } else {
                vk::Extent2D { width: quer.width.clamp(c.min_image_extent.width, c.max_image_extent.width), height: quer.height.clamp(c.min_image_extent.height, c.max_image_extent.height) }
            };
            if self.tamanho.width == 0 || self.tamanho.height == 0 {
                return Err("janela minimizada".into());
            }
            let teto = if c.max_image_count == 0 { u32::MAX } else { c.max_image_count };
            let antiga = self.cadeia;
            let i = vk::SwapchainCreateInfoKHR::default()
                .surface(self.sup)
                .min_image_count(IMAGENS.max(c.min_image_count).min(teto))
                .image_format(self.formato.format)
                .image_color_space(self.formato.color_space)
                .image_extent(self.tamanho)
                .image_array_layers(1)
                .image_usage(c.supported_usage_flags & (vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC))
                .pre_transform(c.current_transform)
                .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                .present_mode(self.modo)
                .clipped(true)
                .old_swapchain(antiga);
            self.cadeia = self.dev.create_swapchain(&i, None)?;
            self.dev.destroy_swapchain(antiga, None);
            self.imagens = self.dev.get_swapchain_images(self.cadeia)?;
            self.pegas.drain(..).chain(self.prontas.drain(..)).for_each(|s| b.dev.destroy_semaphore(s, None));
            for _ in &self.imagens {
                self.pegas.push(b.dev.create_semaphore(&Default::default(), None)?);
                self.prontas.push(b.dev.create_semaphore(&Default::default(), None)?);
            }
            self.vez = 0;
            Ok(())
        }
    }

    /// # Safety
    /// Quem chama espera o quadro de `imagens.len()` atrás antes de pedir outro.
    pub unsafe fn proxima(&mut self) -> R<Vez> {
        let s = self.pegas[self.vez];
        // SAFETY: a de quem chama: `s` já foi consumida.
        match unsafe { self.dev.acquire_next_image(self.cadeia, PACIENCIA, s, vk::Fence::null()) } {
            Ok((i, _)) => {
                self.vez = (self.vez + 1) % self.pegas.len();
                Ok(Vez::Imagem(i, s, self.prontas[i as usize]))
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR | vk::Result::TIMEOUT) => Ok(Vez::Refazer),
            Err(e) => Err(e.into()),
        }
    }

    /// Mostra a imagem; falso quando a cadeia precisa ser refeita.
    /// # Safety
    /// A imagem está em PRESENT_SRC quando `prontas[i]` sinaliza.
    pub unsafe fn mostra(&self, fila: vk::Queue, i: u32) -> R<bool> {
        let (s, c, n) = ([self.prontas[i as usize]], [self.cadeia], [i]);
        // SAFETY: a de quem chama.
        match unsafe { self.dev.queue_present(fila, &vk::PresentInfoKHR::default().wait_semaphores(&s).swapchains(&c).image_indices(&n)) } {
            Ok(pior) => Ok(!pior),
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// `mostra`, com a fila trancada para as outras threads.
    /// # Safety
    /// Como `mostra`.
    pub unsafe fn mostra_na(&self, fila: &Fila, i: u32) -> R<bool> {
        let _t = fila.tranca.lock().unwrap();
        // SAFETY: a de quem chama.
        unsafe { self.mostra(fila.fila, i) }
    }
    /// O tamanho da janela não é mais o das imagens.
    pub fn mudou(&self, b: &Base) -> bool {
        // SAFETY: a superfície vive com a tela.
        let c = unsafe { self.inst.get_physical_device_surface_capabilities(b.fis, self.sup) };
        c.is_ok_and(|c| c.current_extent.width != u32::MAX && c.current_extent != self.tamanho)
    }
    /// A tela aceita HDR10 nesta janela agora.
    pub fn tem_hdr(&self, b: &Base) -> bool {
        // SAFETY: a superfície vive com a tela.
        let f = unsafe { self.inst.get_physical_device_surface_formats(b.fis, self.sup) };
        f.is_ok_and(|f| f.iter().any(|f| f.color_space == vk::ColorSpaceKHR::HDR10_ST2084_EXT && f.format == vk::Format::A2B10G10R10_UNORM_PACK32))
    }
    /// Se a família de filas pode mostrar nesta janela.
    pub fn aceita_familia(&self, b: &Base, familia: u32) -> bool {
        // SAFETY: a superfície vive com a tela.
        unsafe { self.inst.get_physical_device_surface_support(b.fis, familia, self.sup) }.unwrap_or(false)
    }
    /// O que o quadro HDR10 tem, para a tela.
    pub fn brilho(&self, d: &ext::hdr_metadata::Device, m: &vk::HdrMetadataEXT) {
        // SAFETY: a cadeia vive com a tela.
        unsafe { d.set_hdr_metadata(&[self.cadeia], std::slice::from_ref(m)) };
    }

    /// # Safety
    /// A tela não é usada depois.
    pub unsafe fn solta_na(self, b: &Base, fila: &Fila) {
        // SAFETY: só esta fila usa a cadeia.
        fila.parada(b, || unsafe { self.solta_parada(b) });
    }
    /// # Safety
    /// A tela não é usada depois, e ninguém envia a nenhuma fila.
    pub unsafe fn solta(self, b: &Base) {
        // SAFETY: a placa termina antes.
        unsafe {
            let _ = b.dev.device_wait_idle();
            self.solta_parada(b);
        }
    }
    unsafe fn solta_parada(self, b: &Base) {
        // SAFETY: nada mais usa a cadeia.
        unsafe {
            self.pegas.iter().chain(&self.prontas).for_each(|&s| b.dev.destroy_semaphore(s, None));
            self.dev.destroy_swapchain(self.cadeia, None);
            self.inst.destroy_surface(self.sup, None);
        }
    }
}
