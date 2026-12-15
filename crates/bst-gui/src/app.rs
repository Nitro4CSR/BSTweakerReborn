//! Main window: 1:1 layout of 6.9.2's `MainForm` (doc 04): "Main" dock on the left (multi-control, VM grid,
//! ADB server control), tabbed documents on the right, status bar at the bottom.
//!
//! Engine calls block (ADB, pipes, disk I/O), so every action runs on a worker thread and reports back through
//! `UiMsg`; the VM grid is re-read from the engine every frame and repainted 4× per second.

use crate::i18n::{self, Lang};
use crate::icons;
use crate::logbuf::{self, Level, LogBuf};
use crate::settings::Settings;
use crate::theme::{self, Colors, PALETTES};
use bst_bluestacks::root::{self, InstallRootStatus, InstanceRootStatus};
use bst_bluestacks::{BlueStacks5, Caps};
use bst_engine::{AdbServerState, Engine, Event, MonitorHandle, VmRow};
use eframe::egui::{
    self, vec2, Align, Align2, Button, Color32, ComboBox, CornerRadius, FontId, Frame, Id, Layout, Margin, Rect, RichText, Sense, Stroke,
    TextEdit, Ui,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const ROOT_GUI_URL: &str = "https://github.com/RobThePCGuy/BlueStacks-Root-GUI";
/// Factory Reset size combo (6.9.2: 4…512 Gb, default 64).
const RESET_SIZES: [&str; 8] = ["4 Gb", "8 Gb", "16 Gb", "32 Gb", "64 Gb", "128 Gb", "256 Gb", "512 Gb"];
const NOT_PORTED: &str = "Not ported yet";
const CLOSE_DEFERRED: &str = "Close deferred until the disk/root operation finishes";
/// Painter fallback for an icon PNG that is not present.
type IconDraw = fn(&egui::Painter, Rect, Color32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Info,
    Root,
    Helpers,
    Phone,
    Device,
    Logs,
    Settings,
}

impl Tab {
    /// Display order = `documentGroupMain.Items` (doc 04).
    pub const ALL: [Tab; 7] = [Tab::Info, Tab::Root, Tab::Helpers, Tab::Phone, Tab::Device, Tab::Logs, Tab::Settings];

    fn key(self) -> (&'static str, &'static str) {
        match self {
            Tab::Info => ("dpInfo.Text", "Info"),
            Tab::Root => ("dpRoot.Text", "Root"),
            Tab::Helpers => ("dpHelpers.Text", "Helpers"),
            Tab::Phone => ("dpPhone.Text", "Phone"),
            Tab::Device => ("dpDevice.Text", "Device"),
            Tab::Logs => ("dpLogsExtend.Text", "Logs"),
            Tab::Settings => ("dpSettings.Text", "Settings"),
        }
    }

    pub fn from_name(s: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|t| t.key().1.eq_ignore_ascii_case(s))
    }

    /// Visibility rules for BlueStacks 5 (`MainForm.DynamicControls`): Phone is hidden.
    fn visible(self) -> bool {
        self != Tab::Phone
    }
}

#[derive(Default)]
pub struct Options {
    pub screenshot: Option<PathBuf>,
    pub tab: Option<Tab>,
    pub theme: Option<String>,
    pub select: Option<String>,
    /// Fake install in a temp folder (screenshots / UI work without BlueStacks).
    pub demo: bool,
    /// Open the File Manager as soon as the primary instance is connected (testing / screenshots).
    pub file_manager: bool,
}

