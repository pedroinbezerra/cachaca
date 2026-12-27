//! Só o que os binários da NVIDIA pedem do zstd (RFC 8878): abrir um quadro
//! comprimido com dicionário e embalar bytes num quadro sem compressão.

pub const DICIONARIO: [u8; 4] = [0x37, 0xa4, 0x30, 0xec];
const QUADRO: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];
const BLOCO: usize = 128 << 10;
use std::{borrow::Cow, sync::{Arc, LazyLock}};

/// Um quadro válido com os bytes como estão.
pub fn embala(b: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(b.len() + 16 + b.len() / BLOCO * 3);
    v.extend(QUADRO);
    v.push(0xa0);
    v.extend((b.len() as u32).to_le_bytes());
    let n = b.len().div_ceil(BLOCO).max(1);
    for i in 0..n {
        let c = &b[i * BLOCO..b.len().min((i + 1) * BLOCO)];
        v.extend(&((c.len() as u32) << 3 | u32::from(i + 1 == n)).to_le_bytes()[..3]);
        v.extend(c);
    }
    v
}

/// Lê do começo para o fim.
struct Frente<'a>(&'a [u8]);
impl<'a> Frente<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn num(&mut self, n: usize) -> Option<usize> {
        Some(self.bytes(n)?.iter().rev().fold(0, |a, &b| a << 8 | usize::from(b)))
    }
}

/// Os 8 bytes a partir de `byte`; fora de `b`, zeros.
fn pontas(b: &[u8], byte: isize) -> u64 {
    let mut v = 0u64;
    for i in 0..8 {
        let k = byte + i;
        if k >= 0 && (k as usize) < b.len() {
            v |= u64::from(b[k as usize]) << (8 * i);
        }
    }
    v
}

/// Lê bits do fim para o começo; passar do começo dá zeros e `resta` negativo.
struct Tras<'a> {
    b: &'a [u8],
    resta: isize,
}
impl<'a> Tras<'a> {
    fn novo(b: &'a [u8]) -> Option<Self> {
        let u = *b.last()?;
        (u != 0).then(|| Tras { b, resta: b.len() as isize * 8 - 1 - u.leading_zeros() as isize })
    }
    fn espia(&self, n: u32) -> usize {
        // Os `n` bits que terminam em `resta`.
        let de = self.resta - n as isize;
        let byte = de.div_euclid(8);
        // Longe das pontas, os 8 bytes de uma vez.
        let v = match usize::try_from(byte).ok().and_then(|k| self.b.get(k..)?.first_chunk::<8>()) {
            Some(q) => u64::from_le_bytes(*q),
            None => pontas(self.b, byte),
        };
        (v >> de.rem_euclid(8)) as usize & ((1usize << n) - 1)
    }
    fn le(&mut self, n: u32) -> usize {
        let v = self.espia(n);
        self.resta -= n as isize;
        v
    }
}

