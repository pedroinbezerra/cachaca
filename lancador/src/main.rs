//! lancador: abre um jogo de Xbox pelo runtime (vodka.exe) no Linux, com o mínimo necessário.
//!
//! Uso:
//!   lancador                  abre a janela (perfil, Jogar, Preparar, Configurar)
//!   lancador jogar            joga direto, sem janela
//!   lancador prepare [modo]   prepara shaders (full, balanced ou fast; padrão full)
//!   lancador mostrar          mostra o comando e as variáveis, sem executar
//!   lancador config           mostra onde fica o arquivo de configuração
//!
//! O runtime é um programa Windows; roda pelo Proton (umu-run).

mod fila;
mod gui;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// Nome usado quando o pacote não traz MicrosoftGame.Config.
const GAME_EXE: &str = "game_scarlett_master.exe";

/// MangoHud só com o essencial: FPS (média e 1% low), tempo de quadro com gráfico,
/// uso e temperatura de CPU e GPU, VRAM e RAM. Amostragem a cada 500 ms para custar o mínimo.
/// Atalho nativo do MangoHud: Shift direito + F12 mostra ou esconde.
const MEDIDOR: &str = "legacy_layout=0,fps,fps_metrics=avg+0.01,frame_timing,frametime,\
cpu_stats,cpu_temp,gpu_stats,gpu_temp,vram,ram,fps_sampling_period=500,position=top-left,\
background_alpha=0.5,font_size=18,round_corners=6";

const DEFAULT_CONFIG: &str = "\
# Configuração do lancador. Linhas com # são comentários.

# Pasta do jogo.
game =

# series-s ou series-x
console = series-s

# Pular as vinhetas de abertura.
skip_intro = true

# Medidor de desempenho (MangoHud): FPS, CPU, GPU, VRAM, RAM e gráfico de estabilidade.
# Só é carregado quando ligado aqui; aí, Shift direito + F12 mostra ou esconde durante o jogo.
medidor = false

# Gerador de quadros: mostra um quadro feito pela placa entre dois do jogo.
gerador = false

# DLSS (só placas NVIDIA RTX): desligado, dlaa, qualidade, equilibrado, desempenho ou ultra.
# Pede o arquivo nvngx_dlss.dll da NVIDIA na pasta ~/.local/share/lancador/dlss.
dlss = desligado

# Simula uma placa menor: toda economia de memória ligada e o jogo limitado a esta VRAM, em GB (8 ou 6; 0 desliga).
# Pode mostrar manchas pretas piscando.
simula_vram = 0

# Modo de desenvolvedor: medições, conferências e sondas, para investigar problemas.
# Desligado, nada disso roda ao jogar, e as variáveis de diagnóstico em [env] são ignoradas.
desenvolvedor = false

# Mudanças que gastam mais RAM, VRAM, CPU ou GPU em troca de desempenho (false desliga todas).
gasta_mais = true

# O jogo passa na frente dos outros programas na CPU e a memória dele não vai para o swap.
prioridade = true

# Opcionais (em branco = padrão):
# data_dir   = saves e configurações do jogo
# cache_dir  = cache de shaders, pipelines e log
# prefix     = prefixo do Proton
# runtime    = outro runtime, no lugar do que vem com o lancador (para testes)
# proton     = pasta do Proton (em branco procura o GE-Proton mais novo)

# Variáveis extras para o runtime, uma por linha (opcional):
[env]
";

struct Config {
    game: PathBuf,
    runtime: PathBuf,
    console: String,
    skip_intro: bool,
    medidor: bool,
    gerador: bool,
    /// Um dos nomes de `DLSS`, com tudo o que ele precisa já no lugar.
    dlss: Option<&'static str>,
    /// VRAM simulada, em MB.
    simula_vram: Option<u64>,
    desenvolvedor: bool,
    gasta_mais: bool,
    prioridade: bool,
    data_dir: PathBuf,
    cache_dir: PathBuf,
    prefix: PathBuf,
    proton: Option<PathBuf>,
    extra_env: BTreeMap<String, String>,
}

pub(crate) enum Mode {
    Play,
    Prepare(String),
}

fn main() -> ExitCode {
    // `preparar`: a janela, já com a preparação andando.
    let prepara = env::args().nth(1).as_deref() == Some("preparar");
    let result = if prepara || env::args().len() == 1 { gui::run(prepara).map(|()| ExitCode::SUCCESS) } else { run() };
    result.unwrap_or_else(|msg| {
        eprintln!("lancador: {msg}");
        ExitCode::FAILURE
    })
}