enum UiMsg {
    Log(Level, String),
    Imei(Option<String>),
    AndroidId(Option<String>),
    Launcher(String, Option<String>),
    Root(Box<RootInfo>),
    Done(&'static str),
    ShotSaved(Result<PathBuf, String>),
    RefreshRoot,
}

#[derive(Default)]
struct RootInfo {
    install: Option<InstallRootStatus>,
    instances: HashMap<String, InstanceRootStatus>,
}

enum Confirm {
    FactoryReset { vm: String, text: String },
    Compress { vm: String, text: String },
    Root { vm: String, text: String },
    UnRoot { vm: String, text: String },
    UnPatchEngine { text: String },
}

pub struct App {
    opts: Options,
    ctx: egui::Context,
    engine: Option<Engine>,
    load_error: Option<String>,
    events: Option<Receiver<Event>>,
    _monitors: Option<MonitorHandle>,
    tx: Sender<UiMsg>,
    rx: Receiver<UiMsg>,
    settings: Settings,
    lang: Lang,
    langs: Vec<String>,
    theme: usize,
    col: Colors,
    tab: Tab,
    log: LogBuf,
    filter: String,
    request: String,
    imei: String,
    android_id: String,
    lat: String,
    lon: String,
    hidden_launcher: HashMap<String, String>,
    reset_size: usize,
    confirm: Option<Confirm>,
    ops: HashSet<&'static str>,
    root: Option<RootInfo>,
    oems: Vec<String>,
    frame_no: u64,
    shot_requested: bool,
    last_pos: Option<egui::Pos2>,
    icons: icons::IconSet,
    fm: crate::fm::FileManager,
    log_sel: HashSet<u64>,
    log_anchor: Option<u64>,
    web: Option<bst_engine::web::WebServer>,
    restart: bool,
    fm_window_grown: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, opts: Options, settings: Settings) -> Self {
        let ctx = cc.egui_ctx.clone();
        let theme = theme::index_of(opts.theme.as_deref().unwrap_or(settings.theme()));
        let col = theme::apply(&ctx, &PALETTES[theme]);
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            tab: opts.tab.unwrap_or(Tab::Info),
            lang: Lang::load(settings.language()),
            langs: i18n::available(),
            opts,
            ctx,
            engine: None,
            load_error: None,
            events: None,
            _monitors: None,
            tx,
            rx,
            theme,
            col,
            log: LogBuf::default(),
            filter: String::new(),
            request: String::new(),
            imei: String::new(),
            android_id: String::new(),
            lat: String::new(),
            lon: String::new(),
            hidden_launcher: HashMap::new(),
            reset_size: 4,
            confirm: None,
            ops: HashSet::new(),
            root: None,
            oems: BlueStacks5::detect_all().into_iter().map(|b| b.install.oem).collect(),
            frame_no: 0,
            shot_requested: false,
            last_pos: None,
            icons: icons::IconSet::load(&cc.egui_ctx),
            fm: {
                let (l, r) = settings.fm_paths();
                crate::fm::FileManager::new(l, r, settings.favourites())
            },
            log_sel: HashSet::new(),
            log_anchor: None,
            web: None,
            restart: false,
            fm_window_grown: false,
            settings,
        };
        if !app.icons.overridden.is_empty() {
            app.log.push(Level::Info, format!("Icons baked in from bst-gui/icons: {}", app.icons.overridden.join(", ")));
        }
        if app.settings.imported_from_692 {
            app.log.push(Level::Info, "Settings imported from BSTweaker 6.9.2");
        }
        app.load_engine();
        app
    }

    fn load_engine(&mut self) {
        let oem = self.settings.oem().to_owned();
        let detected = if self.opts.demo { demo_install() } else { BlueStacks5::detect(&oem) };
        match detected {
            Ok(bs) => {
                let e = Engine::new(bs);
                e.set_auto_restart(self.settings.adb_auto_restart());
                self.events = Some(e.subscribe());
                match e.load() {
                    Ok(n) => self.log.push(Level::Info, format!("VM.Load:{n}")),
                    Err(err) => self.log.push(Level::Fatal, format!("CRITICAL bluestacks.conf: {err}")),
                }
                if let Some(sel) = &self.opts.select {
                    e.set_primary(sel);
                }
                self._monitors = Some(e.spawn_monitors(Duration::from_millis(bst_engine::MONITOR_INTERVAL_MS)));
                self.engine = Some(e);
                self.refresh_root();
            }
            Err(err) => {
                let msg = format!("CRITICAL BlueStacks{oem} not found: {err}");
                self.log.push(Level::Fatal, msg.clone());
                self.load_error = Some(msg);
            }
        }
    }

    fn t<'a>(&'a self, key: &str, en: &'a str) -> &'a str {
        self.lang.t(key, en)
    }

    // ---------- background work ----------

    /// Run `f` on a worker thread; `op` guards against double clicks while it runs.
    fn run(&mut self, op: &'static str, f: impl FnOnce(Engine, &Sender<UiMsg>) + Send + 'static) {
        let Some(e) = self.engine.clone() else { return };
        if !self.ops.insert(op) {
            return;
        }
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            f(e, &tx);
            let _ = tx.send(UiMsg::Done(op));
            ctx.request_repaint();
        });
    }

    fn refresh_root(&mut self) {
        self.run("root-status", |e, tx| {
            let bs = e.backend();
            let mut info = RootInfo::default();
            if let Ok(conf) = bs.load_conf() {
                info.install = Some(root::install_status(&bs.install, &conf));
                for r in e.rows() {
                    info.instances.insert(r.name.clone(), root::instance_status(&bs.install, &conf, &r.name));
                }
            }
            let _ = tx.send(UiMsg::Root(Box::new(info)));
        });
    }

    fn pump(&mut self) {
        if let Some(rx) = &self.events {
            let evs: Vec<Event> = rx.try_iter().collect();
            for ev in evs {
                match ev {
                    Event::Log(m) => self.log.push(Level::Info, m),
                    Event::AdbServer(AdbServerState::Disconnected) => self.log.push(Level::Warn, "Adb.Server:Disconnected"),
                    _ => {}
                }
            }
        }
        let msgs: Vec<UiMsg> = self.rx.try_iter().collect();
        for m in msgs {
            match m {
                UiMsg::Log(l, s) => self.log.push(l, s),
                UiMsg::Imei(v) => self.imei = v.unwrap_or_default(),
                UiMsg::AndroidId(v) => self.android_id = v.unwrap_or_default(),
                UiMsg::Launcher(vm, Some(p)) => {
                    self.hidden_launcher.insert(vm, p);
                }
                UiMsg::Launcher(_, None) => {}
                UiMsg::Root(r) => self.root = Some(*r),
                UiMsg::Done(op) => {
                    self.ops.remove(op);
                }
                UiMsg::RefreshRoot => self.refresh_root(),
                UiMsg::ShotSaved(r) => {
                    match r {
                        Ok(p) => eprintln!("screenshot saved: {}", p.display()),
                        Err(e) => eprintln!("screenshot failed: {e}"),
                    }
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn rows(&self) -> Vec<VmRow> {
        self.engine.as_ref().map(|e| e.rows()).unwrap_or_default()
    }

    fn primary(&self) -> Option<VmRow> {
        self.rows().into_iter().find(|r| r.is_primary)
    }

    fn caps(&self) -> Option<Caps> {
        self.engine.as_ref().map(|e| e.backend().install.caps())
    }

    fn batch_running(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| e.is_batch_running())
    }

    // ---------- widgets ----------

    /// Run `add` inside `rect` with a left-to-right, vertically centred layout (6.9.2 absolute positioning).
    fn place<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)), add).inner
    }

    /// Text button at a fixed rect with 6.9.2's optional corner dot (`CustomSimpleButton.DotColor`).
    fn button_at(&self, ui: &mut Ui, rect: Rect, enabled: bool, text: &str, dot: Option<Color32>) -> egui::Response {
        let r = Self::place(ui, rect, |ui| ui.add_enabled(enabled, Button::new(text).min_size(rect.size())));
        if let Some(c) = dot {
            icons::dot(ui.painter(), r.rect, if enabled { c } else { c.gamma_multiply(0.35) });
        }
        r
    }

    /// Image-only `CustomSimpleButton`: skinned button frame, icon tinted `base`, `hover` while the mouse is over it.
    #[allow(clippy::too_many_arguments)]
    fn icon_button(
        &self,
        ui: &mut Ui,
        enabled: bool,
        size: egui::Vec2,
        tex: &Option<egui::TextureHandle>,
        fallback: IconDraw,
        icon: f32,
        base: Color32,
        hover: Color32,
    ) -> egui::Response {
        let r = ui.add_enabled(enabled, Button::new("").min_size(size));
        let c = if !enabled { base.gamma_multiply(0.4) } else if r.hovered() { hover } else { base };
        match tex {
            Some(t) => icons::bitmap(ui.painter(), t, r.rect, icon, c),
            None => fallback(ui.painter(), r.rect.shrink(2.0), c),
        }
        r
    }

    /// Row of a 6.9.2 flow layout: allocates `w × h` (+ the control's 2 px vertical margins) and returns its rect.
    fn flow_row(ui: &mut Ui, w: f32, h: f32) -> Rect {
        let (r, _) = ui.allocate_exact_size(vec2(w, h + 4.0), Sense::hover());
        Rect::from_min_size(r.min + vec2(3.0, 2.0), vec2(w, h))
    }

    fn at(origin: Rect, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(origin.min + vec2(x, y), vec2(w, h))
    }

    // ---------- main panel (dock "Main") ----------

    fn main_panel(&mut self, ui: &mut Ui) {
        let rows = self.rows();
        let batch = self.batch_running();

        // dock panel caption
        let (cap, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        ui.painter().rect_filled(cap, CornerRadius::ZERO, self.col.panel);
        ui.painter().text(cap.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, "Main", FontId::proportional(13.0), self.col.text);
        ui.add_space(5.0);

        // ADB server control (row of 39 px at the bottom)
        egui::Panel::bottom("adb_server").exact_size(39.0).frame(Frame::NONE).show(ui, |ui| self.adb_server_control(ui));

        // AnyVMMultiControl: "Select All" left, image buttons flowing right-to-left (Delete, Stop, Start)
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            let all = !rows.is_empty() && rows.iter().all(|r| r.is_checked);
            let mut v = all;
            if ui.checkbox(&mut v, self.t("ceSelectAll.Text", "Select All")).changed() {
                if let Some(e) = &self.engine {
                    for r in &rows {
                        e.set_checked(&r.name, v);
                    }
                }
            }
            let stopped: Vec<String> = rows.iter().filter(|r| r.is_checked && !r.is_running).map(|r| r.name.clone()).collect();
            let running: Vec<String> = rows.iter().filter(|r| r.is_checked && r.is_running).map(|r| r.name.clone()).collect();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let sz = vec2(32.0, 26.0);
                let (icon, tr, tg) = (self.col.icon, icons::LINK_OFF, icons::LINK_ON);
                if !stopped.is_empty() {
                    self.icon_button(ui, false, sz, &self.icons.trash, icons::trash, 24.0, tr, tr)
                        .on_disabled_hover_text("Delete: not supported on BlueStacks 5.22 (HD-VmManager.exe no longer exists)");
                }
                if !running.is_empty() && self.icon_button(ui, !batch, sz, &self.icons.stop, icons::stop, 24.0, icon, tr).clicked() {
                    if let Some(e) = &self.engine {
                        e.multi_stop(running.clone());
                    }
                }
                if !stopped.is_empty() && self.icon_button(ui, !batch, sz, &self.icons.start, icons::play, 24.0, icon, tg).clicked() {
                    if let Some(e) = &self.engine {
                        e.multi_start(stopped.clone());
                    }
                }
            });
        });
        ui.add_space(5.0);

        // VM grid
        let any_progress = rows.iter().any(|r| (1..100).contains(&r.progress));
        let grid_rect = ui.available_rect_before_wrap();
        let bg = ui.interact(grid_rect, Id::unique("grid_bg"), Sense::click());
        self.grid_context_menu(&bg, &rows);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for r in &rows {
                self.grid_row(ui, r, any_progress, &rows);
            }
            if let Some(err) = &self.load_error {
                ui.add_space(8.0);
                ui.colored_label(self.col.red, err);
            }
        });
    }

    fn grid_row(&mut self, ui: &mut Ui, r: &VmRow, any_progress: bool, all: &[VmRow]) {
        let w = ui.available_width();
        let row_h = (32.0_f32 * self.settings.ui_density_factor()).round().max(22.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::click());
        let col = self.col;
        let p = ui.painter().clone();
        if r.is_busy {
            p.rect_filled(rect, CornerRadius::ZERO, col.busy);
        } else if resp.hovered() {
            // GridHotTrackHelper (row mode)
            p.rect_filled(rect, CornerRadius::ZERO, col.highlight);
        }
        let cell = |x: f32, cw: f32| Rect::from_min_size(rect.min + vec2(x, 0.0), vec2(cw, rect.height()));
        let prog_w = if any_progress { 86.0 } else { 0.0 };
        let title_w = (w - 27.0 * 4.0 - prog_w).max(40.0);
        let (c_primary, c_check, c_title) = (cell(0.0, 27.0), cell(27.0, 27.0), cell(54.0, title_w));
        let c_prog = cell(54.0 + title_w, prog_w);
        let c_action = cell(54.0 + title_w + prog_w, 27.0);
        let c_conn = cell(54.0 + title_w + prog_w + 27.0, 27.0);

        icons::radio(&p, c_primary, r.is_primary, col.weak, col.accent);
        icons::check(&p, c_check, r.is_checked, col.weak, col.accent);
        let galley = p.layout_no_wrap(r.title.clone(), FontId::proportional(13.0), col.text);
        let clipped = p.with_clip_rect(c_title.shrink2(vec2(2.0, 0.0)));
        clipped.galley(c_title.left_center() + vec2(2.0, -galley.size().y / 2.0), galley, col.text);
        if any_progress && (1..100).contains(&r.progress) {
            // RepositoryItemProgressBar: padding 0/10, ShowTitle
            let bar = c_prog.shrink2(vec2(0.0, 10.0));
            p.rect_filled(bar, CornerRadius::ZERO, col.panel);
            p.rect_stroke(bar, CornerRadius::ZERO, Stroke::new(1.0, col.weak.gamma_multiply(0.5)), egui::StrokeKind::Inside);
            let mut fill = bar;
            fill.set_width(bar.width() * r.progress as f32 / 100.0);
            p.rect_filled(fill, CornerRadius::ZERO, col.accent.gamma_multiply(0.8));
            p.text(bar.center(), Align2::CENTER_CENTER, format!("{}%", r.progress), FontId::proportional(11.0), col.text);
        }
        // Action column: highlight-tinted start/stop; while hovered (and not busy) pure green start / red stop
        let action_hover = !r.is_busy && resp.hover_pos().is_some_and(|h| c_action.contains(h));
        let (tex, fallback, hover_c): (&Option<egui::TextureHandle>, IconDraw, Color32) =
            if r.is_running { (&self.icons.stop, icons::stop, icons::LINK_OFF) } else { (&self.icons.start, icons::play, icons::LINK_ON) };
        let c = if action_hover { hover_c } else { col.icon };
        match tex {
            Some(t) => icons::bitmap(&p, t, c_action, 24.0, c),
            None => fallback(&p, c_action, c),
        }
        self.icons.link(&p, c_conn, r.is_connected, 16.0);

        let tip = format!(
            "{}  ·  ADB {}  ·  {}{}",
            r.name,
            r.adb_port.map(|p| p.to_string()).unwrap_or_else(|| "-".into()),
            if r.is_running { "running" } else { "stopped" },
            if r.is_connected { ", connected" } else { "" }
        );
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
        if resp.clicked() {
            if let (Some(pos), Some(e)) = (resp.interact_pointer_pos(), self.engine.clone()) {
                if c_primary.contains(pos) {
                    e.set_primary(&r.name);
                } else if c_check.contains(pos) {
                    e.set_checked(&r.name, !r.is_checked);
                } else if c_action.contains(pos) && !r.is_busy {
                    let (name, running) = (r.name.clone(), r.is_running);
                    std::thread::spawn(move || {
                        if running {
                            e.stop_vm(&name);
                        } else {
                            e.start_vm(&name);
                        }
                    });
                }
            }
        }
        self.grid_context_menu(&resp, all);
    }

    /// 6.9.2 popup: Reload (disabled while any VM is busy), Stop All, Force Kill (red, no confirmation), Create ▸.
    fn grid_context_menu(&mut self, resp: &egui::Response, rows: &[VmRow]) {
        let any_busy = rows.iter().any(|r| r.is_busy);
        let reload = self.t("bbiReloadVms.Caption", "Reload").to_owned();
        let create = self.t("bbiSubCreate.Caption", "Create").to_owned();
        let stop_all = self.t("bbiStopAll.Caption", "Stop All").to_owned();
        let kill = self.t("bbiForceKill.Caption", "Force Kill").to_owned();
        resp.context_menu(|ui| {
            if ui.add_enabled(!any_busy, Button::new(&reload)).clicked() {
                if let Some(e) = &self.engine {
                    if let Err(err) = e.load() {
                        self.log.push(Level::Fatal, format!("CRITICAL reload: {err}"));
                    }
                }
                self.refresh_root();
                ui.close();
            }
            if ui.button(&stop_all).clicked() {
                if let Some(e) = &self.engine {
                    e.stop_all();
                }
                ui.close();
            }
            if ui.button(RichText::new(&kill).color(icons::LINK_OFF)).clicked() {
                self.run("kill", |e, _| {
                    e.force_kill();
                });
                ui.close();
            }
            // BlueStacks 5: every Create item is hidden in 6.9.2
            ui.menu_button(&create, |ui| {
                ui.add_enabled(false, egui::Label::new("(BlueStacks 5: use the Multi-Instance Manager)"));
            });
        });
    }

    /// AdbServerControl (281 × 32): link icon left of "ADB Server" (10 px gap), restart button 59 × 30 at x = 220.
    fn adb_server_control(&mut self, ui: &mut Ui) {
        let state = self.engine.as_ref().map(|e| e.adb_server_state()).unwrap_or(AdbServerState::Disconnected);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 39.0), Sense::hover());
        let origin = Rect::from_min_size(row.min + vec2(4.0, 4.0), vec2(281.0, 32.0));
        let icon = Self::at(origin, 3.0, 6.0, 16.0, 20.0);
        self.icons.link(ui.painter(), icon, state == AdbServerState::Connected, 16.0);
        ui.painter().text(
            icon.right_center() + vec2(10.0, 0.0),
            Align2::LEFT_CENTER,
            self.t("lcAdbServerState.Text", "ADB Server"),
            FontId::proportional(13.0),
            self.col.text,
        );
        let restarting = state == AdbServerState::Restarting || self.ops.contains("adb-restart");
        let btn = Self::at(origin, 220.0, 1.0, 59.0, 30.0);
        let (c, tex) = (self.col.icon, self.icons.restart.clone());
        let clicked = Self::place(ui, btn, |ui| self.icon_button(ui, !restarting, btn.size(), &tex, icons::restart, 24.0, c, c).clicked());
        if clicked {
            self.run("adb-restart", |e, _| {
                e.restart_adb_server();
            });
        }
    }

    // ---------- tabs ----------

    fn tab_strip(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // TabbedView headers: FontSizeDelta −1
            let font = FontId::proportional(12.0);
            for t in Tab::ALL.into_iter().filter(|t| t.visible()) {
                let (k, en) = t.key();
                let text = self.t(k, en).to_owned();
                let sel = self.tab == t;
                let galley_w = ui.fonts_mut(|f| f.layout_no_wrap(text.clone(), font.clone(), Color32::WHITE).size().x);
                let (rect, resp) = ui.allocate_exact_size(vec2(galley_w + 22.0, 26.0), Sense::click());
                let p = ui.painter();
                if sel {
                    p.rect_filled(rect, CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, self.col.panel);
                    p.rect_filled(Rect::from_min_size(rect.left_top(), vec2(rect.width(), 2.0)), CornerRadius::ZERO, self.col.accent);
                } else if resp.hovered() {
                    p.rect_filled(rect, CornerRadius::same(3), self.col.highlight);
                }
                p.text(rect.center(), Align2::CENTER_CENTER, &text, font.clone(), if sel { self.col.text } else { self.col.weak });
                if resp.clicked() {
                    self.tab = t;
                }
            }
        });
    }

    fn tab_content(&mut self, ui: &mut Ui) {
        // 6.9.2 panels: 18 px top padding; the Logs control fills its page (3 px margin)
        let margin = if self.tab == Tab::Logs { Margin::same(3) } else { Margin { left: 2, right: 4, top: 18, bottom: 4 } };
        Frame::new().fill(self.col.panel).inner_margin(margin).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            match self.tab {
                Tab::Info => self.tab_info(ui),
                Tab::Logs => self.tab_logs(ui),
                Tab::Settings => self.tab_settings(ui),
                t => {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match t {
                        Tab::Root => self.tab_root(ui),
                        Tab::Helpers => self.tab_helpers(ui),
                        Tab::Device => self.tab_device(ui),
                        _ => {
                            ui.label("Phone profiles are a BlueStacks 4 feature (hidden for BlueStacks 5).");
                        }
                    });
                }
            }
        });
    }

    fn path_link(ui: &mut Ui, rect: Rect, path: PathBuf) {
        let text = path.display().to_string();
        let clicked = Self::place(ui, rect, |ui| ui.add(egui::Link::new(&text)).on_hover_text(&text).clicked());
        if clicked {
            let _ = std::process::Command::new("explorer").arg(&path).spawn();
        }
    }

    /// AnyVMInfoControl: titles at x = 3, values at x = 159; Program Dir, Data Dir, Selected Instance, Version.
    fn tab_info(&mut self, ui: &mut Ui) {
        let Some(e) = self.engine.clone() else {
            ui.colored_label(self.col.red, self.load_error.clone().unwrap_or_default());
            return;
        };
        let inst = &e.backend().install;
        let caps = inst.caps();
        let area = ui.available_rect_before_wrap();
        let origin = Rect::from_min_size(area.min + vec2(4.0, 0.0), vec2(area.width() - 8.0, 146.0));
        // MainForm.ShowAttention: bold red label at the top, everything else moves down 20 px
        let supported = caps.0.major() == 5 && caps.0.minor() <= 22;
        let dy = if supported { 0.0 } else { 20.0 };
        if !supported {
            let mut msg = self.t("Static.NotSupport", "This version ({0}) is not supported").to_owned();
            if !msg.contains("{0}") {
                msg.push_str("{0}");
            }
            let msg = msg.replace("{0}", &inst.version);
            Self::place(ui, Self::at(origin, 3.0, 3.0, origin.width(), 16.0), |ui| ui.label(RichText::new(msg).strong().color(icons::LINK_OFF)));
        }
        let value_w = (origin.width() - 162.0).max(60.0);
        let rows: [(&str, &str, f32); 4] = [
            ("lcProgramDirTitle.Text", "Program Dir", 4.0),
            ("lcDataDirTitle.Text", "Data Dir", 38.0),
            ("lcSelectedDataDirTitle.Text", "Selected Instance", 71.0),
            ("lcVersionTitle.Text", "Version", 106.0),
        ];
        for (i, (k, en, y)) in rows.into_iter().enumerate() {
            let label = self.t(k, en).to_owned();
            Self::place(ui, Self::at(origin, 3.0, y + dy, 150.0, 16.0), |ui| ui.label(label));
            let v = Self::at(origin, 159.0, y + dy, value_w, 16.0);
            match i {
                0 => Self::path_link(ui, v, inst.install_dir.clone()),
                1 => Self::path_link(ui, v, inst.data_dir.clone()),
                2 => match self.primary() {
                    Some(p) => Self::path_link(ui, v, inst.vm_data_dir(&p.name)),
                    None => {
                        Self::place(ui, v, |ui| ui.label(""));
                    }
                },
                _ => {
                    Self::place(ui, v, |ui| ui.label(&inst.version));
                }
            }
        }
        // new: engine capabilities of this BlueStacks build
        let yes = |b: bool| if b { "yes" } else { "no" };
        let caps_text = format!(
            "Android 13 engine: {}   ·   Patch mode (5.22.150+): {}   ·   New instances: {}",
            yes(caps.android13()),
            yes(caps.patch_mode()),
            caps.creatable_engines().join(", ")
        );
        Self::place(ui, Self::at(origin, 3.0, 140.0 + dy, origin.width(), 16.0), |ui| ui.label(RichText::new(caps_text).small().color(self.col.weak)));

        // File Manager: 189 × 33, column icon, bottom-left; always enabled (6.9.2), opens once
        let label = self.t("sbFileManager.Text", "File Manager").to_owned();
        let btn = Rect::from_min_size(egui::pos2(area.left() + 4.0, area.bottom() - 35.0), vec2(189.0, 33.0));
        let tint = self.col.icon;
        let tex = self.icons.column.clone();
        let open = self.fm.open;
        let clicked = Self::place(ui, btn, |ui| {
            match &tex {
                Some(t) => ui.add_enabled(!open, Button::image_and_text(egui::Image::new(t).fit_to_exact_size(vec2(24.0, 24.0)).tint(tint), &label).min_size(btn.size())).clicked(),
                None => {
                    // vector fallback: draw the list glyph, then a text button padded past it
                    let r = ui.add_enabled(!open, Button::new(format!("      {label}")).min_size(btn.size()));
                    icons::column(ui.painter(), Rect::from_min_size(r.rect.min + vec2(10.0, 0.0), vec2(24.0, r.rect.height())), tint);
                    r.clicked()
                }
            }
        });
        if clicked {
            let primary = self.primary().map(|p| p.name);
            self.fm.show(primary.as_deref(), &e);
            self.log.push(Level::Info, "FileManager.Open");
        }
    }

    fn status_row(&self, ui: &mut Ui, label: &str, ok: Option<bool>, text: &str) {
        ui.label(label);
        ui.horizontal(|ui| {
            let c = match ok {
                Some(true) => self.col.green,
                Some(false) => self.col.red,
                None => self.col.weak,
            };
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, c);
            ui.label(text);
        });
        ui.end_row();
    }

    /// BSRootControl (Lock/Patch/Install SuperSu over Unlock/UnPatch/Update Su binary) + BSXposedControl.
    fn tab_root(&mut self, ui: &mut Ui) {
        let Some(caps) = self.caps() else { return };
        let primary = self.primary();
        let (lime, red) = (self.col.lime, self.col.dot_red);

        if caps.patch_mode() {
            self.tab_root_patch_mode(ui, &primary);
            return;
        }

        // Classic builds (≤ 5.22.130): 6.9.2's buttons, not ported (they modify the system disk).
        ui.add_space(3.0);
        let row = Self::flow_row(ui, 366.0, 49.0);
        let b = |x: f32, y: f32, w: f32| Self::at(row, x, y, w, 23.0);
        let items: [(&str, &str, Rect, Color32); 6] = [
            ("sbRootLock.Text", "Lock", b(0.0, 0.0, 75.0), red),
            ("sbRootPatch.Text", "Patch", b(80.0, 0.0, 75.0), lime),
            ("sbInstallSuperSu.Text", "Install SuperSu", b(159.0, 0.0, 136.0), lime),
            ("sbRootUnlock.Text", "Unlock", b(0.0, 26.0, 75.0), red),
            ("sbRootUnPatch.Text", "UnPatch", b(80.0, 26.0, 75.0), lime),
            ("sbUpdateSuperSu.Text", "Update Su binary", b(159.0, 26.0, 136.0), lime),
        ];
        for (k, en, r, dot) in items {
            let t = self.t(k, en).to_owned();
            self.button_at(ui, r, false, &t, Some(dot)).on_disabled_hover_text(NOT_PORTED);
        }
        ui.add_space(21.0);
        self.xposed_group(ui, &primary);
    }

    /// Root tab on patch-mode builds (≥ 5.22.150.1014): real Root / Un-root actions implemented with the
    /// BlueStacks-Root-GUI method (ported in `bst-bluestacks`), plus the status panel and attribution.
    fn tab_root_patch_mode(&mut self, ui: &mut Ui, primary: &Option<VmRow>) {
        let busy = self.ops.contains("root");
        let stopped = primary.as_ref().is_some_and(|p| !p.is_running && !p.is_busy);
        let rooted = primary.as_ref().and_then(|p| self.root.as_ref().and_then(|r| r.instances.get(&p.name))).map(|i| i.su_patched).unwrap_or(false);
        let any_rooted = self.root.as_ref().map(|r| r.instances.values().any(|i| i.su_patched)).unwrap_or(false);
        let vm = primary.as_ref().map(|p| p.name.clone()).unwrap_or_default();

        group(self.col, ui, "Root (BlueStacks 5.22.150+)", |ui| {
            ui.horizontal(|ui| {
                let r = ui.add_enabled(stopped && !busy && !rooted, Button::new("Root this instance").min_size(vec2(150.0, 26.0)));
                icons::dot(ui.painter(), r.rect, if stopped && !rooted { self.col.lime } else { self.col.lime.gamma_multiply(0.35) });
                if r.on_hover_text("Patch HD-Player + MIM, set enable_root_access, patch the guest su in Data.vhdx").clicked() {
                    self.ask_root(&vm, true);
                }
                let r = ui.add_enabled(stopped && !busy && rooted, Button::new("Un-root this instance").min_size(vec2(150.0, 26.0)));
                icons::dot(ui.painter(), r.rect, if stopped && rooted { self.col.dot_red } else { self.col.dot_red.gamma_multiply(0.35) });
                if r.clicked() {
                    self.ask_root(&vm, false);
                }
            });
            ui.add_space(4.0);
            if ui.add_enabled(!busy && !any_rooted, Button::new("Un-patch engine (HD-Player, MIM)").min_size(vec2(230.0, 24.0)))
                .on_hover_text("Restore the original executables from their .prepatch.bak backups")
                .on_disabled_hover_text(if any_rooted { "Un-root every instance first" } else { "no running task" })
                .clicked()
            {
                self.confirm = Some(Confirm::UnPatchEngine {
                    text: "Restore HD-Player.exe and HD-MultiInstanceManager.exe from their .prepatch.bak backups?\n\nClose BlueStacks completely first.".to_owned(),
                });
            }
            if busy {
                ui.add_space(2.0);
                ui.label(RichText::new(format!("{} …", self.log.last_info)).small().color(self.col.weak));
            }
        });

        ui.add_space(8.0);
        group(self.col, ui, "Root status", |ui| {
            match self.root.as_ref().and_then(|r| r.install.as_ref()) {
                None => {
                    ui.label("reading…");
                }
                Some(s) => {
                    egui::Grid::new("root").num_columns(2).spacing(vec2(16.0, 6.0)).show(ui, |ui| {
                        use bst_bluestacks::root::ExePatch::*;
                        let ok = |p| match p {
                            Patched => Some(true),
                            Replaced => Some(false),
                            _ => None,
                        };
                        self.status_row(ui, "HD-Player.exe", ok(s.player), s.player.label());
                        self.status_row(ui, "HD-MultiInstanceManager.exe", ok(s.mim), s.mim.label());
                        self.status_row(ui, "bst.feature.rooting", None, if s.feature_rooting { "1" } else { "0" });
                        self.status_row(ui, "bluestacks.conf read-only", None, if s.conf_locked { "yes (root persistence)" } else { "no" });
                        if let Some(p) = primary {
                            let i = self.root.as_ref().and_then(|r| r.instances.get(&p.name));
                            let (ra, su) = i.map(|i| (i.enable_root_access, i.su_patched)).unwrap_or_default();
                            self.status_row(ui, &format!("{}: enable_root_access", p.name), Some(ra), if ra { "1" } else { "0" });
                            self.status_row(ui, &format!("{}: su for apps", p.name), Some(su), if su { "patched (suroot.json)" } else { "not patched" });
                        }
                    });
                }
            }
            ui.add_space(6.0);
            if ui.add_enabled(!self.ops.contains("root-status"), Button::new("Refresh")).clicked() {
                self.refresh_root();
            }
        });

        ui.add_space(8.0);
        self.xposed_group(ui, primary);

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Rooting method ported from").small().color(self.col.weak));
            ui.hyperlink_to(RichText::new("BlueStacks-Root-GUI").small(), ROOT_GUI_URL);
            ui.label(RichText::new("by RobThePCGuy (GPL-3.0). Close BlueStacks before rooting; the instance must be stopped.").small().color(self.col.weak));
        });
    }

    /// Xposed (Nougat 7.1) actions, shown on every Root tab but enabled only for a connected Nougat instance.
    fn xposed_group(&mut self, ui: &mut Ui, primary: &Option<VmRow>) {
        use bst_bluestacks::instance::{bitness_from_name, AndroidGen};
        let nougat = primary.as_ref().map(|p| AndroidGen::from_name(&p.name) == AndroidGen::Nougat).unwrap_or(false);
        let ready = nougat && primary.as_ref().is_some_and(|p| p.is_connected && p.is_running && !p.is_busy);
        let busy = self.ops.contains("xposed");
        let vm = primary.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        let want64 = primary.as_ref().map(|p| bitness_from_name(&p.name) == 64).unwrap_or(false);
        let title = self.t("lcXposedTitle.Text", "Xposed (Nougat 7.1)").to_owned();
        group(self.col, ui, &title, |ui| {
            if !nougat {
                ui.label(RichText::new("Select a Nougat 7.1 instance (it must be running, connected and rooted).").small().color(self.col.weak));
            }
            let lime = self.col.lime;
            ui.horizontal(|ui| {
                let patch = self.t("sbXposedPatch.Text", "Patch").to_owned();
                let unpatch = self.t("sbXposedUnPatch.Text", "UnPatch").to_owned();
                if self.xbtn(ui, ready && !busy, &patch, lime).clicked() {
                    self.run_xposed(&vm, "patch", want64);
                }
                if self.xbtn(ui, ready && !busy, &unpatch, lime).clicked() {
                    self.run_xposed(&vm, "unpatch", want64);
                }
                let install = self.t("sbXposedInstall.Text", "Install").to_owned();
                if self.xbtn(ui, ready && !busy, &install, lime).on_hover_text("Needs Utils\\XposedInstaller_3.1.5.apk next to the exe").clicked() {
                    self.run_xposed(&vm, "install", want64);
                }
                let flash = self.t("sbXposedFlash.Text", "Flash").to_owned();
                if self.xbtn(ui, ready && !busy, &flash, lime).on_hover_text("Needs Utils\\xposed-v89-sdk25-x86*.zip next to the exe").clicked() {
                    self.run_xposed(&vm, "flash", want64);
                }
            });
            if busy {
                ui.add_space(2.0);
                ui.label(RichText::new(format!("{} …", self.log.last_info)).small().color(self.col.weak));
            }
        });
    }

    fn xbtn(&self, ui: &mut Ui, enabled: bool, text: &str, dot: Color32) -> egui::Response {
        let r = ui.add_enabled(enabled, Button::new(text).min_size(vec2(75.0, 23.0)));
        icons::dot(ui.painter(), r.rect, if enabled { dot } else { dot.gamma_multiply(0.35) });
        r
    }

    fn run_xposed(&mut self, vm: &str, action: &'static str, want64: bool) {
        let vm = vm.to_owned();
        self.run("xposed", move |e, tx| {
            let send = |l: &str| {
                let _ = tx.send(UiMsg::Log(Level::Info, format!("Xposed:{l}")));
            };
            let r = match action {
                "patch" => e.xposed_patch(&vm, true, send),
                "unpatch" => e.xposed_patch(&vm, false, send),
                "install" => e.xposed_install(&vm, send),
                _ => e.xposed_flash(&vm, want64, send),
            };
            match r {
                Ok(lines) => {
                    for l in lines {
                        let _ = tx.send(UiMsg::Log(Level::Info, format!("Xposed.{action}:{vm}:{l}")));
                    }
                }
                Err(err) => {
                    let _ = tx.send(UiMsg::Log(Level::Fatal, format!("CRITICAL Xposed.{action}:{vm}:{err}")));
                }
            }
        });
    }

    fn ask_root(&mut self, vm: &str, on: bool) {
        if vm.is_empty() {
            return;
        }
        if on {
            let text = format!(
                "Root {vm}?\n\nThis patches HD-Player.exe and HD-MultiInstanceManager.exe (backed up to .prepatch.bak), sets enable_root_access=1, and patches the guest su inside Data.vhdx (backed up to Data.vhdx.suroot.json).\n\nClose BlueStacks completely first. Reversible with Un-root."
            );
            self.confirm = Some(Confirm::Root { vm: vm.to_owned(), text });
        } else {
            let text = format!("Un-root {vm}?\n\nRestores the guest su from Data.vhdx.suroot.json and sets enable_root_access=0. The engine patches are shared, so un-patch them separately once no instance is rooted.");
            self.confirm = Some(Confirm::UnRoot { vm: vm.to_owned(), text });
        }
    }

    fn tab_helpers(&mut self, ui: &mut Ui) {
        let p = self.primary();
        let adb_ok = p.as_ref().is_some_and(|p| p.is_connected && p.is_running && !p.is_busy);
        let stopped_ok = p.as_ref().is_some_and(|p| !p.is_running && !p.is_busy);
        let vm = p.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        let (lime, red) = (self.col.lime, self.col.dot_red);
        let (patch, unpatch) = (self.t("sbHomeScreenPatch.Text", "Patch").to_owned(), self.t("sbHomeScreentUnPatch.Text", "UnPatch").to_owned());

        // Hide Launcher (BS5)
        let row = Self::flow_row(ui, 279.0, 25.0);
        let tip = self.t("lcBSHideLauncher.ToolTip", "Install any Launcher before the patch").to_owned();
        let title = self.t("lcBSHideLauncher.Text", "Hide Launcher").to_owned();
        Self::place(ui, Self::at(row, 3.0, 0.0, 115.0, 25.0), |ui| ui.label(title).on_hover_text(tip));
        let busy = self.ops.contains("launcher");
        if self.button_at(ui, Self::at(row, 120.0, 0.0, 75.0, 23.0), adb_ok && !busy, &patch, Some(lime)).clicked() {
            let vm = vm.clone();
            self.run("launcher", move |e, tx| {
                let pkg = e.launcher_hide(&vm);
                let _ = tx.send(UiMsg::Launcher(vm, pkg));
            });
        }
        if self.button_at(ui, Self::at(row, 200.0, 0.0, 75.0, 23.0), adb_ok && !busy, &unpatch, Some(lime)).clicked() {
            let pkg = self.hidden_launcher.get(&vm).cloned();
            let vm = vm.clone();
            self.run("launcher", move |e, _| {
                e.launcher_unhide(&vm, pkg.as_deref());
            });
        }

        // Factory Reset (BS5): size combo 71 × 23 at x = 123, Apply (red dot)
        let row = Self::flow_row(ui, 279.0, 25.0);
        let title = self.t("lcFactoryResetTitle.Text", "Factory Reset").to_owned();
        Self::place(ui, Self::at(row, 3.0, 0.0, 115.0, 25.0), |ui| ui.label(title));
        Self::place(ui, Self::at(row, 123.0, 1.0, 71.0, 23.0), |ui| {
            ui.add_enabled_ui(false, |ui| {
                ComboBox::from_id_salt("reset_size").width(71.0).selected_text(RESET_SIZES[self.reset_size]).show_ui(ui, |ui| {
                    for (i, s) in RESET_SIZES.iter().enumerate() {
                        ui.selectable_value(&mut self.reset_size, i, *s);
                    }
                });
            })
            .response
            .on_disabled_hover_text("BlueStacks 5.22 resets from its own template (fixed size)");
        });
        let apply = self.t("sbApply.Text", "Apply").to_owned();
        if self.button_at(ui, Self::at(row, 200.0, 1.0, 75.0, 23.0), stopped_ok && !self.ops.contains("disk"), &apply, Some(red)).clicked() {
            self.ask_factory_reset(&vm);
        }

        // Compress drives: Prepare (lime, not ported), Compress (red)
        let row = Self::flow_row(ui, 279.0, 25.0);
        let title = self.t("lcCompressDriveTitle.Text", "Compress drives").to_owned();
        Self::place(ui, Self::at(row, 3.0, 0.0, 115.0, 25.0), |ui| ui.label(title));
        let prep = self.t("sbZeroFill.Text", "Prepare").to_owned();
        if self.button_at(ui, Self::at(row, 120.0, 0.0, 75.0, 23.0), adb_ok && !self.ops.contains("disk"), &prep, Some(lime)).clicked() {
            let vm = vm.clone();
            self.run("disk", move |e, _| {
                e.zero_fill(&vm);
            });
        }
        let comp = self.t("sbCompress.Text", "Compress").to_owned();
        if self.button_at(ui, Self::at(row, 200.0, 0.0, 75.0, 23.0), stopped_ok && !self.ops.contains("disk"), &comp, Some(red)).clicked() {
            self.ask_compress(&vm);
        }
    }

    fn ask_factory_reset(&mut self, vm: &str) {
        let Some(e) = &self.engine else { return };
        match bst_bluestacks::disks::plan_data_reset(&e.backend().install, vm) {
            Ok(plan) => {
                let mut text = format!(
                    "All apps, accounts and settings of {vm} will be erased.\n\nData disk: {}\nTemplate: {}",
                    plan.target.display(),
                    plan.template.display()
                );
                if plan.drops_su_patch {
                    text.push_str("\n\n⚠ This instance has the BlueStacks-Root-GUI su patch. It is removed by the reset; run Root-GUI again afterwards.");
                }
                self.confirm = Some(Confirm::FactoryReset { vm: vm.to_owned(), text });
            }
            Err(err) => self.log.push(Level::Fatal, format!("CRITICAL FactoryReset:{vm}:{err}")),
        }
    }

    fn ask_compress(&mut self, vm: &str) {
        let Some(e) = &self.engine else { return };
        let Some(disk) = bst_bluestacks::disks::data_disk(&e.backend().install, vm) else {
            self.log.push(Level::Fatal, format!("CRITICAL Compress:{vm}: no data disk"));
            return;
        };
        let size = std::fs::metadata(&disk).map(|m| m.len()).unwrap_or(0) as f64 / (1u64 << 30) as f64;
        let mut text = format!("Compact the data disk of {vm}?\n\n{} ({size:.2} GiB)\nBstkVMMgr modifymedium disk … --compact", disk.display());
        if e.backend().install.vm_data_dir(vm).join(bst_bluestacks::disks::SUROOT_SIDECAR).exists() {
            text.push_str("\n\n⚠ Not yet verified whether compaction keeps the BlueStacks-Root-GUI su patch intact.");
        }
        self.confirm = Some(Confirm::Compress { vm: vm.to_owned(), text });
    }

    /// AnyVMDeviceControl: one AnyVMDeviceUniversalControl per property (430 × 26: label x = 3, textbox 125 at
    /// x = 81, Random / Read / Apply 69 × 23 at x = 210 / 284 / 357), then AnyVMGpsControl.
    fn tab_device(&mut self, ui: &mut Ui) {
        let p = self.primary();
        let adb_ok = p.as_ref().is_some_and(|p| p.is_connected && p.is_running && !p.is_busy);
        let stopped_ok = p.as_ref().is_some_and(|p| !p.is_running && !p.is_busy);
        let vm = p.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        let lime = self.col.lime;
        let (random, read, apply) = (
            self.t("sbGenerateRandomProperty.Text", "Random").to_owned(),
            self.t("sbReadProperty.Text", "Read").to_owned(),
            self.t("sbApplyProperty.Text", "Apply").to_owned(),
        );
        let field = |ui: &mut Ui, r: Rect, v: &mut String, max: usize| {
            Self::place(ui, r, |ui| ui.add(TextEdit::singleline(v).char_limit(max).min_size(r.size()).desired_width(r.width())));
        };

        // IMEI: mask \d*, max 15
        let row = Self::flow_row(ui, 430.0, 26.0);
        Self::place(ui, Self::at(row, 3.0, 0.0, 76.0, 26.0), |ui| ui.label("IMEI"));
        field(ui, Self::at(row, 81.0, 2.0, 125.0, 23.0), &mut self.imei, 15);
        self.imei.retain(|c| c.is_ascii_digit());
        if self.button_at(ui, Self::at(row, 210.0, 2.0, 69.0, 23.0), true, &random, None).clicked() {
            self.imei = bst_android::random::imei();
        }
        if self.button_at(ui, Self::at(row, 284.0, 2.0, 69.0, 23.0), adb_ok, &read, Some(lime)).clicked() {
            let vm = vm.clone();
            self.run("imei", move |e, tx| {
                let _ = tx.send(UiMsg::Imei(e.get_imei(&vm)));
            });
        }
        if self.button_at(ui, Self::at(row, 357.0, 2.0, 69.0, 23.0), adb_ok, &apply, Some(lime)).on_hover_text("Runtime only on BlueStacks 5.22 (bug 28)").clicked() {
            let (vm, v) = (vm.clone(), self.imei.clone());
            self.run("imei", move |e, _| {
                e.set_imei(&vm, &v);
            });
        }

        // Android ID: mask [0-9A-Fa-f]*, max 16
        let row = Self::flow_row(ui, 430.0, 26.0);
        Self::place(ui, Self::at(row, 3.0, 0.0, 76.0, 26.0), |ui| ui.label("Android ID"));
        field(ui, Self::at(row, 81.0, 2.0, 125.0, 23.0), &mut self.android_id, 16);
        self.android_id.retain(|c| c.is_ascii_hexdigit());
        if self.button_at(ui, Self::at(row, 210.0, 2.0, 69.0, 23.0), true, &random, None).clicked() {
            self.android_id = bst_android::random::android_id();
        }
        if self.button_at(ui, Self::at(row, 284.0, 2.0, 69.0, 23.0), adb_ok, &read, Some(lime)).clicked() {
            let vm = vm.clone();
            self.run("aid", move |e, tx| {
                let _ = tx.send(UiMsg::AndroidId(e.get_android_id(&vm)));
            });
        }
        if self.button_at(ui, Self::at(row, 357.0, 2.0, 69.0, 23.0), adb_ok, &apply, Some(lime)).on_hover_text("6.9.2 method: runtime only on BlueStacks 5.22").clicked() {
            let (vm, v) = (vm.clone(), self.android_id.clone());
            self.run("aid", move |e, _| {
                e.set_android_id(&vm, &v);
            });
        }

        // AnyVMGpsControl (431 × 60): Random / Apply on the Longitude row, Read hidden (6.9.2)
        let row = Self::flow_row(ui, 431.0, 58.0);
        let (lat_t, lon_t) = (self.t("lcLatitudeTitle.Text", "Latitude").to_owned(), self.t("lcLongitudeTitle.Text", "Longitude").to_owned());
        Self::place(ui, Self::at(row, 3.0, 3.0, 76.0, 23.0), |ui| ui.label(lat_t));
        field(ui, Self::at(row, 81.0, 3.0, 125.0, 23.0), &mut self.lat, 32);
        Self::place(ui, Self::at(row, 3.0, 32.0, 76.0, 23.0), |ui| ui.label(lon_t));
        field(ui, Self::at(row, 81.0, 32.0, 125.0, 23.0), &mut self.lon, 32);
        gps_mask(&mut self.lat);
        gps_mask(&mut self.lon);
        let r = self.t("sbGenerateRandomGps.Text", "Random").to_owned();
        if self.button_at(ui, Self::at(row, 210.0, 32.0, 69.0, 23.0), true, &r, None).clicked() {
            let (la, lo) = bst_android::random::gps();
            self.lat = bst_android::device::format_n14(la);
            self.lon = bst_android::device::format_n14(lo);
        }
        let a = self.t("sbApplyGps.Text", "Apply").to_owned();
        if self.button_at(ui, Self::at(row, 357.0, 32.0, 69.0, 23.0), adb_ok, &a, Some(lime)).clicked() {
            let (vm, la, lo) = (vm.clone(), self.lat.clone(), self.lon.clone());
            self.run("gps", move |e, _| {
                e.set_gps(&vm, &la, &lo);
            });
        }

        // new: persistent Android ID through bluestacks.conf (doc 07 §5.2)
        ui.add_space(10.0);
        let row = Self::flow_row(ui, 430.0, 26.0);
        Self::place(ui, Self::at(row, 3.0, 0.0, 280.0, 26.0), |ui| {
            ui.label(RichText::new("Android ID → bluestacks.conf (instance stopped, next boot)").small().color(self.col.weak))
        });
        let valid = self.android_id.len() == 16;
        if self
            .button_at(ui, Self::at(row, 357.0, 2.0, 69.0, 23.0), stopped_ok && valid, "Save", Some(self.col.dot_red))
            .on_hover_text("Persistent: writes bst.instance.<vm>.android_id to bluestacks.conf; applied at the next boot")
            .clicked()
        {
            let (vm, v) = (vm.clone(), self.android_id.clone());
            self.run("aid", move |e, _| {
                e.set_android_id_persistent(&vm, &v);
            });
        }
    }

    /// LogExendControl: list on top, *Request:* row, then *Open debug log* / *Open folder* / *Terminal* and the
    /// filter box (bottom right). Multi-select (click, Ctrl+click, Shift+click), Ctrl+C copies.
    fn tab_logs(&mut self, ui: &mut Ui) {
        let p = self.primary();
        let adb_ok = p.as_ref().is_some_and(|p| p.is_connected && p.is_running && !p.is_busy);
        let area = ui.available_rect_before_wrap();
        let (w, h) = (area.width(), area.height());
        let o = area;

        // list
        let list = Self::at(o, 0.0, 0.0, w, (h - 66.0).max(40.0));
        let font = FontId::proportional(13.0);
        let ids: Vec<u64> = self.log.filtered(&self.filter).map(|l| l.id).collect();
        let mut clicked: Option<(u64, egui::Modifiers)> = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(list).layout(Layout::top_down(Align::Min)), |ui| {
            Frame::new().fill(self.col.bg).stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color)).show(ui, |ui| {
                ui.set_min_size(list.size() - vec2(2.0, 2.0));
                egui::ScrollArea::both().id_salt("loglist").auto_shrink([false, false]).show(ui, |ui| {
                    for l in self.log.filtered(&self.filter) {
                        let c = if l.display.to_uppercase().contains("CRITICAL") { icons::LINK_OFF } else { self.col.text };
                        let sel = self.log_sel.contains(&l.id);
                        let galley = ui.painter().layout_no_wrap(l.display.clone(), font.clone(), c);
                        let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x.max(ui.available_width()), 18.0), Sense::click());
                        if sel {
                            ui.painter().rect_filled(r, CornerRadius::ZERO, self.col.accent.gamma_multiply(0.45));
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, CornerRadius::ZERO, self.col.highlight);
                        }
                        ui.painter().galley(r.left_center() + vec2(3.0, -galley.size().y / 2.0), galley, c);
                        if resp.clicked() {
                            clicked = Some((l.id, ui.input(|i| i.modifiers)));
                        }
                    }
                });
            });
        });
        if let Some((id, m)) = clicked {
            if m.shift {
                if let (Some(a), Some(b)) = (ids.iter().position(|x| Some(*x) == self.log_anchor), ids.iter().position(|x| *x == id)) {
                    let (a, b) = (a.min(b), a.max(b));
                    if !m.command {
                        self.log_sel.clear();
                    }
                    self.log_sel.extend(&ids[a..=b]);
                }
            } else if m.command {
                if !self.log_sel.remove(&id) {
                    self.log_sel.insert(id);
                }
                self.log_anchor = Some(id);
            } else {
                self.log_sel.clear();
                self.log_sel.insert(id);
                self.log_anchor = Some(id);
            }
        }
        if !self.log_sel.is_empty() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            let text: String = self.log.filtered(&self.filter).filter(|l| self.log_sel.contains(&l.id)).map(|l| format!("{}\r\n", l.display)).collect();
            ui.ctx().copy_text(text);
        }

        // Request: row
        let y = h - 62.0;
        let req = self.t("lcHttpRequest.Text", "Request:").to_owned();
        Self::place(ui, Self::at(o, 5.0, y, 48.0, 26.0), |ui| ui.label(req).on_hover_text("Direct request"));
        let te = Self::at(o, 54.0, y, (w - 141.0).max(60.0), 26.0);
        Self::place(ui, te, |ui| ui.add_enabled(false, TextEdit::singleline(&mut self.request).min_size(te.size()).desired_width(te.width())));
        let s = self.t("sbSendHttpRequest.Text", "Send").to_owned();
        self.button_at(ui, Self::at(o, w - 82.0, y, 79.0, 26.0), false, &s, None).on_disabled_hover_text(NOT_PORTED);

        // bottom row
        let y = h - 30.0;
        let (a, b, c) = (
            self.t("sbOpenLogFile.Text", "Open debug log").to_owned(),
            self.t("sbOpenLocalSettingsFolder.Text", "Open folder").to_owned(),
            self.t("sbOpenTerminal.Text", "Terminal").to_owned(),
        );
        if self.button_at(ui, Self::at(o, 3.0, y, 120.0, 26.0), true, &a, None).clicked() {
            let f = logbuf::today_file();
            if f.exists() {
                let _ = std::process::Command::new("explorer").arg(&f).spawn();
            } else {
                self.log.push(Level::Info, "File not found");
            }
        }
        if self.button_at(ui, Self::at(o, 128.0, y, 93.0, 26.0), true, &b, None).clicked() {
            let d = crate::settings::app_dir();
            if d.exists() {
                let _ = std::process::Command::new("explorer").arg(d).spawn();
            }
        }
        if self.button_at(ui, Self::at(o, 226.0, y, 79.0, 26.0), adb_ok, &c, Some(self.col.lime)).clicked() {
            self.open_terminal();
        }
        let prompt = self.t("teFilter.NullValuePrompt", "filter").to_owned();
        let fr = Self::at(o, w - 115.0, y, 111.0, 26.0);
        Self::place(ui, fr, |ui| ui.add(TextEdit::singleline(&mut self.filter).hint_text(prompt).min_size(fr.size()).desired_width(fr.width())));
        ui.allocate_rect(area, Sense::hover());
    }

    /// 6.9.2 Terminal: an interactive `adb shell` on the primary instance in a console window.
    fn open_terminal(&mut self) {
        let (Some(e), Some(p)) = (&self.engine, self.primary()) else { return };
        let Some(port) = p.adb_port else { return };
        let adb = e.backend().install.adb_exe();
        let r = std::process::Command::new("cmd")
            .args(["/c", "start", &format!("Terminal session: {}", p.name), "cmd", "/k"])
            .arg(format!("\"{}\" -e -s 127.0.0.1:{port} shell", adb.display()))
            .spawn();
        self.log.push(Level::Info, format!("Terminal:{}:{}", p.name, r.is_ok()));
    }

    /// Settings page (two 50 % columns, padding 4/18): left Web server, Emulator, Theme, Language, (bottom) ADB Server
    /// Auto Restart; right Check update.
    fn tab_settings(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let col_w = ((area.width() - 8.0) / 2.0 - 8.0).max(160.0);
        let left = Rect::from_min_size(area.min + vec2(6.0, 2.0), vec2(col_w, area.height() - 4.0));
        let right = Rect::from_min_size(area.min + vec2(6.0 + col_w + 16.0, 2.0), vec2(col_w, area.height() - 4.0));

        // WebServerControl: button 28 high, link (centred) below
        let start_t = self.t("sbWebServerStart.Text", "Start HTTP Server").to_owned();
        let starting = self.ops.contains("web");
        if self.button_at(ui, Self::at(left, 0.0, 0.0, col_w, 28.0), !starting, &start_t, None).clicked() {
            self.start_web_server();
        }
        let primary = self.primary().map(|p| p.name).unwrap_or_else(|| "Android".into());
        let link = self.web.as_ref().map(|w| w.config.link(&primary));
        let lr = Self::at(left, 0.0, 30.0, col_w, 25.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(lr).layout(Layout::centered_and_justified(egui::Direction::LeftToRight)), |ui| {
            let text = link.clone().unwrap_or_else(|| self.settings.web_config().link(&primary));
            if ui.add_enabled(link.is_some(), egui::Link::new(&text)).clicked() {
                let key = self.web.as_ref().map(|w| w.config.key.clone()).unwrap_or_default();
                let _ = std::process::Command::new("explorer").arg(format!("{text}?apiKey={key}&command=&param1=&param2=")).spawn();
            }
        });

        // Emulator / Theme / Language selectors (245 × 48: label + combo)
        let mut y = 76.0;
        let label = |o: &str| match o {
            "_nxt" => "BlueStacks 5".to_owned(),
            "_msi5" => "MSI App Player 5".to_owned(),
            "_nxt_cn" => "BlueStacks 5 (CN)".to_owned(),
            o => format!("BlueStacks{o}"),
        };
        let emu_t = self.t("lcEmulatorSelectorTitle.Text", "Emulator").to_owned();
        Self::place(ui, Self::at(left, 0.0, y, col_w, 18.0), |ui| ui.label(emu_t));
        let mut oem = self.settings.oem().to_owned();
        let mut list = self.oems.clone();
        if !list.contains(&oem) {
            list.insert(0, oem.clone());
        }
        Self::place(ui, Self::at(left, 0.0, y + 20.0, col_w, 24.0), |ui| {
            ComboBox::from_id_salt("emu").width(col_w).selected_text(label(&oem)).show_ui(ui, |ui| {
                for o in &list {
                    ui.selectable_value(&mut oem, o.clone(), label(o));
                }
            })
        });
        if oem != self.settings.oem() {
            self.settings.set_oem(&oem);
            let _ = self.settings.save();
            self.log.push(Level::Info, format!("Settings.Emulator:{oem}"));
            // 6.9.2 SmartExitHelper: the emulator change restarts the application
            self.restart = true;
        }
        y += 50.0;
        let theme_t = self.t("lcThemeSelectorTitle.Text", "Theme").to_owned();
        Self::place(ui, Self::at(left, 0.0, y, col_w, 18.0), |ui| ui.label(theme_t));
        let mut th = self.theme;
        Self::place(ui, Self::at(left, 0.0, y + 20.0, col_w, 24.0), |ui| {
            ComboBox::from_id_salt("theme").width(col_w).selected_text(PALETTES[th].name).show_ui(ui, |ui| {
                for (i, p) in PALETTES.iter().enumerate() {
                    ui.selectable_value(&mut th, i, p.name).on_hover_text(p.devexpress);
                }
            })
        });
        if th != self.theme {
            self.theme = th;
            self.col = theme::apply(ui.ctx(), &PALETTES[th]);
            self.settings.set_theme(PALETTES[th].name);
            let _ = self.settings.save();
        }
        y += 50.0;
        let lang_t = self.t("lcLanguageSelectorTitle.Text", "Language").to_owned();
        Self::place(ui, Self::at(left, 0.0, y, col_w, 18.0), |ui| ui.label(lang_t));
        let mut lang = self.lang.name.clone();
        Self::place(ui, Self::at(left, 0.0, y + 20.0, col_w, 24.0), |ui| {
            ComboBox::from_id_salt("lang").width(col_w).selected_text(&lang).show_ui(ui, |ui| {
                for l in &self.langs {
                    ui.selectable_value(&mut lang, l.clone(), l);
                }
            })
        });
        if lang != self.lang.name {
            self.lang = Lang::load(&lang);
            self.settings.set_language(&lang);
            let _ = self.settings.save();
        }
        // ADB Server Auto Restart, anchored to the bottom
        let mut auto = self.settings.adb_auto_restart();
        let cb_t = self.t("ceAdbAutoRestart.Text", "ADB Server Auto Restart").to_owned();
        let changed = Self::place(ui, Rect::from_min_size(egui::pos2(left.left(), left.bottom() - 24.0), vec2(col_w, 20.0)), |ui| ui.checkbox(&mut auto, cb_t).changed());
        if changed {
            self.settings.set_adb_auto_restart(auto);
            if let Some(e) = &self.engine {
                e.set_auto_restart(auto);
            }
            let _ = self.settings.save();
        }
        // File Manager in the main window (new; not a 6.9.2 option)
        let mut in_window = self.settings.fm_in_window();
        let fmw_t = self.t("ceFmInWindow.Text", "File Manager in main window").to_owned();
        let fmw_changed = Self::place(ui, Rect::from_min_size(egui::pos2(left.left(), left.bottom() - 48.0), vec2(col_w, 20.0)), |ui| {
            ui.checkbox(&mut in_window, fmw_t).on_hover_text("Show the File Manager inside this window with a Back button, instead of a separate window").changed()
        });
        if fmw_changed {
            self.settings.set_fm_in_window(in_window);
            let _ = self.settings.save();
        }

        // CheckUpdateControl: button, version link, radio group (CheckUpdateIndex)
        let t = self.t("sbCheckUpdate.Text", "Check update").to_owned();
        self.button_at(ui, Self::at(right, 0.0, 0.0, col_w, 28.0), false, &t, None).on_disabled_hover_text("No release channel yet");
        let mut idx = self.settings.check_update_index();
        let before = idx;
        Self::place(ui, Self::at(right, 0.0, 61.0, col_w, 110.0), |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for (i, (k, en)) in [
                    ("rGroupUpdate.0.Description", "Every day"),
                    ("rGroupUpdate.1.Description", "Every week"),
                    ("rGroupUpdate.2.Description", "Every month"),
                    ("rGroupUpdate.3.Description", "Disable"),
                ]
                .into_iter()
                .enumerate()
                {
                    ui.radio_value(&mut idx, i, self.t(k, en));
                }
            })
        });
        if idx != before {
            self.settings.set_check_update_index(idx);
            let _ = self.settings.save();
        }

        // UI size / UI density / scroll speed (new; applied live, saved to settings.json)
        let mut sy = 180.0;
        let ui_size_t = self.t("lcUiSizeTitle.Text", "UI size").to_owned();
        Self::place(ui, Self::at(right, 0.0, sy, col_w, 18.0), |ui| ui.label(ui_size_t));
        let mut sz = self.settings.ui_size().to_owned();
        Self::place(ui, Self::at(right, 0.0, sy + 20.0, col_w, 24.0), |ui| {
            ComboBox::from_id_salt("ui_size").width(col_w).selected_text(&sz).show_ui(ui, |ui| {
                for o in ["Small", "Medium", "Large"] {
                    ui.selectable_value(&mut sz, o.to_owned(), o);
                }
            })
        });
        if sz != self.settings.ui_size() {
            self.settings.set_ui_size(&sz);
            let _ = self.settings.save();
        }
        sy += 52.0;
        let ui_dens_t = self.t("lcUiDensityTitle.Text", "UI density").to_owned();
        Self::place(ui, Self::at(right, 0.0, sy, col_w, 18.0), |ui| ui.label(ui_dens_t));
        let mut den = self.settings.ui_density().to_owned();
        Self::place(ui, Self::at(right, 0.0, sy + 20.0, col_w, 24.0), |ui| {
            ComboBox::from_id_salt("ui_density").width(col_w).selected_text(&den).show_ui(ui, |ui| {
                for o in ["Dense", "Normal", "Relaxed"] {
                    ui.selectable_value(&mut den, o.to_owned(), o);
                }
            })
        });
        if den != self.settings.ui_density() {
            self.settings.set_ui_density(&den);
            let _ = self.settings.save();
        }
        sy += 52.0;
        let scroll_t = self.t("lcScrollSpeedTitle.Text", "Scroll speed").to_owned();
        Self::place(ui, Self::at(right, 0.0, sy, col_w, 18.0), |ui| ui.label(scroll_t));
        let mut scr = self.settings.scroll_speed().to_owned();
        Self::place(ui, Self::at(right, 0.0, sy + 20.0, col_w, 24.0), |ui| {
            ComboBox::from_id_salt("scroll_speed").width(col_w).selected_text(&scr).show_ui(ui, |ui| {
                for o in ["Slow", "Normal", "Fast", "Very Fast"] {
                    ui.selectable_value(&mut scr, o.to_owned(), o);
                }
            })
        });
        if scr != self.settings.scroll_speed() {
            self.settings.set_scroll_speed(&scr);
            let _ = self.settings.save();
        }

        ui.allocate_rect(area, Sense::hover());
    }

    /// Settings → *Start HTTP Server* (`WebServer.RunAll` with `ApiKey`, `ApiAddress`, `ApiPort`).
    fn start_web_server(&mut self) {
        let Some(e) = &self.engine else { return };
        if self.web.is_some() {
            return; // already listening (6.9.2 re-ran RunAll, which kept the existing listeners)
        }
        match e.start_web_server(self.settings.web_config()) {
            Ok(w) => self.web = Some(w),
            Err(err) => self.log.push(Level::Fatal, format!("CRITICAL WebServer:{err}")),
        }
    }

    fn confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.confirm else { return };
        let (title, text) = match c {
            Confirm::FactoryReset { text, .. } => (self.t("lcFactoryResetTitle.Text", "Factory Reset").to_owned(), text.clone()),
            Confirm::Compress { text, .. } => (self.t("lcCompressDriveTitle.Text", "Compress drives").to_owned(), text.clone()),
            Confirm::Root { text, .. } => ("Root instance".to_owned(), text.clone()),
            Confirm::UnRoot { text, .. } => ("Un-root instance".to_owned(), text.clone()),
            Confirm::UnPatchEngine { text } => ("Un-patch engine".to_owned(), text.clone()),
        };
        let mut answer = None;
        egui::Modal::new(Id::unique("confirm")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading(&title);
            ui.add_space(6.0);
            ui.label(&text);
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(self.t("sbCancel.Text", "Cancel")).clicked() {
                    answer = Some(false);
                }
                if ui.button(RichText::new("OK").strong()).clicked() {
                    answer = Some(true);
                }
            });
        });
        match answer {
            Some(true) => {
                let c = self.confirm.take();
                match c {
                    Some(Confirm::FactoryReset { vm, .. }) => self.run("disk", move |e, tx| {
                        if let Err(err) = e.factory_reset(&vm) {
                            let _ = tx.send(UiMsg::Log(Level::Fatal, format!("CRITICAL FactoryReset:{vm}:{err}")));
                        }
                    }),
                    Some(Confirm::Root { vm, .. }) => self.run("root", move |e, tx| {
                        let send = |l: &str| { let _ = tx.send(UiMsg::Log(Level::Info, format!("Root:{l}"))); };
                        match e.root_instance(&vm, send) {
                            Ok(lines) => for l in lines { let _ = tx.send(UiMsg::Log(Level::Info, format!("Root:{vm}:{l}"))); },
                            Err(err) => { let _ = tx.send(UiMsg::Log(Level::Fatal, format!("CRITICAL Root:{vm}:{err}"))); }
                        }
                        let _ = tx.send(UiMsg::RefreshRoot);
                    }),
                    Some(Confirm::UnRoot { vm, .. }) => self.run("root", move |e, tx| {
                        let send = |l: &str| { let _ = tx.send(UiMsg::Log(Level::Info, format!("UnRoot:{l}"))); };
                        match e.unroot_instance(&vm, send) {
                            Ok(lines) => for l in lines { let _ = tx.send(UiMsg::Log(Level::Info, format!("UnRoot:{vm}:{l}"))); },
                            Err(err) => { let _ = tx.send(UiMsg::Log(Level::Fatal, format!("CRITICAL UnRoot:{vm}:{err}"))); }
                        }
                        let _ = tx.send(UiMsg::RefreshRoot);
                    }),
                    Some(Confirm::UnPatchEngine { .. }) => self.run("root", move |e, tx| {
                        match e.unroot_engine(|l| { let _ = tx.send(UiMsg::Log(Level::Info, format!("UnRoot:{l}"))); }) {
                            Ok(lines) => for l in lines { let _ = tx.send(UiMsg::Log(Level::Info, format!("UnRoot:engine:{l}"))); },
                            Err(err) => { let _ = tx.send(UiMsg::Log(Level::Fatal, format!("CRITICAL UnRoot:engine:{err}"))); }
                        }
                        let _ = tx.send(UiMsg::RefreshRoot);
                    }),
                    Some(Confirm::Compress { vm, .. }) => self.run("disk", move |e, tx| {
                        let m = match e.compact_data_disk(&vm) {
                            Ok((a, b)) => (Level::Info, format!("Compress:{vm}:{:.2} GiB -> {:.2} GiB", a as f64 / 1073741824.0, b as f64 / 1073741824.0)),
                            Err(err) => (Level::Fatal, format!("CRITICAL Compress:{vm}:{err}")),
                        };
                        let _ = tx.send(UiMsg::Log(m.0, m.1));
                    }),
                    None => {}
                }
            }
            Some(false) => self.confirm = None,
            None => {}
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let status = if self.ops.is_empty() { self.log.last_info.clone() } else { format!("{} …", self.log.last_info) };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format!("BSTweaker Reborn {VERSION}")).small().color(self.col.weak));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(status).color(self.col.text)).truncate());
                });
            });
        });
    }

    /// Grow the window to the File Manager's size while it is shown in-window, and restore the previous size
    /// when it closes. Sent only on the open/close transition so it never fights a manual resize.
    fn sync_fm_window(&mut self, ctx: &egui::Context, embedded_fm: bool) {
        if embedded_fm && !self.fm_window_grown {
            self.fm_window_grown = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1000.0, 640.0)));
        } else if !embedded_fm && self.fm_window_grown {
            self.fm_window_grown = false;
            // Leaving the FM resets to the windowed main view, even if the user maximised while in it.
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(820.0, 420.0)));
        }
    }

    fn screenshot_logic(&mut self, ctx: &egui::Context) {
        if self.opts.file_manager && !self.fm.open && !self.shot_requested {
            // screenshot scaffolding: open the FM for a connected instance (fall back to the primary)
            let conn = self.rows().into_iter().find(|r| r.is_connected).or_else(|| self.primary());
            if let (Some(p), Some(e)) = (conn, self.engine.clone()) {
                self.fm.show(Some(&p.name), &e);
            }
        }
        let Some(path) = self.opts.screenshot.clone() else { return };
        // give the monitors a few ticks to fill in running/connected before capturing
        let fm_wait = self.opts.file_manager && (!self.fm.open || self.fm.is_loading() || ctx.input(|i| i.time) < 7.0);
        let t = ctx.input(|i| i.time);
        if self.shot_requested || self.frame_no < 3 || t < 4.0 || (fm_wait && t < 30.0) {
            if !self.shot_requested {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
            return;
        }
        self.shot_requested = true;
        let tx = self.tx.clone();
        let c2 = ctx.clone();
        let cb = egui::ScreenshotCallback::new(move |img| {
            let [w, h] = img.size;
            let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            let r = image::RgbaImage::from_raw(w as u32, h as u32, bytes)
                .ok_or_else(|| "bad image".to_owned())
                .and_then(|im| im.save(&path).map_err(|e| e.to_string()))
                .map(|_| path.clone());
            let _ = tx.send(UiMsg::ShotSaved(r));
            c2.request_repaint();
        });
        if self.fm.open && !self.settings.fm_in_window() {
            self.fm.shot = Some(cb);
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(cb));
        }
    }
}

