//! As threads que seguram o quadro passam na frente na fila da CPU.
//!
//! O jogo tem bem mais threads prontas do que o PC tem de núcleos, e no Linux o
//! Proton não consegue subir a prioridade delas: o usuário comum só pode baixar.
//! Quem pode subir é o rtkit, o serviço do sistema que o áudio já usa, sem senha.
//! Só as poucas threads de que todas as outras dependem recebem prioridade.
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const NIVEL: i32 = -10;
const PASSO: Duration = Duration::from_secs(1);
/// Voltas entre duas leituras dos nomes das threads, que quase não mudam.
const VARREDURA: u32 = 5;
/// Tempo de cada lado da comparação. O rtkit aceita 25 pedidos a cada 20 s.
const TROCA: Duration = Duration::from_secs(12);
/// Mais que isso num jogo só seria engano; sobra margem no limite do rtkit.
const MAXIMO: usize = 16;

/// Tradução dos comandos, envio do quadro e a fila do driver.
fn segura_o_quadro(nome: &str) -> bool {
    nome.starts_with("larp-list-") || nome == "larp-envio" || nome == "larp-preparo" || nome == "vkd3d_queue"
}

fn numeros(dir: &Path) -> Vec<u32> {
    fs::read_dir(dir).map(|d| d.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect()).unwrap_or_default()
}

fn nice(tarefa: &Path) -> Option<i32> {
    let stat = fs::read_to_string(tarefa.join("stat")).ok()?;
    stat.rsplit_once(") ")?.1.split_whitespace().nth(16)?.parse().ok()
}

/// O processo do jogo aberto com este prefixo do Proton, e o wineserver dele.
fn processos(prefixo: &Path) -> (Option<u32>, Option<u32>) {
    let marca = format!("WINEPREFIX={}", prefixo.display());
    let (mut jogo, mut servidor) = (None, None);
    for pid in numeros(Path::new("/proc")) {
        let p = PathBuf::from(format!("/proc/{pid}"));
        let nome = fs::read_to_string(p.join("comm")).unwrap_or_default();
        let e_servidor = nome.trim() == "wineserver";
        let e_jogo = !e_servidor
            && fs::read(p.join("cmdline")).is_ok_and(|c| {
                let c = String::from_utf8_lossy(&c);
                c.contains("vodka.exe") && c.contains("--execute")
            })
            && numeros(&p.join("task"))
                .iter()
                .any(|t| fs::read_to_string(p.join(format!("task/{t}/comm"))).is_ok_and(|n| n.starts_with("larp-list-")));
        if (e_servidor || e_jogo)
            && fs::read(p.join("environ")).is_ok_and(|e| {
                e.split(|&b| b == 0).any(|v| v.starts_with(marca.as_bytes()))
            })
        {
            *if e_jogo { &mut jogo } else { &mut servidor } = Some(pid);
        }
    }
    (jogo, servidor)
}