fn run() -> Result<ExitCode, String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let path = config_path()?;
    let (mode, show) = match args.first().map(String::as_str) {
        Some("jogar") => (Mode::Play, false),
        Some("prepare") => {
            let m = args.get(1).cloned().unwrap_or_else(|| modo_de_preparo(&path).into());
            if !matches!(m.as_str(), "full" | "balanced" | "fast") {
                return Err("modo de preparação: full, balanced ou fast".into());
            }
            (Mode::Prepare(m), false)
        }
        Some("mostrar") => (Mode::Play, true),
        Some("config") => {
            ensure_config(&path)?;
            println!("{}", path.display());
            return Ok(ExitCode::SUCCESS);
        }
        Some(other) => return Err(format!("comando desconhecido: {other} (use jogar, prepare, mostrar ou config)")),
        None => unreachable!(),
    };

    let mut cmd = prepared_command(&path, &mode)?;

    if show {
        let mut envs: Vec<_> = cmd.get_envs().collect();
        envs.sort();
        for (k, v) in envs {
            println!("{}={}", k.to_string_lossy(), v.map(|v| v.to_string_lossy()).unwrap_or_default());
        }
        print!("{}", cmd.get_program().to_string_lossy());
        for a in cmd.get_args() {
            print!(" {}", a.to_string_lossy());
        }
        println!();
        return Ok(ExitCode::SUCCESS);
    }

    // O jogo nunca compila shaders: sem o preparo desta versão, ele vem antes.
    if matches!(mode, Mode::Play) && falta_preparar(&path) {
        return Err("faltam shaders por preparar; abra o lançador e clique em Jogar ou em Preparar shaders".into());
    }

    let mut reaberturas = 0;
    let status = loop {
        let mut child = cmd.spawn().map_err(|e| format!("não consegui iniciar {:?}: {e}", cmd.get_program()))?;
        let aberto = std::sync::Arc::new(());
        if matches!(mode, Mode::Play) {
            cuida_da_fila(&path, &aberto);
        }
        let mut vigia = Vigia::nova(&path, &cmd);
        let mut travou = false;
        while let Some(v) = &mut vigia {
            if child.try_wait().map_err(|e| format!("erro ao acompanhar o jogo: {e}"))?.is_some() {
                break;
            }
            match v.olha() {
                Abertura::Esperar => std::thread::sleep(Duration::from_millis(500)),
                Abertura::Pronto => vigia = None,
                Abertura::Travou => {
                    v.encerra(&mut child)?;
                    travou = true;
                    break;
                }
            }
        }
        if !travou {
            break child.wait().map_err(|e| format!("erro ao acompanhar o jogo: {e}"))?;
        }
        if reaberturas == REABERTURAS {
            return Err(format!("o jogo travou na abertura {} vezes seguidas; desisti", REABERTURAS + 1));
        }
        reaberturas += 1;
        eprintln!("lancador: o jogo travou na abertura; abrindo de novo ({reaberturas} de {REABERTURAS})");
        cmd = prepared_command(&path, &mode)?;
    };
    if status.success() && matches!(mode, Mode::Prepare(_)) {
        anota_preparado(&path);
    }
    Ok(if status.success() { ExitCode::SUCCESS } else { ExitCode::from(status.code().unwrap_or(1) as u8) })
}

// ---------- trava na abertura ----------

// Às vezes o jogo trava no começo (trava cruzada no win32u do Proton). Só a
// abertura é observada: com o dispositivo criado, nada mais roda.

/// Tempo sem o log crescer que, antes do dispositivo, é tido como trava.
const PARADO: Duration = Duration::from_secs(10);
/// Depois disso, contado do começo do log, desiste de observar.
const OBSERVA: Duration = Duration::from_secs(60);
pub(crate) const REABERTURAS: u32 = 2;

#[derive(Debug, PartialEq)]
pub(crate) enum Abertura {
    Esperar,
    Pronto,
    Travou,
}

fn abertura(log: &str, parado: Duration) -> Abertura {
    if log.contains("D3D12.X device made") {
        Abertura::Pronto
    } else if parado >= PARADO && ["title thread priority", "back-buffer block"].iter().any(|m| log.contains(m)) {
        Abertura::Travou
    } else {
        Abertura::Esperar
    }
}

pub(crate) struct Vigia {
    /// O escopo do systemd desta abertura: tudo o que ela criou está nele.
    escopo: String,
    log: PathBuf,
    /// O log de antes disto é da abertura anterior.
    aberto_em: SystemTime,
    comecou: Option<Instant>,
    tamanho: u64,
    cresceu: Instant,
}

impl Vigia {
    /// `None` se o comando não é o jogo num escopo próprio.
    pub(crate) fn nova(config: &Path, cmd: &Command) -> Option<Vigia> {
        let escopo = cmd.get_args().find_map(|a| a.to_str()?.strip_prefix("--unit="))?.to_string();
        let log = load_config(config).ok()?.cache_dir.join("last-run.log");
        Some(Vigia { escopo, log, aberto_em: SystemTime::now(), comecou: None, tamanho: 0, cresceu: Instant::now() })
    }

    /// `Pronto` também quando já não há o que observar.
    pub(crate) fn olha(&mut self) -> Abertura {
        let Ok(m) = fs::metadata(&self.log) else { return Abertura::Esperar };
        if m.modified().map_or(true, |t| t < self.aberto_em) {
            return Abertura::Esperar;
        }
        if self.comecou.get_or_insert_with(Instant::now).elapsed() > OBSERVA {
            return Abertura::Pronto;
        }
        if m.len() != self.tamanho {
            (self.tamanho, self.cresceu) = (m.len(), Instant::now());
        }
        let Ok(texto) = fs::read(&self.log) else { return Abertura::Esperar };
        abertura(&String::from_utf8_lossy(&texto), self.cresceu.elapsed())
    }

    /// Mata o escopo desta abertura e espera todos os processos dele saírem.
    /// Guarda o log dela em `travada.log`.
    pub(crate) fn encerra(&self, child: &mut Child) -> Result<(), String> {
        let _ = fs::copy(&self.log, self.log.with_file_name("travada.log"));
        encerra_escopo(&self.escopo, child)
    }
}

