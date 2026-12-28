//! A janela: perfil do console, Jogar, Preparar shaders e uma tela para
//! apontar a pasta do jogo.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;

use crate::{
    Abertura, DLSS, Mode, REABERTURAS, dlss_falta, com_prioridade, config_path, config_value, expand_home, game_title, sem_limite, medidor_disponivel, prepared_command, rebar_on,
    resolve_game, set_config_value, set_sem_limite,
};

const PROFILES: [(&str, &str); 2] = [("series-s", "Xbox Series S"), ("series-x", "Xbox Series X")];

pub fn run(prepara: bool) -> Result<(), String> {
    std::thread::spawn(com_prioridade);
    let path = config_path()?;
    let mut app = App {
        console: config_value(&path, "console").unwrap_or_else(|| "series-s".into()),
        game: config_value(&path, "game").unwrap_or_default(),
        sem_limite: sem_limite(&path).unwrap_or(false),
        medidor: config_value(&path, "medidor").is_some_and(|v| matches!(v.as_str(), "true" | "1" | "sim")),
        medidor_ok: medidor_disponivel(),
        gerador: config_value(&path, "gerador").is_some_and(|v| matches!(v.as_str(), "true" | "1" | "sim")),
        dlss: config_value(&path, "dlss").unwrap_or_else(|| DLSS[0].0.into()),
        dlss_falta: dlss_falta(),
        simula_vram: config_value(&path, "simula_vram").unwrap_or_else(|| "0".into()),
        desenvolvedor: config_value(&path, "desenvolvedor").is_some_and(|v| matches!(v.as_str(), "true" | "1" | "sim")),
        rebar_off: rebar_on() == Some(false),
        path,
        screen: Screen::Main,
        task: None,
        picking: None,
        status: String::new(),
        retomadas: 0,
        reaberturas: 0,
        recolher: std::env::var_os("VODKA_AUD_13_5").is_some_and(|v| v == "1"),
        recolhe: false,
    };
    if app.game_check().is_err() {
        app.screen = Screen::Settings;
    } else if prepara {
        app.start(Kind::Prepare);
    }
    let app = Arc::new(Mutex::new(app));
    loop {
        janela(&app)?;
        // Com `VODKA_AUD_13_5=1`, a janela fecha quando o jogo abre (o contexto
        // gráfico dela sai da memória) e volta quando ele fecha.
        if !std::mem::take(&mut app.lock().unwrap().recolhe) {
            return Ok(());
        }
        loop {
            let mut app = app.lock().unwrap();
            app.poll_task();
            if app.task.is_none() {
                break;
            }
            drop(app);
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Uma janela, até ser fechada.
fn janela(app: &Arc<Mutex<App>>) -> Result<(), String> {
    let app = Arc::clone(app);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("lancador")
            .with_inner_size([360.0, 390.0])
            .with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "lancador",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            // A tarefa anda mesmo com a janela encoberta, quando nada é redesenhado.
            let (dela, ctx) = (Arc::downgrade(&app), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                while let Some(app) = dela.upgrade() {
                    let mut app = app.lock().unwrap();
                    if app.task.is_some() {
                        let antes = app.status.clone();
                        app.poll_task();
                        if app.status != antes || app.task.is_none() {
                            ctx.request_repaint();
                        }
                    }
                    if app.recolhe {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        ctx.request_repaint();
                        break;
                    }
                    drop(app);
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
            Ok(Box::new(Janela(app)))
        }),
    )
    .map_err(|e| e.to_string())
}

#[derive(PartialEq)]
enum Screen {
    Main,
    Settings,
}

enum Kind {
    Play,
    Prepare,
}

struct Task {
    kind: Kind,
    child: Child,
    /// Abre o jogo quando a preparação acabar.
    depois_joga: bool,
    /// Última linha "PROGRESS n/total" da preparação.
    progress: Arc<Mutex<Option<(u64, u64)>>>,
    /// Some com a tarefa: é como o cuidado com a fila sabe que o jogo fechou.
    /// Só enquanto o jogo está abrindo.
    vigia: Option<crate::Vigia>,
    _aberto: Arc<()>,
}

struct App {
    path: PathBuf,
    console: String,
    game: String,
    /// Limite de quadros do perfil desativado.
    sem_limite: bool,
    medidor: bool,
    gerador: bool,
    /// O nível escolhido, um dos nomes de `DLSS`.
    dlss: String,
    /// O que impede o DLSS neste PC.
    dlss_falta: Option<&'static str>,
    /// VRAM simulada, em GB ("0": desligada).
    simula_vram: String,
    desenvolvedor: bool,
    medidor_ok: bool,
    /// Resizable BAR desligado na placa de vídeo.
    rebar_off: bool,
    screen: Screen,
    task: Option<Task>,
    /// Seletor de pasta aberto em outra thread, para a janela não travar.
    picking: Option<Receiver<Option<PathBuf>>>,
    status: String,
    /// Quantas vezes a preparação foi retomada sozinha.
    retomadas: u8,
    reaberturas: u32,
    /// `VODKA_AUD_13_5=1`: fechar a janela durante a partida.
    recolher: bool,
    /// O jogo abriu: a janela deve fechar agora.
    recolhe: bool,
}

impl App {
    fn game_check(&self) -> Result<String, String> {
        if self.game.is_empty() {
            return Err("Escolha a pasta do jogo.".into());
        }
        let dir = expand_home(&self.game);
        let exe = resolve_game(&dir).map_err(|_| "Executável do jogo não encontrado nessa pasta.".to_string())?;
        let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(match game_title(&exe) {
            Some(title) => format!("{title} ({name})"),
            None => name,
        })
    }

    fn pick(&mut self) {
        let start = Some(expand_home(&self.game)).filter(|p| p.is_dir());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new();
            if let Some(dir) = start {
                dialog = dialog.set_directory(dir);
            }
            let _ = tx.send(dialog.pick_folder());
        });
        self.picking = Some(rx);
    }

    fn poll_pick(&mut self) {
        let Some(rx) = &self.picking else { return };
        let Ok(choice) = rx.try_recv() else { return };
        self.picking = None;
        let Some(dir) = choice else { return };
        self.game = dir.display().to_string();
        match set_config_value(&self.path, "game", &self.game) {
            Ok(()) => self.sem_limite = sem_limite(&self.path).unwrap_or(false),
            Err(e) => self.status = e,
        }
    }

    fn start(&mut self, kind: Kind) {
        self.retomadas = 0;
        self.reaberturas = 0;
        if matches!(kind, Kind::Play) && crate::falta_preparar(&self.path) {
            return self.start_com(Kind::Prepare, true);
        }
        self.start_com(kind, false)
    }

    fn start_com(&mut self, kind: Kind, depois_joga: bool) {
        let mode = match kind {
            Kind::Play => Mode::Play,
            Kind::Prepare => Mode::Prepare(crate::modo_de_preparo(&self.path).into()),
        };
        let mut cmd = match prepared_command(&self.path, &mode) {
            Ok(cmd) => cmd,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(match kind {
            Kind::Prepare => crate::erros_em(&self.path, "preparo-erros.log", self.retomadas > 0),
            // As pilhas de um travamento saem por aqui.
            Kind::Play => crate::erros_em(&self.path, "jogo-erros.log", false),
        });
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => {
                self.status = format!("não consegui iniciar: {e}");
                return;
            }
        };
        // Lê a saída para não travar o processo e para acompanhar o progresso.
        let progress = Arc::new(Mutex::new(None));
        if let Some(out) = child.stdout.take() {
            let progress = Arc::clone(&progress);
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some(rest) = line.trim().strip_prefix("PROGRESS ")
                        && let Some((a, b)) = rest.split_once('/')
                        && let (Ok(a), Ok(b)) = (a.trim().parse(), b.trim().parse())
                    {
                        *progress.lock().unwrap() = Some((a, b));
                    }
                }
            });
        }
        self.status = match kind {
            Kind::Play => "Jogo aberto.".into(),
            Kind::Prepare => "Preparando shaders…".into(),
        };
        let aberto = Arc::new(());
        if let Kind::Play = kind {
            crate::cuida_da_fila(&self.path, &aberto);
        }
        let vigia = crate::Vigia::nova(&self.path, &cmd);
        self.task = Some(Task { kind, child, depois_joga, progress, vigia, _aberto: aberto });
    }

    fn poll_task(&mut self) {
        let Some(task) = &mut self.task else { return };
        match task.child.try_wait() {
            Ok(Some(status)) if status.success() && matches!(task.kind, Kind::Prepare) => {
                let joga = task.depois_joga;
                self.task = None;
                crate::anota_preparado(&self.path);
                self.status = "Shaders prontos.".into();
                if joga {
                    self.start_com(Kind::Play, false);
                }
            }
            // O que já foi feito está no disco: retomar continua de onde parou.
            Ok(Some(status)) if matches!(task.kind, Kind::Prepare) && self.retomadas < 3 => {
                let ate = task.progress.lock().unwrap().map_or(String::new(), |(a, b)| format!(" em {a} de {b}"));
                let joga = task.depois_joga;
                self.task = None;
                crate::anota_parada(&self.path, &format!("a preparação parou{ate}: {status}"));
                self.retomadas += 1;
                self.start_com(Kind::Prepare, joga);
            }
            Ok(Some(status)) => {
                self.status = match (&task.kind, status.success()) {
                    (Kind::Play, true) => "Jogo fechado.".into(),
                    (Kind::Prepare, true) => "Shaders prontos.".into(),
                    (_, false) => format!("Terminou com erro ({status}). Veja o last-run.log no cache."),
                };
                self.task = None;
            }
            Ok(None) => {
                match task.vigia.as_mut().map(|v| v.olha()) {
                    Some(Abertura::Pronto) => {
                        task.vigia = None;
                        self.recolhe = self.recolher && matches!(task.kind, Kind::Play);
                    }
                    Some(Abertura::Travou) => return self.reabre(),
                    _ => {}
                }
                if let Kind::Prepare = task.kind
                    && let Some((a, b)) = *task.progress.lock().unwrap()
                {
                    self.status = format!("Preparando shaders… {a} de {b}");
                }
            }
            Err(e) => {
                self.status = format!("erro ao acompanhar o processo: {e}");
                self.task = None;
            }
        }
    }

    /// Encerra a abertura travada e abre de novo, até [`REABERTURAS`] vezes.
    fn reabre(&mut self) {
        let Some(mut task) = self.task.take() else { return };
        let Some(vigia) = task.vigia.take() else { return };
        if let Err(e) = vigia.encerra(&mut task.child) {
            eprintln!("lancador: {e}");
            self.status = e;
            return;
        }
        if self.reaberturas == REABERTURAS {
            self.status = format!("O jogo travou na abertura {} vezes seguidas; desisti.", REABERTURAS + 1);
            eprintln!("lancador: {}", self.status);
            return;
        }
        self.reaberturas += 1;
        let aviso = format!("O jogo travou na abertura; abrindo de novo ({} de {REABERTURAS}).", self.reaberturas);
        eprintln!("lancador: {aviso}");
        self.start_com(Kind::Play, false);
        if self.task.is_some() {
            self.status = aviso;
        }
    }

    fn main_screen(&mut self, ui: &mut egui::Ui) {
        let busy = self.task.is_some();
        ui.horizontal(|ui| {
            ui.label("Perfil");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!busy, egui::Button::new("Configurar")).clicked() {
                    self.screen = Screen::Settings;
                    self.status.clear();
                }
            });
        });
        ui.add_enabled_ui(!busy, |ui| {
            for (value, label) in PROFILES {
                if ui.radio(self.console == value, label).clicked() && self.console != value {
                    self.console = value.to_string();
                    if let Err(e) = set_config_value(&self.path, "console", value) {
                        self.status = e;
                    }
                }
            }
            ui.add_space(4.0);
            let hint = "Desmarcado: o limite do perfil escolhido, como no console. Marcado: até 120, o máximo que o jogo aceita.";
            if ui.checkbox(&mut self.sem_limite, "Desativar limite de quadros").on_hover_text(hint).changed()
                && let Err(e) = set_sem_limite(&self.path, self.sem_limite)
            {
                self.sem_limite = !self.sem_limite;
                self.status = e;
            }
            let hint = if self.medidor_ok {
                "FPS, CPU, GPU, VRAM, RAM e gráfico de estabilidade. Com a caixa marcada, Shift direito + F12 mostra ou esconde durante o jogo; desmarcada, ele nem é carregado."
            } else {
                "Instale o MangoHud oficial para usar o medidor."
            };
            let check = ui.add_enabled(self.medidor_ok, egui::Checkbox::new(&mut self.medidor, "Carregar o medidor ao jogar (Shift dir. + F12)"));
            if check.on_hover_text(hint).on_disabled_hover_text(hint).changed() {
                let value = if self.medidor { "true" } else { "false" };
                if let Err(e) = set_config_value(&self.path, "medidor", value) {
                    self.status = e;
                }
            }
            let hint = "A placa cria um quadro entre dois do jogo: a imagem fica mais fluida, com um pouco mais de atraso no controle. Rende mais com o limite do perfil ligado. O medidor passa a contar os quadros criados (e, fora das placas NVIDIA, não abre junto).";
            if ui.checkbox(&mut self.gerador, "Gerador de quadros").on_hover_text(hint).changed()
                && let Err(e) = set_config_value(&self.path, "gerador", if self.gerador { "true" } else { "false" })
            {
                self.gerador = !self.gerador;
                self.status = e;
            }
            let hint = "O DLSS da NVIDIA monta a imagem final no lugar do método do jogo. Do DLAA ao Ultra, o jogo desenha cada vez menor: a placa trabalha menos e a imagem perde detalhe. Qualidade desenha no mesmo tamanho de hoje. Vale na próxima vez que o jogo abrir.";
            ui.horizontal(|ui| {
                ui.label("DLSS:").on_hover_text(hint);
                let atual = DLSS.iter().find(|n| self.dlss_falta.is_none() && n.0 == self.dlss).unwrap_or(&DLSS[0]);
                ui.add_enabled_ui(self.dlss_falta.is_none(), |ui| {
                    let caixa = egui::ComboBox::from_id_salt("dlss").width(170.0).selected_text(atual.1).show_ui(ui, |ui| {
                        for (valor, nome) in DLSS {
                            if ui.selectable_label(valor == atual.0, nome).clicked() && valor != atual.0 {
                                match set_config_value(&self.path, "dlss", valor) {
                                    Ok(()) => self.dlss = valor.to_string(),
                                    Err(e) => self.status = e,
                                }
                            }
                        }
                    });
                    caixa.response.on_hover_text(hint).on_disabled_hover_text(self.dlss_falta.unwrap_or(hint));
                });
            });
            let hint = "Para ver como o jogo roda numa placa menor: liga todas as economias de memória, inclusive as que podem mostrar manchas pretas piscando, e limita a VRAM do jogo. O processador e a RAM continuam os deste PC. Para jogar normalmente, deixe em Não.";
            ui.horizontal(|ui| {
                ui.label("Simular placa menor:").on_hover_text(hint);
                for (value, label) in [("0", "Não"), ("8", "8 GB"), ("6", "6 GB")] {
                    if ui.radio(self.simula_vram == value, label).on_hover_text(hint).clicked() && self.simula_vram != value {
                        match set_config_value(&self.path, "simula_vram", value) {
                            Ok(()) => self.simula_vram = value.to_string(),
                            Err(e) => self.status = e,
                        }
                    }
                }
            });
            let hint = "Liga as medições, conferências e sondas usadas para investigar problemas. O jogo fica mais lento e o registro, maior. Para jogar, deixe desmarcada.";
            if ui.checkbox(&mut self.desenvolvedor, "Habilitar modo de desenvolvedor").on_hover_text(hint).changed()
                && let Err(e) = set_config_value(&self.path, "desenvolvedor", if self.desenvolvedor { "true" } else { "false" })
            {
                self.desenvolvedor = !self.desenvolvedor;
                self.status = e;
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let size = egui::vec2(160.0, 34.0);
                if ui.add_sized(size, egui::Button::new("Jogar")).clicked() {
                    self.start(Kind::Play);
                }
                if ui.add_sized(size, egui::Button::new("Preparar shaders")).clicked() {
                    self.start(Kind::Prepare);
                }
            });
        });
        ui.add_space(8.0);
        if self.rebar_off {
            ui.colored_label(
                egui::Color32::from_rgb(230, 150, 90),
                "⚠ Resizable BAR desligado. Ative na BIOS (Above 4G Decoding e Re-Size BAR) para não perder desempenho.",
            );
        }
        ui.label(&self.status);
        if let Some(Task { kind: Kind::Prepare, progress, .. }) = &self.task
            && let Some((a, b)) = *progress.lock().unwrap()
            && b != 0
        {
            let f = a as f32 / b as f32;
            ui.add(egui::ProgressBar::new(f).text(format!("{:.1}%", f * 100.0)));
        }
    }

    fn settings_screen(&mut self, ui: &mut egui::Ui) {
        let check = self.game_check();
        let shown = if self.game.is_empty() { "(nenhuma)".to_string() } else { short(Path::new(&self.game)) };
        ui.label("Pasta do jogo");
        ui.horizontal(|ui| {
            ui.add_sized([250.0, 20.0], egui::Label::new(shown).truncate());
            if ui.add_enabled(self.picking.is_none(), egui::Button::new("Escolher…")).clicked() {
                self.pick();
            }
        });
        let ready = check.is_ok();
        match check {
            Ok(msg) => ui.colored_label(egui::Color32::from_rgb(110, 200, 120), format!("✔ {msg}")),
            Err(msg) => ui.colored_label(egui::Color32::from_rgb(230, 150, 90), msg),
        };
        ui.add_space(6.0);
        if ui.add_enabled(ready, egui::Button::new("Voltar")).clicked() {
            self.screen = Screen::Main;
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }
}

/// Mostra ~ no lugar da pasta do usuário.
fn short(p: &Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && s.starts_with(&home) => format!("~{}", &s[home.len()..]),
        _ => s,
    }
}

struct Janela(Arc<Mutex<App>>);

impl eframe::App for Janela {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut app = self.0.lock().unwrap();
        app.poll_task();
        app.poll_pick();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(4.0);
            match app.screen {
                Screen::Main => app.main_screen(ui),
                Screen::Settings => app.settings_screen(ui),
            }
        });
        if app.picking.is_some() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }
}
