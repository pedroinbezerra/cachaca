//! Tira do shader de malha as saídas que o de pixels não lê. O driver da NVIDIA
//! não faz isso com malhas: calcula e guarda cada uma, mesmo numa sombra, que
//! não tem pixels. Sem a escrita, a conta que a fazia fica sem uso, e ele a corta.
//! No que não se reconhece, a saída fica.
use std::collections::{HashMap, HashSet};

const NOME: u32 = 5;
const ENTRADA: u32 = 15;
const VETOR: u32 = 23;
const ARRANJO: u32 = 28;
const PONTEIRO: u32 = 32;
const CONSTANTE: u32 = 43;
const FUNCAO: u32 = 54;
const VARIAVEL: u32 = 59;
const GRAVA: u32 = 62;
const CAMINHO: [u32; 2] = [65, 66];
const DECORA: [u32; 2] = [71, 332];
const LOCATION: u32 = 30;
const COMPONENT: u32 = 31;
/// Lida por vértice do triângulo: a primeira dimensão não é uma posição.
const POR_VERTICE: u32 = 5285;

/// Uma instrução: onde começa, e as palavras.
fn instrucoes(s: &[u32]) -> Option<Vec<&[u32]>> {
    if s.first() != Some(&0x0723_0203) {
        return None;
    }
    let (mut v, mut em) = (Vec::new(), 5);
    while em < s.len() {
        let n = (s[em] >> 16) as usize;
        v.push(s.get(em..em + n).filter(|i| !i.is_empty())?);
        em += n;
    }
    Some(v)
}
fn op(i: &[u32]) -> u32 {
    i[0] & 0xffff
}

#[derive(Clone, Copy)]
struct Var {
    local: u32,
    comp: u32,
    tipo: u32,
    por_vertice: bool,
}
struct Modulo<'a> {
    ins: Vec<&'a [u32]>,
    /// Onde começam as funções.
    corpo: usize,
    tipos: HashMap<u32, &'a [u32]>,
    ks: HashMap<u32, u32>,
    vars: HashMap<u32, Var>,
}
impl<'a> Modulo<'a> {
    /// As variáveis com posição, desta classe (1 entrada, 3 saída).
    fn novo(s: &'a [u32], classe: u32) -> Option<Self> {
        let ins = instrucoes(s)?;
        let corpo = ins.iter().position(|i| op(i) == FUNCAO)?;
        let (mut tipos, mut ks, mut locais, mut comps, mut vars) = (HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new());
        let mut por_vertice = HashSet::new();
        for i in &ins[..corpo] {
            match (op(i), i.len()) {
                (VETOR | ARRANJO | PONTEIRO, 4) => _ = tipos.insert(i[1], *i),
                (CONSTANTE, 4) => _ = ks.insert(i[2], i[3]),
                (71, 4) if i[2] == LOCATION => _ = locais.insert(i[1], i[3]),
                (71, 4) if i[2] == COMPONENT => _ = comps.insert(i[1], i[3]),
                (71, _) if i[2] == POR_VERTICE => _ = por_vertice.insert(i[1]),
                (VARIAVEL, _) if i[3] == classe => {
                    if let Some(&local) = locais.get(&i[2]) {
                        let tipo = tipos.get(&i[1])?[3];
                        vars.insert(i[2], Var { local, comp: comps.get(&i[2]).copied().unwrap_or(0), tipo, por_vertice: por_vertice.contains(&i[2]) });
                    }
                }
                _ => {}
            }
        }
        Some(Modulo { ins, corpo, tipos, ks, vars })
    }
    /// Quantas posições o tipo ocupa, e o tipo de cada uma.
    fn posicoes(&self, tipo: u32) -> Option<(u32, u32)> {
        match self.tipos.get(&tipo) {
            Some(t) if op(t) == ARRANJO => {
                let (n, dentro) = self.posicoes(t[2])?;
                Some((n * self.ks.get(&t[3])?, dentro))
            }
            _ => Some((1, tipo)),
        }
    }
    /// O que `indices` alcança numa variável deste tipo.
    fn alcanca(&self, v: Var, mut tipo: u32, mut indices: &[u32]) -> Option<Vec<(u32, u32)>> {
        let mut local = v.local;
        while let (Some(t), Some((i, resto))) = (self.tipos.get(&tipo).filter(|t| op(t) == ARRANJO), indices.split_first()) {
            let Some(k) = self.ks.get(i) else { break };
            local += k * self.posicoes(t[2])?.0;
            (tipo, indices) = (t[2], resto);
        }
        let (n, dentro) = self.posicoes(tipo)?;
        let comps = match (self.tipos.get(&dentro), indices) {
            (Some(t), [i]) if op(t) == VETOR && n == 1 && self.ks.contains_key(i) => self.ks[i]..self.ks[i] + 1,
            (Some(t), _) if op(t) == VETOR => 0..t[3],
            _ => 0..1,
        };
        Some((local..local + n).flat_map(|l| comps.clone().map(move |c| (l, v.comp + c))).collect())
    }
}

