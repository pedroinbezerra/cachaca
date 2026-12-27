//! Estruturas de ray tracing: construir, atualizar, compactar e copiar. Os
//! shaders do jogo só fazem consultas de raio, então não há pipelines próprios.
use crate::{Base, R, lista::Lista};
use ash::vk::{self, BuildAccelerationStructureFlagsKHR as F};

#[derive(Clone, Copy, Debug)]
pub enum Geometria {
    Triangulos { vertices: u64, passo: u64, formato: vk::Format, n: u32, indices: u64, tipo: vk::IndexType, ni: u32, matriz: u64, opaca: bool, uma_vez: bool },
    Caixas { em: u64, passo: u64, n: u32, opaca: bool, uma_vez: bool },
    /// Os descritores de instância têm os mesmos 64 bytes nas duas APIs.
    Instancias { em: u64, n: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tamanhos {
    pub estrutura: u64,
    pub rascunho: u64,
    pub rascunho_atualizar: u64,
}

/// Os números das opções são os mesmos, menos o de atualizar, que é um modo.
fn opcoes(d3d: u32) -> F {
    [(1, F::ALLOW_UPDATE), (2, F::ALLOW_COMPACTION), (4, F::PREFER_FAST_TRACE), (8, F::PREFER_FAST_BUILD), (16, F::LOW_MEMORY)].into_iter().filter(|o| d3d & o.0 != 0).fold(F::empty(), |a, o| a | o.1)
}

fn traduz(g: &Geometria) -> (vk::AccelerationStructureGeometryKHR<'static>, vk::AccelerationStructureBuildRangeInfoKHR) {
    let end = |device_address| vk::DeviceOrHostAddressConstKHR { device_address };
    let (data, tipo, opaca, uma, prims) = match *g {
        Geometria::Triangulos { vertices, passo, formato, n, indices, tipo, ni, matriz, opaca, uma_vez } => {
            let com = tipo != vk::IndexType::NONE_KHR;
            let t = vk::AccelerationStructureGeometryTrianglesDataKHR::default().vertex_format(formato).vertex_data(end(vertices)).vertex_stride(passo).max_vertex(n.saturating_sub(1)).index_type(tipo).index_data(end(indices)).transform_data(end(matriz));
            (vk::AccelerationStructureGeometryDataKHR { triangles: t }, vk::GeometryTypeKHR::TRIANGLES, opaca, uma_vez, if com { ni / 3 } else { n / 3 })
        }
        Geometria::Caixas { em, passo, n, opaca, uma_vez } => (vk::AccelerationStructureGeometryDataKHR { aabbs: vk::AccelerationStructureGeometryAabbsDataKHR::default().data(end(em)).stride(passo) }, vk::GeometryTypeKHR::AABBS, opaca, uma_vez, n),
        Geometria::Instancias { em, n } => (vk::AccelerationStructureGeometryDataKHR { instances: vk::AccelerationStructureGeometryInstancesDataKHR::default().data(end(em)) }, vk::GeometryTypeKHR::INSTANCES, false, false, n),
    };
    let mut f = vk::GeometryFlagsKHR::empty();
    f |= if opaca { vk::GeometryFlagsKHR::OPAQUE } else { f };
    f |= if uma { vk::GeometryFlagsKHR::NO_DUPLICATE_ANY_HIT_INVOCATION } else { f };
    (vk::AccelerationStructureGeometryKHR::default().geometry_type(tipo).geometry(data).flags(f), vk::AccelerationStructureBuildRangeInfoKHR { primitive_count: prims, ..Default::default() })
}
fn tipo(g: &[Geometria]) -> vk::AccelerationStructureTypeKHR {
    if matches!(g, [Geometria::Instancias { .. }]) { vk::AccelerationStructureTypeKHR::TOP_LEVEL } else { vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL }
}

impl Base {
    pub fn tamanhos(&self, g: &[Geometria], op: u32) -> Tamanhos {
        let (gs, faixas): (Vec<_>, Vec<_>) = g.iter().map(traduz).unzip();
        let n: Vec<_> = faixas.iter().map(|f| f.primitive_count).collect();
        let i = vk::AccelerationStructureBuildGeometryInfoKHR::default().ty(tipo(g)).flags(opcoes(op)).geometries(&gs);
        let mut s = vk::AccelerationStructureBuildSizesInfoKHR::default();
        // SAFETY: só pergunta: nenhum endereço é lido.
        unsafe { self.raios.get_acceleration_structure_build_sizes(vk::AccelerationStructureBuildTypeKHR::DEVICE, &i, &n, &mut s) };
        Tamanhos { estrutura: s.acceleration_structure_size, rascunho: s.build_scratch_size, rascunho_atualizar: s.update_scratch_size }
    }
    /// Uma estrutura que serve de topo ou de base: para quem só tem o endereço.
    /// # Safety
    /// Como `estrutura`.
    pub unsafe fn estrutura_geral(&self, b: vk::Buffer, em: u64, n: u64) -> R<vk::AccelerationStructureKHR> {
        // SAFETY: a de quem chama.
        Ok(unsafe { self.raios.create_acceleration_structure(&vk::AccelerationStructureCreateInfoKHR::default().buffer(b).offset(em).size(n).ty(vk::AccelerationStructureTypeKHR::GENERIC), None)? })
    }
    /// Uma estrutura no buffer, com início em múltiplo de 256.
    /// # Safety
    /// O buffer cobre a faixa e vive mais que a estrutura.
    pub unsafe fn estrutura(&self, b: vk::Buffer, em: u64, n: u64, topo: bool) -> R<(vk::AccelerationStructureKHR, u64)> {
        use vk::AccelerationStructureTypeKHR as T;
        // SAFETY: a de quem chama.
        unsafe {
            let a = self.raios.create_acceleration_structure(&vk::AccelerationStructureCreateInfoKHR::default().buffer(b).offset(em).size(n).ty(if topo { T::TOP_LEVEL } else { T::BOTTOM_LEVEL }), None)?;
            Ok((a, self.raios.get_acceleration_structure_device_address(&vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(a))))
        }
    }
}

/// Onde vai o tamanho compactado de uma estrutura: a consulta e o destino.
#[derive(Clone, Copy, Debug)]
pub struct Medida {
    pub consultas: vk::QueryPool,
    pub i: u32,
    pub para: vk::Buffer,
    pub em: u64,
}
/// Uma construção guardada. `i` fica sem as geometrias até a hora de gravar.
/// As construções guardadas; os vetores ficam de um comando para o outro.
#[derive(Default)]
pub(crate) struct Obras {
    pub(crate) fila: Vec<Obra>,
    gs: Vec<vk::AccelerationStructureGeometryKHR<'static>>,
    faixas: Vec<vk::AccelerationStructureBuildRangeInfoKHR>,
}
impl Obras {
    pub(crate) fn is_empty(&self) -> bool {
        self.fila.is_empty()
    }
    pub(crate) fn clear(&mut self) {
        self.fila.clear();
        self.gs.clear();
        self.faixas.clear();
    }
}

pub(crate) struct Obra {
    /// O trecho dela em `Obras::gs` e `Obras::faixas`.
    de: std::ops::Range<usize>,
    i: vk::AccelerationStructureBuildGeometryInfoKHR<'static>,
    medida: Option<Medida>,
}

impl Lista<'_> {
    /// Constrói em `para`; com `de`, atualiza a partir dela. Construções seguidas,
    /// sem espera entre elas, vão num comando só. `medida`: onde escrever o
    /// tamanho compactado.
    /// # Safety
    /// Endereços vivos até a lista rodar; o rascunho tem o tamanho de `tamanhos`;
    /// a consulta de `medida` é só desta lista.
    pub unsafe fn constroi(&mut self, g: &[Geometria], op: u32, para: vk::AccelerationStructureKHR, de: Option<vk::AccelerationStructureKHR>, rascunho: u64, medida: Option<Medida>) {
        use vk::BuildAccelerationStructureModeKHR as M;
        if self.obras.is_empty() || self.tem_esperas() {
            self.fecha_passe();
        }
        let i = vk::AccelerationStructureBuildGeometryInfoKHR::default().ty(tipo(g)).flags(opcoes(op)).mode(if de.is_some() { M::UPDATE } else { M::BUILD }).src_acceleration_structure(de.unwrap_or_default()).dst_acceleration_structure(para).scratch_data(vk::DeviceOrHostAddressKHR { device_address: rascunho });
        let de = self.obras.gs.len();
        for (g, faixa) in g.iter().map(traduz) {
            self.obras.gs.push(g);
            self.obras.faixas.push(faixa);
        }
        self.guarda_obra(Obra { de: de..self.obras.gs.len(), i, medida });
    }
    /// Grava as construções guardadas e, depois delas, os tamanhos pedidos.
    pub(crate) fn solta_obras(&mut self) {
        if self.obras.is_empty() {
            return;
        }
        let mut guardadas = std::mem::take(&mut self.obras);
        let obras = &guardadas.fila;
        // Os ponteiros só agora, depois do último crescimento dos vetores.
        let infos: Vec<_> = obras.iter().map(|o| o.i.geometries(&guardadas.gs[o.de.clone()])).collect();
        let faixas: Vec<&[_]> = obras.iter().map(|o| &guardadas.faixas[o.de.clone()]).collect();
        let (d, c) = (&self.b.dev, self.c);
        // SAFETY: a de `constroi`, fora de um passe.
        unsafe { self.b.raios.cmd_build_acceleration_structures(c, &infos, &faixas) };
        let medidas: Vec<_> = obras.iter().filter_map(|o| o.medida.map(|m| (m, o.i.dst_acceleration_structure))).collect();
        if !medidas.is_empty() {
            use vk::{AccessFlags2 as A, PipelineStageFlags2 as S};
            let espera = |de: (S, A), para: (S, A)| vk::MemoryBarrier2::default().src_stage_mask(de.0).src_access_mask(de.1).dst_stage_mask(para.0).dst_access_mask(para.1);
            let raios = S::ACCELERATION_STRUCTURE_BUILD_KHR;
            let copia = (S::ALL_TRANSFER, A::TRANSFER_WRITE);
            let antes = [espera((raios, A::ACCELERATION_STRUCTURE_WRITE_KHR), (raios, A::ACCELERATION_STRUCTURE_READ_KHR)), espera((S::COMPUTE_SHADER, A::SHADER_WRITE), copia)];
            let depois = [espera(copia, (S::ALL_COMMANDS, A::MEMORY_READ | A::MEMORY_WRITE))];
            let tipo = vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR;
            // SAFETY: consultas só desta lista, e destinos vivos do jogo.
            unsafe {
                d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&antes));
                // Consultas seguidas vão num comando só.
                let juntas = || medidas.chunk_by(|(a, _), (b, _)| a.consultas == b.consultas && a.i + 1 == b.i);
                juntas().for_each(|t| d.cmd_reset_query_pool(c, t[0].0.consultas, t[0].0.i, t.len() as u32));
                for t in juntas() {
                    let quais: Vec<_> = t.iter().map(|x| x.1).collect();
                    self.b.raios.cmd_write_acceleration_structures_properties(c, &quais, tipo, t[0].0.consultas, t[0].0.i);
                }
                for t in medidas.chunk_by(|(a, _), (b, _)| a.consultas == b.consultas && a.i + 1 == b.i && a.para == b.para && a.em + 8 == b.em) {
                    let m = &t[0].0;
                    d.cmd_copy_query_pool_results(c, m.consultas, m.i, t.len() as u32, m.para, m.em, 8, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT);
                }
                d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&depois));
            }
        }
        drop(infos);
        drop(faixas);
        guardadas.clear();
        self.obras = guardadas;
    }
    /// # Safety
    /// `para` tem ao menos o tamanho de `de`, ou o compactado dela.
    pub unsafe fn copia_estrutura(&mut self, de: vk::AccelerationStructureKHR, para: vk::AccelerationStructureKHR, compacta: bool) {
        use vk::CopyAccelerationStructureModeKHR as M;
        self.fecha_passe();
        // SAFETY: a de quem chama.
        unsafe { self.b.raios.cmd_copy_acceleration_structure(self.c, &vk::CopyAccelerationStructureInfoKHR::default().src(de).dst(para).mode(if compacta { M::COMPACT } else { M::CLONE })) };
    }
    /// Escreve o tamanho compactado na consulta `i`, já zerada.
    /// # Safety
    /// A estrutura foi construída com a opção de compactar.
    pub unsafe fn tamanho_compacto(&mut self, a: vk::AccelerationStructureKHR, q: vk::QueryPool, i: u32) {
        self.fecha_passe();
        // SAFETY: a de quem chama.
        unsafe { self.b.raios.cmd_write_acceleration_structures_properties(self.c, &[a], vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR, q, i) };
    }
}