/// A throw-away BlueStacks 5.22 layout in the temp folder: conf with five instances, empty disks.
fn demo_install() -> std::io::Result<BlueStacks5> {
    let root = std::env::temp_dir().join("bstweaker-reborn-demo");
    let data = root.join("Engine");
    let names = [("Rvc64", "#1 Main"), ("Rvc64_1", "#2 Farm"), ("Rvc64_2", "#3 Testing"), ("Tiramisu64", "Android 13"), ("Pie64_3", "Old games")];
    let mut conf = String::from("bst.enable_adb_access=\"1\"\nbst.feature.rooting=\"1\"\n");
    for (i, (n, d)) in names.iter().enumerate() {
        std::fs::create_dir_all(data.join(n))?;
        conf.push_str(&format!("bst.instance.{n}.display_name=\"{d}\"\nbst.instance.{n}.status.adb_port=\"{}\"\nbst.instance.{n}.enable_root_access=\"1\"\nbst.instance.{n}.android_id=\"{}\"\n", 5555 + 10 * i, bst_android::random::android_id()));
    }
    std::fs::write(root.join("bluestacks.conf"), conf)?;
    Ok(BlueStacks5 {
        install: bst_bluestacks::Install {
            oem: "_nxt".into(),
            install_dir: root.join("Program"),
            data_dir: data,
            user_defined_dir: root,
            version: "5.22.262.1001".into(),
        },
    })
}