#[derive(Clone, Copy, Default)]
struct Passo {
    simbolo: u8,
    bits: u8,
    base: u16,
}
#[derive(Clone)]
struct Fse {
    log: u32,
    t: Vec<Passo>,
}
impl Fse {
    fn um(simbolo: u8) -> Self {
        Fse { log: 0, t: vec![Passo { simbolo, bits: 0, base: 0 }] }
    }
    fn monta(p: &[i16], log: u32) -> Option<Self> {
        let n = 1usize << log;
        let mut t = vec![Passo::default(); n];
        let mut alto = n;
        let mut prox: Vec<u32> = p.iter().map(|&x| if x < 0 { 1 } else { x as u32 }).collect();
        for (s, _) in p.iter().enumerate().filter(|x| *x.1 < 0) {
            alto = alto.checked_sub(1)?;
            t[alto].simbolo = s as u8;
        }
        let (passo, mut em) = ((n >> 1) + (n >> 3) + 3, 0);
        for (s, &q) in p.iter().enumerate() {
            for _ in 0..q.max(0) {
                t[em].simbolo = s as u8;
                loop {
                    em = (em + passo) & (n - 1);
                    if em < alto || alto == 0 { break; }
                }
            }
        }
        if em != 0 {
            return None;
        }
        for x in &mut t {
            let e = &mut prox[usize::from(x.simbolo)];
            let bits = log - e.ilog2();
            x.bits = bits as u8;
            x.base = ((*e << bits) - n as u32) as u16;
            *e += 1;
        }
        Some(Fse { log, t })
    }
    fn le(f: &mut Frente, max_log: u32, max_simbolo: usize) -> Option<Self> {
        let b = f.0;
        let mut em = 0usize;
        let mut espia = |n: usize, anda: usize| {
            let v = (0..4).map(|i| u64::from(b.get(em / 8 + i).copied().unwrap_or(0)) << (8 * i)).sum::<u64>() >> (em % 8);
            em += anda;
            (v & ((1 << n) - 1)) as i32
        };
        let log = espia(4, 4) as u32 + 5;
        if log > max_log {
            return None;
        }
        let mut resta = (1i32 << log) + 1;
        let mut p = Vec::new();
        while resta > 1 && p.len() <= max_simbolo {
            let bits = resta.ilog2() + 1;
            let corte = (1i32 << bits) - 1 - resta;
            let v = espia(bits as usize, 0);
            let baixo = v & ((1 << (bits - 1)) - 1);
            let v = if baixo < corte {
                espia(0, bits as usize - 1);
                baixo
            } else {
                espia(0, bits as usize);
                if v >= 1 << (bits - 1) { v - corte } else { v }
            };
            let q = v - 1;
            resta -= q.abs();
            p.push(q as i16);
            if q == 0 {
                loop {
                    let z = espia(2, 2);
                    p.extend(std::iter::repeat_n(0, z as usize));
                    if z != 3 { break; }
                }
            }
        }
        if resta != 1 || p.len() > max_simbolo + 1 {
            return None;
        }
        f.bytes(em.div_ceil(8))?;
        Self::monta(&p, log)
    }
}

#[derive(Clone)]
struct Huffman {
    log: u32,
    t: Vec<(u8, u8)>,
}
impl Huffman {
    fn le(f: &mut Frente) -> Option<Self> {
        let h = f.num(1)?;
        let mut p: Vec<u8> = Vec::new();
        if h >= 128 {
            let n = h - 127;
            for b in f.bytes(n.div_ceil(2))? {
                p.extend([b >> 4, b & 15]);
            }
            p.truncate(n);
        } else {
            let mut c = Frente(f.bytes(h)?);
            let t = Fse::le(&mut c, 6, 255)?;
            let mut r = Tras::novo(c.0)?;
            let mut e = [r.le(t.log), r.le(t.log)];
            if r.resta < 0 {
                return None;
            }
            for k in (0..2).cycle() {
                let x = t.t[e[k]];
                p.push(x.simbolo);
                e[k] = usize::from(x.base) + r.le(x.bits.into());
                if r.resta < 0 {
                    p.push(t.t[e[1 - k]].simbolo);
                    break;
                }
                if p.len() > 255 {
                    return None;
                }
            }
        }
        let peso = |w: u8| if w == 0 { 0 } else { 1u32 << (w - 1) };
        if p.iter().any(|&w| w > 11) {
            return None;
        }
        let soma: u32 = p.iter().map(|&w| peso(w)).sum();
        if soma == 0 {
            return None;
        }
        let log = soma.ilog2() + 1;
        let falta = (1 << log) - soma;
        if log > 11 || !falta.is_power_of_two() || p.len() > 255 {
            return None;
        }
        p.push(falta.ilog2() as u8 + 1);
        let mut t = Vec::with_capacity(1 << log);
        for w in 1..=log as u8 {
            for (s, _) in p.iter().enumerate().filter(|x| *x.1 == w) {
                t.extend(std::iter::repeat_n((s as u8, log as u8 + 1 - w), 1 << (w - 1)));
            }
        }
        (t.len() == 1 << log).then_some(Huffman { log, t })
    }
    fn abre(&self, b: &[u8], n: usize, v: &mut Vec<u8>) -> Option<()> {
        let mut r = Tras::novo(b)?;
        for _ in 0..n {
            let (s, bits) = self.t[r.espia(self.log)];
            r.resta -= isize::from(bits);
            v.push(s);
        }
        (r.resta == 0).then_some(())
    }
}