fn encerra_escopo(escopo: &str, child: &mut Child) -> Result<(), String> {
    let systemctl = |args: &[&str]| Command::new("systemctl").arg("--user").args(args).arg(escopo).stderr(Stdio::null()).output();
    let _ = systemctl(&["kill", "--signal=SIGKILL"]);
    let limite = Instant::now() + Duration::from_secs(15);
    while Instant::now() < limite {
        let saiu = matches!(child.try_wait(), Ok(Some(_)));
        let vazio = systemctl(&["show", "--property=ActiveState", "--value"])
            .is_ok_and(|o| o.status.success() && matches!(o.stdout.trim_ascii(), b"inactive" | b"failed"));
        if saiu && vazio {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("o jogo travou na abertura e não consegui encerrá-lo".into())
}

/// Dá prioridade às threads que seguram o quadro enquanto `aberto` existir.
pub(crate) fn cuida_da_fila(path: &Path, aberto: &std::sync::Arc<()>) {
    let Ok(c) = load_config(path) else { return };
    if !c.prioridade {
        return;
    }
    let alternar = c.extra_env.get("LANCADOR_FILA_ALTERNAR").is_some_and(|v| v == "1");
    let aberto = std::sync::Arc::downgrade(aberto);
    std::thread::spawn(move || fila::vigia(&c.prefix, alternar, &c.cache_dir.join("fila.log"), || aberto.strong_count() == 0));
}

/// Lê a configuração, confere os caminhos, cria as pastas e devolve o comando pronto.
pub(crate) fn prepared_command(path: &Path, mode: &Mode) -> Result<Command, String> {
    ensure_config(path)?;
    let config = load_config(path)?;
    let game = resolve_game(&config.game)?;
    let runtime_exe = config.runtime.join("vodka.exe");
    if !runtime_exe.is_file() {
        return Err(format!("instalação incompleta: falta o runtime em {}", config.runtime.display()));
    }
    let cmd = build_command(&config, &game, &runtime_exe, mode)?;
    for dir in [&config.data_dir, &config.cache_dir, &config.prefix] {
        fs::create_dir_all(dir).map_err(|e| format!("criar {}: {e}", dir.display()))?;
    }
    Ok(cmd)
}

/// A GPU tem Resizable BAR ligado? `None` quando não dá para saber.
/// Com ReBAR a maior janela de memória pré-buscável da placa cobre a VRAM
/// inteira; sem ele fica em 256 MB.
pub(crate) fn rebar_on() -> Option<bool> {
    let mut largest: Option<u64> = None;
    for dev in fs::read_dir("/sys/bus/pci/devices").ok()?.flatten() {
        let class = fs::read_to_string(dev.path().join("class")).unwrap_or_default();
        if !class.trim().starts_with("0x03") {
            continue; // só placas de vídeo
        }
        let Ok(res) = fs::read_to_string(dev.path().join("resource")) else { continue };
        for line in res.lines().take(6) {
            let mut f = line.split_whitespace().map(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok());
            let (Some(Some(start)), Some(Some(end)), Some(Some(flags))) = (f.next(), f.next(), f.next()) else { continue };
            if start == 0 || flags & 0x2000 == 0 {
                continue; // vazio ou não pré-buscável
            }
            let size = end - start + 1;
            largest = Some(largest.map_or(size, |l| l.max(size)));
        }
    }
    largest.map(|size| size > 1 << 30)
}

/// VRAM da maior placa, em MB. `None` quando não dá para saber (Intel).
fn vram_mb() -> Option<u64> {
    // AMD: o próprio driver diz.
    let amd = fs::read_dir("/sys/class/drm").ok().into_iter().flatten().flatten()
        .filter_map(|c| fs::read_to_string(c.path().join("device/mem_info_vram_total")).ok()?.trim().parse::<u64>().ok())
        .map(|b| b >> 20)
        .max();
    let nvidia = || {
        let out = Command::new("nvidia-smi").args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse::<u64>().ok()).max()
    };
    let nvidia = Path::new("/proc/driver/nvidia").exists().then(nvidia).flatten();
    amd.max(nvidia)
}

/// Imagens dividindo memória economizam uns 600 MB, mas deixam manchas pretas
/// piscando. Só vale a troca em placas com menos de 8 GB, onde o jogo talvez nem
/// coubesse. O modo em ladrilhos, o que mais economiza, só foi testado em NVIDIA.
fn divisao_de_imagens(vram_mb: Option<u64>, nvidia: bool) -> [(&'static str, String); 2] {
    // Uma placa de 8 GB mostra um pouco menos que 8192 MB.
    let pequena = vram_mb.is_some_and(|mb| mb < 7600);
    let liga = |sim: bool| if sim { "1" } else { "0" }.to_string();
    [("LARP_ALIAS_SHARE", liga(pequena)), ("LARP_ALIAS_TILED", liga(pequena && nvidia))]
}

fn threads() -> String {
    std::thread::available_parallelism().map_or(4, |n| n.get()).to_string()
}

/// Com a lista do que o jogo já criou, basta traduzir os shaders e compilar a
/// lista; sem ela (primeira vez), compila cada shader com um par de teste.
pub(crate) fn modo_de_preparo(path: &Path) -> &'static str {
    let lista = load_config(path).ok().and_then(|c| fs::metadata(c.cache_dir.join("pipelines/created-pipelines.bin")).ok());
    if lista.is_some_and(|m| m.len() > 1 << 20) { "fast" } else { "full" }
}

/// O runtime instalado, para saber se a preparação feita ainda vale para ele.
fn marca_do_runtime(c: &Config) -> Option<String> {
    let m = fs::metadata(c.runtime.join("vodka.exe")).ok()?;
    let quando = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{} {}", m.len(), quando.as_secs()))
}

/// Este runtime ainda não passou pela preparação completa?
pub(crate) fn falta_preparar(path: &Path) -> bool {
    load_config(path).is_ok_and(|c| fs::read_to_string(c.cache_dir.join("preparado")).ok() != marca_do_runtime(&c))
}

/// Guarda as mensagens de erro em `nome`; `soma` mantém as anteriores.
pub(crate) fn erros_em(path: &Path, nome: &str, soma: bool) -> Stdio {
    let Ok(c) = load_config(path) else { return Stdio::null() };
    let _ = fs::create_dir_all(&c.cache_dir);
    let onde = c.cache_dir.join(nome);
    fs::OpenOptions::new().create(true).write(true).append(soma).truncate(!soma).open(onde).map_or_else(|_| Stdio::null(), Stdio::from)
}
pub(crate) fn anota_parada(path: &Path, texto: &str) {
    use std::io::Write;
    let Ok(c) = load_config(path) else { return };
    let quando = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(c.cache_dir.join("preparo-paradas.log")) {
        let _ = writeln!(f, "{quando} {texto}");
    }
}

pub(crate) fn anota_preparado(path: &Path) {
    if let Ok(c) = load_config(path)
        && let Some(m) = marca_do_runtime(&c)
    {
        let _ = fs::write(c.cache_dir.join("preparado"), m);
    }
}

/// Os níveis do DLSS, como vão na configuração, e o nome de cada um na janela.
pub(crate) const DLSS: [(&str, &str); 6] = [
    ("desligado", "Desligado"),
    ("dlaa", "DLAA (melhor imagem)"),
    ("qualidade", "Qualidade"),
    ("equilibrado", "Equilibrado"),
    ("desempenho", "Desempenho"),
    ("ultra", "Ultra desempenho"),
];
fn nivel_dlss(v: &str) -> Option<&'static str> {
    DLSS[1..].iter().find(|n| n.0 == v.trim()).map(|n| n.0)
}
/// Onde quem usa o DLSS põe o arquivo que baixou da NVIDIA.
pub(crate) fn dlss_dir() -> Result<PathBuf, String> {
    Ok(xdg("XDG_DATA_HOME", ".local/share")?.join("lancador/dlss"))
}
/// O que impede o DLSS neste PC.
pub(crate) fn dlss_falta() -> Option<&'static str> {
    if !Path::new("/proc/driver/nvidia").exists() {
        return Some("O DLSS só funciona em placas NVIDIA RTX.");
    }
    let ha = dlss_dir().is_ok_and(|d| d.join("nvngx_dlss.dll").is_file());
    (!ha).then_some("Falta o arquivo nvngx_dlss.dll. Baixe-o do GitHub oficial da NVIDIA (NVIDIA/DLSS, pasta lib/Windows_x86_64/rel) e ponha em ~/.local/share/lancador/dlss.")
}

