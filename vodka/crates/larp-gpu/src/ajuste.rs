//! Troca só o código de um shader traduzido, com as mesmas ligações.
//! `<hash>.ajuste` na pasta `shader-replace`: 32 bytes (blake3 da tradução
//! esperada) e o DXIL novo. Se a tradução não for a esperada, nada muda.
//! `VODKA_SEGURA_LUZ=0` desliga.
//!
//! `22f4971293b8fdcc` (`CS_TAA2_Resolve`): a marca de material "não segurar"
//! só desfaz a trava contra piscada quando cobre metade da área, e não num
//! ponto menor que um pixel (luz de casa ao longe).
//! A máscara do foco (720p) é gravada no pixel dela, e não no da tela
//! (1080p): antes saía ampliada 1,5x e cortada.
use std::collections::HashMap;
use std::sync::OnceLock;

struct Ajuste {
    base: [u8; 32],
    dxil: Vec<u8>,
}
static TODOS: OnceLock<HashMap<String, Ajuste>> = OnceLock::new();

fn parte(bytes: &[u8]) -> Option<Ajuste> {
    let (base, dxil) = bytes.split_first_chunk::<32>()?;
    dxil.starts_with(b"DXBC").then(|| Ajuste { base: *base, dxil: dxil.to_vec() })
}

pub(crate) fn le(pasta: &std::path::Path) {
    TODOS.get_or_init(|| {
        let mut todos = HashMap::new();
        if std::env::var("VODKA_SEGURA_LUZ").is_ok_and(|v| v.trim() == "0") {
            return todos;
        }
        for e in std::fs::read_dir(pasta).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "ajuste")
                && let Some(nome) = p.file_stem().and_then(|n| n.to_str())
                && let Some(a) = std::fs::read(&p).ok().as_deref().and_then(parte)
            {
                todos.insert(nome.to_owned(), a);
            }
        }
        todos
    });
}

/// O que muda nos pipelines guardados quando os ajustes mudam.
pub(crate) fn identidade(hash: &mut blake3::Hasher) {
    let Some(todos) = TODOS.get().filter(|t| !t.is_empty()) else { return };
    let mut nomes: Vec<_> = todos.iter().collect();
    nomes.sort_unstable_by_key(|(n, _)| *n);
    for (n, a) in nomes {
        hash.update(n.as_bytes());
        hash.update(&a.dxil);
    }
}

pub(crate) fn troca(hash: &str, dxil: &mut Vec<u8>) {
    let Some(a) = TODOS.get().and_then(|t| t.get(hash)) else { return };
    let certo = blake3::hash(dxil).as_bytes() == &a.base;
    if certo {
        dxil.clone_from(&a.dxil);
    }
    tracing::info!(hash, aplicado = certo, "ajuste de shader");
}

#[cfg(test)]
mod testes {
    #[test]
    fn so_aceita_base_e_codigo_inteiros() {
        assert!(super::parte(&[0; 20]).is_none());
        assert!(super::parte(&[0; 60]).is_none());
        let mut b = vec![7u8; 32];
        b.extend(b"DXBCxyz");
        let a = super::parte(&b).unwrap();
        assert_eq!((a.base, a.dxil.as_slice()), ([7; 32], &b"DXBCxyz"[..]));
    }
}