/// O que um bloco herda do anterior ou do dicionário.
#[derive(Clone)]
struct Estado {
    huffman: Option<Arc<Huffman>>,
    /// Literais, distâncias e cópias. Um bloco troca a tabela, nunca a altera.
    fse: [Option<Arc<Fse>>; 3],
    volta: [usize; 3],
}

const LL: [(u32, u32); 20] = [(16, 1), (18, 1), (20, 1), (22, 1), (24, 2), (28, 2), (32, 3), (40, 3), (48, 4), (64, 6), (128, 7), (256, 8), (512, 9), (1024, 10), (2048, 11), (4096, 12), (8192, 13), (16384, 14), (32768, 15), (65536, 16)];
const ML: [(u32, u32); 21] = [(35, 1), (37, 1), (39, 1), (41, 1), (43, 2), (47, 2), (51, 3), (59, 3), (67, 4), (83, 4), (99, 5), (131, 7), (259, 8), (515, 9), (1027, 10), (2051, 11), (4099, 12), (8195, 13), (16387, 14), (32771, 15), (65539, 16)];
const PADRAO: [(&[i16], u32); 3] = [
    (&[4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1, -1, -1, -1, -1], 6),
    (&[1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1], 5),
    (&[1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1], 6),
];
/// As de `PADRAO` já montadas.
static PADROES: LazyLock<[Option<Arc<Fse>>; 3]> = LazyLock::new(|| PADRAO.map(|(p, log)| Fse::monta(p, log).map(Arc::new)));
/// Maior log e maior símbolo de cada tabela.
const LIMITE: [(u32, usize); 3] = [(9, 35), (8, 31), (9, 52)];

fn literais<'a>(f: &mut Frente<'a>, e: &mut Estado) -> Option<Cow<'a, [u8]>> {
    let h = usize::from(*f.0.first()?);
    let (tipo, forma) = (h & 3, h >> 2 & 3);
    if tipo < 2 {
        let n = match forma {
            0 | 2 => f.num(1)? >> 3,
            1 => f.num(2)? >> 4,
            _ => f.num(3)? >> 4,
        };
        return Some(if tipo == 0 { Cow::Borrowed(f.bytes(n)?) } else { Cow::Owned(vec![f.num(1)? as u8; n]) });
    }
    let (bytes, bits) = [(3, 10), (3, 10), (4, 14), (5, 18)][forma];
    let h = f.num(bytes)? >> 4;
    let (n, c) = (h & ((1 << bits) - 1), h >> bits);
    let mut c = Frente(f.bytes(c)?);
    if tipo == 2 {
        e.huffman = Some(Arc::new(Huffman::le(&mut c)?));
    }
    let t = e.huffman.as_ref()?;
    let mut v = Vec::with_capacity(n);
    if forma == 0 {
        t.abre(c.0, n, &mut v)?;
    } else {
        let s = [c.num(2)?, c.num(2)?, c.num(2)?];
        let cada = n.div_ceil(4);
        for s in s {
            t.abre(c.bytes(s)?, cada, &mut v)?;
        }
        t.abre(c.0, n.checked_sub(cada * 3)?, &mut v)?;
    }
    Some(Cow::Owned(v))
}