/// O MangoHud oficial está instalado (camada Vulkan do usuário ou do sistema)?
pub(crate) fn medidor_disponivel() -> bool {
    let user = xdg("XDG_DATA_HOME", ".local/share").map(|d| d.join("vulkan/implicit_layer.d/MangoHud.x86_64.json"));
    user.is_ok_and(|p| p.is_file()) || Path::new("/usr/share/vulkan/implicit_layer.d/MangoHud.x86_64.json").is_file()
}

// ---------- configuração ----------

/// Valor atual de uma chave da configuração (fora da seção [env]).
pub(crate) fn config_value(path: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            break;
        }
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

/// Troca o valor de uma chave da configuração, mantendo o resto do arquivo.
pub(crate) fn set_config_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    ensure_config(path)?;
    let text = fs::read_to_string(path).map_err(|e| format!("ler {}: {e}", path.display()))?;
    let mut done = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let is_key = !done
            && !line.trim_start().starts_with('#')
            && line.split_once('=').is_some_and(|(k, _)| k.trim() == key);
        if is_key {
            out.push(format!("{key} = {value}"));
            done = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !done {
        let at = out.iter().position(|l| l.trim() == "[env]").unwrap_or(out.len());
        out.insert(at, format!("{key} = {value}"));
    }
    fs::write(path, out.join("\n") + "\n").map_err(|e| format!("escrever {}: {e}", path.display()))
}

fn home() -> Result<PathBuf, String> {
    env::var_os("HOME").map(PathBuf::from).ok_or_else(|| "HOME não definido".into())
}

fn xdg(var: &str, fallback: &str) -> Result<PathBuf, String> {
    match env::var_os(var).map(PathBuf::from) {
        Some(p) if p.is_absolute() => Ok(p),
        _ => Ok(home()?.join(fallback)),
    }
}

/// O runtime que vem com o lancador.
fn runtime_dir() -> Result<PathBuf, String> {
    Ok(xdg("XDG_DATA_HOME", ".local/share")?.join("lancador").join("runtime"))
}

pub(crate) fn config_path() -> Result<PathBuf, String> {
    Ok(xdg("XDG_CONFIG_HOME", ".config")?.join("lancador").join("config.ini"))
}

fn ensure_config(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("criar {}: {e}", dir.display()))?;
    }
    fs::write(path, DEFAULT_CONFIG).map_err(|e| format!("escrever {}: {e}", path.display()))
}

fn load_config(path: &Path) -> Result<Config, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("ler {}: {e}", path.display()))?;
    let mut keys = BTreeMap::new();
    let mut extra_env = BTreeMap::new();
    let mut in_env = false;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_env = line == "[env]";
            if !in_env {
                return Err(format!("{}:{}: seção desconhecida {line}", path.display(), n + 1));
            }
            continue;
        }
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| format!("{}:{}: esperava chave = valor", path.display(), n + 1))?;
        let (k, v) = (k.trim().to_string(), v.trim().to_string());
        if in_env {
            extra_env.insert(k, v);
        } else {
            keys.insert(k, v);
        }
    }
    let get = |k: &str| keys.get(k).filter(|v| !v.is_empty()).cloned();
    let path_of = |k: &str| get(k).map(|v| expand_home(&v));

    let game = path_of("game").ok_or("escolha a pasta do jogo em Configurar")?;
    let runtime = path_of("runtime").map_or_else(runtime_dir, Ok)?;
    let console = get("console").unwrap_or_else(|| "series-s".into());
    if !matches!(console.as_str(), "series-s" | "series-x") {
        return Err("console: series-s ou series-x".into());
    }
    let yes = |v: String| matches!(v.as_str(), "true" | "1" | "sim");

    // Os mesmos lugares que o vodka usa, para reaproveitar saves, cache e prefixo.
    let data = xdg("XDG_DATA_HOME", ".local/share")?.join("vodka");
    Ok(Config {
        game,
        runtime,
        console,
        skip_intro: get("skip_intro").map_or(true, yes),
        medidor: get("medidor").is_some_and(yes),
        gerador: get("gerador").is_some_and(yes),
        dlss: get("dlss").and_then(|v| nivel_dlss(&v)).filter(|_| dlss_falta().is_none()),
        simula_vram: get("simula_vram").and_then(|v| vram_simulada(&v)),
        desenvolvedor: get("desenvolvedor").is_some_and(yes),
        gasta_mais: get("gasta_mais").is_none_or(yes),
        prioridade: get("prioridade").map_or(true, yes),
        data_dir: path_of("data_dir").unwrap_or_else(|| data.join("data")),
        cache_dir: path_of("cache_dir").map_or_else(|| xdg("XDG_CACHE_HOME", ".cache").map(|c| c.join("vodka")), Ok)?,
        prefix: path_of("prefix").unwrap_or_else(|| data.join("proton")),
        proton: path_of("proton"),
        extra_env,
    })
}