/// 6.9.2 GPS textbox mask `-{0,1}\d{0,3}[,|.]{0,1}\d{0,20}`: input is cut at the first character that breaks it.
fn gps_mask(s: &mut String) {
    let mut out = String::new();
    let mut stage = 0; // 0 sign, 1 int digits, 2 separator seen
    let (mut int_n, mut frac_n) = (0, 0);
    for c in s.chars() {
        match (stage, c) {
            (0, '-') if out.is_empty() => out.push(c),
            (0 | 1, d) if d.is_ascii_digit() && int_n < 3 => {
                stage = 1;
                int_n += 1;
                out.push(d);
            }
            (0 | 1, ',' | '|' | '.') => {
                stage = 2;
                out.push(c);
            }
            (2, d) if d.is_ascii_digit() && frac_n < 20 => {
                frac_n += 1;
                out.push(d);
            }
            _ => break,
        }
    }
    if out != *s {
        *s = out;
    }
}

fn group<R>(col: Colors, ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(col.panel)
        .stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.label(RichText::new(title).strong());
                ui.add_space(2.0);
            }
            add(ui)
        })
        .inner
}


impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Global UI preferences: size (zoom), density (spacing + list row heights), scroll speed.
        let density = self.settings.ui_density_factor();
        let zoom = self.settings.ui_size_factor();
        if (ctx.zoom_factor() - zoom).abs() > f32::EPSILON {
            ctx.set_zoom_factor(zoom);
        }
        let scroll_mul = self.settings.scroll_speed_mul();
        if (scroll_mul - 1.0).abs() > f32::EPSILON {
            ctx.input_mut(|i| i.smooth_scroll_delta *= scroll_mul);
        }
        ctx.all_styles_mut(|s| {
            s.spacing.item_spacing.y = (4.0_f32 * density).round();
            s.spacing.button_padding.y = (3.0_f32 * density).round().max(1.0);
            s.spacing.interact_size.y = (18.0_f32 * density).round();
        });
        self.fm.density = density;
        self.frame_no += 1;
        self.pump();

        // same-window File Manager (setting FmInWindow): the FM takes over the central area with a Back button
        let embedded_fm = self.engine.is_some() && self.settings.fm_in_window() && self.fm.open && (self.opts.screenshot.is_none() || self.opts.file_manager);
        let was_open = self.fm.open;
        self.sync_fm_window(&ctx, embedded_fm);

        egui::Panel::bottom("status").exact_size(25.0).frame(Frame::new().fill(self.col.panel).inner_margin(Margin::symmetric(8, 2))).show(ui, |ui| {
            self.status_bar(ui)
        });
        if embedded_fm {
            let e = self.engine.clone().unwrap();
            egui::CentralPanel::default().frame(Frame::new().fill(self.col.bg).inner_margin(Margin::same(0))).show(ui, |ui| {
                self.fm.ui_embedded(ui, &e, &self.lang, self.col, &self.icons);
            });
        } else {
            egui::Panel::left("main")
                .exact_size(310.0)
                .resizable(false)
                .frame(Frame::new().fill(self.col.bg).inner_margin(Margin::same(6)))
                .show(ui, |ui| self.main_panel(ui));
            egui::CentralPanel::default().frame(Frame::new().fill(self.col.bg).inner_margin(Margin { left: 4, right: 6, top: 6, bottom: 6 })).show(ui, |ui| {
                self.tab_strip(ui);
                self.tab_content(ui);
            });
        }
        self.confirm_modal(&ctx);
        if let Some(e) = self.engine.clone() {
            if !embedded_fm {
                let last = self.log.last_info.clone();
                self.fm.ui(&ctx, &e, &self.lang, self.col, &self.icons, &last);
            }
            for st in std::mem::take(&mut self.fm.status) {
                let lvl = if st.contains("CRITICAL") { Level::Fatal } else { Level::Info };
                self.log.push(lvl, st);
            }
            if self.fm.favourites_dirty {
                self.fm.favourites_dirty = false;
                self.settings.set_favourites(&self.fm.favourites);
                let _ = self.settings.save();
            }
            if was_open && !self.fm.open {
                let (l, r) = self.fm.paths();
                let (l, r) = (l.to_owned(), r.to_owned());
                self.settings.set_fm_paths(&l, &r);
                let _ = self.settings.save();
            }
        }
        self.screenshot_logic(&ctx);

        if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
            self.last_pos = Some(r.min);
        }
        if self.fm.open && !self.settings.fm_in_window() && self.opts.screenshot.is_none() && ctx.input(|i| i.viewport().close_requested()) {
            // 6.9.2 hides the main window's close box while the File Manager is a separate window
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd_to(egui::ViewportId::from_hash_of(crate::fm::VIEWPORT), egui::ViewportCommand::Focus);
        } else if ctx.input(|i| i.viewport().close_requested()) {
            // A disk/root write must finish first (process::exit below would kill it mid-write).
            let writing = self.opts.screenshot.is_none() && (self.ops.contains("disk") || self.ops.contains("root"));
            if writing {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if self.log.last_info != CLOSE_DEFERRED {
                    self.log.push(Level::Info, CLOSE_DEFERRED);
                }
            } else {
                if let Some(p) = self.last_pos {
                    self.settings.set_start_pos(p.x, p.y);
                }
                if self.opts.screenshot.is_none() && self.opts.theme.is_none() {
                    let _ = self.settings.save();
                }
                // Exit at once instead of letting eframe tear down: the background threads (monitors, ADB
                // probes) are read-only, and joining them on drop is what made the window linger at close.
                // Screenshot/theme runs fall through to eframe's own close so their capture still completes.
                if self.opts.screenshot.is_none() && self.opts.theme.is_none() {
                    std::process::exit(0);
                }
            }
        }
        if self.restart {
            if let Some(p) = self.last_pos {
                self.settings.set_start_pos(p.x, p.y);
            }
            let _ = self.settings.save();
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).args(std::env::args().skip(1)).spawn();
            }
            // the new process waits up to 5 s for the single-instance mutex
            std::process::exit(0);
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}
