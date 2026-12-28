//! Uma lista de comandos. Só grava o que mudou: os parâmetros vão numa faixa
//! única antes do desenho, o passe só abre no primeiro desenho e só fecha
//! quando outra coisa precisa acontecer, e as esperas se juntam até o próximo
//! comando que depende delas.
use crate::{Base, R, raiz::Raiz};
use ash::vk::{self, AccessFlags2 as A, ImageAspectFlags as P, PipelineStageFlags2 as S};
use std::mem::MaybeUninit;

#[derive(Clone, Copy, PartialEq, Default)]
pub struct Alvos {
    pub cores: [vk::ImageView; 8],
    pub quantos: usize,
    pub fundo: vk::ImageView,
    pub estencil: bool,
    /// O alvo de profundidade tem a parte de profundidade.
    pub tamanho: vk::Extent2D,
}

/// Os parâmetros de um dos lados: desenho ou computação.
struct Lado {
    raiz: Option<(&'static Raiz, vk::PipelineLayout)>,
    palavras: [u32; 64],
    /// A faixa a mandar.
    sujas: (u32, u32),
    tabelas: bool,
    /// Um bit por bloco de constantes a mandar.
    blocos: u32,
    pipeline: vk::Pipeline,
}
impl Lado {
    fn novo() -> Lado {
        Lado { raiz: None, palavras: [0; 64], sujas: (64, 0), tabelas: true, blocos: 0, pipeline: vk::Pipeline::null() }
    }
}

/// Um lado de uma espera: quem, e que acessos.
pub type Ponta = (S, A);
type Espera = (Ponta, Ponta);
const NADA: Espera = ((S::NONE, A::NONE), (S::NONE, A::NONE));
/// Todo acesso que escreve.
const ESCRITAS: A = A::from_raw(
    A::MEMORY_WRITE.as_raw() | A::SHADER_WRITE.as_raw() | A::SHADER_STORAGE_WRITE.as_raw() | A::COLOR_ATTACHMENT_WRITE.as_raw()
        | A::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw() | A::TRANSFER_WRITE.as_raw() | A::HOST_WRITE.as_raw()
        | A::ACCELERATION_STRUCTURE_WRITE_KHR.as_raw(),
);
/// Quem escreve nos alvos.
const NOS_ALVOS: S = S::from_raw(S::COLOR_ATTACHMENT_OUTPUT.as_raw() | S::EARLY_FRAGMENT_TESTS.as_raw() | S::LATE_FRAGMENT_TESTS.as_raw());
const ACESSO_ALVOS: A = A::from_raw(
    A::COLOR_ATTACHMENT_READ.as_raw() | A::COLOR_ATTACHMENT_WRITE.as_raw() | A::DEPTH_STENCIL_ATTACHMENT_READ.as_raw() | A::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw(),
);

fn contem((s, a): Ponta, (t, b): Ponta) -> bool {
    let a = if a.contains(A::MEMORY_WRITE) { a | ESCRITAS } else { a };
    let falta = b & !a;
    (s.contains(S::ALL_COMMANDS) || s.contains(t)) && (falta.is_empty() || (a.contains(A::MEMORY_READ) && !falta.intersects(ESCRITAS)))
}

/// Uma limpeza que ainda pode virar a abertura do passe.
#[derive(Clone, Copy)]
struct Limpeza {
    view: vk::ImageView,
    id: u64,
    partes: P,
    cor: vk::ClearColorValue,
    fundo: vk::ClearDepthStencilValue,
    tamanho: vk::Extent2D,
    camadas: u32,
}

/// Um alvo a limpar; `id` é a imagem dele.
#[derive(Clone, Copy)]
pub struct Limpo {
    pub view: vk::ImageView,
    pub id: u64,
    pub partes: P,
    pub tamanho: vk::Extent2D,
    pub camadas: u32,
}

pub struct Lista<'b> {
    pub(crate) b: &'b Base,
    pub c: vk::CommandBuffer,
    lados: [Lado; 2],
    alvos: Alvos,
    /// A imagem de cada alvo (o de profundidade por último) e as camadas.
    ids: [u64; 9],
    camadas: u32,
    aberto: bool,
    heaps: [u64; 2],
    heaps_sujos: bool,
    vistas: [vk::Viewport; 16],
    recortes: [vk::Rect2D; 16],
    quantas: (usize, usize),
    vistas_sujas: bool,
    topo: (vk::PrimitiveTopology, bool),
    topo_posta: Option<(vk::PrimitiveTopology, bool)>,
    com_malha: bool,
    /// O estado dinâmico já gravado (números em bits), para não regravar igual.
    constantes: [u32; 4],
    referencia: u32,
    fundo: [u32; 2],
    /// Há esperas ou limpezas por gravar.
    pendente: bool,
    esperas: [Espera; 8],
    ne: usize,
    imagens: Vec<vk::ImageMemoryBarrier2<'static>>,
    limpezas: Vec<Limpeza>,
    /// Estruturas de raios que vão juntas; as esperas guardadas vêm depois delas.
    pub(crate) obras: crate::raios::Obras,
    /// Imagens escritas como alvo desde a última espera por elas.
    escritos: [u64; 24],
    nx: usize,
    /// Os buffers dos últimos blocos de constantes.
    vistos: [crate::raiz::Visto; 8],
    conta: crate::relogio::Conta,
}
// SAFETY: os ponteiros das barreiras guardadas são sempre nulos.
unsafe impl Send for Lista<'_> {}

const G: usize = 0;
const C: usize = 1;
const PONTO: [vk::PipelineBindPoint; 2] = [vk::PipelineBindPoint::GRAPHICS, vk::PipelineBindPoint::COMPUTE];

