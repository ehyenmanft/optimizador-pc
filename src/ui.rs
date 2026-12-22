use crate::autostart;
use crate::config;
use crate::hardware;
use crate::models::{
    format_gb, format_rate, Backup, HwFacts, Page, ProcessRow, Settings, StartupItem,
    TelemetrySnapshot, APP_VERSION,
};
use crate::processes;
use crate::startup;
use crate::telemetry::TelemetryWorker;
use crate::tray::{AppTray, TrayAction};
use crate::tweaks;
use crate::win32::{self, SingleInstance};
use chrono::Local;
use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect, RichText, Rounding,
    Sense, Stroke, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
};
use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::System;

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let r = ((r as u16 * a as u16 + 127) / 255) as u8;
    let g = ((g as u16 * a as u16 + 127) / 255) as u8;
    let b = ((b as u16 * a as u16 + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(r, g, b, a)
}

// True frosted glass dark palette (translucent so Win32 blur-behind wallpaper shows softly through!)
const BG_DARK: Color32 = rgba(10, 14, 20, 168);
const BG_SIDEBAR: Color32 = rgba(12, 17, 26, 188);
const BG_LOG: Color32 = rgba(9, 13, 19, 182);
const CARD_BG: Color32 = rgba(22, 29, 42, 148);
const CARD_BORDER: Color32 = rgba(255, 255, 255, 36);
const DIVIDER: Color32 = rgba(255, 255, 255, 24);
const GLASS_BTN_BG: Color32 = rgba(255, 255, 255, 22);
const GLASS_BTN_HOVER: Color32 = rgba(255, 255, 255, 38);
const GLASS_BTN_BORDER: Color32 = rgba(255, 255, 255, 42);
const TRACK_BG: Color32 = rgba(255, 255, 255, 30);
const SWITCH_OFF_BG: Color32 = rgba(255, 255, 255, 48);
const SWITCH_OFF_DISABLED: Color32 = rgba(255, 255, 255, 22);
const NAV_HOVER_BG: Color32 = rgba(255, 255, 255, 18);

const ACCENT: Color32 = Color32::from_rgb(118, 185, 0);
const ACCENT_BRIGHT: Color32 = Color32::from_rgb(154, 224, 34);
const ACCENT_TINT: Color32 = rgba(118, 185, 0, 38);
const ACCENT_BORDER: Color32 = rgba(118, 185, 0, 140);

const TEXT_PRI: Color32 = Color32::from_rgb(240, 244, 250);
const TEXT_NAV: Color32 = Color32::from_rgb(201, 209, 219);
const TEXT_SEC: Color32 = Color32::from_rgb(154, 164, 178);
const TEXT_MUTED: Color32 = Color32::from_rgb(94, 104, 120);

const PIE_CPU: Color32 = Color32::from_rgb(118, 185, 0);
const PIE_RAM: Color32 = Color32::from_rgb(56, 189, 248);
const PIE_GPU: Color32 = Color32::from_rgb(167, 139, 250);
const PIE_TEMP: Color32 = Color32::from_rgb(245, 158, 11);
const PIE_DISK: Color32 = Color32::from_rgb(20, 184, 166);
const PIE_WARN: Color32 = Color32::from_rgb(245, 158, 11);
const PIE_ALERT: Color32 = Color32::from_rgb(239, 68, 68);
const PIE_TRACK: Color32 = rgba(255, 255, 255, 36);
const PIE_INNER_BG: Color32 = rgba(0, 0, 0, 56);

const WIDGET_BG: Color32 = Color32::from_rgb(16, 22, 32);
const WIDGET_BORDER: Color32 = rgba(255, 255, 255, 38);

enum BgMsg {
    Log(String),
    HwReady(HwFacts),
    AudioReady(String),
    PurgeDone(Result<u64, u32>, bool),
}

pub struct OptimizerApp {
    instance: Option<SingleInstance>,
    tray: Option<AppTray>,
    telemetry: TelemetryWorker,
    settings: Settings,
    backup: Backup,
    hw: Option<HwFacts>,
    page: Page,
    opt_selected: Vec<bool>,
    turbo_on: bool,
    turbo_prev_scheme: Option<String>,
    turbo_by_game: bool,
    boosted_pids: HashMap<u32, String>,
    sys: System,
    proc_rows: Vec<ProcessRow>,
    proc_selected: HashSet<u32>,
    startup_items: Vec<StartupItem>,
    startup_selected: HashSet<usize>,
    startup_loaded: bool,
    game_input: String,
    game_selected: HashSet<usize>,
    audio_report: String,
    audio_loaded: bool,
    volume_pct: f32,
    muted: bool,
    audio_ok: bool,
    autostart_on: bool,
    logs: Vec<String>,
    bg_tx: Sender<BgMsg>,
    bg_rx: Receiver<BgMsg>,
    last_game_check: Instant,
    last_tray_tip: Instant,
    last_tray_tip_text: String,
    widget_minimized: bool,
    widget_resize_pending: bool,
    widget_purge_busy: bool,
    widget_purge_label: String,
    widget_purge_until: Option<Instant>,
    exiting: bool,
    hidden_to_tray: bool,
    glass_applied: bool,
    widget_overlay_applied: bool,
}

impl OptimizerApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        instance: Option<SingleInstance>,
        start_minimized: bool,
    ) -> Self {
        Self::setup_fonts(&cc.egui_ctx);
        Self::setup_style(&cc.egui_ctx);

        let settings = config::load_settings();
        let backup = config::load_backup();
        let tray = AppTray::new(settings.widget, cc.egui_ctx.clone()).ok();
        let telemetry = TelemetryWorker::start();
        let (bg_tx, bg_rx) = mpsc::channel();

        let (volume_pct, muted, audio_ok) = match win32::get_master_volume() {
            Ok((v, m)) => ((v * 100.0).round(), m, true),
            Err(_) => (0.0, false, false),
        };

        let mut app = Self {
            instance,
            tray,
            telemetry,
            settings,
            backup,
            hw: None,
            page: Page::Panel,
            opt_selected: tweaks::OPT_DEFS.iter().map(|_| true).collect(),
            turbo_on: false,
            turbo_prev_scheme: None,
            turbo_by_game: false,
            boosted_pids: HashMap::new(),
            sys: System::new(),
            proc_rows: Vec::new(),
            proc_selected: HashSet::new(),
            startup_items: Vec::new(),
            startup_selected: HashSet::new(),
            startup_loaded: false,
            game_input: String::new(),
            game_selected: HashSet::new(),
            audio_report: String::new(),
            audio_loaded: false,
            volume_pct,
            muted,
            audio_ok,
            autostart_on: autostart::is_autostart_enabled(),
            logs: Vec::new(),
            bg_tx,
            bg_rx,
            last_game_check: Instant::now(),
            last_tray_tip: Instant::now(),
            last_tray_tip_text: String::new(),
            widget_minimized: false,
            widget_resize_pending: false,
            widget_purge_busy: false,
            widget_purge_label: "Liberar".to_string(),
            widget_purge_until: None,
            exiting: false,
            hidden_to_tray: start_minimized,
            glass_applied: false,
            widget_overlay_applied: false,
        };

        app.log(format!("Optimizador PC {APP_VERSION} iniciado."));
        app.refresh_hardware_async();

        if start_minimized {
            cc.egui_ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            app.log("Iniciado minimizado.");
        }

        app
    }

    fn setup_fonts(ctx: &egui::Context) {
        let mut fonts = FontDefinitions::default();
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            fonts
                .font_data
                .insert("segoe_ui".to_owned(), FontData::from_owned(bytes));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
        }
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
            fonts
                .font_data
                .insert("consolas".to_owned(), FontData::from_owned(bytes));
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "consolas".to_owned());
        }
        ctx.set_fonts(fonts);
    }

    fn setup_style(ctx: &egui::Context) {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_DARK;
        visuals.window_fill = CARD_BG;
        visuals.window_stroke = Stroke::new(1.0_f32, CARD_BORDER);
        visuals.window_rounding = Rounding::same(12.0);
        visuals.extreme_bg_color = Color32::from_rgba_unmultiplied(10, 14, 20, 220);
        visuals.faint_bg_color = Color32::from_rgba_unmultiplied(255, 255, 255, 10);
        visuals.override_text_color = Some(TEXT_PRI);

        visuals.widgets.noninteractive.bg_fill = CARD_BG;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, DIVIDER);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRI);
        visuals.widgets.noninteractive.rounding = Rounding::same(8.0);

        visuals.widgets.inactive.bg_fill = GLASS_BTN_BG;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, GLASS_BTN_BORDER);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRI);
        visuals.widgets.inactive.rounding = Rounding::same(8.0);

        visuals.widgets.hovered.bg_fill = GLASS_BTN_HOVER;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 68));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.widgets.hovered.rounding = Rounding::same(8.0);

        visuals.widgets.active.bg_fill = ACCENT;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::BLACK);
        visuals.widgets.active.rounding = Rounding::same(8.0);

        visuals.selection.bg_fill = ACCENT_TINT;
        visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        ctx.set_visuals(visuals);
    }

    // --- Vector icon helpers (zero missing-glyph boxes!) ---
    fn paint_bolt(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
        let s = radius / 12.0;
        let pts = vec![
            Pos2::new(center.x + 2.0 * s, center.y - 10.0 * s),
            Pos2::new(center.x - 6.0 * s, center.y + 1.5 * s),
            Pos2::new(center.x - 0.5 * s, center.y + 1.5 * s),
            Pos2::new(center.x - 2.0 * s, center.y + 10.0 * s),
            Pos2::new(center.x + 6.0 * s, center.y - 1.5 * s),
            Pos2::new(center.x + 0.5 * s, center.y - 1.5 * s),
        ];
        painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    }

    fn widget_icon_button(ui: &mut egui::Ui, tooltip: &str, draw: impl FnOnce(&egui::Painter, Pos2, Color32)) -> bool {
        let size = Vec2::new(24.0, 20.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(
                rect,
                Rounding::same(5.0),
                Color32::from_rgba_unmultiplied(255, 255, 255, 36),
            );
        }
        let col = if resp.hovered() { TEXT_PRI } else { TEXT_SEC };
        draw(ui.painter(), rect.center(), col);
        resp.on_hover_text(tooltip).clicked()
    }

    fn paint_down_arrow(painter: &egui::Painter, center: Pos2, color: Color32) {
        let stroke = Stroke::new(1.4_f32, color);
        painter.line_segment([Pos2::new(center.x, center.y - 4.0), Pos2::new(center.x, center.y + 3.5)], stroke);
        painter.line_segment([Pos2::new(center.x - 3.0, center.y + 1.0), Pos2::new(center.x, center.y + 4.0)], stroke);
        painter.line_segment([Pos2::new(center.x + 3.0, center.y + 1.0), Pos2::new(center.x, center.y + 4.0)], stroke);
    }

    fn log(&mut self, msg: impl Into<String>) {
        let ts = Local::now().format("%H:%M:%S");
        self.logs.push(format!("[{ts}] {}", msg.into()));
        if self.logs.len() > 250 {
            let drain = self.logs.len() - 250;
            self.logs.drain(0..drain);
        }
    }

    fn save_settings(&mut self) {
        if let Err(e) = config::save_settings(&self.settings) {
            self.log(format!("No se pudieron guardar los ajustes: {e}"));
        }
    }

    fn refresh_hardware_async(&mut self) {
        let tx = self.bg_tx.clone();
        self.log("Analizando hardware del equipo...");
        thread::spawn(move || {
            let hw = hardware::analyze_hardware();
            let _ = tx.send(BgMsg::HwReady(hw));
        });
    }

    fn refresh_audio_async(&mut self) {
        let tx = self.bg_tx.clone();
        thread::spawn(move || {
            let rep = hardware::get_audio_report();
            let _ = tx.send(BgMsg::AudioReady(rep));
        });
        if let Ok((v, m)) = win32::get_master_volume() {
            self.volume_pct = (v * 100.0).round();
            self.muted = m;
            self.audio_ok = true;
        }
    }

    fn trigger_purge(&mut self, from_widget: bool) {
        if from_widget {
            if self.widget_purge_busy {
                return;
            }
            self.widget_purge_busy = true;
            self.widget_purge_label = "Liberando".to_string();
        }
        let tx = self.bg_tx.clone();
        thread::spawn(move || {
            let res = win32::purge_standby_memory();
            let _ = tx.send(BgMsg::PurgeDone(res, from_widget));
        });
    }

    fn trigger_clean_temp(&mut self) {
        let tx = self.bg_tx.clone();
        self.log("Limpiando archivos temporales...");
        thread::spawn(move || {
            let msg = tweaks::clear_temp_files();
            let _ = tx.send(BgMsg::Log(msg));
        });
    }

    fn enable_turbo(&mut self) {
        if self.turbo_on {
            return;
        }
        self.turbo_prev_scheme = tweaks::get_active_scheme_guid();
        let msg = tweaks::enable_performance_plan();
        self.log(msg);
        self.trigger_purge(false);
        self.turbo_on = true;
        if let Some(ref t) = self.tray {
            t.set_turbo(true);
        }
        self.log("Modo Turbo ACTIVADO.");
    }

    fn disable_turbo(&mut self) {
        if !self.turbo_on {
            return;
        }
        if let Some(prev) = self.turbo_prev_scheme.take() {
            let _ = tweaks::set_power_scheme(&prev);
        }
        self.turbo_on = false;
        self.turbo_by_game = false;
        if let Some(ref t) = self.tray {
            t.set_turbo(false);
        }
        self.log("Modo Turbo desactivado: plan de energía anterior restaurado.");
    }

    fn add_game(&mut self, raw: &str) {
        let mut s = raw.trim().to_string();
        if s.is_empty() {
            return;
        }
        if let Some(fname) = std::path::Path::new(&s).file_name() {
            s = fname.to_string_lossy().to_string();
        }
        if !s.to_lowercase().ends_with(".exe") {
            s.push_str(".exe");
        }
        if self.settings.games.iter().any(|g| g.eq_ignore_ascii_case(&s)) {
            self.log(format!("{s} ya está en tu lista."));
            return;
        }
        self.settings.games.push(s.clone());
        self.save_settings();
        self.log(format!("Juego añadido: {s}"));
    }

    fn show_main(&mut self, ctx: &egui::Context) {
        self.hidden_to_tray = false;
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    fn exit_app(&mut self, ctx: &egui::Context) {
        self.exiting = true;
        win32::hide_window_by_title("Widget Optimizador PC");
        win32::hide_window_by_title("Optimizador PC");
        self.disable_turbo();
        self.telemetry.stop();
        self.tray = None;
        self.save_settings();
        ctx.send_viewport_cmd(ViewportCommand::Close);
        std::process::exit(0);
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgMsg::Log(line) => self.log(line),
                BgMsg::HwReady(hw) => {
                    for (i, def) in tweaks::OPT_DEFS.iter().enumerate() {
                        if def.requires_hags && !hw.hags_supported {
                            self.opt_selected[i] = false;
                        }
                    }
                    self.hw = Some(hw);
                    self.log("Análisis completo. Recomendado: crea un punto de restauración antes de aplicar ajustes.");
                }
                BgMsg::AudioReady(rep) => {
                    self.audio_report = rep;
                    self.audio_loaded = true;
                }
                BgMsg::PurgeDone(res, from_widget) => {
                    match res {
                        Ok(freed) => {
                            let mb = freed as f64 / (1024.0 * 1024.0);
                            self.log(format!("Memoria en espera liberada: {mb:.0} MB pasaron a memoria libre."));
                            if from_widget {
                                self.widget_purge_label = format!("+{}", format_gb(freed));
                            }
                        }
                        Err(code) => {
                            self.log(format!("No se pudo liberar memoria en espera (código 0x{code:X})."));
                            if from_widget {
                                self.widget_purge_label = "Error".to_string();
                            }
                        }
                    }
                    if from_widget {
                        self.widget_purge_busy = false;
                        self.widget_purge_until = Some(Instant::now() + Duration::from_secs(4));
                    }
                }
            }
        }

        if let Some(until) = self.widget_purge_until {
            if Instant::now() >= until {
                self.widget_purge_label = "Liberar".to_string();
                self.widget_purge_until = None;
            }
        }

        if let Some(ref inst) = self.instance {
            if inst.poll_show_request() {
                self.show_main(ctx);
            }
        }

        let actions: Vec<TrayAction> = if let Some(ref tray) = self.tray {
            let mut v = Vec::new();
            while let Some(a) = tray.poll_event() {
                v.push(a);
            }
            v
        } else {
            Vec::new()
        };
        for act in actions {
            match act {
                TrayAction::Open => self.show_main(ctx),
                TrayAction::ToggleTurbo => {
                    if self.turbo_on {
                        self.disable_turbo();
                    } else {
                        self.enable_turbo();
                    }
                }
                TrayAction::ToggleWidget => {
                    let next = !self.settings.widget;
                    self.settings.widget = next;
                    if let Some(ref t) = self.tray {
                        t.set_widget(next);
                    }
                    self.save_settings();
                }
                TrayAction::PurgeRam => self.trigger_purge(false),
                TrayAction::ClearTemp => self.trigger_clean_temp(),
                TrayAction::MaxVolume => {
                    let _ = win32::set_master_mute(false);
                    let _ = win32::set_master_volume(1.0);
                    self.volume_pct = 100.0;
                    self.muted = false;
                    self.log("Volumen del altavoz al 100%.");
                }
                TrayAction::ToggleMute => {
                    self.muted = !self.muted;
                    let _ = win32::set_master_mute(self.muted);
                }
                TrayAction::Exit => self.exit_app(ctx),
            }
        }

        if self.last_tray_tip.elapsed() >= Duration::from_secs(2) {
            self.last_tray_tip = Instant::now();
            if let Ok(snap) = self.telemetry.snapshot.lock() {
                let mut tip = format!("Optimizador PC - CPU {:.0}% - RAM {:.0}%", snap.cpu_pct, snap.ram_pct);
                if self.turbo_on {
                    tip.push_str(" - TURBO");
                }
                if tip != self.last_tray_tip_text {
                    self.last_tray_tip_text = tip.clone();
                    if let Some(ref t) = self.tray {
                        t.set_tooltip(&tip);
                    }
                }
            }
        }

        if self.last_game_check.elapsed() >= Duration::from_secs(4) {
            self.last_game_check = Instant::now();
            let running = processes::find_running_games(&mut self.sys, &self.settings.games);
            let alive_pids: HashSet<u32> = running.iter().map(|(pid, _)| *pid).collect();
            for (pid, name) in &running {
                if self.boosted_pids.contains_key(pid) {
                    continue;
                }
                self.boosted_pids.insert(*pid, name.clone());
                let mut msg = format!("Juego detectado: {name}.");
                if self.settings.auto_priority {
                    if win32::set_process_high_priority(*pid).is_ok() {
                        msg.push_str(" Prioridad alta aplicada.");
                    } else {
                        msg.push_str(" No se pudo subir su prioridad.");
                    }
                }
                if self.settings.auto_turbo && !self.turbo_on {
                    self.enable_turbo();
                    self.turbo_by_game = true;
                    msg.push_str(" Modo Turbo activado.");
                }
                self.log(msg);
            }
            self.boosted_pids.retain(|pid, _| alive_pids.contains(pid));
            if running.is_empty() && self.turbo_by_game {
                self.disable_turbo();
            }
        }
    }

    fn toggle_switch(ui: &mut egui::Ui, value: &mut bool, enabled: bool) -> bool {
        let desired = Vec2::new(40.0, 22.0);
        let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
        if !enabled {
            resp = resp.on_disabled_hover_text("No disponible");
        }
        let clicked = enabled && resp.clicked();
        if clicked {
            *value = !*value;
            resp.mark_changed();
        }
        let bg = if *value {
            if enabled {
                ACCENT
            } else {
                ACCENT.linear_multiply(0.45)
            }
        } else if enabled {
            SWITCH_OFF_BG
        } else {
            SWITCH_OFF_DISABLED
        };
        let border = if *value {
            ACCENT_BORDER
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 40)
        };
        let painter = ui.painter();
        painter.rect_filled(rect, Rounding::same(11.0), bg);
        painter.rect_stroke(rect, Rounding::same(11.0), Stroke::new(1.0_f32, border));
        let cx = if *value {
            rect.right() - 11.0
        } else {
            rect.left() + 11.0
        };
        let knob_color = if *value { Color32::BLACK } else { Color32::WHITE };
        painter.circle_filled(Pos2::new(cx, rect.center().y), 7.5, knob_color);
        clicked
    }

    fn accent_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
        ui.add(
            egui::Button::new(RichText::new(label).color(Color32::BLACK).size(13.0).strong())
                .fill(ACCENT)
                .stroke(Stroke::new(1.0_f32, ACCENT_BRIGHT))
                .rounding(Rounding::same(9.0))
                .min_size(Vec2::new(0.0, 34.0)),
        )
    }

    fn glass_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
        ui.add(
            egui::Button::new(RichText::new(label).color(TEXT_PRI).size(12.5))
                .fill(GLASS_BTN_BG)
                .stroke(Stroke::new(1.0_f32, GLASS_BTN_BORDER))
                .rounding(Rounding::same(9.0))
                .min_size(Vec2::new(0.0, 34.0)),
        )
    }

    fn card<R>(
        ui: &mut egui::Ui,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R> {
        egui::Frame::none()
            .fill(CARD_BG)
            .stroke(Stroke::new(1.0_f32, CARD_BORDER))
            .rounding(Rounding::same(14.0))
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, add_contents)
    }

    fn draw_pie(
        ui: &mut egui::Ui,
        pct: Option<f32>,
        label_val: &str,
        title: &str,
        base_color: Color32,
        warn_at: f32,
        alert_at: f32,
    ) -> egui::Response {
        let size = Vec2::new(48.0, 48.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        let p = ui.painter();
        let center = rect.center();
        let radius = 19.5;

        // Concentric glass ring track
        p.circle_filled(center, radius, PIE_INNER_BG);
        p.circle_stroke(center, radius, Stroke::new(5.5_f32, PIE_TRACK));

        if let Some(raw) = pct {
            if raw >= 1.0 {
                let v = raw.clamp(1.0, 100.0);
                let color = if v >= alert_at {
                    PIE_ALERT
                } else if v >= warn_at {
                    PIE_WARN
                } else {
                    base_color
                };
                let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 52);
                let sweep = (v / 100.0) * TAU;
                let steps = ((sweep / TAU) * 56.0).ceil().max(4.0) as usize;
                let start = -std::f32::consts::FRAC_PI_2;
                let mut arc_pts = Vec::with_capacity(steps + 1);
                let mut mesh = egui::Mesh::default();
                let c_idx = mesh.vertices.len() as u32;
                mesh.colored_vertex(center, fill);
                for i in 0..=steps {
                    let a = start + sweep * (i as f32 / steps as f32);
                    let ax = center.x + radius * a.cos();
                    let ay = center.y + radius * a.sin();
                    arc_pts.push(Pos2::new(ax, ay));
                    let fx = center.x + (radius - 3.0) * a.cos();
                    let fy = center.y + (radius - 3.0) * a.sin();
                    mesh.colored_vertex(Pos2::new(fx, fy), fill);
                    if i > 0 {
                        mesh.add_triangle(c_idx, c_idx + i as u32, c_idx + i as u32 + 1);
                    }
                }
                p.add(egui::Shape::mesh(mesh));
                p.add(egui::Shape::line(arc_pts, Stroke::new(5.5_f32, color)));
            }
        }

        p.text(
            center,
            egui::Align2::CENTER_CENTER,
            label_val,
            FontId::proportional(10.5),
            TEXT_PRI,
        );
        ui.label(RichText::new(title).size(9.5).color(TEXT_SEC).strong());
        resp
    }

    fn show_widget_viewport(&mut self, ctx: &egui::Context, snap: &TelemetrySnapshot) {
        if !self.settings.widget {
            return;
        }
        let w_size = if self.widget_minimized {
            Vec2::new(206.0, 38.0)
        } else {
            Vec2::new(112.0, 512.0)
        };
        let mut builder = ViewportBuilder::default()
            .with_title("Widget Optimizador PC")
            .with_inner_size(w_size)
            .with_decorations(false)
            .with_transparent(false)
            .with_always_on_top()
            .with_resizable(false)
            .with_taskbar(false);

        // Set initial position ONLY once when the viewport is first created!
        // Passing with_position every frame creates an oscillation/tremble loop with outer_rect.
        if !self.widget_overlay_applied {
            if let (Some(x), Some(y)) = (self.settings.widget_x, self.settings.widget_y) {
                builder = builder.with_position(Pos2::new(x, y));
            }
        }

        let vp_id = ViewportId::from_hash_of("optimizador_widget");
        let need_resize = self.widget_resize_pending;
        let mut apply_overlay_after = false;
        ctx.show_viewport_immediate(vp_id, builder, |wctx, _class| {
            if wctx.input(|i| i.viewport().close_requested()) {
                self.exit_app(ctx);
                return;
            }
            if need_resize {
                wctx.send_viewport_cmd(ViewportCommand::InnerSize(w_size));
                self.widget_resize_pending = false;
            }

            // Paint solid widget background across the entire viewport rect (zero black strip)
            let full_rect = wctx.screen_rect();
            wctx.layer_painter(egui::LayerId::background()).rect_filled(
                full_rect,
                Rounding::ZERO,
                WIDGET_BG,
            );

            // Clean borderless panel matching DWM rounded corners (no black triangles, no ghost titlebar)
            let panel_frame = egui::Frame::none()
                .fill(WIDGET_BG)
                .stroke(Stroke::new(1.0_f32, WIDGET_BORDER))
                .rounding(Rounding::ZERO)
                .inner_margin(egui::Margin::symmetric(8.0, 6.0));

            egui::CentralPanel::default()
                .frame(panel_frame)
                .show(wctx, |ui| {
                    if !self.widget_overlay_applied {
                        self.widget_overlay_applied = true;
                        apply_overlay_after = true;
                    }
                    // Top bar with crisp vector buttons
                    ui.horizontal(|ui| {
                        if self.widget_minimized {
                            ui.label(
                                RichText::new(format!(
                                    "CPU {:.0}% · RAM {:.0}%",
                                    snap.cpu_pct, snap.ram_pct
                                ))
                                .size(10.5)
                                .color(Color32::from_rgb(183, 240, 81))
                                .strong(),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            // Close button (X)
                            if Self::widget_icon_button(
                                ui,
                                "Cerrar widget (vuelve desde la bandeja)",
                                |p, c, col| {
                                    let st = Stroke::new(1.4_f32, col);
                                    p.line_segment([Pos2::new(c.x - 4.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y + 4.0)], st);
                                    p.line_segment([Pos2::new(c.x + 4.0, c.y - 4.0), Pos2::new(c.x - 4.0, c.y + 4.0)], st);
                                },
                            ) {
                                self.settings.widget = false;
                                if let Some(ref t) = self.tray {
                                    t.set_widget(false);
                                }
                                self.save_settings();
                            }
                            // Minimize / Restore button
                            let is_min = self.widget_minimized;
                            if Self::widget_icon_button(
                                ui,
                                if is_min { "Restaurar" } else { "Minimizar" },
                                |p, c, col| {
                                    let st = Stroke::new(1.3_f32, col);
                                    if is_min {
                                        p.rect_stroke(Rect::from_center_size(c, Vec2::new(8.0, 8.0)), Rounding::same(1.0), st);
                                    } else {
                                        p.line_segment([Pos2::new(c.x - 4.5, c.y + 1.0), Pos2::new(c.x + 4.5, c.y + 1.0)], st);
                                    }
                                },
                            ) {
                                self.widget_minimized = !self.widget_minimized;
                                self.widget_resize_pending = true;
                            }
                            // Open main panel button
                            if Self::widget_icon_button(
                                ui,
                                "Abrir panel principal",
                                |p, c, col| {
                                    let st = Stroke::new(1.3_f32, col);
                                    p.rect_stroke(Rect::from_center_size(Pos2::new(c.x - 0.5, c.y + 0.5), Vec2::new(8.0, 8.0)), Rounding::same(1.0), st);
                                    p.line_segment([Pos2::new(c.x - 1.0, c.y + 1.0), Pos2::new(c.x + 4.5, c.y - 4.5)], st);
                                    p.line_segment([Pos2::new(c.x + 1.0, c.y - 4.5), Pos2::new(c.x + 4.5, c.y - 4.5)], st);
                                    p.line_segment([Pos2::new(c.x + 4.5, c.y - 4.5), Pos2::new(c.x + 4.5, c.y - 1.0)], st);
                                },
                            ) {
                                self.show_main(ctx);
                            }
                        });
                    });

                    // Drag widget smoothly using drag_started (never spams StartDrag every frame!)
                    let drag_resp = ui.interact(
                        ui.max_rect(),
                        egui::Id::new("widget_bg_drag"),
                        Sense::drag(),
                    );
                    if drag_resp.drag_started() {
                        wctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }

                    if !self.widget_minimized {
                        ui.add_space(2.0);
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            Self::draw_pie(ui, Some(snap.cpu_pct), &format!("{:.0}%", snap.cpu_pct), "CPU", PIE_CPU, 78.0, 90.0);
                            ui.add_space(3.0);
                            Self::draw_pie(ui, Some(snap.ram_pct), &format!("{:.0}%", snap.ram_pct), "RAM", PIE_RAM, 80.0, 92.0);
                            ui.add_space(3.0);
                            let gpu_lbl = snap.gpu_pct.map(|g| format!("{g:.0}%")).unwrap_or_else(|| "N/D".to_string());
                            Self::draw_pie(ui, snap.gpu_pct, &gpu_lbl, "GPU", PIE_GPU, 80.0, 92.0)
                                .on_hover_text(format!("Memoria GPU: {}", format_gb(snap.gpu_mem_bytes)));
                            ui.add_space(3.0);
                            let tmp_lbl = snap.temp_c.map(|t| format!("{t:.0}°C")).unwrap_or_else(|| "N/D".to_string());
                            let tmp_tip = if snap.temp_c.is_some() {
                                format!("Fuente: {}", snap.temp_source)
                            } else {
                                "Sensor no expuesto por el hardware".to_string()
                            };
                            Self::draw_pie(ui, snap.temp_c, &tmp_lbl, "TEMP", PIE_TEMP, 72.0, 84.0)
                                .on_hover_text(tmp_tip);
                            ui.add_space(3.0);
                            let disk_lbl = if snap.disk_total_bytes > 0 {
                                format!("{:.0}%", snap.disk_pct)
                            } else {
                                "--%".to_string()
                            };
                            let disk_pct = if snap.disk_total_bytes > 0 { Some(snap.disk_pct) } else { None };
                            Self::draw_pie(ui, disk_pct, &disk_lbl, "DISCOS", PIE_DISK, 80.0, 90.0)
                                .on_hover_text(&snap.disks_summary);

                            ui.add_space(4.0);
                            let (sep_r, _) = ui.allocate_exact_size(Vec2::new(72.0, 1.0), Sense::hover());
                            ui.painter().rect_filled(sep_r, Rounding::ZERO, DIVIDER);
                            ui.add_space(3.0);

                            // Compact network rate with vector down arrow
                            let rate_str = format_rate(snap.net_down_bps);
                            let net_resp = ui.horizontal(|ui| {
                                ui.add_space(10.0);
                                let (ar, _) = ui.allocate_exact_size(Vec2::new(10.0, 12.0), Sense::hover());
                                Self::paint_down_arrow(ui.painter(), ar.center(), TEXT_SEC);
                                ui.label(RichText::new(&rate_str).size(9.5).color(TEXT_SEC));
                            }).response;
                            net_resp.on_hover_text(format!(
                                "Descarga: {} · Subida: {}",
                                format_rate(snap.net_down_bps),
                                format_rate(snap.net_up_bps)
                            ));

                            ui.add_space(4.0);

                            // Pulsing green RAM purge button with vector lightning bolt
                            let btn_size = Vec2::new(36.0, 36.0);
                            let (brect, bresp) = ui.allocate_exact_size(btn_size, Sense::click());
                            let bp = ui.painter();
                            bp.circle_filled(brect.center(), 17.0, Color32::from_rgb(11, 14, 20));
                            bp.circle_stroke(brect.center(), 17.0, Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 58)));
                            let cap_r = if self.widget_purge_busy || bresp.is_pointer_button_down_on() {
                                12.0
                            } else {
                                13.5
                            };
                            let cap_col = if bresp.hovered() {
                                ACCENT_BRIGHT
                            } else {
                                ACCENT
                            };
                            bp.circle_filled(brect.center(), cap_r, cap_col);
                            Self::paint_bolt(bp, brect.center(), 8.0, Color32::from_rgb(14, 20, 6));
                            if bresp.on_hover_text("Liberar RAM caché (memoria en espera)").clicked() {
                                self.trigger_purge(true);
                            }
                            ui.add_space(2.0);
                            ui.label(RichText::new(&self.widget_purge_label).size(9.5).color(TEXT_SEC));
                        });
                    }
                });

            // Only save position once when pointer is released after dragging (never every frame!)
            if wctx.input(|i| i.pointer.any_released()) {
                if let Some(outer) = wctx.input(|i| i.viewport().outer_rect) {
                    let p = outer.min;
                    let changed = self
                        .settings
                        .widget_x
                        .map(|x| (x - p.x).abs() > 4.0)
                        .unwrap_or(true)
                        || self
                            .settings
                            .widget_y
                            .map(|y| (y - p.y).abs() > 4.0)
                            .unwrap_or(true);
                    if changed && p.x > -4000.0 && p.y > -4000.0 {
                        self.settings.widget_x = Some(p.x);
                        self.settings.widget_y = Some(p.y);
                        let _ = config::save_settings(&self.settings);
                    }
                }
            }
        });
        if apply_overlay_after {
            win32::make_widget_overlay_by_title("Widget Optimizador PC");
        }
    }

    fn metric_card(ui: &mut egui::Ui, title: &str, big: &str, pct: f32, sub: &str, alert: bool) {
        Self::card(ui, |ui| {
            ui.set_min_height(104.0);
            ui.label(RichText::new(title).size(11.0).color(TEXT_SEC).strong());
            ui.add_space(4.0);
            ui.label(RichText::new(big).size(26.0).color(TEXT_PRI).strong());
            ui.add_space(8.0);
            let bar_col = if alert { PIE_ALERT } else { ACCENT };
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
            ui.painter().rect_filled(rect, Rounding::same(3.0), TRACK_BG);
            let fill_w = (rect.width() * (pct.clamp(0.0, 100.0) / 100.0)).max(0.0);
            if fill_w > 0.5 {
                let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
                ui.painter().rect_filled(fill_rect, Rounding::same(3.0), bar_col);
            }
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(sub).size(11.0).color(TEXT_SEC)).truncate());
        });
    }

    fn page_panel(&mut self, ui: &mut egui::Ui, snap: &TelemetrySnapshot) {
        ui.label(RichText::new("Panel").size(22.0).color(TEXT_PRI).strong());
        ui.label(RichText::new("Estado del equipo en tiempo real y acciones rápidas.").size(12.5).color(TEXT_SEC));
        ui.add_space(14.0);

        let hw_cpu = self
            .hw
            .as_ref()
            .map(|h| {
                let short = h.cpu_desc.replace("núcleos", "C").replace("hilos", "T");
                format!("{} · {}", h.cpu_name, short)
            })
            .unwrap_or_else(|| "Analizando CPU...".to_string());
        let hw_gpu = self
            .hw
            .as_ref()
            .map(|h| h.gpu_name.clone())
            .unwrap_or_else(|| "Analizando GPU...".to_string());
        let is_hdd = self.hw.as_ref().map(|h| h.sys_hdd).unwrap_or(false);

        ui.columns(4, |cols| {
            Self::metric_card(&mut cols[0], "CPU", &format!("{:.0}%", snap.cpu_pct), snap.cpu_pct, &hw_cpu, snap.cpu_pct >= 90.0);
            let ram_sub = if snap.ram_total_bytes > 0 {
                format!("{} de {} en uso", format_gb(snap.ram_used_bytes), format_gb(snap.ram_total_bytes))
            } else {
                String::new()
            };
            Self::metric_card(&mut cols[1], "MEMORIA RAM", &format!("{:.0}%", snap.ram_pct), snap.ram_pct, &ram_sub, snap.ram_pct >= 92.0);
            let gpu_big = snap.gpu_pct.map(|g| format!("{g:.0}%")).unwrap_or_else(|| "N/D".to_string());
            let gpu_sub = if snap.gpu_mem_bytes > 0 {
                format!("Mem: {} · {hw_gpu}", format_gb(snap.gpu_mem_bytes))
            } else {
                hw_gpu.clone()
            };
            Self::metric_card(&mut cols[2], "GPU", &gpu_big, snap.gpu_pct.unwrap_or(0.0), &gpu_sub, snap.gpu_pct.unwrap_or(0.0) >= 92.0);
            let disk_big = if snap.disk_total_bytes > 0 {
                format_gb(snap.disk_free_bytes)
            } else {
                "--".to_string()
            };
            let kind = if is_hdd { "HDD" } else { "SSD" };
            let disk_sub = format!("libres ({kind}) · {:.0}% usado", snap.disk_pct);
            Self::metric_card(&mut cols[3], "DISCO DEL SISTEMA", &disk_big, snap.disk_pct, &disk_sub, snap.disk_pct >= 90.0);
        });

        ui.add_space(12.0);
        let row_min_h = 162.0;
        ui.columns(2, |cols| {
            Self::card(&mut cols[0], |ui| {
                ui.set_min_height(row_min_h);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Modo Turbo").size(16.0).color(TEXT_PRI).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut state = self.turbo_on;
                        if Self::toggle_switch(ui, &mut state, true) {
                            if state {
                                self.enable_turbo();
                            } else {
                                self.disable_turbo();
                            }
                        }
                    });
                });
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Activa el plan de energía de máximo rendimiento y libera la memoria en espera. Al desactivarlo vuelve tu plan anterior. Se activa solo cuando abres un juego de tu lista.",
                    )
                    .size(12.5)
                    .color(TEXT_SEC),
                );
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    if Self::glass_button(ui, "Liberar memoria").clicked() {
                        self.trigger_purge(false);
                    }
                    if Self::glass_button(ui, "Limpiar temporales").clicked() {
                        self.trigger_clean_temp();
                    }
                    if Self::glass_button(ui, "Volumen al 100%").clicked() {
                        let _ = win32::set_master_mute(false);
                        let _ = win32::set_master_volume(1.0);
                        self.volume_pct = 100.0;
                        self.muted = false;
                        self.log("Volumen del altavoz al 100%.");
                    }
                });
            });

            Self::card(&mut cols[1], |ui| {
                ui.set_min_height(row_min_h);
                ui.label(RichText::new("Recomendaciones para tu PC").size(16.0).color(TEXT_PRI).strong());
                ui.add_space(8.0);
                if let Some(ref hw) = self.hw {
                    for line in &hw.recommendations {
                        ui.label(RichText::new(line).size(12.5).color(TEXT_NAV));
                        ui.add_space(4.0);
                    }
                } else {
                    ui.label(RichText::new("Analizando el equipo...").color(TEXT_SEC));
                }
            });
        });
    }

    fn page_sistema(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Sistema y dual channel").size(22.0).color(TEXT_PRI).strong());
        ui.label(RichText::new("Hardware detectado, estado de la RAM y mantenimiento del disco.").size(12.5).color(TEXT_SEC));
        ui.add_space(12.0);

        let report = self
            .hw
            .as_ref()
            .map(|h| h.report.as_str())
            .unwrap_or("Analizando hardware...");
        let avail_h = (ui.available_height() - 52.0).max(160.0);
        Self::card(ui, |ui| {
            egui::ScrollArea::both().max_height(avail_h).show(ui, |ui| {
                ui.add(
                    egui::Label::new(RichText::new(report).monospace().size(12.5).color(TEXT_PRI))
                        .selectable(true),
                );
            });
        });

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if Self::glass_button(ui, "Analizar de nuevo").clicked() {
                self.refresh_hardware_async();
            }
            if Self::glass_button(ui, "Drivers de la GPU").clicked() {
                let gname = self
                    .hw
                    .as_ref()
                    .map(|h| h.gpu_name.to_lowercase())
                    .unwrap_or_default();
                let url = if gname.contains("nvidia") {
                    "https://www.nvidia.com/es-la/drivers/"
                } else if gname.contains("amd") || gname.contains("radeon") {
                    "https://www.amd.com/es/support/download/drivers.html"
                } else {
                    "https://www.intel.com/content/www/us/en/support/detect.html"
                };
                win32::shell_open(url, None);
                self.log(format!("Abriendo página de drivers: {url}"));
            }
            if Self::glass_button(ui, "Optimizar disco C:").clicked() {
                let tx = self.bg_tx.clone();
                self.log("Optimizando disco C: en segundo plano...");
                thread::spawn(move || {
                    let msg = tweaks::optimize_disk_c();
                    let _ = tx.send(BgMsg::Log(msg));
                });
            }
            if Self::glass_button(ui, "Crear punto de restauración").clicked() {
                let tx = self.bg_tx.clone();
                self.log("Creando punto de restauración en segundo plano...");
                thread::spawn(move || {
                    let msg = tweaks::create_restore_point();
                    let _ = tx.send(BgMsg::Log(msg));
                });
            }
        });
    }

    fn page_optimizar(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Optimizar Windows").size(22.0).color(TEXT_PRI).strong());
        ui.label(
            RichText::new(
                "Elige los ajustes y pulsa Aplicar. Los valores originales se guardan y puedes revertirlos cuando quieras.",
            )
            .size(12.5)
            .color(TEXT_SEC),
        );
        ui.add_space(12.0);

        let hags_ok = self.hw.as_ref().map(|h| h.hags_supported).unwrap_or(true);
        let avail_h = (ui.available_height() - 52.0).max(160.0);
        egui::ScrollArea::vertical().max_height(avail_h).show(ui, |ui| {
            for (i, def) in tweaks::OPT_DEFS.iter().enumerate() {
                let enabled = !(def.requires_hags && !hags_ok);
                Self::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut v = self.opt_selected[i];
                        if Self::toggle_switch(ui, &mut v, enabled) {
                            self.opt_selected[i] = v;
                        }
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(def.title).size(13.5).color(TEXT_PRI).strong());
                            let mut desc = def.desc.to_string();
                            if def.requires_hags && !hags_ok {
                                desc.push_str(" (No compatible con tu GPU/driver: requiere WDDM 2.7+).");
                            }
                            ui.label(RichText::new(desc).size(12.0).color(TEXT_SEC));
                        });
                    });
                });
                ui.add_space(8.0);
            }
        });

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if Self::glass_button(ui, "Crear punto de restauración").clicked() {
                let tx = self.bg_tx.clone();
                self.log("Creando punto de restauración en segundo plano...");
                thread::spawn(move || {
                    let msg = tweaks::create_restore_point();
                    let _ = tx.send(BgMsg::Log(msg));
                });
            }
            if Self::accent_button(ui, "Aplicar seleccionados").clicked() {
                for (i, def) in tweaks::OPT_DEFS.iter().enumerate() {
                    if !self.opt_selected[i] {
                        continue;
                    }
                    match tweaks::apply_optimization(def.id, &mut self.backup) {
                        Ok(msg) => self.log(msg),
                        Err(e) => self.log(format!("Error en {}: {e}", def.title)),
                    }
                }
                let _ = config::save_backup(&self.backup);
                self.log("Listo. Reinicia el equipo para aplicar todos los cambios.");
            }
            if Self::glass_button(ui, "Revertir cambios").clicked() {
                if config::backup_path().exists() {
                    match tweaks::undo_optimizations(&mut self.backup) {
                        Ok(msg) => self.log(msg),
                        Err(e) => self.log(format!("Error al revertir: {e}")),
                    }
                } else {
                    self.log("No hay cambios guardados para revertir.");
                }
            }
        });
    }

    fn page_procesos(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Procesos").size(22.0).color(TEXT_PRI).strong());
        ui.label(RichText::new("Los programas que más RAM usan. Selecciona uno o varios para cerrarlos o darles prioridad alta.").size(12.5).color(TEXT_SEC));
        ui.add_space(10.0);

        if self.proc_rows.is_empty() {
            self.proc_rows = processes::list_top_processes(&mut self.sys, 60);
        }

        let avail_h = (ui.available_height() - 52.0).max(160.0);
        Self::card(ui, |ui| {
            egui::ScrollArea::vertical().max_height(avail_h).show(ui, |ui| {
                egui::Grid::new("proc_grid").striped(true).num_columns(4).spacing([20.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("Sel").strong().color(TEXT_SEC));
                    ui.label(RichText::new("Proceso").strong().color(TEXT_SEC));
                    ui.label(RichText::new("PID").strong().color(TEXT_SEC));
                    ui.label(RichText::new("RAM (MB)").strong().color(TEXT_SEC));
                    ui.end_row();

                    for row in &self.proc_rows {
                        let mut sel = self.proc_selected.contains(&row.pid);
                        if ui.checkbox(&mut sel, "").changed() {
                            if sel {
                                self.proc_selected.insert(row.pid);
                            } else {
                                self.proc_selected.remove(&row.pid);
                            }
                        }
                        ui.label(&row.name);
                        ui.label(RichText::new(row.pid.to_string()).color(TEXT_SEC));
                        ui.label(RichText::new(row.ram_mb.to_string()).strong());
                        ui.end_row();
                    }
                });
            });
        });

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if Self::glass_button(ui, "Actualizar").clicked() {
                self.proc_rows = processes::list_top_processes(&mut self.sys, 60);
                self.proc_selected.clear();
            }
            if Self::glass_button(ui, "Cerrar seleccionados").clicked() {
                let to_kill: Vec<(u32, String)> = self
                    .proc_rows
                    .iter()
                    .filter(|r| self.proc_selected.contains(&r.pid))
                    .map(|r| (r.pid, r.name.clone()))
                    .collect();
                if to_kill.is_empty() {
                    self.log("Selecciona uno o varios procesos primero.");
                } else {
                    for (pid, name) in to_kill {
                        match win32::kill_process(pid) {
                            Ok(_) => self.log(format!("Cerrado: {name}")),
                            Err(e) => self.log(format!("No se pudo cerrar {name}: {e}")),
                        }
                    }
                    self.proc_selected.clear();
                    self.proc_rows = processes::list_top_processes(&mut self.sys, 60);
                }
            }
            if Self::glass_button(ui, "Prioridad alta").clicked() {
                let targets: Vec<(u32, String)> = self
                    .proc_rows
                    .iter()
                    .filter(|r| self.proc_selected.contains(&r.pid))
                    .map(|r| (r.pid, r.name.clone()))
                    .collect();
                for (pid, name) in targets {
                    match win32::set_process_high_priority(pid) {
                        Ok(_) => self.log(format!("Prioridad ALTA aplicada a {name}.")),
                        Err(e) => self.log(format!("No se pudo cambiar prioridad de {name}: {e}")),
                    }
                }
            }
            if Self::accent_button(ui, "Añadir a mis juegos").clicked() {
                let names: Vec<String> = self
                    .proc_rows
                    .iter()
                    .filter(|r| self.proc_selected.contains(&r.pid))
                    .map(|r| r.name.clone())
                    .collect();
                for n in names {
                    self.add_game(&n);
                }
            }
        });
    }

    fn page_arranque(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Programas de arranque").size(22.0).color(TEXT_PRI).strong());
        ui.label(RichText::new("Usa el mismo mecanismo reversible (StartupApproved) que el Administrador de tareas.").size(12.5).color(TEXT_SEC));
        ui.add_space(10.0);

        if !self.startup_loaded {
            self.startup_items = startup::get_startup_items();
            self.startup_loaded = true;
        }

        let avail_h = (ui.available_height() - 52.0).max(160.0);
        Self::card(ui, |ui| {
            egui::ScrollArea::both().max_height(avail_h).show(ui, |ui| {
                egui::Grid::new("startup_grid").striped(true).num_columns(5).spacing([18.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("Sel").strong().color(TEXT_SEC));
                    ui.label(RichText::new("Programa").strong().color(TEXT_SEC));
                    ui.label(RichText::new("Estado").strong().color(TEXT_SEC));
                    ui.label(RichText::new("Origen").strong().color(TEXT_SEC));
                    ui.label(RichText::new("Comando").strong().color(TEXT_SEC));
                    ui.end_row();

                    for (i, item) in self.startup_items.iter().enumerate() {
                        let mut sel = self.startup_selected.contains(&i);
                        if ui.checkbox(&mut sel, "").changed() {
                            if sel {
                                self.startup_selected.insert(i);
                            } else {
                                self.startup_selected.remove(&i);
                            }
                        }
                        ui.label(&item.name);
                        let st_col = if item.enabled { ACCENT } else { TEXT_MUTED };
                        ui.label(RichText::new(if item.enabled { "Activado" } else { "Desactivado" }).color(st_col).strong());
                        ui.label(RichText::new(&item.location).color(TEXT_SEC));
                        ui.label(RichText::new(&item.command).size(11.5).color(TEXT_SEC));
                        ui.end_row();
                    }
                });
            });
        });

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if Self::glass_button(ui, "Actualizar").clicked() {
                self.startup_items = startup::get_startup_items();
                self.startup_selected.clear();
            }
            if Self::accent_button(ui, "Desactivar seleccionados").clicked() {
                let idxs: Vec<usize> = self.startup_selected.iter().copied().collect();
                for i in idxs {
                    if let Some(item) = self.startup_items.get(i) {
                        match startup::set_startup_enabled(item, false) {
                            Ok(_) => self.log(format!("{}: desactivado al iniciar Windows.", item.name)),
                            Err(e) => self.log(format!("Error en {}: {e}", item.name)),
                        }
                    }
                }
                self.startup_items = startup::get_startup_items();
                self.startup_selected.clear();
            }
            if Self::glass_button(ui, "Activar seleccionados").clicked() {
                let idxs: Vec<usize> = self.startup_selected.iter().copied().collect();
                for i in idxs {
                    if let Some(item) = self.startup_items.get(i) {
                        match startup::set_startup_enabled(item, true) {
                            Ok(_) => self.log(format!("{}: activado al iniciar Windows.", item.name)),
                            Err(e) => self.log(format!("Error en {}: {e}", item.name)),
                        }
                    }
                }
                self.startup_items = startup::get_startup_items();
                self.startup_selected.clear();
            }
        });
    }

    fn page_juegos(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Mis juegos").size(22.0).color(TEXT_PRI).strong());
        ui.label(RichText::new("Cuando abras uno de estos programas, se aplica prioridad alta y se activa el Modo Turbo automáticamente.").size(12.5).color(TEXT_SEC));
        ui.add_space(10.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let enter = ui
                .add_sized([290.0, 34.0], egui::TextEdit::singleline(&mut self.game_input).hint_text("Ejemplo: GTA5.exe"))
                .lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter || Self::accent_button(ui, "Agregar").clicked() {
                let val = self.game_input.clone();
                self.game_input.clear();
                self.add_game(&val);
            }
            if Self::glass_button(ui, "Buscar .exe...").clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Programas", &["exe"]).pick_file() {
                    self.add_game(&path.to_string_lossy());
                }
            }
            if Self::glass_button(ui, "Quitar").clicked() {
                let mut idx = 0;
                let sel = self.game_selected.clone();
                self.settings.games.retain(|_| {
                    let keep = !sel.contains(&idx);
                    idx += 1;
                    keep
                });
                self.game_selected.clear();
                self.save_settings();
            }
        });

        ui.add_space(10.0);
        let avail_h = (ui.available_height() - 140.0).max(90.0);
        Self::card(ui, |ui| {
            egui::ScrollArea::vertical().max_height(avail_h).show(ui, |ui| {
                if self.settings.games.is_empty() {
                    ui.label(RichText::new("No hay juegos en la lista todavía.").color(TEXT_MUTED));
                } else {
                    for (i, g) in self.settings.games.iter().enumerate() {
                        let mut sel = self.game_selected.contains(&i);
                        if ui.checkbox(&mut sel, g).changed() {
                            if sel {
                                self.game_selected.insert(i);
                            } else {
                                self.game_selected.remove(&i);
                            }
                        }
                    }
                }
            });
        });

        ui.add_space(10.0);
        Self::card(ui, |ui| {
            let mut changed = false;
            ui.horizontal(|ui| {
                changed |= Self::toggle_switch(ui, &mut self.settings.auto_priority, true);
                ui.add_space(6.0);
                ui.label("Dar prioridad alta al juego");
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                changed |= Self::toggle_switch(ui, &mut self.settings.auto_turbo, true);
                ui.add_space(6.0);
                ui.label("Activar el Modo Turbo mientras juego");
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                changed |= Self::toggle_switch(ui, &mut self.settings.notify, true);
                ui.add_space(6.0);
                ui.label("Avisarme con una notificación");
            });
            if changed {
                self.save_settings();
            }
            ui.add_space(6.0);
            let status = if self.boosted_pids.is_empty() {
                "Ningún juego de la lista está abierto.".to_string()
            } else {
                let mut names: Vec<String> = self.boosted_pids.values().cloned().collect();
                names.sort();
                names.dedup();
                format!("En juego: {}", names.join(", "))
            };
            ui.label(RichText::new(status).color(ACCENT));
        });
    }

    fn page_audio(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Audio").size(22.0).color(TEXT_PRI).strong());
        ui.label(RichText::new("Volumen del altavoz, mejoras de sonido y solución de problemas.").size(12.5).color(TEXT_SEC));
        ui.add_space(10.0);

        if !self.audio_loaded {
            self.refresh_audio_async();
            self.audio_loaded = true;
        }

        Self::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Volumen").size(14.5).strong());
                ui.add_space(10.0);
                if self.audio_ok {
                    if ui
                        .add(egui::Slider::new(&mut self.volume_pct, 0.0..=100.0).show_value(false))
                        .changed()
                    {
                        let _ = win32::set_master_volume(self.volume_pct / 100.0);
                    }
                    ui.label(RichText::new(format!("{:.0}%", self.volume_pct)).size(16.0).strong());
                    ui.add_space(14.0);
                    if Self::toggle_switch(ui, &mut self.muted, true) {
                        let _ = win32::set_master_mute(self.muted);
                    }
                    ui.add_space(4.0);
                    ui.label("Silenciado");
                } else {
                    ui.label(RichText::new("Control de volumen no disponible").color(TEXT_MUTED));
                }
            });
        });

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if Self::accent_button(ui, "Volumen al 100%").clicked() {
                let _ = win32::set_master_mute(false);
                let _ = win32::set_master_volume(1.0);
                self.volume_pct = 100.0;
                self.muted = false;
                self.log("Volumen del altavoz al 100%.");
            }
            if Self::glass_button(ui, "No bajar volumen en llamadas").clicked() {
                match tweaks::disable_audio_ducking(&mut self.backup) {
                    Ok(m) => self.log(m),
                    Err(e) => self.log(format!("Error: {e}")),
                }
            }
            if Self::glass_button(ui, "Reiniciar servicio de audio").clicked() {
                let tx = self.bg_tx.clone();
                self.log("Reiniciando servicios de audio...");
                thread::spawn(move || match tweaks::restart_audio_services() {
                    Ok(m) => {
                        let _ = tx.send(BgMsg::Log(m));
                    }
                    Err(e) => {
                        let _ = tx.send(BgMsg::Log(format!("Error al reiniciar audio: {e}")));
                    }
                });
            }
            if Self::glass_button(ui, "Panel de sonido (Mejoras)").clicked() {
                win32::shell_open("control.exe", Some("mmsys.cpl,,0"));
            }
            if Self::glass_button(ui, "Volumen por app").clicked() {
                win32::shell_open("ms-settings:apps-volume", None);
            }
            if Self::glass_button(ui, "Equalizer APO").clicked() {
                win32::shell_open("https://sourceforge.net/projects/equalizerapo/", None);
            }
            if Self::glass_button(ui, "Analizar de nuevo").clicked() {
                self.refresh_audio_async();
            }
        });

        ui.add_space(10.0);
        let avail_h = ui.available_height().max(120.0);
        Self::card(ui, |ui| {
            egui::ScrollArea::both().max_height(avail_h).show(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(&self.audio_report)
                            .monospace()
                            .size(12.0)
                            .color(TEXT_PRI),
                    )
                    .selectable(true),
                );
            });
        });
    }

    fn page_ajustes(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Ajustes").size(22.0).color(TEXT_PRI).strong());
        ui.label(RichText::new("Comportamiento del programa y de la bandeja del sistema.").size(12.5).color(TEXT_SEC));
        ui.add_space(12.0);

        Self::card(ui, |ui| {
            ui.horizontal(|ui| {
                let mut auto = self.autostart_on;
                if Self::toggle_switch(ui, &mut auto, true) {
                    match autostart::set_autostart(auto) {
                        Ok(m) => self.log(m),
                        Err(e) => self.log(format!("Error en inicio automático: {e}")),
                    }
                    self.autostart_on = autostart::is_autostart_enabled();
                }
                ui.add_space(8.0);
                ui.label("Iniciar con Windows (minimizado en la bandeja, sin aviso de permisos)");
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if Self::toggle_switch(ui, &mut self.settings.close_to_tray, true) {
                    self.save_settings();
                }
                ui.add_space(8.0);
                ui.label("Al cerrar la ventana, seguir funcionando en la bandeja del sistema");
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if Self::toggle_switch(ui, &mut self.settings.widget, true) {
                    if let Some(ref t) = self.tray {
                        t.set_widget(self.settings.widget);
                    }
                    self.save_settings();
                }
                ui.add_space(8.0);
                ui.label("Mostrar el widget flotante (CPU, RAM, GPU, Temp, Discos, red y pulsador RAM)");
            });
        });

        ui.add_space(12.0);
        Self::card(ui, |ui| {
            ui.label(RichText::new("Archivos del programa").size(15.0).strong());
            ui.add_space(8.0);
            let paths = format!(
                "Programa:  {}\nAjustes:   {}\nRespaldo:  {}",
                config::exe_path().display(),
                config::settings_path().display(),
                config::backup_path().display()
            );
            ui.label(RichText::new(paths).monospace().size(12.0).color(TEXT_SEC));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                if Self::glass_button(ui, "Abrir carpeta del programa").clicked() {
                    win32::shell_open("explorer.exe", Some(&config::app_dir().to_string_lossy()));
                }
                if Self::glass_button(ui, "Salir del optimizador").clicked() {
                    let ctx = ui.ctx().clone();
                    self.exit_app(&ctx);
                }
            });
        });
    }
}