pub(crate) fn expand_home(v: &str) -> PathBuf {
    match v.strip_prefix("~/") {
        Some(rest) => home().map(|h| h.join(rest)).unwrap_or_else(|_| PathBuf::from(v)),
        None => PathBuf::from(v),
    }
}

pub(crate) fn resolve_game(p: &Path) -> Result<PathBuf, String> {
    if p.is_file() {
        return Ok(p.to_path_buf());
    }
    [p.to_path_buf(), p.join("game")]
        .iter()
        .find_map(|dir| {
            let name = exe_from_game_config(dir).unwrap_or_else(|| GAME_EXE.to_string());
            Some(dir.join(name)).filter(|exe| exe.is_file())
        })
        .ok_or_else(|| format!("executável do jogo não encontrado em {}", p.display()))
}

/// O nome do executável que o próprio pacote do Xbox declara
/// (`<Executable Name="..."/>` no MicrosoftGame.Config).
fn exe_from_game_config(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("MicrosoftGame.Config")).ok()?;
    let tag = &text[text.find("<Executable ")?..];
    let rest = &tag[tag.find("Name=\"")? + 6..];
    let name = &rest[..rest.find('"')?];
    (name.ends_with(".exe") && !name.contains(['/', '\\'])).then(|| name.to_string())
}

/// O texto do MicrosoftGame.Config entre `before` e `after`.
fn from_game_config(p: &Path, before: &str, after: char) -> Option<String> {
    let dir = if p.is_file() { p.parent()? } else { p };
    let text = fs::read_to_string(dir.join("MicrosoftGame.Config")).ok()?;
    let rest = &text[text.find(before)? + before.len()..];
    Some(rest[..rest.find(after)?].trim().to_string())
}

/// Nome do jogo declarado no pacote, para mostrar na janela.
pub(crate) fn game_title(p: &Path) -> Option<String> {
    from_game_config(p, "DefaultDisplayName=\"", '"')
}

// ---------- limite de quadros ----------

/// Deixa o jogo usar o limite do perfil de console escolhido.
const LIMITE_DO_PERFIL: &str = "default";
/// O maior limite que o jogo aceita (não há "sem limite").
const LIMITE_MAXIMO: &str = "120";

/// O settings.ini do jogo escolhido: o mesmo arquivo que o menu F10 usa.
fn settings_path(config: &Path) -> Result<PathBuf, String> {
    let c = load_config(config)?;
    let id = from_game_config(&resolve_game(&c.game)?, "<TitleId>", '<')
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or("o pacote do jogo não informa o TitleId")?;
    Ok(c.data_dir.join(id).join("settings.ini"))
}

/// O limite de quadros está desativado? Sem ajuste salvo, vale o do perfil.
pub(crate) fn sem_limite(config: &Path) -> Result<bool, String> {
    let text = fs::read_to_string(settings_path(config)?).unwrap_or_default();
    Ok(frame_rate(&text) == Some(LIMITE_MAXIMO))
}

pub(crate) fn set_sem_limite(config: &Path, on: bool) -> Result<(), String> {
    let path = settings_path(config)?;
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("ler {}: {e}", path.display())),
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("criar {}: {e}", dir.display()))?;
    }
    let value = if on { LIMITE_MAXIMO } else { LIMITE_DO_PERFIL };
    fs::write(&path, with_frame_rate(&text, value)).map_err(|e| format!("escrever {}: {e}", path.display()))
}

fn is_frame_rate(line: &str) -> bool {
    line.split_once('=').is_some_and(|(k, _)| k.trim() == "frame_rate")
}

fn frame_rate(text: &str) -> Option<&str> {
    text.lines().find(|l| is_frame_rate(l)).and_then(|l| l.split_once('=')).map(|(_, v)| v.trim())
}

/// O mesmo texto com `frame_rate = value` na seção [picture]; o resto fica igual.
fn with_frame_rate(text: &str, value: &str) -> String {
    let new = format!("frame_rate = {value}");
    let mut lines: Vec<&str> = text.lines().collect();
    if let Some(at) = lines.iter().position(|l| is_frame_rate(l)) {
        lines[at] = &new;
    } else if let Some(at) = lines.iter().position(|l| l.trim() == "[picture]") {
        lines.insert(at + 1, &new);
    } else {
        lines.extend(["[picture]", &new]);
    }
    lines.join("\n") + "\n"
}

// ---------- comando ----------

/// Caminho como o programa Windows enxerga dentro do Proton: Z:\...
fn win(p: &Path) -> String {
    format!("Z:{}", p.display().to_string().replace('/', "\\"))
}