fn bloco(b: &[u8], e: &mut Estado, dic: &[u8], v: &mut Vec<u8>) -> Option<()> {
    let mut f = Frente(b);
    let lit = literais(&mut f, e)?;
    let mut lit = Frente(&lit);
    let n = match f.num(1)? {
        x @ 0..128 => x,
        255 => f.num(2)? + 0x7f00,
        x => (x - 128) << 8 | f.num(1)?,
    };
    if n > 0 {
        let modos = f.num(1)?;
        for (i, t) in e.fse.iter_mut().enumerate() {
            match modos >> (6 - 2 * i) & 3 {
                0 => *t = Some(PADROES[i].clone()?),
                1 => {
                    let s = f.num(1)?;
                    if s > LIMITE[i].1 { return None; }
                    *t = Some(Arc::new(Fse::um(s as u8)));
                }
                2 => *t = Some(Arc::new(Fse::le(&mut f, LIMITE[i].0, LIMITE[i].1)?)),
                _ => {}
            }
        }
        let [Some(tl), Some(to), Some(tm)] = &e.fse else { return None };
        let mut r = Tras::novo(f.0)?;
        let mut s = [r.le(tl.log), r.le(to.log), r.le(tm.log)];
        for i in 0..n {
            let (l, o, m) = (tl.t[s[0]], to.t[s[1]], tm.t[s[2]]);
            let bruta = (1usize << o.simbolo) + r.le(o.simbolo.into());
            let mut extra = |c: u8, diretos: u8, soma: usize, t: &[(u32, u32)]| {
                if c < diretos { usize::from(c) + soma } else { let (b, n) = t[usize::from(c - diretos)]; b as usize + r.le(n) }
            };
            let copia = extra(m.simbolo, 32, 3, &ML);
            let solta = extra(l.simbolo, 16, 0, &LL);
            if i + 1 < n {
                s[0] = usize::from(l.base) + r.le(l.bits.into());
                s[2] = usize::from(m.base) + r.le(m.bits.into());
                s[1] = usize::from(o.base) + r.le(o.bits.into());
            }
            let w = &mut e.volta;
            let dist = if bruta > 3 {
                *w = [bruta - 3, w[0], w[1]];
                w[0]
            } else {
                let k = bruta - 1 + usize::from(solta == 0);
                let d = if k == 3 { w[0].checked_sub(1)? } else { w[k] };
                if k > 1 { w[2] = w[1]; }
                if k > 0 { w[1] = w[0]; }
                w[0] = d;
                d
            };
            v.extend(lit.bytes(solta)?);
            if dist == 0 || dist > v.len() + dic.len() {
                return None;
            }
            if copia <= dist && dist <= v.len() {
                let de = v.len() - dist;
                v.extend_from_within(de..de + copia);
                continue;
            }
            for _ in 0..copia {
                let x = if dist <= v.len() { v[v.len() - dist] } else { dic[dic.len() - (dist - v.len())] };
                v.push(x);
            }
        }
        if r.resta != 0 {
            return None;
        }
    }
    v.extend(lit.0);
    Some(())
}

/// Um dicionário com as tabelas já montadas, para abrir vários quadros.
pub struct Dicionario<'a> {
    e: Estado,
    id: usize,
    bytes: &'a [u8],
}
/// `None` se não for um dicionário; vazio, nenhum.
pub fn dicionario(dic: &[u8]) -> Option<Dicionario<'_>> {
    let mut e = Estado { huffman: None, fse: [None, None, None], volta: [1, 4, 8] };
    let mut d = Frente(dic);
    let mut id = 0;
    if !dic.is_empty() {
        if d.bytes(4)? != DICIONARIO {
            return None;
        }
        id = d.num(4)?;
        e.huffman = Some(Arc::new(Huffman::le(&mut d)?));
        for i in [1, 2, 0] {
            e.fse[i] = Some(Arc::new(Fse::le(&mut d, LIMITE[i].0, LIMITE[i].1)?));
        }
        e.volta = [d.num(4)?, d.num(4)?, d.num(4)?];
    }
    Some(Dicionario { e, id, bytes: d.0 })
}