fn um_alvo(v: vk::ImageView, limpa: Option<vk::ClearValue>) -> vk::RenderingAttachmentInfo<'static> {
    let i = vk::RenderingAttachmentInfo::default().image_view(v).image_layout(vk::ImageLayout::GENERAL).load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE);
    match limpa {
        Some(c) => i.load_op(vk::AttachmentLoadOp::CLEAR).clear_value(c),
        None => i,
    }
}

impl<'b> Lista<'b> {
    /// Uma lista parada: `comeca` a põe para gravar.
    pub fn nova(b: &'b Base) -> Self {
        Lista {
            b, c: vk::CommandBuffer::null(), lados: [Lado::novo(), Lado::novo()], alvos: Alvos::default(), ids: [0; 9], camadas: 1, aberto: false,
            heaps: [0; 2], heaps_sujos: false, vistas: Default::default(), recortes: Default::default(), quantas: (0, 0), vistas_sujas: true,
            topo: (vk::PrimitiveTopology::TRIANGLE_LIST, false), topo_posta: None, com_malha: false, pendente: false,
            constantes: [1f32.to_bits(); 4], referencia: 0, fundo: [0f32.to_bits(), 1f32.to_bits()],
            esperas: [NADA; 8], ne: 0, imagens: Vec::new(), limpezas: Vec::new(), obras: Default::default(), escritos: [0; 24], nx: 0, vistos: Default::default(), conta: Default::default(),
        }
    }
    /// # Safety
    /// `c` não está em uso na placa; `heaps` são os endereços das duas tabelas,
    /// vivas até a lista rodar. As outras funções pedem o mesmo do que recebem.
    pub unsafe fn abre(b: &'b Base, c: vk::CommandBuffer, heaps: [u64; 2]) -> R<Self> {
        let mut l = Self::nova(b);
        // SAFETY: a de quem chama.
        unsafe { l.comeca(c, true, vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)? };
        l.heaps(heaps);
        Ok(l)
    }
    /// Tudo volta ao estado de uma lista nova, gravando em `c`.
    /// # Safety
    /// Como `abre`; `desenha`: a fila de `c` é a gráfica.
    pub unsafe fn comeca(&mut self, c: vk::CommandBuffer, desenha: bool, uso: vk::CommandBufferUsageFlags) -> R<()> {
        let (mut im, mut li, mut ob) = (std::mem::take(&mut self.imagens), std::mem::take(&mut self.limpezas), std::mem::take(&mut self.obras));
        (im.clear(), li.clear(), ob.clear());
        *self = Lista { c, imagens: im, limpezas: li, obras: ob, ..Self::nova(self.b) };
        // SAFETY: a de quem chama.
        unsafe {
            self.b.dev.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default().flags(uso))?;
            if desenha {
                self.b.dev.cmd_set_depth_bounds(c, 0., 1.);
                self.b.dev.cmd_set_blend_constants(c, &[1.; 4]);
                self.b.dev.cmd_set_stencil_reference(c, vk::StencilFaceFlags::FRONT_AND_BACK, 0);
            }
        }
        self.relogio('(', u64::from(desenha), 0);
        Ok(())
    }
    /// As constantes de mistura; só grava se mudaram.
    pub fn mistura(&mut self, v: [f32; 4]) {
        if self.constantes != v.map(f32::to_bits) {
            self.constantes = v.map(f32::to_bits);
            // SAFETY: lista aberta.
            unsafe { self.b.dev.cmd_set_blend_constants(self.c, &v) };
        }
    }
    /// A referência do estêncil; só grava se mudou.
    pub fn estencil(&mut self, v: u32) {
        if self.referencia != v {
            self.referencia = v;
            // SAFETY: lista aberta.
            unsafe { self.b.dev.cmd_set_stencil_reference(self.c, vk::StencilFaceFlags::FRONT_AND_BACK, v) };
        }
    }
    /// Os limites de profundidade; só grava se mudaram.
    pub fn limites(&mut self, min: f32, max: f32) {
        if self.fundo != [min.to_bits(), max.to_bits()] {
            self.fundo = [min.to_bits(), max.to_bits()];
            // SAFETY: lista aberta.
            unsafe { self.b.dev.cmd_set_depth_bounds(self.c, min, max) };
        }
    }
    /// # Safety
    /// Tudo o que a lista usa vive até a placa terminar.
    pub unsafe fn fecha(mut self) -> R<vk::CommandBuffer> {
        // SAFETY: a de quem chama.
        unsafe { self.termina() }
    }
    /// # Safety
    /// Como `fecha`; a lista pode começar de novo depois.
    pub unsafe fn termina(&mut self) -> R<vk::CommandBuffer> {
        self.fecha_passe();
        self.relogio(')', 0, 0);
        // SAFETY: a lista está aberta.
        unsafe { self.b.dev.end_command_buffer(self.c)? };
        Ok(self.c)
    }

    /// Os endereços das duas tabelas: recursos e samplers.
    pub fn heaps(&mut self, h: [u64; 2]) {
        if h != self.heaps {
            self.heaps = h;
            self.heaps_sujos = true;
        }
    }
    pub fn raiz(&mut self, compute: bool, r: &'static Raiz, layout: vk::PipelineLayout) {
        let l = &mut self.lados[usize::from(compute)];
        if l.raiz.as_ref().is_none_or(|x| x.1 != layout) {
            l.raiz = Some((r, layout));
            l.sujas = (0, r.enviadas());
            l.tabelas = true;
        }
    }
    fn poe(&mut self, compute: bool, param: u32, em: u32, v: &[u32]) {
        let l = &mut self.lados[usize::from(compute)];
        let Some((r, _)) = &l.raiz else { return };
        let Some(&o) = r.onde.get(param as usize) else { return };
        let o = o + em;
        let Some(onde) = l.palavras.get_mut(o as usize..o as usize + v.len()) else { return };
        if onde != v {
            onde.copy_from_slice(v);
            let fim = r.enviadas();
            if o >= fim {
                l.blocos |= 1 << ((o - fim) / 2);
                return;
            }
            l.sujas = (l.sujas.0.min(o), l.sujas.1.max(o + v.len() as u32));
        }
    }
    pub fn endereco(&mut self, compute: bool, param: u32, e: u64) {
        self.poe(compute, param, 0, &[e as u32, (e >> 32) as u32]);
    }
    /// A tabela começa na posição `i` do heap.
    pub fn tabela(&mut self, compute: bool, param: u32, i: u32) {
        self.poe(compute, param, 0, &[i]);
    }
    pub fn constantes(&mut self, compute: bool, param: u32, em: u32, v: &[u32]) {
        self.poe(compute, param, em, v);
    }
    /// # Safety
    /// O pipeline é do layout da assinatura atual.
    pub unsafe fn pipeline(&mut self, compute: bool, p: vk::Pipeline) {
        let i = usize::from(compute);
        if self.lados[i].pipeline != p {
            if self.conta.desenhos > 0 && crate::relogio::fino() {
                self.relogio('p', self.alvos.tamanho.width.into(), self.alvos.tamanho.height.into());
            }
            self.lados[i].pipeline = p;
            // SAFETY: a de quem chama.
            unsafe { self.b.dev.cmd_bind_pipeline(self.c, PONTO[i], p) };
        }
    }
    /// O pipeline de desenho atual é de malha: não tem topologia.
    pub fn de_malha(&mut self, sim: bool) {
        self.com_malha = sim;
        if sim {
            self.topo_posta = None;
        }
    }
    /// Assinatura e pipeline desse lado já vieram.
    pub fn pronta(&self, compute: bool) -> bool {
        let l = &self.lados[usize::from(compute)];
        l.raiz.is_some() && l.pipeline != vk::Pipeline::null()
    }

    pub fn alvos(&mut self, a: Alvos) {
        use vk::Handle;
        let mut ids = [0; 9];
        for (i, v) in a.cores.iter().chain([&a.fundo]).enumerate() {
            ids[i] = v.as_raw();
        }
        self.alvos_de(a, ids, 1);
    }
    /// Com a imagem de cada alvo (o de profundidade por último) e as camadas.
    pub fn alvos_de(&mut self, a: Alvos, ids: [u64; 9], camadas: u32) {
        if a != self.alvos || camadas != self.camadas {
            self.fim_do_passe();
            (self.alvos, self.ids, self.camadas) = (a, ids, camadas);
        }
    }
    /// Os viewports do jogo têm y para baixo a partir do topo.
    pub fn vistas(&mut self, v: &[vk::Viewport]) {
        let n = v.len().min(16);
        let campos = |v: &vk::Viewport| [v.x, v.y, v.width, v.height, v.min_depth, v.max_depth];
        if self.quantas.0 != n || self.vistas.iter().zip(&v[..n]).any(|(a, b)| campos(a) != campos(b)) {
            self.vistas[..n].copy_from_slice(&v[..n]);
            self.quantas.0 = n;
            self.vistas_sujas = true;
        }
    }
    pub fn recortes(&mut self, r: &[vk::Rect2D]) {
        let n = r.len().min(16);
        if self.quantas.1 != n || self.recortes[..n] != r[..n] {
            self.recortes[..n].copy_from_slice(&r[..n]);
            self.quantas.1 = n;
            self.vistas_sujas = true;
        }
    }
    pub fn topologia(&mut self, t: vk::PrimitiveTopology, corta_faixa: bool) {
        use vk::PrimitiveTopology as T;
        let faixa = matches!(t, T::TRIANGLE_STRIP | T::LINE_STRIP | T::TRIANGLE_STRIP_WITH_ADJACENCY | T::LINE_STRIP_WITH_ADJACENCY);
        self.topo = (t, faixa && corta_faixa);
    }
    fn manda_vistas(&mut self) {
        self.vistas_sujas = false;
        // O Vulkan quer tantos recortes quantos viewports, e nenhum viewport
        // vazio: o que falta, ou é vazio, não desenha.
        let n = self.quantas.0.max(1);
        // Só as `n` primeiras são preparadas.
        let mut v = [MaybeUninit::<vk::Viewport>::uninit(); 16];
        let mut r = [MaybeUninit::<vk::Rect2D>::uninit(); 16];
        for i in 0..n {
            let (v, r) = (v[i].write(self.vistas[i]), r[i].write(self.recortes[i]));
            let some = i >= self.quantas.0 || i >= self.quantas.1 || v.width <= 0. || v.height <= 0.;
            if some {
                *r = vk::Rect2D::default();
                *v = vk::Viewport { width: 1., height: 1., ..Default::default() };
            }
            v.y += v.height;
            v.height = -v.height;
        }
        // SAFETY: as `n` primeiras foram escritas (`n` de 1 a 16).
        let (v, r) = unsafe { (std::slice::from_raw_parts(v.as_ptr().cast::<vk::Viewport>(), n), std::slice::from_raw_parts_mut(r.as_mut_ptr().cast::<vk::Rect2D>(), n)) };
        // SAFETY: lista aberta.
        unsafe {
            self.b.dev.cmd_set_viewport_with_count(self.c, v);
            if crate::relogio::sem_pixels() {
                r.iter_mut().for_each(|r| r.extent = vk::Extent2D { width: r.extent.width.min(1), height: r.extent.height.min(1) });
            }
            self.b.dev.cmd_set_scissor_with_count(self.c, r);
        }
    }

    /// Os comandos seguintes rodam depois destas esperas.
    fn solta_esperas(&mut self) {
        if self.ne == 0 && self.imagens.is_empty() {
            return;
        }
        let mut m = [vk::MemoryBarrier2::default(); 8];
        for (m, e) in m.iter_mut().zip(&self.esperas[..self.ne]) {
            *m = vk::MemoryBarrier2::default().src_stage_mask(e.0.0).src_access_mask(e.0.1).dst_stage_mask(e.1.0).dst_access_mask(e.1.1);
            if [e.0.0, e.1.0].iter().all(|s| s.contains(S::ALL_COMMANDS) || s.contains(NOS_ALVOS)) {
                self.nx = 0;
            }
        }
        let (de, para) = self.esperas[..self.ne].iter().fold((0, 0), |s, e| (s.0 | e.0.0.as_raw(), s.1 | e.1.0.as_raw()));
        self.relogio(if self.imagens.is_empty() { 'e' } else { 'i' }, de, para);
        let i = vk::DependencyInfo::default().memory_barriers(&m[..self.ne]).image_memory_barriers(&self.imagens);
        // SAFETY: lista aberta, fora de um passe.
        unsafe { self.b.dev.cmd_pipeline_barrier2(self.c, &i) };
        self.ne = 0;
        self.imagens.clear();
    }
    fn relogio(&mut self, que: char, de: u64, para: u64) {
        let p = self.lados[usize::from(self.conta.calculos > 0)].pipeline;
        crate::relogio::marca(self.b, self.c, que, de, para, &mut self.conta, p);
    }
    fn repete_alvo(&self, ids: &[u64]) -> bool {
        let ja = &self.escritos[..self.nx.min(24)];
        self.nx > 24 || ids.iter().any(|i| *i != 0 && ja.contains(i))
    }
    /// Se já há algo guardado para esperar, além de obras.
    pub(crate) fn tem_esperas(&self) -> bool {
        self.ne != 0 || !self.imagens.is_empty() || !self.limpezas.is_empty()
    }
    pub(crate) fn guarda_obra(&mut self, o: crate::raios::Obra) {
        self.obras.fila.push(o);
        self.pendente = true;
    }
    /// Um alvo escrito antes e usado de novo espera as escritas.
    fn espera_alvos(&mut self, ids: &[u64]) {
        if self.repete_alvo(ids) {
            self.relogio('a', 0, 0);
            let m = [vk::MemoryBarrier2::default().src_stage_mask(NOS_ALVOS).src_access_mask(ACESSO_ALVOS & ESCRITAS).dst_stage_mask(NOS_ALVOS).dst_access_mask(ACESSO_ALVOS)];
            // SAFETY: lista aberta, fora de um passe.
            unsafe { self.b.dev.cmd_pipeline_barrier2(self.c, &vk::DependencyInfo::default().memory_barriers(&m)) };
            self.nx = 0;
        }
        for &i in ids.iter().filter(|i| **i != 0) {
            if let Some(x) = self.escritos.get_mut(self.nx) {
                *x = i;
            }
            self.nx += 1;
        }
    }
    /// Um passe só para um alvo que não é dos atuais.
    fn passe_so(&mut self, l: &Limpeza, areas: &[vk::Rect2D]) {
        self.espera_alvos(&[l.id]);
        let v = vk::ClearValue { depth_stencil: l.fundo };
        let quer = |c| areas.is_empty().then_some(c);
        let cor = [um_alvo(l.view, quer(vk::ClearValue { color: l.cor }))];
        let fundo = um_alvo(l.view, quer(v));
        let mut i = vk::RenderingInfo::default().render_area(l.tamanho.into()).layer_count(l.camadas);
        if l.partes.contains(P::COLOR) {
            i = i.color_attachments(&cor);
        }
        if l.partes.contains(P::DEPTH) {
            i = i.depth_attachment(&fundo);
        }
        if l.partes.contains(P::STENCIL) {
            i = i.stencil_attachment(&fundo);
        }
        // SAFETY: lista aberta, fora de um passe, e a view vive (`abre`).
        unsafe {
            self.b.dev.cmd_begin_rendering(self.c, &i);
            if !areas.is_empty() {
                self.limpa_areas(l, 0, areas);
            }
            self.b.dev.cmd_end_rendering(self.c);
        }
    }
    /// # Safety
    /// Há um passe aberto com o alvo.
    unsafe fn limpa_areas(&self, l: &Limpeza, qual: u32, areas: &[vk::Rect2D]) {
        let valor = if l.partes.contains(P::COLOR) { vk::ClearValue { color: l.cor } } else { vk::ClearValue { depth_stencil: l.fundo } };
        let a = [vk::ClearAttachment { aspect_mask: l.partes, color_attachment: qual, clear_value: valor }];
        for areas in areas.chunks(16) {
            let mut r = [vk::ClearRect { rect: vk::Rect2D::default(), base_array_layer: 0, layer_count: l.camadas }; 16];
            r.iter_mut().zip(areas).for_each(|(r, a)| r.rect = *a);
            // SAFETY: a de quem chama.
            unsafe { self.b.dev.cmd_clear_attachments(self.c, &a, &r[..areas.len()]) };
        }
    }

    fn abre_passe(&mut self) {
        if self.aberto && !self.pendente {
            return;
        }
        self.fim_do_passe();
        self.solta_obras();
        // A espera pelos alvos vai no mesmo comando das outras: parar uma vez, não duas.
        let ids = self.ids;
        if self.limpezas.is_empty() && self.ne < 8 && (self.ne != 0 || !self.imagens.is_empty()) && self.repete_alvo(&ids) {
            self.esperas[self.ne] = ((NOS_ALVOS, ACESSO_ALVOS & ESCRITAS), (NOS_ALVOS, ACESSO_ALVOS));
            self.ne += 1;
        }
        self.solta_esperas();
        self.pendente = false;
        let mut limpa = [None; 10];
        if !self.limpezas.is_empty() {
            let v = std::mem::take(&mut self.limpezas);
            for l in &v {
                let serve = l.tamanho == self.alvos.tamanho && l.camadas == self.camadas;
                match self.qual_alvo(l.view).filter(|_| serve) {
                    Some(8) => {
                        let c = vk::ClearValue { depth_stencil: l.fundo };
                        limpa[8] = l.partes.contains(P::DEPTH).then_some(c).or(limpa[8]);
                        limpa[9] = l.partes.contains(P::STENCIL).then_some(c).or(limpa[9]);
                    }
                    Some(i) => limpa[i] = Some(vk::ClearValue { color: l.cor }),
                    None => self.passe_so(l, &[]),
                }
            }
            self.limpezas = v;
            self.limpezas.clear();
        }
        self.espera_alvos(&ids);
        let a = &self.alvos;
        let cores: [_; 8] = std::array::from_fn(|i| um_alvo(a.cores[i], limpa[i]));
        let (fundo, est) = (um_alvo(a.fundo, limpa[8]), um_alvo(a.fundo, limpa[9]));
        let mut i = vk::RenderingInfo::default().render_area(a.tamanho.into()).layer_count(self.camadas).color_attachments(&cores[..a.quantos]);
        if a.fundo != vk::ImageView::null() {
            i = i.depth_attachment(&fundo);
            if a.estencil {
                i = i.stencil_attachment(&est);
            }
        }
        // SAFETY: lista aberta e views vivas (`abre`).
        unsafe { self.b.dev.cmd_begin_rendering(self.c, &i) };
        self.aberto = true;
    }
    fn fim_do_passe(&mut self) {
        if std::mem::take(&mut self.aberto) {
            // SAFETY: há um passe aberto.
            unsafe { self.b.dev.cmd_end_rendering(self.c) };
        }
    }
    /// Antes de qualquer comando que não desenha: o passe fecha, e as esperas e
    /// limpezas guardadas são gravadas.
    pub fn fecha_passe(&mut self) {
        self.conta.cortes += u32::from(self.aberto && !self.pendente);
        self.fim_do_passe();
        self.solta_obras();
        if self.pendente {
            self.solta_esperas();
            if !self.limpezas.is_empty() {
                let v = std::mem::take(&mut self.limpezas);
                v.iter().for_each(|l| self.passe_so(l, &[]));
                self.limpezas = v;
                self.limpezas.clear();
            }
            self.pendente = false;
        }
    }
    fn qual_alvo(&self, v: vk::ImageView) -> Option<usize> {
        if v == self.alvos.fundo { Some(8) } else { self.alvos.cores[..self.alvos.quantos].iter().position(|c| *c == v) }
    }

    fn manda(&mut self, i: usize) {
        if std::mem::take(&mut self.heaps_sujos) {
            use vk::BufferUsageFlags as U;
            let h = |i: usize, u| vk::DescriptorBufferBindingInfoEXT::default().address(self.heaps[i]).usage(u | U::SHADER_DEVICE_ADDRESS);
            // SAFETY: lista aberta; os heaps vivem (`abre`).
            unsafe { self.b.db.cmd_bind_descriptor_buffers(self.c, &[h(0, U::RESOURCE_DESCRIPTOR_BUFFER_EXT), h(1, U::SAMPLER_DESCRIPTOR_BUFFER_EXT)]) };
            self.lados.iter_mut().for_each(|l| l.tabelas = true);
        }
        let l = &mut self.lados[i];
        let (r, layout) = l.raiz.as_ref().expect("assinatura antes do desenho");
        let enviadas = r.enviadas();
        let (de, ate) = std::mem::replace(&mut l.sujas, (64, 0));
        // SAFETY: lista aberta; o layout é o do pipeline.
        unsafe {
            if std::mem::take(&mut l.tabelas) {
                self.b.db.cmd_set_descriptor_buffer_offsets(self.c, PONTO[i], *layout, 0, &[0, 1], &[0, 0]);
                if !r.fixos.is_empty() {
                    self.b.db.cmd_bind_descriptor_buffer_embedded_samplers(self.c, PONTO[i], *layout, 2);
                }
                l.blocos = ((1u64 << r.blocos) - 1) as u32;
            }
            let sujos = std::mem::take(&mut l.blocos);
            if let Some(e) = self.b.empurra.as_ref().filter(|_| sujos != 0) {
                let mut info = [const { MaybeUninit::<vk::DescriptorBufferInfo>::uninit() }; 32];
                let mut w = [const { MaybeUninit::<vk::WriteDescriptorSet>::uninit() }; 32];
                let (mut n, mut faltam, fim) = (0, sujos, enviadas as usize);
                let vez = crate::raiz::vez();
                while faltam != 0 {
                    let k = faltam.trailing_zeros() as usize;
                    faltam &= faltam - 1;
                    let o = fim + 2 * k;
                    // Um endereço nulo ou de ninguém lê zero.
                    let onde: *const _ = info[n].write(match self.vistos[k & 7].acha(u64::from(l.palavras[o]) | u64::from(l.palavras[o + 1]) << 32, vez, crate::raiz::acha_buffer) {
                        Some((b, em, resta)) => vk::DescriptorBufferInfo { buffer: b, offset: em, range: resta.min(1 << 16) },
                        None => vk::DescriptorBufferInfo::default().range(vk::WHOLE_SIZE),
                    });
                    w[n].write(vk::WriteDescriptorSet { dst_binding: k as u32, descriptor_type: vk::DescriptorType::UNIFORM_BUFFER, descriptor_count: 1, p_buffer_info: onde, ..Default::default() });
                    n += 1;
                }
                // As `n` primeiras foram escritas, e `info` vive até o fim da chamada.
                let w = std::slice::from_raw_parts(w.as_ptr().cast::<vk::WriteDescriptorSet>(), n);
                e.cmd_push_descriptor_set(self.c, PONTO[i], *layout, r.conjunto_dos_blocos(), w);
            }
            if de >= ate {
                return;
            }
            let w = &l.palavras[de as usize..ate as usize];
            self.b.dev.cmd_push_constants(self.c, *layout, vk::ShaderStageFlags::ALL, de * 4, std::slice::from_raw_parts(w.as_ptr().cast(), w.len() * 4));
        }
        // As push constants são uma só para os dois lados: o outro remanda as dele.
        let o = &mut self.lados[1 - i];
        if let Some((r, _)) = &o.raiz {
            // Com a mesma faixa, o que não foi escrito aqui continua valendo.
            let n = r.enviadas();
            o.sujas = if n == enviadas { (o.sujas.0.min(de), o.sujas.1.max(ate)) } else { (0, n) };
        }
    }
    fn antes_de_desenhar(&mut self) {
        self.conta.desenhos += 1;
        self.conta.passa(1);
        self.manda(G);
        if self.vistas_sujas {
            self.manda_vistas();
        }
        if !self.com_malha && self.topo_posta != Some(self.topo) {
            self.topo_posta = Some(self.topo);
            // SAFETY: lista aberta.
            unsafe {
                self.b.dev.cmd_set_primitive_topology(self.c, self.topo.0);
                self.b.dev.cmd_set_primitive_restart_enable(self.c, self.topo.1);
            }
        }
        self.abre_passe();
    }
    /// Ver `falha`.
    fn marco(&self, i: usize, que: impl FnOnce() -> String) {
        if self.b.diag.is_some() {
            let l = &self.lados[i];
            self.b.marca(self.c, l.pipeline, l.raiz.map(|r| r.0), &l.palavras, que);
        }
    }
    fn antes_de_computar(&mut self) {
        self.fecha_passe();
        self.manda(C);
        self.conta.calculos += 1;
        self.conta.passa(2);
    }

    /// # Safety
    /// Pipeline, assinatura, alvos e parâmetros estão postos.
    pub unsafe fn desenha(&mut self, vertices: u32, copias: u32, v0: u32, c0: u32) {
        self.antes_de_desenhar();
        self.marco(G, || format!("desenha {vertices}x{copias} de {v0},{c0}"));
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_draw(self.c, vertices, copias, v0, c0) };
    }
    /// # Safety
    /// Como `desenha`, com o buffer de índices posto.
    pub unsafe fn desenha_indices(&mut self, n: u32, copias: u32, i0: u32, v0: i32, c0: u32) {
        self.antes_de_desenhar();
        self.marco(G, || format!("desenha_indices {n}x{copias}"));
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_draw_indexed(self.c, n, copias, i0, v0, c0) };
    }
    /// # Safety
    /// Como `desenha`; os argumentos estão no buffer quando a lista roda.
    pub unsafe fn desenha_indireta(&mut self, indices: bool, a: (vk::Buffer, u64), n: Option<(vk::Buffer, u64)>, max: u32, passo: u32) {
        self.antes_de_desenhar();
        self.marco(G, || format!("desenha_indireta {max}"));
        let (d, c) = (&self.b.dev, self.c);
        // SAFETY: a de quem chama.
        unsafe {
            match (indices, n) {
                (false, None) => d.cmd_draw_indirect(c, a.0, a.1, max, passo),
                (false, Some(n)) => d.cmd_draw_indirect_count(c, a.0, a.1, n.0, n.1, max, passo),
                (true, None) => d.cmd_draw_indexed_indirect(c, a.0, a.1, max, passo),
                (true, Some(n)) => d.cmd_draw_indexed_indirect_count(c, a.0, a.1, n.0, n.1, max, passo),
            }
        }
    }
    /// # Safety
    /// O buffer vive até a lista rodar.
    pub unsafe fn indices(&self, b: vk::Buffer, em: u64, t: vk::IndexType) {
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_bind_index_buffer(self.c, b, em, t) };
    }
    /// Buffer, início, tamanho e passo de cada um, a partir de `de`.
    /// # Safety
    /// Os buffers vivem até a lista rodar.
    pub unsafe fn vertices(&self, de: u32, b: &[vk::Buffer], em: &[u64], tam: &[u64], passo: &[u64]) {
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_bind_vertex_buffers2(self.c, de, b, em, Some(tam), Some(passo)) };
    }
    /// # Safety
    /// Como `desenha`, com um pipeline de malha.
    pub unsafe fn malha(&mut self, x: u32, y: u32, z: u32) {
        self.antes_de_desenhar();
        self.marco(G, || format!("malha {x},{y},{z}"));
        // SAFETY: a de quem chama.
        unsafe {
            let q = crate::relogio::comeca(self.b, self.c);
            self.b.malha.cmd_draw_mesh_tasks(self.c, x, y, z);
            crate::relogio::acaba(self.b, self.c, q, self.lados[0].pipeline);
        }
    }
    /// # Safety
    /// Como `malha`; os argumentos estão no buffer quando a lista roda.
    pub unsafe fn malha_indireta(&mut self, a: (vk::Buffer, u64), n: Option<(vk::Buffer, u64)>, max: u32, passo: u32) {
        self.antes_de_desenhar();
        self.marco(G, || format!("malha_indireta {max}"));
        // SAFETY: a de quem chama.
        unsafe {
            let q = crate::relogio::comeca(self.b, self.c);
            match n {
                Some(n) => self.b.malha.cmd_draw_mesh_tasks_indirect_count(self.c, a.0, a.1, n.0, n.1, max, passo),
                None => self.b.malha.cmd_draw_mesh_tasks_indirect(self.c, a.0, a.1, max, passo),
            }
            crate::relogio::acaba(self.b, self.c, q, self.lados[0].pipeline);
        }
    }
    /// # Safety
    /// O pipeline de computação e os parâmetros estão postos.
    pub unsafe fn computa(&mut self, x: u32, y: u32, z: u32) {
        self.antes_de_computar();
        self.conta.grupos += u64::from(x) * u64::from(y) * u64::from(z);
        self.marco(C, || format!("computa {x},{y},{z}"));
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_dispatch(self.c, x, y, z) };
    }
    /// # Safety
    /// Como `computa`; os argumentos estão no buffer quando a lista roda.
    pub unsafe fn computa_indireto(&mut self, a: vk::Buffer, em: u64) {
        self.antes_de_computar();
        self.marco(C, || format!("computa_indireto {em:#x}"));
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_dispatch_indirect(self.c, a, em) };
    }
    /// Uma computação nossa no meio da lista do jogo: o que ele tinha posto
    /// desse lado volta sozinho antes do próximo comando dele.
    /// # Safety
    /// Como `computa`; `palavras` são todas as push constants da assinatura.
    pub unsafe fn computa_nossa(&mut self, p: vk::Pipeline, layout: vk::PipelineLayout, palavras: &[u32], grupos: u32) {
        self.fecha_passe();
        // SAFETY: a de quem chama.
        unsafe {
            let d = &self.b.dev;
            self.b.marca(self.c, p, None, &[0; 64], || format!("nossa {palavras:x?} x{grupos}"));
            d.cmd_bind_pipeline(self.c, PONTO[C], p);
            d.cmd_push_constants(self.c, layout, vk::ShaderStageFlags::ALL, 0, std::slice::from_raw_parts(palavras.as_ptr().cast(), palavras.len() * 4));
            d.cmd_dispatch(self.c, grupos, 1, 1);
            if self.lados[C].pipeline != vk::Pipeline::null() {
                d.cmd_bind_pipeline(self.c, PONTO[C], self.lados[C].pipeline);
            }
        }
        for l in &mut self.lados {
            l.tabelas = true;
            if let Some((r, _)) = &l.raiz {
                l.sujas = (0, r.enviadas());
            }
        }
    }

    /// Outra biblioteca gravou computação nesta lista, com pipeline, tabelas e
    /// parâmetros dela: os do jogo voltam antes do próximo comando dele.
    pub(crate) fn estrangeira(&mut self) {
        for (l, ponto) in self.lados.iter_mut().zip(PONTO) {
            if l.pipeline != vk::Pipeline::null() {
                // SAFETY: lista aberta, fora de um passe; o pipeline é o que já estava posto.
                unsafe { self.b.dev.cmd_bind_pipeline(self.c, ponto, l.pipeline) };
            }
            l.tabelas = true;
            if let Some((r, _)) = &l.raiz {
                l.sujas = (0, r.enviadas());
            }
        }
        self.heaps_sujos = true;
    }
    /// O que vem depois espera tudo o que veio antes.
    pub(crate) fn tudo_espera(&mut self) {
        self.barreira((S::ALL_COMMANDS, A::MEMORY_WRITE), (S::ALL_COMMANDS, A::MEMORY_READ | A::MEMORY_WRITE));
    }

    /// As imagens nunca mudam de disposição: toda barreira é só uma espera.
    /// Fica guardada até o próximo comando, junto das vizinhas; a que nada
    /// acrescenta às últimas é esquecida.
    pub fn barreira(&mut self, de: Ponta, para: Ponta) {
        // Só escritas precisam chegar à memória; ler depois de ler, no que já
        // se podia ler, não espera nada.
        let mut e = ((de.0, de.1 & ESCRITAS), para);
        if e.0.1.is_empty() && !para.1.intersects(ESCRITAS) && contem(de, para) {
            return;
        }
        let cobre = |f: &Espera| contem(f.0, e.0) && contem(f.1, e.1);
        if self.esperas[..self.ne].iter().any(cobre) {
            return;
        }
        if !self.limpezas.is_empty() && (de.0.contains(S::ALL_COMMANDS) || de.0.contains(S::ALL_GRAPHICS) || de.0.intersects(NOS_ALVOS)) {
            self.fecha_passe();
        }
        self.pendente = true;
        e.0 = self.encadeia(de, e.0);
        for f in &mut self.esperas[..self.ne] {
            if f.0 == e.0 {
                f.1 = (f.1.0 | para.0, f.1.1 | para.1);
                return;
            }
            if f.1 == e.1 {
                f.0 = (f.0.0 | e.0.0, f.0.1 | e.0.1);
                return;
            }
        }
        if self.ne == 8 {
            let f = &mut self.esperas[7];
            *f = ((f.0.0 | e.0.0, f.0.1 | e.0.1), (f.1.0 | para.0, f.1.1 | para.1));
        } else {
            self.esperas[self.ne] = e;
            self.ne += 1;
        }
    }
    /// Barreiras de um mesmo comando não esperam umas pelas outras: a que vem
    /// depois de `de` espera também o que as guardadas até ali esperavam.
    fn encadeia(&self, de: Ponta, mut soma: Ponta) -> Ponta {
        let toca = |s: S| s.contains(S::ALL_COMMANDS) || de.0.contains(S::ALL_COMMANDS) || s.intersects(de.0);
        for f in self.esperas[..self.ne].iter().filter(|f| toca(f.1.0)) {
            soma = (soma.0 | f.0.0, soma.1 | f.0.1);
        }
        for i in self.imagens.iter().filter(|i| toca(i.dst_stage_mask)) {
            soma = (soma.0 | i.src_stage_mask | i.dst_stage_mask, soma.1 | i.src_access_mask);
        }
        soma
    }
    /// O conteúdo da imagem não importa mais: outra usou a memória dela.
    pub fn descarta(&mut self, imagem: vk::Image, faixa: vk::ImageSubresourceRange, de: Ponta, para: Ponta) {
        if !self.limpezas.is_empty() {
            self.fecha_passe();
        }
        self.pendente = true;
        let de = self.encadeia(de, de);
        self.imagens.push(vk::ImageMemoryBarrier2::default().image(imagem).subresource_range(faixa).new_layout(vk::ImageLayout::GENERAL).src_stage_mask(de.0).src_access_mask(de.1 & ESCRITAS).dst_stage_mask(para.0).dst_access_mask(para.1));
    }

    /// Limpa uma parte dos alvos atuais, dentro do passe.
    /// # Safety
    /// Os alvos estão postos, e as áreas dentro deles.
    pub unsafe fn limpa(&mut self, o_que: P, alvo: u32, valor: vk::ClearValue, areas: &[vk::Rect2D]) {
        self.abre_passe();
        // SAFETY: a união tem bytes válidos nos dois lados.
        let (cor, fundo) = unsafe { (valor.color, valor.depth_stencil) };
        let l = Limpeza { view: vk::ImageView::null(), id: 0, partes: o_que, cor, fundo, tamanho: self.alvos.tamanho, camadas: self.camadas };
        let tudo = [self.alvos.tamanho.into()];
        // SAFETY: a de quem chama.
        unsafe { self.limpa_areas(&l, alvo, if areas.is_empty() { &tudo } else { areas }) };
    }
    /// Limpa um alvo qualquer. Inteiro, vira a abertura do próximo passe que o
    /// usa; se já está no passe aberto, é limpo ali mesmo.
    /// # Safety
    /// A view vive até a lista rodar.
    pub unsafe fn limpa_alvo(&mut self, a: Limpo, valor: vk::ClearValue, areas: Option<&[vk::Rect2D]>) {
        // SAFETY: a união tem bytes válidos nos dois lados.
        let (cor, fundo) = unsafe { (valor.color, valor.depth_stencil) };
        let mut l = Limpeza { view: a.view, id: a.id, partes: a.partes, cor, fundo, tamanho: a.tamanho, camadas: a.camadas };
        let qual = self.qual_alvo(a.view);
        let dentro = qual.filter(|_| a.tamanho == self.alvos.tamanho && a.camadas == self.camadas);
        match (dentro, areas) {
            (Some(i), Some(r)) => {
                self.abre_passe();
                // SAFETY: o passe está aberto com este alvo.
                unsafe { self.limpa_areas(&l, if i == 8 { 0 } else { i as u32 }, r) };
            }
            (None, Some(r)) => {
                self.fecha_passe();
                self.passe_so(&l, r);
            }
            (Some(i), None) if self.aberto && !self.pendente => {
                let r = [self.alvos.tamanho.into()];
                // SAFETY: o passe está aberto com este alvo.
                unsafe { self.limpa_areas(&l, if i == 8 { 0 } else { i as u32 }, &r) };
            }
            (_, None) => {
                self.pendente = true;
                if let Some(i) = self.limpezas.iter().position(|x| x.view == l.view) {
                    let x = self.limpezas.remove(i);
                    if !l.partes.contains(P::COLOR) {
                        if !l.partes.contains(P::DEPTH) {
                            l.fundo.depth = x.fundo.depth;
                        }
                        if !l.partes.contains(P::STENCIL) {
                            l.fundo.stencil = x.fundo.stencil;
                        }
                        l.partes |= x.partes;
                    }
                }
                self.limpezas.push(l);
            }
        }
    }
    /// Conta os pixels que passam entre `comeca_conta` e `termina_conta`. Fora
    /// de um passe, para a conta poder atravessar vários.
    /// # Safety
    /// A consulta foi zerada antes.
    pub unsafe fn comeca_conta(&mut self, q: vk::QueryPool, i: u32, exata: bool) {
        self.fecha_passe();
        let f = if exata { vk::QueryControlFlags::PRECISE } else { vk::QueryControlFlags::empty() };
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_begin_query(self.c, q, i, f) };
    }
    /// # Safety
    /// Como `comeca_conta`.
    pub unsafe fn termina_conta(&mut self, q: vk::QueryPool, i: u32) {
        self.fecha_passe();
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_end_query(self.c, q, i) };
    }
    /// # Safety
    /// A consulta de tempo foi zerada antes.
    pub unsafe fn hora(&mut self, q: vk::QueryPool, i: u32) {
        if self.pendente {
            self.fecha_passe();
        }
        // SAFETY: a de quem chama.
        unsafe { self.b.dev.cmd_write_timestamp2(self.c, S::ALL_COMMANDS, q, i) };
    }

    /// Para o que ainda não tem função própria: fecha o passe e dá a lista.
    pub fn crua(&mut self) -> (&'b ash::Device, vk::CommandBuffer) {
        self.fecha_passe();
        (&self.b.dev, self.c)
    }
    /// A lista sem mexer no passe, para estados soltos.
    pub fn solta(&self) -> (&'b ash::Device, vk::CommandBuffer) {
        (&self.b.dev, self.c)
    }
}