/// Um escopo do systemd do próprio usuário, sem senha; some quando o jogo fecha.
/// Com `prioridade`, como no console, o jogo tem preferência sobre o resto: dez
/// vezes o peso de cada outro aplicativo na CPU quando ela está disputada, e nada
/// dele no swap.
fn escopo(run: &Path, prioridade: bool) -> Command {
    let mut cmd = Command::new(run);
    cmd.args(["--user", "--scope", "--quiet", "--collect"]);
    if prioridade {
        cmd.args(["-p", "CPUWeight=1000", "-p", "MemorySwapMax=0"]);
    }
    cmd
}

/// O `systemd-run`, se este sistema aceita o escopo com prioridade.
/// `None` se não oferece isso: o jogo abre do jeito comum.
pub(crate) fn com_prioridade() -> Option<PathBuf> {
    let run = find_in_path("systemd-run")?;
    // Uma vez só: a janela já pergunta ao abrir, e Jogar não espera.
    static ACEITA: OnceLock<bool> = OnceLock::new();
    ACEITA
        .get_or_init(|| escopo(&run, true).args(["--", "true"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()))
        .then_some(run)
}

/// O ambiente do umu (steamrt*) já foi baixado por inteiro.
fn umu_instalado() -> bool {
    let dados = env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/share")));
    dados.and_then(|d| fs::read_dir(d.join("umu")).ok()).is_some_and(|itens| {
        itens.flatten().any(|i| i.file_name().to_string_lossy().starts_with("steamrt") && i.path().join("VERSIONS.txt").is_file())
    })
}

fn build_command(c: &Config, game: &Path, runtime_exe: &Path, mode: &Mode) -> Result<Command, String> {
    let game_dir = game.parent().ok_or("pasta do jogo inválida")?;
    let umu = find_in_path("umu-run").ok_or("umu-run não encontrado; instale o umu-launcher")?;
    let proton = match &c.proton {
        Some(p) => p.clone(),
        None => find_proton()?,
    };
    if !proton.join("proton").is_file() {
        return Err(format!("Proton não encontrado em {}", proton.display()));
    }

    // O jogo abre num escopo com nome: é por ele que uma abertura travada é encerrada.
    let mut cmd = match matches!(mode, Mode::Play).then(com_prioridade).flatten() {
        Some(run) => {
            static ABERTURAS: AtomicU32 = AtomicU32::new(0);
            let n = ABERTURAS.fetch_add(1, Ordering::Relaxed);
            let mut cmd = escopo(&run, c.prioridade);
            cmd.arg(format!("--unit=lancador-jogo-{}-{n}.scope", std::process::id())).arg("--").arg(umu);
            cmd
        }
        None => Command::new(umu),
    };
    // Caminho Windows: o GE-Proton mantém stdout e o código de saída.
    cmd.arg(win(runtime_exe));
    match mode {
        Mode::Play => {
            cmd.args(["run", &win(game), "--execute", "--console", &c.console]);
            if let Some(mb) = c.simula_vram {
                cmd.args(["--card-budget", &mb.to_string()]);
            }
            if c.skip_intro {
                cmd.args(["--", "-skipToIIS"]);
            }
        }
        Mode::Prepare(m) => {
            // Com o jogo fechado, todas as threads; o vodka usa menos se faltar RAM.
            cmd.args(["prepare-shaders", &win(game_dir), "--prepare-mode", m, "--jobs", &threads(), "--console", &c.console]);
        }
    }

    let mut overrides = env::var("WINEDLLOVERRIDES").unwrap_or_default();
    if !overrides.is_empty() {
        overrides.push(';');
    }
    overrides.push_str("d3dcompiler_47=n");

    // O driver não cria esta pasta sozinho.
    let driver_cache = c.cache_dir.join("driver");
    fs::create_dir_all(&driver_cache).map_err(|e| format!("não consegui criar {}: {e}", driver_cache.display()))?;

    // Só o que o runtime não acerta sozinho. O resto (ray tracing, pipelines,
    // shaders de substituição ao lado do vodka.exe) já é o padrão dele.
    let mut env: Vec<(&str, String)> = vec![
        // Runtime
        ("LARP_GAME_DIR", win(game_dir)),
        ("LARP_DATA_DIR", win(&c.data_dir)),
        ("LARP_CACHE_DIR", win(&c.cache_dir)),
        // Log em arquivo: o Proton pode perder a saída de erro do programa.
        ("LARP_LOG", "info".into()),
        ("LARP_LOG_FILE", win(&c.cache_dir.join("last-run.log"))),
        ("NO_COLOR", "1".into()),
        // Proton
        ("PROTONPATH", proton.display().to_string()),
        ("GAMEID", "umu-default".into()),
        ("WINEPREFIX", c.prefix.display().to_string()),
        ("STEAM_COMPAT_INSTALL_PATH", c.runtime.display().to_string()),
        ("WINEDLLOVERRIDES", overrides),
        // Ajudante do Proton para janelas de lançadores no controle: gasta CPU o jogo todo.
        ("PROTON_USE_XALIA", "0".into()),
        ("VKD3D_CONFIG", "pipeline_library_app_cache".into()),
        // Cache de shaders do driver grande o bastante para todos os pipelines do jogo
        // (o padrão, ~1 GB, descarta boa parte do que a preparação compila).
        // Vale para Jogar e para Preparar. NVIDIA:
        // O runtime guarda o binário de cada pipeline. Com o cache do driver ligado,
        // o da NVIDIA ainda poria um dicionário de 2 MB dentro de cada um.
        ("__GL_SHADER_DISK_CACHE", "0".into()),
        // AMD e Intel (Mesa: RADV e ANV):
        ("MESA_SHADER_CACHE_MAX_SIZE", "10G".into()),
        // Pasta só do jogo: na pasta comum do driver, outro programa (com o limite
        // padrão) apaga os shaders daqui ao limpar os dele.
        ("MESA_SHADER_CACHE_DIR", driver_cache.display().to_string()),
    ];
    env.extend(AJUSTES.iter().map(|(k, v)| (*k, v.to_string())));
    if c.gasta_mais {
        env.extend(GASTA_MAIS.iter().map(|(k, v)| (*k, v.to_string())));
    }
    env.extend(divisao_de_imagens(vram_mb(), Path::new("/proc/driver/nvidia").exists()));
    // O umu consulta o servidor da Steam a cada abertura e, se ele não responde,
    // segura o jogo por meio minuto. Com o ambiente já instalado, uma tentativa
    // curta basta; na primeira vez ele precisa baixar e fica como é.
    if umu_instalado() {
        env.push(("UMU_RUNTIME_UPDATE", "0".into()));
        env.push(("UMU_HTTP_RETRIES", "0".into()));
        env.push(("UMU_HTTP_TIMEOUT", "2".into()));
    }
    // Desligado, o medidor nem é carregado no jogo.
    // Só a NVIDIA tem uma segunda fila gráfica, de que ele precisa junto do gerador.
    let cabe = !c.gerador || Path::new("/proc/driver/nvidia").exists();
    if matches!(mode, Mode::Play) && c.medidor && medidor_disponivel() && cabe {
        env.push(("MANGOHUD", "1".into()));
        env.push(("MANGOHUD_CONFIG", MEDIDOR.to_string()));
    }
    if matches!(mode, Mode::Play) && c.gerador {
        env.push(("VODKA_QUADROS", "1".into()));
    }
    if let Some(nivel) = c.dlss.filter(|_| matches!(mode, Mode::Play)) {
        env.push(("VODKA_DLSS", nivel.into()));
        env.push(("VODKA_DLSS_PASTA", win(&dlss_dir()?)));
    }
    // O container do Steam Runtime só enxerga /home, /tmp etc. por padrão.
    let outside: Vec<String> = [&c.runtime, &c.data_dir, &c.cache_dir, &c.prefix, &game_dir.to_path_buf()]
        .iter()
        .map(|p| p.display().to_string())
        .filter(|p| {
            p.starts_with("/run/media/") || !["/home/", "/usr/", "/run/", "/tmp/", "/nix/", "/etc/"].iter().any(|s| p.starts_with(s))
        })
        .collect();
    if !outside.is_empty() {
        env.push(("PRESSURE_VESSEL_FILESYSTEMS_RW", outside.join(":")));
    }

    // Depois dos shaders, o que o jogo criou em partidas anteriores.
    if matches!(mode, Mode::Prepare(_)) {
        env.push(("VODKA_SO_PREPARA", "1".into()));
        env.push(("LARP_PIPELINE_WORKERS", threads()));
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    // O que o terminal ou a sessão tiver de diagnóstico também não passa: só a opção liga.
    for k in diagnostico::VARIAVEIS.iter().chain([&diagnostico::CHAVE]) {
        if !c.desenvolvedor {
            cmd.env_remove(k);
        }
    }
    if c.desenvolvedor {
        cmd.env(diagnostico::CHAVE, "1");
    }
    for (k, v) in &c.extra_env {
        if passa(k, c.desenvolvedor) {
            cmd.env(k, v);
        } else {
            eprintln!("lancador: {k} é de diagnóstico e só vale com desenvolvedor = true");
        }
    }
    // Por último: a simulação vale mais que as linhas de `[env]`.
    if matches!(mode, Mode::Play) && c.simula_vram.is_some() {
        for (k, _) in GASTA_MAIS {
            cmd.env(k, "0");
        }
        for (k, v) in PC_FRACO {
            cmd.env(k, v);
        }
        for (k, v) in divisao_de_imagens(Some(0), Path::new("/proc/driver/nvidia").exists()) {
            cmd.env(k, v);
        }
    }
    cmd.current_dir(&c.data_dir);
    Ok(cmd)
}

/// Se uma variável de `[env]` vai para o runtime: as de diagnóstico, só no modo de desenvolvedor.
fn passa(nome: &str, desenvolvedor: bool) -> bool {
    desenvolvedor || nome != diagnostico::CHAVE && !diagnostico::VARIAVEIS.contains(&nome)
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// O GE-Proton mais novo nas pastas comuns do Steam (inclusive snap e flatpak).
fn find_proton() -> Result<PathBuf, String> {
    let h = home()?;
    let steams = [
        ".local/share/Steam",
        ".steam/root",
        "snap/steam/common/.local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ];
    let mut best: Option<((u32, u32), PathBuf)> = None;
    for s in steams {
        let Ok(dir) = fs::read_dir(h.join(s).join("compatibilitytools.d")) else { continue };
        for entry in dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(ver) = name.strip_prefix("GE-Proton") else { continue };
            let mut nums = ver.split(|ch: char| !ch.is_ascii_digit()).filter(|s| !s.is_empty());
            let (Some(a), Some(b)) = (nums.next(), nums.next()) else { continue };
            let (Ok(a), Ok(b)) = (a.parse(), b.parse()) else { continue };
            if entry.path().join("proton").is_file() && best.as_ref().is_none_or(|(v, _)| (a, b) > *v) {
                best = Some(((a, b), entry.path()));
            }
        }
    }
    best.map(|(_, p)| p)
        .ok_or_else(|| "GE-Proton não encontrado; instale um ou preencha proton na configuração".into())
}

/// O que as medições aprovaram. Uma linha igual em `[env]` na configuração vale mais.
const AJUSTES: &[(&str, &str)] = &[
    // Motor próprio, direto em Vulkan, e envio de dados sem fila de cópia
    ("VODKA_MOTOR", "vulkan"),
    ("LARP_HEAP_SCATTER", "1"),
    ("LARP_OBJECT_DIRECT", "1"),
    // Menos VRAM: ray tracing só com o que usa, texturas compactadas
    ("LARP_RT_POSITIONS_MB", "192"),
    ("LARP_COMPACT_TEXTURES", "always"),
    ("LARP_TEX_BLOCK_MB", "64"),
    // No Proton o cache do driver não fica dentro do jogo: nada a procurar.
    ("LARP_DRIVER_CACHE_TRIM", "0"),
    // Dados descompactados na RAM, do segundo pedido em diante: carregando, 9 em cada 10 são pedidos uma vez só;
    // jogando, 11% dos pedidos saem daqui com 128 MB (era até 512).
    ("LARP_INFLATE_CACHE_MB", "128"),
    // Blocos de memória devolvidos pelo jogo, guardados para o próximo pedido (era até 512 MB).
    ("LARP_ARENA_KEEP", "128"),
];

/// O que gasta mais de um recurso em troca de desempenho ou de outro recurso. Fica à parte dos AJUSTES e sai inteiro
/// com `gasta_mais = false` na configuração.
const GASTA_MAIS: &[(&str, &str)] = &[
    // Os dados do jogo em páginas de 2 MB: até 64 MB a mais de RAM, menos espera das threads do jogo pela memória.
    ("VODKA_DADOS_GRANDES", "1"),
    // As que o próprio jogo pede em páginas de 2 MB, já na criação.
    ("VODKA_GRANDES_JA", "1"),
];

/// A VRAM, em MB, da placa simulada: 8 ou 6 GB.
fn vram_simulada(gb: &str) -> Option<u64> {
    match gb.trim() {
        "8" => Some(8192),
        "6" => Some(6144),
        _ => None,
    }
}

/// O que a simulação de placa menor liga além da divisão de imagens, sem o que gasta mais.
const PC_FRACO: &[(&str, &str)] = &[
    ("VODKA_AUD_OBJ_PEQUENO", "1"),
    ("LARP_TEX_BLOCK_MB", "32"),
    ("LARP_INFLATE_CACHE_MB", "64"),
    ("LARP_ARENA_KEEP", "32"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abertura_espera_fica_pronta_ou_trava() {
        let (pouco, muito) = (Duration::from_secs(9), Duration::from_secs(10));
        for marca in ["title thread priority capped", "hook: back-buffer block of"] {
            assert_eq!(abertura(marca, pouco), Abertura::Esperar);
            assert_eq!(abertura(marca, muito), Abertura::Travou);
            assert_eq!(abertura(&format!("{marca}\ndevice: D3D12.X device made"), muito), Abertura::Pronto);
        }
        // Antes de o jogo começar, parado não é trava.
        assert_eq!(abertura("", muito), Abertura::Esperar);
        assert_eq!(abertura("vodka build version", muito), Abertura::Esperar);
    }

    #[test]
    fn encerra_o_escopo_inteiro_e_so_ele() {
        let Some(run) = com_prioridade() else { return };
        let unidade = format!("lancador-teste-{}.scope", std::process::id());
        let mut outro = Command::new("sleep").arg("30").spawn().unwrap();
        // Um neto em outra sessão, como o wineserver.
        let mut filho = escopo(&run, false)
            .arg(format!("--unit={unidade}"))
            .args(["--", "sh", "-c", "setsid sleep 30 & sleep 30"])
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(encerra_escopo(&unidade, &mut filho), Ok(()));
        assert!(outro.try_wait().unwrap().is_none());
        outro.kill().unwrap();
        let _ = outro.wait();
    }

    #[test]
    fn dlss_so_com_um_nivel_conhecido() {
        assert_eq!(nivel_dlss("qualidade"), Some("qualidade"));
        assert_eq!(nivel_dlss("desligado"), None);
        assert_eq!(nivel_dlss("true"), None);
    }
    #[test]
    fn simula_so_8_ou_6_gb() {
        assert_eq!(["8", " 6 ", "0", "", "16"].map(super::vram_simulada), [Some(8192), Some(6144), None, None, None]);
    }

    #[test]
    fn imagens_so_dividem_memoria_abaixo_de_8_gb() {
        let v = |mb, nvidia| divisao_de_imagens(mb, nvidia).map(|(_, v)| v);
        for mb in [Some(16311), Some(12282), Some(8188), Some(8151), None] {
            assert_eq!(v(mb, true), ["0", "0"], "{mb:?}");
        }
        assert_eq!(v(Some(6144), true), ["1", "1"]);
        assert_eq!(v(Some(6128), false), ["1", "0"]);
    }

    #[test]
    fn diagnostico_so_passa_no_modo_de_desenvolvedor() {
        for nome in [diagnostico::CHAVE, "VODKA_RELOGIO", "LARP_CARD_TIMES"] {
            assert!(!passa(nome, false) && passa(nome, true), "{nome}");
        }
        assert!(passa("VODKA_VIGIA", false));
        // O que o próprio Lançador passa não pode sumir com o modo desligado.
        for (nome, _) in super::AJUSTES.iter().chain(super::GASTA_MAIS) {
            assert!(passa(nome, false), "{nome}");
        }
    }

    #[test]
    fn limite_troca_so_a_propria_linha() {
        let text = "[picture]\n; nota\nframe_rate = 120\ngamma = 1\n[audio]\nx = 1\n";
        let new = with_frame_rate(text, "default");
        assert_eq!(new, text.replace("120", "default"));
        assert_eq!(frame_rate(&new), Some("default"));
    }

    #[test]
    fn limite_entra_na_secao_certa() {
        assert_eq!(with_frame_rate("", "120"), "[picture]\nframe_rate = 120\n");
        assert_eq!(with_frame_rate("[a]\nb = 1\n[picture]\nc = 2\n", "30"), "[a]\nb = 1\n[picture]\nframe_rate = 30\nc = 2\n");
        assert_eq!(frame_rate("[picture]\n; frame_rate = 60\n"), None);
    }
}