fn sobe(pid: u32, tid: u32) -> bool {
    const RT: &str = "org.freedesktop.RealtimeKit1";
    Command::new("busctl")
        .args(["call", "--quiet", RT, "/org/freedesktop/RealtimeKit1", RT, "MakeThreadHighPriorityWithPID", "tti"])
        .args([pid.to_string(), tid.to_string(), "--".into(), NIVEL.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn volta(tids: &[u32]) {
    let _ = Command::new("renice")
        .args(["-n", "0", "-p"])
        .args(tids.iter().map(u32::to_string))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Acompanha o jogo até `fim` dizer que ele fechou. Com `alternar`, liga e
/// desliga a cada [`TROCA`] e anota a hora em `registro`, para comparar.
pub(crate) fn vigia(prefixo: &Path, alternar: bool, registro: &Path, fim: impl Fn() -> bool) {
    let anota = |texto: &str| {
        let hora = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(registro) {
            let _ = writeln!(f, "{hora:.1} {texto}");
        }
    };
    let _ = fs::remove_file(registro);
    let (mut jogo, mut servidor) = (None, None);
    let mut ligado = true;
    let mut desde = Instant::now();
    let mut recusadas = HashSet::new();
    let mut alvos: Vec<(u32, u32)> = Vec::new();
    // Voltas desde a última varredura; 0 manda varrer de novo.
    let mut idade = 0;
    // Todas já no nível certo na última conferência: a próxima é na varredura.
    let mut certas = false;
    while !fim() {
        std::thread::sleep(PASSO);
        let Some(pid) = jogo else {
            (jogo, servidor) = processos(prefixo);
            continue;
        };
        let varre = idade == 0;
        if varre {
            let raiz = PathBuf::from(format!("/proc/{pid}/task"));
            alvos = numeros(&raiz)
                .into_iter()
                .filter(|t| fs::read_to_string(raiz.join(format!("{t}/comm"))).is_ok_and(|n| segura_o_quadro(n.trim())))
                .map(|t| (pid, t))
                .collect();
            if alvos.is_empty() {
                jogo = None; // fechou
                continue;
            }
            alvos.sort_unstable();
            alvos.truncate(MAXIMO);
            alvos.extend(servidor.map(|s| (s, s)));
        }
        idade = (idade + 1) % VARREDURA;
        if alternar && desde.elapsed() >= TROCA {
            (ligado, desde) = (!ligado, Instant::now());
            if !ligado {
                volta(&alvos.iter().map(|a| a.1).collect::<Vec<_>>());
            }
            certas = false;
            anota(if ligado { "ligado" } else { "desligado" });
        }
        if !ligado || (certas && !varre) {
            continue;
        }
        certas = true;
        for &(dono, tid) in &alvos {
            let tarefa = PathBuf::from(format!("/proc/{dono}/task/{tid}"));
            let Some(atual) = nice(&tarefa) else {
                idade = 0; // a thread sumiu
                certas = false;
                continue;
            };
            if atual > NIVEL && !recusadas.contains(&tid) {
                certas = false; // conferir de novo na volta seguinte
                if sobe(dono, tid) {
                    if !alternar {
                        anota(&format!("subiu {}", fs::read_to_string(tarefa.join("comm")).unwrap_or_default().trim()));
                    }
                } else {
                    anota(&format!("recusada {tid}"));
                    recusadas.insert(tid);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_as_threads_que_seguram_o_quadro() {
        for sim in ["larp-list-0", "larp-list-5", "larp-envio", "larp-preparo", "vkd3d_queue"] {
            assert!(segura_o_quadro(sim));
        }
        for nao in ["title-main", "larp-pipelines-", "larp-land", "dstorage_0", "main"] {
            assert!(!segura_o_quadro(nao));
        }
    }

    #[test]
    fn sobe_e_volta_um_processo_proprio() {
        let mut filho = Command::new("sleep").arg("20").spawn().unwrap();
        let pid = filho.id();
        let tarefa = PathBuf::from(format!("/proc/{pid}"));
        assert_eq!(nice(&tarefa), Some(0));
        if sobe(pid, pid) {
            assert_eq!(nice(&tarefa), Some(NIVEL));
            volta(&[pid]);
            assert_eq!(nice(&tarefa), Some(0));
        }
        filho.kill().unwrap();
        let _ = filho.wait();
    }

    /// Um processo com os nomes do jogo, achado pelo prefixo e só ele.
    #[test]
    fn acha_o_jogo_e_sobe_so_as_threads_certas() {
        const JOGO: &str = "import ctypes,threading,time\nc=ctypes.CDLL(None)\ndef t(n):\n c.prctl(15,n);time.sleep(9)\n\
            for n in (b'larp-list-0',b'larp-envio',b'title-main'): threading.Thread(target=t,args=(n,),daemon=True).start()\ntime.sleep(9)";
        let prefixo = std::env::temp_dir().join(format!("fila-{}", std::process::id()));
        let registro = prefixo.with_extension("log");
        let mut filho = Command::new("python3")
            .args(["-I", "-c", JOGO, "vodka.exe", "--execute"])
            .env("WINEPREFIX", &prefixo)
            .spawn()
            .unwrap();
        let inicio = Instant::now();
        vigia(&prefixo, false, &registro, || inicio.elapsed() > Duration::from_secs(4));
        let raiz = PathBuf::from(format!("/proc/{}/task", filho.id()));
        let mut visto: Vec<_> = numeros(&raiz)
            .iter()
            .map(|t| raiz.join(t.to_string()))
            .map(|t| (fs::read_to_string(t.join("comm")).unwrap().trim().to_string(), nice(&t).unwrap()))
            .collect();
        visto.sort();
        filho.kill().unwrap();
        let _ = filho.wait();
        let _ = fs::remove_file(&registro);
        let de = |n: &str| visto.iter().find(|v| v.0 == n).unwrap().1;
        assert_eq!(de("title-main"), 0);
        assert_eq!((de("larp-list-0"), de("larp-envio")), (NIVEL, NIVEL));
    }
}