impl eframe::App for OptimizerApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Transparent clear so floating widget rounded corners never have black boxes
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.glass_applied && !self.hidden_to_tray {
            win32::enable_glass_by_title("Optimizador PC");
            self.glass_applied = true;
        }
        self.poll_background(ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.exiting {
            if self.settings.close_to_tray {
                // Cancel close and minimize cleanly instead of Visible(false), which stalls
                // winit 0.30 / egui_glow and freezes the tray icon on Windows!
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                self.hidden_to_tray = true;
                if !self.settings.tray_hint_shown {
                    self.settings.tray_hint_shown = true;
                    self.save_settings();
                }
            } else {
                self.exit_app(ctx);
            }
        }

        // If user restored the window from the taskbar, un-flag hidden_to_tray
        if self.hidden_to_tray && !ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
            self.hidden_to_tray = false;
        }

        let snap = self.telemetry.snapshot.lock().map(|g| g.clone()).unwrap_or_default();

        self.show_widget_viewport(ctx, &snap);

        if !self.hidden_to_tray {
            // Left sidebar
            egui::SidePanel::left("sidebar")
                .exact_width(214.0)
                .frame(
                    egui::Frame::none()
                        .fill(BG_SIDEBAR)
                        .stroke(Stroke::new(1.0_f32, DIVIDER))
                        .inner_margin(egui::Margin::same(12.0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(26.0, 26.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 13.0, ACCENT);
                        Self::paint_bolt(ui.painter(), r.center(), 8.0, Color32::BLACK);
                        ui.add_space(4.0);
                        ui.label(RichText::new("Optimizador PC").size(14.5).strong().color(TEXT_PRI));
                    });
                    if self.turbo_on {
                        ui.add_space(8.0);
                        egui::Frame::none()
                            .fill(ACCENT_TINT)
                            .stroke(Stroke::new(1.0_f32, ACCENT_BORDER))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(egui::Margin::symmetric(8.0, 3.0))
                            .show(ui, |ui| {
                                ui.label(RichText::new("TURBO ACTIVO").size(10.0).color(ACCENT).strong());
                            });
                    }
                    ui.add_space(16.0);

                    let nav_items: [(Page, &str); 8] = [
                        (Page::Panel, "Panel"),
                        (Page::Sistema, "Sistema"),
                        (Page::Optimizar, "Optimizar"),
                        (Page::Procesos, "Procesos"),
                        (Page::Arranque, "Arranque"),
                        (Page::Juegos, "Mis juegos"),
                        (Page::Audio, "Audio"),
                        (Page::Ajustes, "Ajustes"),
                    ];
                    for (p, label) in nav_items {
                        let active = self.page == p;
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
                        let fill = if active {
                            ACCENT_TINT
                        } else if resp.hovered() {
                            NAV_HOVER_BG
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(rect, Rounding::same(9.0), fill);
                        if active {
                            ui.painter().rect_stroke(rect, Rounding::same(9.0), Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(118, 185, 0, 75)));
                            let bar = Rect::from_min_size(
                                Pos2::new(rect.left() + 3.0, rect.top() + 8.0),
                                Vec2::new(3.0, 20.0),
                            );
                            ui.painter().rect_filled(bar, Rounding::same(2.0), ACCENT);
                        }
                        let fg = if active { TEXT_PRI } else { TEXT_NAV };
                        ui.painter().text(
                            Pos2::new(rect.left() + 16.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(13.5),
                            fg,
                        );
                        if resp.clicked() {
                            self.page = p;
                        }
                        ui.add_space(3.0);
                    }

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                        ui.label(
                            RichText::new(format!("Optimizador PC {APP_VERSION}"))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });

            // Bottom live log console
            egui::TopBottomPanel::bottom("log_panel")
                .exact_height(98.0)
                .frame(
                    egui::Frame::none()
                        .fill(BG_LOG)
                        .stroke(Stroke::new(1.0_f32, DIVIDER))
                        .inner_margin(egui::Margin::symmetric(18.0, 8.0)),
                )
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                        for line in &self.logs {
                            ui.label(RichText::new(line).monospace().size(11.0).color(TEXT_SEC));
                        }
                    });
                });

            // Main content area
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::none()
                        .fill(BG_DARK)
                        .inner_margin(egui::Margin::same(20.0)),
                )
                .show(ctx, |ui| match self.page {
                    Page::Panel => self.page_panel(ui, &snap),
                    Page::Sistema => self.page_sistema(ui),
                    Page::Optimizar => self.page_optimizar(ui),
                    Page::Procesos => self.page_procesos(ui),
                    Page::Arranque => self.page_arranque(ui),
                    Page::Juegos => self.page_juegos(ui),
                    Page::Audio => self.page_audio(ui),
                    Page::Ajustes => self.page_ajustes(ui),
                });
        }

        ctx.request_repaint_after(Duration::from_millis(500));
    }
}