/// O que o shader de pixels lê, em posição e componente.
fn lidas(fs: &[u32]) -> Option<HashSet<(u32, u32)>> {
    let m = Modulo::novo(fs, 1)?;
    let mut r = HashSet::new();
    for i in &m.ins[m.corpo..] {
        let base = CAMINHO.contains(&op(i)).then(|| i[3]);
        for (k, p) in i.iter().enumerate().skip(1) {
            if let Some(&v) = m.vars.get(p) {
                r.extend(m.alcanca(v, v.tipo, if k == 3 && base == Some(*p) && !v.por_vertice { &i[4..] } else { &[] })?);
            }
        }
    }
    Some(r)
}

/// O shader de malha sem as saídas que `fs` não lê (sem `fs`, todas as que têm
/// posição); nada, se não há o que tirar.
pub fn enxuga(ms: &[u32], fs: Option<&[u32]>) -> Option<Vec<u32>> {
    let lidas = fs.map_or_else(|| Some(HashSet::new()), lidas)?;
    let m = Modulo::novo(ms, 3)?;
    // Os caminhos até algo que ninguém lê.
    let mut mortos = HashMap::new();
    let mut presas = HashSet::new();
    // Os ids são densos: a maioria das palavras sai daqui sem consultar a tabela.
    let mut e_var = vec![false; ms[3] as usize];
    for &v in m.vars.keys() {
        if let Some(x) = e_var.get_mut(v as usize) {
            *x = true;
        }
    }
    for i in &m.ins[m.corpo..] {
        let base = CAMINHO.contains(&op(i)).then(|| i[3]);
        for (k, p) in i.iter().enumerate().skip(1) {
            if !e_var.get(*p as usize).copied().unwrap_or(false) { continue }
            let Some(&v) = m.vars.get(p) else { continue };
            let morto = k == 3 && base == Some(*p) && i.len() > 4 && {
                // A primeira dimensão é o vértice, ou a primitiva.
                let t = m.tipos.get(&v.tipo).filter(|t| op(t) == ARRANJO)?;
                m.alcanca(v, t[2], &i[5..])?.iter().all(|a| !lidas.contains(a))
            };
            if morto {
                mortos.insert(i[2], *p);
            } else {
                presas.insert(*p);
            }
        }
    }
    // Um caminho usado de outro jeito que não para gravar fica.
    for i in &m.ins[m.corpo..] {
        for (k, p) in i.iter().enumerate().skip(1) {
            let define = CAMINHO.contains(&op(i)) && k == 2;
            if !(define || op(i) == GRAVA && k == 1) && let Some(v) = mortos.remove(p) {
                presas.insert(v);
            }
        }
    }
    let some: HashSet<u32> = m.vars.keys().copied().filter(|v| !presas.contains(v)).collect();
    if mortos.is_empty() && some.is_empty() {
        return None;
    }
    let mut r = ms[..5].to_vec();
    for (n, i) in m.ins.iter().enumerate() {
        let tira = match op(i) {
            GRAVA => mortos.contains_key(&i[1]),
            o if n >= m.corpo => CAMINHO.contains(&o) && mortos.contains_key(&i[2]),
            VARIAVEL => some.contains(&i[2]),
            o => (o == NOME || DECORA.contains(&o)) && (some.contains(&i[1]) || mortos.contains_key(&i[1])),
        };
        if tira {
            continue;
        }
        if op(i) == ENTRADA {
            // Depois do nome, que acaba na palavra com um byte zero.
            let nome = 4 + i[3..].iter().position(|p| p.to_le_bytes().contains(&0))?;
            let em = r.len();
            r.extend_from_slice(&i[..nome]);
            r.extend(i[nome..].iter().filter(|p| !some.contains(p)));
            r[em] = ENTRADA | ((r.len() - em) as u32) << 16;
        } else {
            r.extend_from_slice(i);
        }
    }
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn i(op: u32, p: &[u32]) -> Vec<u32> {
        [&[op | (p.len() as u32 + 1) << 16], p].concat()
    }
    fn modulo(partes: &[Vec<u32>]) -> Vec<u32> {
        [&[0x0723_0203, 0x10600, 0, 100, 0][..], &partes.concat()].concat()
    }
    /// Duas saídas float4 nas posições 1 e 2, gravadas nos componentes 0 e 1.
    fn malha() -> Vec<u32> {
        let nome = u32::from_le_bytes(*b"m\0\0\0");
        let mut v = vec![i(ENTRADA, &[5364, 1, nome, 20, 21]), i(71, &[20, LOCATION, 1]), i(71, &[21, LOCATION, 2]),
            i(22, &[2, 32]), i(VETOR, &[3, 2, 4]), i(21, &[4, 32, 0]), i(CONSTANTE, &[4, 5, 3]), i(CONSTANTE, &[4, 6, 0]), i(CONSTANTE, &[4, 7, 1]),
            i(ARRANJO, &[8, 3, 5]), i(PONTEIRO, &[9, 3, 8]), i(PONTEIRO, &[10, 3, 2]), i(VARIAVEL, &[9, 20, 3]), i(VARIAVEL, &[9, 21, 3]),
            i(FUNCAO, &[11, 1, 0, 12])];
        for (n, (var, c)) in [(20, 6), (20, 7), (21, 6), (21, 7)].into_iter().enumerate() {
            let p = 30 + n as u32;
            v.push(i(65, &[10, p, var, 40, c]));
            v.push(i(GRAVA, &[p, 41]));
        }
        modulo(&v)
    }
    /// Lê só o componente 1 da posição 2.
    fn pixels() -> Vec<u32> {
        modulo(&[i(71, &[50, LOCATION, 2]), i(VETOR, &[3, 2, 4]), i(CONSTANTE, &[4, 7, 1]), i(PONTEIRO, &[9, 1, 3]), i(PONTEIRO, &[10, 1, 2]),
            i(VARIAVEL, &[9, 50, 1]), i(FUNCAO, &[11, 1, 0, 12]), i(65, &[10, 60, 50, 7]), i(61, &[2, 61, 60])])
    }
    fn conta(s: &[u32], o: u32) -> usize {
        instrucoes(s).unwrap().iter().filter(|i| op(i) == o).count()
    }
    #[test]
    fn sem_pixels_nenhuma_saida_fica() {
        let r = enxuga(&malha(), None).unwrap();
        assert_eq!((conta(&r, GRAVA), conta(&r, 65), conta(&r, VARIAVEL), conta(&r, 71)), (0, 0, 0, 0));
        assert_eq!(instrucoes(&r).unwrap()[0].len(), 4);
    }
    #[test]
    fn fica_so_o_componente_lido() {
        let r = enxuga(&malha(), Some(&pixels())).unwrap();
        assert_eq!((conta(&r, GRAVA), conta(&r, 65), conta(&r, VARIAVEL)), (1, 1, 1));
        assert!(instrucoes(&r).unwrap().iter().any(|i| op(i) == GRAVA && i[1] == 33));
        assert!(enxuga(&r, Some(&pixels())).is_none(), "a segunda vez não acha nada");
    }
    #[test]
    fn uma_leitura_inteira_segura_tudo_da_posicao() {
        let mut p = pixels();
        p.extend(i(61, &[3, 62, 50]));
        assert_eq!(conta(&enxuga(&malha(), Some(&p)).unwrap(), GRAVA), 2);
    }
}