/// O conteúdo de um quadro, com o dicionário que ele pede; `None` se algo não
/// bate.
pub fn abre(b: &[u8], dic: &Dicionario) -> Option<Vec<u8>> {
    let (mut e, id) = (dic.e.clone(), dic.id);
    let mut f = Frente(b);
    if f.bytes(4)? != QUADRO {
        return None;
    }
    let h = f.num(1)?;
    let unico = h & 32 != 0;
    if !unico {
        f.num(1)?;
    }
    let pede = f.num([0, 1, 2, 4][h & 3])?;
    if pede != 0 && pede != id {
        return None;
    }
    let n = match h >> 6 {
        0 if unico => Some(f.num(1)?),
        0 => None,
        1 => Some(f.num(2)? + 256),
        2 => Some(f.num(4)?),
        _ => Some(f.num(8)?),
    };
    let mut v = Vec::with_capacity(n.unwrap_or(0).min(64 << 20));
    loop {
        let c = f.num(3)?;
        let n = c >> 3;
        match c >> 1 & 3 {
            0 => v.extend(f.bytes(n)?),
            1 => {
                let x = f.num(1)? as u8;
                v.resize(v.len() + n, x);
            }
            2 => bloco(f.bytes(n)?, &mut e, dic.bytes, &mut v)?,
            _ => return None,
        }
        if c & 1 != 0 {
            break;
        }
    }
    n.is_none_or(|n| n == v.len()).then_some(v)
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::process::Command;

    #[test]
    fn os_oito_bytes_de_uma_vez_sao_os_das_pontas() {
        let b: Vec<u8> = (1..40).collect();
        for k in 0..=b.len() - 8 {
            assert_eq!(u64::from_le_bytes(*b[k..].first_chunk::<8>().unwrap()), pontas(&b, k as isize));
        }
    }

    /// Contra a ferramenta oficial, se houver.
    #[test]
    fn abre_o_que_o_zstd_fecha() {
        if Command::new("zstd").arg("--version").output().is_err() {
            return;
        }
        let p = std::env::temp_dir().join(format!("larp-zstd-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        let roda = |a: &[&str]| assert!(Command::new("zstd").current_dir(&p).args(a).status().unwrap().success(), "{a:?}");
        // Textos, números repetidos, ruído, zeros e um executável.
        let mut x = 1u32;
        let mut sorte = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x };
        let mut casos = vec![
            include_bytes!("zstd.rs").to_vec(),
            (0..300_000u32).flat_map(|i| (i / 7 % 91).to_le_bytes()).collect(),
            (0..200_000).map(|_| sorte() as u8).collect(),
            (0..400_000).map(|_| (sorte() % 5 * (sorte() % 3)) as u8).collect(),
            vec![0; 500_000],
            b"abc".to_vec(),
        ];
        casos.push(std::fs::read(std::env::current_exe().unwrap()).unwrap());
        let exe = casos[6].clone();
        for i in 0..200 {
            std::fs::write(p.join(format!("amostra{i}")), &exe[i * 6000..i * 6000 + 12_000]).unwrap();
            if i % 8 == 0 { casos.push(exe[i * 6000 + 500..i * 6000 + 9_000].to_vec()); }
        }
        let nomes: Vec<_> = (0..200).map(|i| format!("amostra{i}")).collect();
        let mut a = vec!["-q", "-f", "--train", "--maxdict=200000", "-o", "dic"];
        a.extend(nomes.iter().map(|s| s.as_str()));
        roda(&a);
        let dic = std::fs::read(p.join("dic")).unwrap();
        let (dic, nenhum) = (dicionario(&dic).unwrap(), dicionario(&[]).unwrap());
        let mut n = 0;
        for c in &casos {
            std::fs::write(p.join("x"), c).unwrap();
            for nivel in ["-1", "-3", "-9", "-19"] {
                for com in [false, true] {
                    let mut a = vec!["-q", "-f", "--no-check", nivel, "x", "-o", "x.zst"];
                    if com { a.extend(["-D", "dic"]); }
                    roda(&a);
                    let z = std::fs::read(p.join("x.zst")).unwrap();
                    assert!(abre(&z, if com { &dic } else { &nenhum }).as_ref() == Some(c), "tamanho {} nível {nivel} dic {com}", c.len());
                    // Cortado ou trocado: recusa, sem pânico.
                    let _ = abre(&z[..z.len() / 2], &dic);
                    let mut ruim = z.clone();
                    let k = ruim.len() / 2;
                    ruim[k] ^= 0x55;
                    let _ = abre(&ruim, &dic);
                    n += 1;
                }
            }
            std::fs::write(p.join("y.zst"), embala(c)).unwrap();
            roda(&["-q", "-d", "-f", "y.zst", "-o", "y"]);
            assert!(std::fs::read(p.join("y")).unwrap() == *c && abre(&embala(c), &nenhum).as_ref() == Some(c));
        }
        println!("{n} quadros iguais");
        std::fs::remove_dir_all(&p).unwrap();
    }
}
