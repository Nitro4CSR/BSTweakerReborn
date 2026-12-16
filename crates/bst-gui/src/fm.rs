//! File Manager window — 6.9.2 `FileManagerForm` / `FileManagerControl` / `FilePanelControl` (doc 03 §11, doc 04).
//!
//! Two panels; each shows Windows or any instance (source selector), with drive buttons, path, favourites, star
//! toggle and refresh. Grid columns Name / Size / Owner / Group / Attribute (the last three only for instances).
//! Keys F2 Rename, F3/Enter Open, F5 Copy, F6 Move, F7 Folder (Shift+F7 File), F8/Del Delete, Tab switches panel,
//! Backspace opens `..`. Context menu: Create Folder, Create File, Open, Rename, Delete (+ Change owner /
//! Change permissions on instances). Drag & drop between panels = Copy.

use crate::i18n::Lang;
use crate::icons::{self, IconSet};
use crate::theme::Colors;
use bst_engine::fm::{self, CopyJob, Item, Progress, Source};
use bst_engine::Engine;
use eframe::egui::{
    self, pos2, vec2, Align, Button, Color32, CornerRadius, FontId, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, TextEdit, Ui,
    ViewportBuilder, ViewportId,
};
use egui_extras::{Column, TableBuilder};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

pub const VIEWPORT: &str = "bstr-file-manager";

/// 6.9.2 `FMNameForm.SetForbidden`.
const FORBIDDEN_ANDROID: &str = "|\\?*<\":>+[]/'";
const FORBIDDEN_WINDOWS: &str = "<>:\"/\\|?*";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SortCol {
    Name,
    Size,
    Owner,
    Group,
    Attr,
}

struct Panel {
    src: Source,
    path: String,
    edit: String,
    /// listing without `..`
    items: Vec<Item>,
    /// display order (indices into `rows()`), `..` first
    order: Vec<usize>,
    home: Option<Item>,
    /// selected rows by full path
    sel: BTreeSet<String>,
    cursor: Option<usize>,
    anchor: Option<usize>,
    sort: Option<(SortCol, bool)>,
    loading: bool,
    error: Option<String>,
    gen: u64,
    focus_names: Vec<String>,
    focus_index: Option<usize>,
    drives: Vec<String>,
}

impl Panel {
    fn new(src: Source, path: String) -> Self {
        Self {
            drives: fm::drives(&src),
            src,
            edit: path.clone(),
            path,
            items: vec![],
            order: vec![],
            home: None,
            sel: BTreeSet::new(),
            cursor: None,
            anchor: None,
            sort: None,
            loading: false,
            error: None,
            gen: 0,
            focus_names: vec![],
            focus_index: None,
        }
    }

    fn rows(&self) -> Vec<&Item> {
        self.home.iter().chain(self.items.iter()).collect()
    }

    /// Row at display position `pos`.
    fn row(&self, pos: usize) -> Option<&Item> {
        let rows = self.rows();
        self.order.get(pos).and_then(|&i| rows.get(i).copied())
    }

    fn len(&self) -> usize {
        self.order.len()
    }

    fn resort(&mut self) {
        let rows = self.rows();
        let mut idx: Vec<usize> = (0..rows.len()).collect();
        if let Some((col, asc)) = self.sort {
            let start = usize::from(self.home.is_some());
            idx[start..].sort_by(|&a, &b| {
                let (x, y) = (rows[a], rows[b]);
                let o = match col {
                    SortCol::Name => x.name.to_lowercase().cmp(&y.name.to_lowercase()),
                    SortCol::Size => x.len.cmp(&y.len),
                    SortCol::Owner => x.owner.cmp(&y.owner),
                    SortCol::Group => x.group.cmp(&y.group),
                    SortCol::Attr => x.attr.cmp(&y.attr),
                };
                if asc { o } else { o.reverse() }
            });
        }
        self.order = idx;
    }

    fn join(&self, name: &str) -> String {
        match self.src {
            Source::Windows => Path::new(&self.path).join(name).display().to_string(),
            Source::Vm(_) => bst_android::fs::join(&self.path, name),
        }
    }

    /// 6.9.2 `GetSelectedCells`: selection without `..`; the focused row when nothing is selected.
    fn targets(&self) -> Vec<Item> {
        let mut v: Vec<Item> = (0..self.len()).filter_map(|k| self.row(k)).filter(|r| r.name != ".." && self.sel.contains(&r.full)).cloned().collect();
        if v.is_empty() {
            if let Some(r) = self.cursor.and_then(|c| self.row(c)).filter(|r| r.name != "..") {
                v.push(r.clone());
            }
        }
        v
    }

    fn focused(&self) -> Option<Item> {
        self.cursor.and_then(|c| self.row(c)).cloned()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NameOp {
    Folder,
    File,
    Rename,
}

enum Dialog {
    Name { op: NameOp, text: String, old: Option<Item> },
    Copy { mv: bool, from: usize, to: usize, items: Vec<Item>, overwrite: bool },
    DeleteAndroid { items: Vec<Item> },
    Perms { item: Item, bits: u32, recursive: bool, no_x_files: bool },
    Owner { item: Item, uid: u32, gid: u32, recursive: bool },
    Message(String),
}

enum Msg {
    Listed { panel: usize, gen: u64, path: String, result: Result<Vec<Item>, String> },
    Done { label: String, result: Result<String, String>, refresh: [bool; 2], focus: Option<(usize, Vec<String>)> },
    Packages(String, Vec<(u32, String)>),
}

struct Job {
    title: String,
    prog: Arc<Progress>,
    counted: bool,
}

#[derive(Clone)]
struct DragPayload {
    from: usize,
}

pub struct FileManager {
    pub open: bool,
    panels: [Panel; 2],
    active: usize,
    dialog: Option<Dialog>,
    job: Option<Job>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    packages: HashMap<String, Vec<(u32, String)>>,
    /// Log lines for the main log (6.9.2 logs every file operation).
    pub status: Vec<String>,
    pub shot: Option<egui::ScreenshotCallback>,
    opened_at: Option<f64>,
    /// 6.9.2 `Settings.FavouritesFolders` (both sides in one list).
    pub favourites: Vec<String>,
    pub favourites_dirty: bool,
    sources: Vec<(Source, String)>,
    del_hover: bool,
    /// UI density factor set by the host each frame (1.0 = normal); scales list row heights.
    pub density: f32,
}

fn fmt_size(len: i64, folder: &str) -> String {
    if len < 0 {
        return folder.to_owned();
    }
    // DevExpress "N0": thousands separators
    let s = len.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn user_folder(sub: &str) -> String {
    std::env::var("USERPROFILE").map(|h| Path::new(&h).join(sub).display().to_string()).unwrap_or_default()
}

impl FileManager {
    pub fn new(left: String, right: String, favourites: Vec<String>) -> Self {
        let (tx, rx) = mpsc::channel();
        let left = if left.is_empty() { fm::windows_drives().into_iter().next().unwrap_or_else(|| "C:\\".into()) } else { left };
        let right = if right.is_empty() { "/".to_owned() } else { right };
        let src = |p: &str| if p.starts_with('/') { Source::Vm(String::new()) } else { Source::Windows };
        Self {
            open: false,
            panels: [Panel::new(src(&left), left), Panel::new(src(&right), right)],
            active: 0,
            dialog: None,
            job: None,
            tx,
            rx,
            packages: HashMap::new(),
            status: vec![],
            shot: None,
            opened_at: None,
            favourites,
            favourites_dirty: false,
            sources: vec![],
            del_hover: false,
            density: 1.0,
        }
    }

    pub fn paths(&self) -> (&str, &str) {
        (&self.panels[0].path, &self.panels[1].path)
    }

    pub fn is_loading(&self) -> bool {
        self.panels.iter().any(|p| p.loading)
    }

    /// Open the window. Panels on an Android path show the primary instance (6.9.2 `EngineInitHelper.GetVmName`).
    pub fn show(&mut self, primary: Option<&str>, engine: &Engine) {
        let rows = engine.rows();
        self.sources = std::iter::once((Source::Windows, "Windows".to_owned())).chain(rows.iter().map(|r| (Source::Vm(r.name.clone()), r.title.clone()))).collect();
        let fallback = primary.map(str::to_owned).or_else(|| rows.first().map(|r| r.name.clone()));
        for i in 0..2 {
            if let Source::Vm(vm) = &self.panels[i].src {
                if vm.is_empty() || !rows.iter().any(|r| &r.name == vm) {
                    match &fallback {
                        Some(f) => self.panels[i].src = Source::Vm(f.clone()),
                        None => {
                            self.panels[i].src = Source::Windows;
                            self.panels[i].path = fm::windows_drives().into_iter().next().unwrap_or_default();
                        }
                    }
                }
            }
            self.panels[i].drives = fm::drives(&self.panels[i].src);
        }
        self.open = true;
        self.opened_at = None;
        self.refresh(0, engine);
        self.refresh(1, engine);
    }

    fn refresh(&mut self, i: usize, engine: &Engine) {
        let p = &mut self.panels[i];
        if p.focus_names.is_empty() {
            p.focus_names = p.sel.iter().cloned().collect();
            if p.focus_names.is_empty() {
                p.focus_index = p.cursor;
            }
        }
        let path = p.path.clone();
        self.navigate(i, path, engine);
    }

    fn navigate(&mut self, i: usize, path: String, engine: &Engine) {
        let p = &mut self.panels[i];
        p.gen += 1;
        p.loading = true;
        p.edit = path.clone();
        let (gen, src, tx, e) = (p.gen, p.src.clone(), self.tx.clone(), engine.clone());
        std::thread::spawn(move || {
            let result = fm::list(&e, &src, &path);
            let _ = tx.send(Msg::Listed { panel: i, gen, path, result });
        });
    }

    fn set_source(&mut self, i: usize, src: Source, engine: &Engine) {
        let p = &mut self.panels[i];
        p.src = src;
        p.drives = fm::drives(&p.src);
        p.sel.clear();
        p.sort = None;
        let first = p.drives.first().cloned().unwrap_or_default();
        self.navigate(i, first, engine);
    }

    fn pump(&mut self, engine: &Engine) {
        let msgs: Vec<Msg> = self.rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Listed { panel, gen, path, result } => {
                    let p = &mut self.panels[panel];
                    if gen != p.gen {
                        continue;
                    }
                    p.loading = false;
                    match result {
                        Ok(items) => {
                            let home = fm::home(&p.src, &path);
                            let changed = p.path != path;
                            p.home = (home.full != path).then_some(home);
                            p.items = items;
                            p.path = path.clone();
                            p.edit = path;
                            p.error = None;
                            p.resort();
                            p.sel.clear();
                            if !p.focus_names.is_empty() {
                                let names = std::mem::take(&mut p.focus_names);
                                let mut last = None;
                                for pos in 0..p.len() {
                                    if let Some(r) = p.row(pos).cloned() {
                                        if names.iter().any(|n| *n == r.full || *n == r.name) {
                                            if r.name != ".." {
                                                p.sel.insert(r.full.clone());
                                            }
                                            last = Some(pos);
                                        }
                                    }
                                }
                                p.cursor = last.or(if changed { Some(0) } else { p.cursor });
                            } else if let Some(fi) = p.focus_index.take() {
                                p.cursor = Some(fi.min(p.len().saturating_sub(1)));
                            } else if changed {
                                p.cursor = Some(0);
                            }
                            if p.cursor.is_some_and(|c| c >= p.len()) {
                                p.cursor = p.len().checked_sub(1);
                            }
                            p.anchor = p.cursor;
                        }
                        Err(e) => {
                            let first_load = p.items.is_empty() && p.home.is_none();
                            p.error = Some(e.trim().to_owned());
                            p.edit = p.path.clone();
                            // 6.9.2 created a missing start folder; here the panel falls back to its first drive
                            if first_load {
                                if let Some(d) = p.drives.first().cloned().filter(|d| *d != path) {
                                    p.path = d.clone();
                                    self.navigate(panel, d, engine);
                                }
                            }
                        }
                    }
                }
                Msg::Done { label, result, refresh, focus } => {
                    self.job = None;
                    match result {
                        Ok(info) => self.status.push(format!("FileManager.{label}:true{}", if info.is_empty() { String::new() } else { format!(":{info}") })),
                        Err(e) => {
                            self.status.push(format!("CRITICAL FileManager.{label}:{e}"));
                            self.dialog = Some(Dialog::Message(e));
                        }
                    }
                    if let Some((i, names)) = focus {
                        self.panels[i].focus_names = names;
                    }
                    for (i, r) in refresh.iter().enumerate() {
                        if *r {
                            self.refresh(i, engine);
                        }
                    }
                }
                Msg::Packages(vm, p) => {
                    self.packages.insert(vm, p);
                }
            }
        }
    }

    /// Run `f` on a worker thread; refreshes the given panels afterwards.
    #[allow(clippy::too_many_arguments)]
    fn spawn(
        &mut self,
        engine: &Engine,
        label: &str,
        progress_title: Option<&str>,
        refresh: [bool; 2],
        focus: Option<(usize, Vec<String>)>,
        f: impl FnOnce(&Engine, &Progress) -> Result<String, String> + Send + 'static,
    ) {
        let prog = Arc::new(Progress::default());
        self.job = Some(match progress_title {
            Some(t) => Job { title: t.to_owned(), prog: prog.clone(), counted: true },
            None => Job { title: label.to_owned(), prog: prog.clone(), counted: false },
        });
        let (e, tx, label) = (engine.clone(), self.tx.clone(), label.to_owned());
        std::thread::spawn(move || {
            let result = f(&e, &prog);
            let _ = tx.send(Msg::Done { label, result, refresh, focus });
        });
    }

    fn open_row(&mut self, i: usize, pos: usize, engine: &Engine) {
        let Some(r) = self.panels[i].row(pos).cloned() else { return };
        if r.is_dir() {
            if r.name == ".." {
                // 6.9.2: focus the folder we came from
                let from = self.panels[i].path.clone();
                self.panels[i].focus_names = vec![from];
            }
            self.navigate(i, r.full, engine);
            return;
        }
        let src = self.panels[i].src.clone();
        let (e, tx) = (engine.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let result = fm::open(&e, &src, &r.full).map(|_| r.full.clone());
            let _ = tx.send(Msg::Done { label: "Open".into(), result, refresh: [false, false], focus: None });
        });
    }

    // ---------- commands ----------

    /// Start the instance this panel is pointed at. Non-blocking; once the instance has booted the
    /// user refreshes the panel to list it. 6.9.2 started instances from the main grid only.
    fn start_instance(&mut self, vm: &str, engine: &Engine) {
        let (e, tx, name) = (engine.clone(), self.tx.clone(), vm.to_owned());
        self.status.push(format!("FileManager.Start:{name}"));
        std::thread::spawn(move || {
            let ok = e.start_vm(&name);
            let result = if ok { Ok(name) } else { Err("Start failed".to_owned()) };
            let _ = tx.send(Msg::Done { label: "Start".into(), result, refresh: [false, false], focus: None });
        });
    }

    fn cmd_open(&mut self, engine: &Engine) {
        if let Some(c) = self.panels[self.active].cursor {
            self.open_row(self.active, c, engine);
        }
    }

    fn cmd_rename(&mut self) {
        if let Some(r) = self.panels[self.active].focused().filter(|r| r.name != "..") {
            self.dialog = Some(Dialog::Name { op: NameOp::Rename, text: r.name.clone(), old: Some(r) });
        }
    }

    /// 6.9.2 `CreateFileFolder`: the name box starts with the focused row's name.
    fn cmd_create(&mut self, file: bool) {
        let name = self.panels[self.active].focused().map(|r| r.name).filter(|n| n != "..").unwrap_or_default();
        self.dialog = Some(Dialog::Name { op: if file { NameOp::File } else { NameOp::Folder }, text: name, old: None });
    }

    fn cmd_copy(&mut self, mv: bool, from: usize, to: usize) {
        let items = self.panels[from].targets();
        if !items.is_empty() {
            self.dialog = Some(Dialog::Copy { mv, from, to, items, overwrite: true });
        }
    }

    /// 6.9.2: no confirmation; Windows → Recycle Bin. Instances keep a confirmation here (no undo there).
    fn cmd_delete(&mut self, engine: &Engine) {
        let items = self.panels[self.active].targets();
        if items.is_empty() {
            return;
        }
        if self.panels[self.active].src.is_windows() {
            self.exec_delete(items, engine);
        } else {
            self.dialog = Some(Dialog::DeleteAndroid { items });
        }
    }

    fn exec_delete(&mut self, items: Vec<Item>, engine: &Engine) {
        let i = self.active;
        let p = &mut self.panels[i];
        p.focus_index = p.cursor;
        p.sel.clear();
        let src = p.src.clone();
        let mut refresh = [false; 2];
        refresh[i] = true;
        let paths: Vec<String> = items.iter().map(|r| r.full.clone()).collect();
        self.spawn(engine, "Delete", None, refresh, None, move |e, _| fm::delete(e, &src, &paths).map(|_| paths.join(", ")));
    }

    fn exec_name(&mut self, op: NameOp, text: String, old: Option<Item>, engine: &Engine) {
        let text = text.trim().to_owned();
        if text.is_empty() || old.as_ref().is_some_and(|o| o.name == text) {
            return;
        }
        let i = self.active;
        let (src, target) = (self.panels[i].src.clone(), self.panels[i].join(&text));
        let mut refresh = [false; 2];
        refresh[i] = true;
        let label = match op {
            NameOp::Folder => "CreateDirectory",
            NameOp::File => "CreateFile",
            NameOp::Rename => "Rename",
        };
        self.spawn(engine, label, None, refresh, Some((i, vec![target.clone()])), move |e, _| {
            match op {
                NameOp::Folder => fm::create_dir(e, &src, &target),
                NameOp::File => fm::create_file(e, &src, &target),
                NameOp::Rename => fm::rename(e, &src, &old.map(|o| o.full).unwrap_or_default(), &target),
            }
            .map(|_| target.clone())
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_copy(&mut self, mv: bool, from: usize, to: usize, items: Vec<Item>, overwrite: bool, engine: &Engine, title: &str) {
        let (fsrc, tsrc, dest) = (self.panels[from].src.clone(), self.panels[to].src.clone(), self.panels[to].path.clone());
        let names: Vec<String> = items.iter().map(|r| r.name.clone()).collect();
        let mut refresh = [false; 2];
        refresh[from] = mv;
        refresh[to] = true;
        let label = if mv { "Move" } else { "Copy" };
        self.spawn(engine, label, Some(title), refresh, Some((to, names)), move |e, prog| {
            let job = CopyJob { engine: e, from: fsrc, to: tsrc, overwrite, prog };
            let st = if mv { fm::move_items(&job, &items, &dest)? } else { job.run(&items, &dest)? };
            Ok(format!("{} copied, {} skipped", st.copied, st.skipped))
        });
    }

    // ---------- UI ----------

    pub fn ui(&mut self, ctx: &egui::Context, engine: &Engine, lang: &Lang, col: Colors, icons: &IconSet, last_log: &str) {
        if !self.open {
            return;
        }
        self.pump(engine);
        let mut vp = ViewportBuilder::default().with_title("File Manager").with_inner_size([1000.0, 520.0]).with_min_inner_size([760.0, 360.0]);
        if let Some(icon) = crate::icons::app_icon() {
            vp = vp.with_icon(icon);
        }
        ctx.show_viewport_immediate(ViewportId::from_hash_of(VIEWPORT), vp, |ui, _| {
            if ui.ctx().input(|i| i.viewport().close_requested()) {
                self.open = false;
                return;
            }
            self.keys(ui.ctx(), engine);
            // status bar (6.9.2: last log message + site link)
            egui::Panel::bottom("fm_status").exact_size(25.0).frame(egui::Frame::new().fill(col.panel).inner_margin(egui::Margin::symmetric(8, 2))).show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("BSTweaker Reborn {}", crate::app::VERSION)).small().color(col.weak));
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(last_log).truncate());
                        });
                    });
                });
            });
            self.body(ui, engine, lang, col, icons);
            let now = ui.ctx().input(|i| i.time);
            let t0 = *self.opened_at.get_or_insert(now);
            if self.shot.is_some() && !self.is_loading() && now - t0 > 2.0 {
                if let Some(cb) = self.shot.take() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Screenshot(cb));
                }
            }
            if self.is_loading() || self.job.is_some() || self.shot.is_some() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
        });
    }

    /// Render the File Manager inside the main window (same-window mode). A top bar with a *Back* button
    /// returns to the main view; the host window keeps its own status bar. No separate OS window.
    pub fn ui_embedded(&mut self, ui: &mut Ui, engine: &Engine, lang: &Lang, col: Colors, icons: &IconSet) {
        if !self.open {
            return;
        }
        self.pump(engine);
        self.keys(ui.ctx(), engine);
        egui::Panel::top("fm_top").exact_size(30.0).frame(egui::Frame::new().fill(col.panel).inner_margin(egui::Margin::symmetric(6, 3))).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                if ui.add(Button::new(lang.t("sbFMBack.Text", "\u{2190} Back")).min_size(vec2(70.0, 22.0))).on_hover_text("Back to the main window").clicked() {
                    self.open = false;
                }
                ui.add_space(6.0);
                ui.label(RichText::new("File Manager").strong().color(col.text));
            });
        });
        self.body(ui, engine, lang, col, icons);
        if self.is_loading() || self.job.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Shared content (button bar, the two panels, dialogs, progress), used by both the separate window and
    /// the embedded view.
    fn body(&mut self, ui: &mut Ui, engine: &Engine, lang: &Lang, col: Colors, icons: &IconSet) {
        egui::Panel::bottom("fm_buttons").exact_size(32.0).frame(egui::Frame::new().fill(col.bg).inner_margin(egui::Margin::symmetric(3, 3))).show(ui, |ui| {
            self.button_bar(ui, engine, lang)
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(col.bg).inner_margin(egui::Margin::symmetric(3, 2))).show(ui, |ui| {
            ui.columns(2, |cols| {
                for (i, c) in cols.iter_mut().enumerate() {
                    self.panel_ui(c, i, engine, lang, col, icons);
                }
            });
        });
        self.dialogs(ui.ctx(), engine, lang, col);
        self.progress(ui.ctx(), lang);
    }

    fn keys(&mut self, ctx: &egui::Context, engine: &Engine) {
        if self.dialog.is_some() || self.job.is_some() || ctx.egui_wants_keyboard_input() {
            return;
        }
        const KEYS: [Key; 16] = [
            Key::F2,
            Key::F3,
            Key::F5,
            Key::F6,
            Key::F7,
            Key::F8,
            Key::Delete,
            Key::Tab,
            Key::Enter,
            Key::Backspace,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::Home,
            Key::End,
            Key::PageUp,
            Key::PageDown,
        ];
        let (k, m) = ctx.input(|i| (KEYS.into_iter().find(|k| i.key_pressed(*k)), i.modifiers));
        let Some(k) = k else { return };
        ctx.input_mut(|i| i.consume_key(m, k));
        let a = self.active;
        match k {
            Key::F2 => self.cmd_rename(),
            Key::F3 | Key::Enter => self.cmd_open(engine),
            Key::F5 => self.cmd_copy(false, a, 1 - a),
            Key::F6 => self.cmd_copy(true, a, 1 - a),
            Key::F7 => self.cmd_create(m.shift),
            Key::F8 | Key::Delete => self.cmd_delete(engine),
            Key::Tab => self.active = 1 - a,
            Key::Backspace => {
                // 6.9.2: focus row 0 and open it when it is ".."
                if self.panels[a].row(0).is_some_and(|r| r.name == "..") {
                    self.open_row(a, 0, engine);
                }
            }
            _ => {
                let p = &mut self.panels[a];
                let n = p.len();
                if n == 0 {
                    return;
                }
                let c = p.cursor.unwrap_or(0);
                let next = match k {
                    Key::ArrowUp => c.saturating_sub(1),
                    Key::ArrowDown => (c + 1).min(n - 1),
                    Key::Home => 0,
                    Key::End => n - 1,
                    Key::PageUp => c.saturating_sub(15),
                    _ => (c + 15).min(n - 1),
                };
                p.cursor = Some(next);
                if m.shift {
                    let anchor = p.anchor.unwrap_or(c);
                    p.sel = (anchor.min(next)..=anchor.max(next)).filter_map(|k| p.row(k)).filter(|r| r.name != "..").map(|r| r.full.clone()).collect();
                } else {
                    p.sel.clear();
                    p.anchor = Some(next);
                }
            }
        }
    }

    fn button_bar(&mut self, ui: &mut Ui, engine: &Engine, lang: &Lang) {
        let enabled = self.job.is_none() && !self.panels.iter().any(|p| p.loading);
        let shift = ui.ctx().input(|i| i.modifiers.shift);
        let gap = 4.0;
        let w = (ui.available_width() - 5.0 * gap) / 6.0;
        let sz = vec2(w, 24.0);
        let a = self.active;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let b = |ui: &mut Ui, t: &str| ui.add_enabled(enabled, Button::new(t).min_size(sz));
            if b(ui, lang.t("sbFMRename.Text", "F2 Rename")).clicked() {
                self.cmd_rename();
            }
            if b(ui, lang.t("sbFMOpen.Text", "F3 Open")).clicked() {
                self.cmd_open(engine);
            }
            if b(ui, lang.t("sbFMCopy.Text", "F5 Copy")).clicked() {
                self.cmd_copy(false, a, 1 - a);
            }
            if b(ui, lang.t("sbFMMove.Text", "F6 Move")).clicked() {
                self.cmd_copy(true, a, 1 - a);
            }
            // 6.9.2 swaps "F7 Folder" for "F7 File" while Shift is held
            let f7 = if shift { lang.t("sbFMCreateFile.Text", "F7 File") } else { lang.t("sbFMCreateFolder.Text", "F7 Folder") };
            if b(ui, f7).clicked() {
                self.cmd_create(shift);
            }
            let del = lang.t("sbFMDelete.Text", "F8 Delete");
            let txt = if self.del_hover && enabled { RichText::new(del).color(Color32::RED) } else { RichText::new(del) };
            let r = ui.add_enabled(enabled, Button::new(txt).min_size(sz));
            self.del_hover = r.hovered();
            if r.clicked() {
                self.cmd_delete(engine);
            }
        });
    }

    fn favourites_for(&self, src: &Source) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = match src {
            Source::Windows => vec![
                ("* Desktop".into(), user_folder("Desktop")),
                ("* Documents".into(), user_folder("Documents")),
                ("* Downloads".into(), user_folder("Downloads")),
            ],
            Source::Vm(_) => vec![("* /data/app".into(), "/data/app".into()), ("* /sdcard/Android".into(), "/sdcard/Android".into())],
        };
        let mine = self.favourites.iter().filter(|f| if src.is_windows() { f.contains(":\\") } else { f.starts_with('/') });
        v.extend(mine.map(|f| (f.clone(), f.clone())));
        v
    }

    fn panel_ui(&mut self, ui: &mut Ui, i: usize, engine: &Engine, lang: &Lang, col: Colors, icons: &IconSet) {
        let active = self.active == i;
        let enabled = !self.panels[i].loading && self.job.is_none();
        let frame = egui::Frame::new().stroke(Stroke::new(1.0, if active { col.accent } else { col.panel })).inner_margin(2);
        let resp = frame.show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            // row 1: drive buttons | source selector
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_enabled_ui(enabled, |ui| {
                    for d in self.panels[i].drives.clone() {
                        let cur = self.panels[i].path == d;
                        if ui.add(Button::new(RichText::new(&d).small()).selected(cur).min_size(vec2(0.0, 18.0))).clicked() {
                            self.active = i;
                            self.navigate(i, d, engine);
                        }
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cur = self.panels[i].src.clone();
                    let label = self.sources.iter().find(|(s, _)| *s == cur).map(|(_, l)| l.clone()).unwrap_or_else(|| "Windows".into());
                    let mut pick = None;
                    ui.add_enabled_ui(enabled, |ui| {
                        egui::ComboBox::from_id_salt(("fm_src", i)).width(150.0).selected_text(label).show_ui(ui, |ui| {
                            for (s, l) in &self.sources {
                                if ui.selectable_label(*s == cur, l).clicked() {
                                    pick = Some(s.clone());
                                }
                            }
                        });
                    });
                    if let Some(s) = pick.filter(|s| *s != cur) {
                        self.active = i;
                        self.set_source(i, s, engine);
                    }
                    // Start the instance this panel is connected to (only that one, and only when it is idle).
                    if let Source::Vm(vm) = &cur {
                        if !vm.is_empty() && engine.rows().iter().any(|r| &r.name == vm && !r.is_running && !r.is_busy) {
                            let vm = vm.clone();
                            ui.add_space(6.0);
                            let b = ui.add_enabled(enabled, Button::new(RichText::new(lang.t("sbFMStart.Text", "\u{25B6} Start")).small()).min_size(vec2(0.0, 18.0)));
                            if b.on_hover_text("Start this instance (then Refresh once it has booted)").clicked() {
                                self.active = i;
                                self.start_instance(&vm, engine);
                            }
                        }
                    }
                });
            });
            // row 2: path | favourites | star | refresh
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let w = ui.available_width() - 3.0 * 31.0;
                let r = ui.add_sized([w, 20.0], TextEdit::singleline(&mut self.panels[i].edit));
                if r.lost_focus() && ui.input(|k| k.key_pressed(Key::Enter)) {
                    let p = self.panels[i].edit.trim().to_owned();
                    self.navigate(i, p, engine);
                }
                if r.gained_focus() {
                    self.active = i;
                }
                let favs = self.favourites_for(&self.panels[i].src);
                let mut go = None;
                ui.add_enabled_ui(enabled, |ui| {
                    egui::ComboBox::from_id_salt(("fm_fav", i)).width(28.0).selected_text("").height(260.0).show_ui(ui, |ui| {
                        ui.set_min_width(220.0);
                        for (name, path) in &favs {
                            if ui.selectable_label(false, name).on_hover_text(path).clicked() {
                                go = Some(path.clone());
                            }
                        }
                    });
                });
                if let Some(p) = go.filter(|p| *p != self.panels[i].path) {
                    self.active = i;
                    self.navigate(i, p, engine);
                }
                let cur = self.panels[i].path.clone();
                let starred = favs.iter().any(|(_, p)| *p == cur);
                let (rect, sr) = ui.allocate_exact_size(vec2(28.0, 20.0), Sense::click());
                paint_button_bg(ui, rect, &sr);
                match (starred, &icons.star_filled, &icons.star_empty) {
                    (true, Some(t), _) | (false, _, Some(t)) => icons::bitmap(ui.painter(), t, rect, 16.0, col.accent),
                    _ => star(ui.painter(), rect, starred, col.accent),
                }
                if sr.on_hover_text(if starred { "Remove from favourites" } else { "Add to favourites" }).clicked() {
                    if let Some(pos) = self.favourites.iter().position(|f| *f == cur) {
                        self.favourites.remove(pos);
                    } else if !favs.iter().any(|(_, p)| *p == cur) {
                        self.favourites.push(cur);
                    }
                    self.favourites.sort();
                    self.favourites_dirty = true;
                }
                let (rect, rr) = ui.allocate_exact_size(vec2(28.0, 20.0), if enabled { Sense::click() } else { Sense::hover() });
                paint_button_bg(ui, rect, &rr);
                match &icons.restart {
                    Some(t) => icons::bitmap(ui.painter(), t, rect, 16.0, col.accent),
                    None => icons::restart(ui.painter(), rect, col.accent),
                }
                if rr.on_hover_text("Refresh").clicked() {
                    self.active = i;
                    self.refresh(i, engine);
                }
            });
            if let Some(e) = self.panels[i].error.clone() {
                ui.add(egui::Label::new(RichText::new(e.replace('\n', " ")).color(col.red)).truncate());
            }
            self.table(ui, i, engine, lang);
        });
        // drag & drop between panels = Copy into this panel (6.9.2 GridControl1_DragDrop)
        let rect = resp.response.rect;
        if let Some(p) = egui::DragAndDrop::payload::<DragPayload>(ui.ctx()) {
            let over = ui.ctx().pointer_hover_pos().is_some_and(|q| rect.contains(q));
            if p.from != i && over {
                ui.painter().rect_stroke(rect.shrink(1.0), CornerRadius::same(2), Stroke::new(2.0, col.green), egui::StrokeKind::Inside);
                if ui.ctx().input(|k| k.pointer.any_released()) {
                    egui::DragAndDrop::clear_payload(ui.ctx());
                    self.active = i;
                    self.cmd_copy(false, p.from, i);
                }
            }
        }
    }

    fn table(&mut self, ui: &mut Ui, i: usize, engine: &Engine, lang: &Lang) {
        let is_android = !self.panels[i].src.is_windows();
        let folder = lang.t("Static.FMFolder", "Folder").to_owned();
        let mut headers: Vec<(SortCol, &str, &str)> = vec![(SortCol::Name, "Column.Name.Caption", "Name"), (SortCol::Size, "Column.Length.Caption", "Size")];
        if is_android {
            headers.extend([(SortCol::Owner, "Column.Owner.Caption", "Owner"), (SortCol::Group, "Column.Group.Caption", "Group"), (SortCol::Attr, "Column.Attribute.Caption", "Attribute")]);
        }
        let row_h = (20.0_f32 * self.density).round().max(15.0);
        let mut clicked: Option<(usize, Modifiers)> = None;
        let mut double: Option<usize> = None;
        let mut menu: Option<(Option<usize>, &'static str)> = None;
        let mut sort_click: Option<SortCol> = None;
        let mut drag_from: Option<usize> = None;
        let line = ui.visuals().widgets.noninteractive.bg_stroke.color;
        let active = self.active == i;
        let p = &self.panels[i];
        let hfont = FontId::proportional(11.0);
        let mut tb = TableBuilder::new(ui)
            .id_salt(("fm_table", i))
            .striped(false)
            .sense(Sense::click_and_drag())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(120.0).clip(true))
            .column(Column::initial(83.0).at_least(40.0).clip(true));
        if is_android {
            tb = tb.column(Column::initial(58.0).at_least(30.0).clip(true)).column(Column::initial(58.0).at_least(30.0).clip(true)).column(Column::initial(90.0).at_least(40.0).clip(true));
        }
        let ncols = headers.len();
        tb.auto_shrink([false, false])
            .header(row_h, |mut h| {
                for (k, (sc, key, en)) in headers.iter().enumerate() {
                    h.col(|ui| {
                        let arrow = match p.sort {
                            Some((s, true)) if s == *sc => " ▲",
                            Some((s, false)) if s == *sc => " ▼",
                            _ => "",
                        };
                        let text = RichText::new(format!("{}{arrow}", lang.t(key, en))).font(hfont.clone());
                        let r = if k == 0 {
                            ui.add(egui::Label::new(text).sense(Sense::click()))
                        } else {
                            ui.with_layout(Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| ui.add(egui::Label::new(text).sense(Sense::click()))).inner
                        };
                        if r.clicked() {
                            sort_click = Some(*sc);
                        }
                        if k + 1 < ncols {
                            let x = ui.max_rect().right() + 3.5;
                            ui.painter().vline(x, ui.max_rect().y_range(), Stroke::new(1.0, line));
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(row_h, p.len(), |mut row| {
                    let pos = row.index();
                    let Some(r) = p.row(pos) else { return };
                    let selected = p.sel.contains(&r.full) || (p.sel.is_empty() && p.cursor == Some(pos) && active);
                    row.set_selected(selected);
                    let mut cells = vec![r.name.clone(), if r.name == ".." { String::new() } else { fmt_size(r.len, &folder) }];
                    if is_android {
                        cells.push(r.owner.map(|o| o.to_string()).unwrap_or_default());
                        cells.push(r.group.map(|o| o.to_string()).unwrap_or_default());
                        cells.push(r.attr.clone().unwrap_or_default());
                    }
                    for (k, text) in cells.iter().enumerate() {
                        row.col(|ui| {
                            let t = if k == 0 && r.is_link { RichText::new(text).italics() } else { RichText::new(text) };
                            // not selectable: a click on the text must reach the row (select / drag / double-click)
                            let label = egui::Label::new(t).selectable(false).truncate();
                            if k == 1 {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(label));
                            } else if k >= 2 {
                                ui.with_layout(Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| ui.add(label));
                            } else {
                                ui.add(label);
                            }
                            if k + 1 < ncols {
                                let x = ui.max_rect().right() + 3.5;
                                ui.painter().vline(x, ui.max_rect().y_range().expand(2.0), Stroke::new(1.0, line));
                            }
                        });
                    }
                    let resp = row.response();
                    if resp.double_clicked() {
                        double = Some(pos);
                    } else if resp.clicked() || (resp.secondary_clicked() && !selected) {
                        clicked = Some((pos, resp.ctx.input(|k| k.modifiers)));
                    }
                    if resp.drag_started() && r.name != ".." {
                        drag_from = Some(pos);
                    }
                    resp.context_menu(|ui| {
                        if let Some(m) = context_menu(ui, lang, is_android) {
                            menu = Some((Some(pos), m));
                        }
                    });
                });
            });
        // empty area below the rows: context menu too
        let rest = ui.available_rect_before_wrap();
        if rest.height() > 4.0 {
            let r = ui.interact(rest, egui::Id::unique(("fm_empty", i)), Sense::click());
            r.context_menu(|ui| {
                if let Some(m) = context_menu(ui, lang, is_android) {
                    menu = Some((None, m));
                }
            });
            if r.clicked() {
                self.active = i;
            }
        }
        if let Some(sc) = sort_click {
            let p = &mut self.panels[i];
            p.sort = match p.sort {
                Some((s, true)) if s == sc => Some((sc, false)),
                Some((s, false)) if s == sc => None,
                _ => Some((sc, true)),
            };
            p.resort();
        }
        if let Some((pos, m)) = clicked {
            self.select_click(i, pos, m);
        }
        if let Some(pos) = drag_from {
            self.active = i;
            let p = &mut self.panels[i];
            if let Some(r) = p.row(pos).cloned() {
                if !p.sel.contains(&r.full) {
                    p.sel = [r.full].into();
                    p.cursor = Some(pos);
                }
            }
            egui::DragAndDrop::set_payload(ui.ctx(), DragPayload { from: i });
        }
        if let Some(pos) = double {
            self.active = i;
            self.panels[i].cursor = Some(pos);
            self.open_row(i, pos, engine);
        }
        if let Some((pos, m)) = menu {
            self.active = i;
            if let Some(pos) = pos {
                self.panels[i].cursor = Some(pos);
            }
            match m {
                "folder" => self.cmd_create(false),
                "file" => self.cmd_create(true),
                "open" => self.cmd_open(engine),
                "rename" => self.cmd_rename(),
                "delete" => self.cmd_delete(engine),
                "owner" | "perms" => self.ask_owner_perms(i, m == "owner", engine),
                _ => {}
            }
        }
    }

    fn select_click(&mut self, i: usize, pos: usize, m: Modifiers) {
        self.active = i;
        let p = &mut self.panels[i];
        let Some(r) = p.row(pos).cloned() else { return };
        if m.ctrl || m.command {
            if r.name != ".." && !p.sel.remove(&r.full) {
                p.sel.insert(r.full);
            }
            p.anchor = Some(pos);
        } else if m.shift {
            let a = p.anchor.or(p.cursor).unwrap_or(pos);
            p.sel = (a.min(pos)..=a.max(pos)).filter_map(|k| p.row(k)).filter(|r| r.name != "..").map(|r| r.full.clone()).collect();
        } else {
            p.sel.clear();
            if r.name != ".." {
                p.sel.insert(r.full);
            }
            p.anchor = Some(pos);
        }
        p.cursor = Some(pos);
    }

    fn ask_owner_perms(&mut self, i: usize, owner: bool, engine: &Engine) {
        let Some(item) = self.panels[i].focused().filter(|r| r.name != "..") else { return };
        let Source::Vm(vm) = self.panels[i].src.clone() else { return };
        if owner {
            let (Some(uid), Some(gid)) = (item.owner, item.group) else { return };
            if !self.packages.contains_key(&vm) {
                let (e, tx) = (engine.clone(), self.tx.clone());
                std::thread::spawn(move || {
                    if let Ok(inst) = fm::instance(&e, &vm) {
                        let _ = tx.send(Msg::Packages(vm, fm::packages(&inst)));
                    }
                });
            }
            self.dialog = Some(Dialog::Owner { item, uid, gid, recursive: false });
        } else {
            let Some(bits) = item.attr.as_deref().map(bst_android::fs::mode_bits) else { return };
            self.dialog = Some(Dialog::Perms { item, bits, recursive: false, no_x_files: false });
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context, engine: &Engine, lang: &Lang, col: Colors) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut result: Option<bool> = None;
        let windows_side = self.panels[self.active].src.is_windows();
        let vm = match &self.panels[self.active].src {
            Source::Vm(v) => v.clone(),
            Source::Windows => String::new(),
        };
        let packages = self.packages.get(&vm).cloned().unwrap_or_default();
        egui::Modal::new(egui::Id::unique("fm_dialog")).show(ctx, |ui| {
            match &mut d {
                Dialog::Name { op, text, .. } => {
                    ui.set_width(290.0);
                    let title = match op {
                        NameOp::Folder => lang.t("Static.FMCreateFolderTitle", "Create Folder"),
                        NameOp::File => lang.t("Static.FMCreateFileTitle", "Create File"),
                        NameOp::Rename => lang.t("Static.FMRenameTitle", "Rename"),
                    };
                    ui.label(RichText::new(title).strong());
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add_sized([80.0, 20.0], egui::Label::new(format!("{}:", lang.t("lcNameTitle.Text", "Name"))));
                        let r = ui.add_sized([190.0, 20.0], TextEdit::singleline(text));
                        r.request_focus();
                        let forbidden = if windows_side { FORBIDDEN_WINDOWS } else { FORBIDDEN_ANDROID };
                        text.retain(|c| !forbidden.contains(c) && !c.is_control());
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            result = Some(true);
                        }
                    });
                    ui.add_space(8.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(Button::new("OK").min_size(vec2(75.0, 23.0))).clicked() {
                            result = Some(true);
                        }
                    });
                }
                Dialog::Copy { mv, to, items, overwrite, .. } => {
                    ui.set_width(361.0);
                    ui.label(RichText::new(if *mv { "Move" } else { "Copy" }).strong());
                    ui.add_space(6.0);
                    let dest = self.panels[*to].path.clone();
                    let side = self.sources.iter().find(|(s, _)| *s == self.panels[*to].src).map(|(_, l)| l.clone()).unwrap_or_default();
                    ui.horizontal_top(|ui| {
                        ui.add_sized([80.0, 16.0], egui::Label::new(lang.t("lcCopyToLabel.Text", "Copy to:")));
                        ui.add(egui::Label::new(format!("{dest}\n({side}, {} item(s))", items.len())).wrap());
                    });
                    ui.add_space(4.0);
                    ui.checkbox(overwrite, lang.t("ceOverwriteExist.Text", "Overwrite existing files"));
                    ui.add_space(8.0);
                    ok_cancel(ui, lang, &mut result);
                }
                Dialog::DeleteAndroid { items } => {
                    ui.set_width(361.0);
                    ui.label(RichText::new(lang.t("bbiDelete.Caption", "Delete")).strong());
                    ui.label(format!("Delete {} item(s) on {vm} permanently?", items.len()));
                    for r in items.iter().take(8) {
                        ui.label(RichText::new(&r.full).monospace());
                    }
                    if items.len() > 8 {
                        ui.label("…");
                    }
                    ui.add_space(8.0);
                    ok_cancel(ui, lang, &mut result);
                }
                Dialog::Perms { item, bits, recursive, no_x_files } => {
                    ui.set_width(440.0);
                    ui.label(RichText::new(lang.t("Static.FMChangePermissionsTitle", "Change permissions")).strong());
                    ui.add_space(6.0);
                    name_row(ui, lang, &item.name);
                    ui.add_space(6.0);
                    egui::Grid::new("fm_perms").num_columns(5).spacing(vec2(22.0, 10.0)).show(ui, |ui| {
                        ui.label("");
                        for h in ["R", "W", "X"] {
                            ui.label(RichText::new(h).strong());
                        }
                        ui.label("");
                        ui.end_row();
                        let specials = [(0o4000, "Set UID"), (0o2000, "Set GID"), (0o1000, "Sticky bit")];
                        for (row, (k, en)) in [("lcOwnerTitle.Text", "Owner"), ("lcGroupTitle.Text", "Group"), ("lcOthersTitle.Text", "Others")].iter().enumerate() {
                            ui.label(lang.t(k, en));
                            for c in 0..3 {
                                let bit = 1u32 << (8 - (row * 3 + c));
                                let mut on = *bits & bit != 0;
                                if ui.checkbox(&mut on, "").changed() {
                                    *bits ^= bit;
                                }
                            }
                            let (bit, name) = specials[row];
                            let mut on = *bits & bit != 0;
                            if ui.checkbox(&mut on, name).changed() {
                                *bits ^= bit;
                            }
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                    let file_bits = *bits & !0o111;
                    let is_dir = item.is_dir();
                    ui.horizontal(|ui| {
                        ui.add_visible(is_dir, egui::Checkbox::new(recursive, lang.t("ceIncludeSubfolders.Text", "Include all subfolders and files")));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_enabled(false, TextEdit::singleline(&mut format!("{bits:o}")).desired_width(70.0));
                        });
                    });
                    let show = is_dir && *recursive;
                    ui.horizontal(|ui| {
                        ui.add_visible(show, egui::Checkbox::new(no_x_files, lang.t("ceDontSetExecute.Text", "Don't set execute (X) on child files")));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_visible(show && *no_x_files, TextEdit::singleline(&mut format!("{file_bits:o}")).desired_width(70.0).interactive(false));
                        });
                    });
                    ui.add_space(8.0);
                    ok_cancel(ui, lang, &mut result);
                }
                Dialog::Owner { item, uid, gid, recursive } => {
                    ui.set_width(330.0);
                    ui.label(RichText::new(lang.t("Static.FMChangeOwnerTitle", "Change owner")).strong());
                    ui.add_space(6.0);
                    name_row(ui, lang, &item.name);
                    ui.horizontal(|ui| {
                        ui.add_sized([95.0, 20.0], egui::Label::new(lang.t("lcOwnerTitle.Text", "Owner")));
                        owner_combo(ui, "fm_owner", uid, &packages);
                    });
                    ui.horizontal(|ui| {
                        ui.add_sized([95.0, 20.0], egui::Label::new(lang.t("lcGroupTitle.Text", "Group")));
                        owner_combo(ui, "fm_group", gid, &packages);
                    });
                    ui.add_visible(item.is_dir(), egui::Checkbox::new(recursive, lang.t("ceIncludeSubfolders.Text", "Include all subfolders and files")));
                    ui.add_space(8.0);
                    ok_cancel(ui, lang, &mut result);
                }
                Dialog::Message(m) => {
                    ui.set_width(380.0);
                    ui.label(RichText::new("File Manager").strong());
                    ui.colored_label(col.red, m.as_str());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("OK").clicked() {
                            result = Some(false);
                        }
                    });
                }
            }
            if result.is_none() && ui.input(|i| i.key_pressed(Key::Enter)) {
                // Enter confirms the open popup (OK: rename / create / delete); a message box just dismisses.
                result = Some(!matches!(&d, Dialog::Message(_)));
            }
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                result = Some(false);
            }
        });
        let title = lang.t("Static.FMProgressTitle", "Progress").to_owned();
        match result {
            None => self.dialog = Some(d),
            Some(false) => {}
            Some(true) => match d {
                Dialog::Name { op, text, old } => self.exec_name(op, text, old, engine),
                Dialog::Copy { mv, from, to, items, overwrite } => self.exec_copy(mv, from, to, items, overwrite, engine, &title),
                Dialog::DeleteAndroid { items } => self.exec_delete(items, engine),
                Dialog::Perms { item, bits, recursive, no_x_files } => {
                    let i = self.active;
                    let mut refresh = [false; 2];
                    refresh[i] = true;
                    let recursive = recursive && item.is_dir();
                    self.spawn(engine, "Chmod", None, refresh, Some((i, vec![item.full.clone()])), move |e, _| {
                        fm::chmod(e, &vm, &item.full, bits, recursive, recursive && no_x_files).map(|_| format!("{}:{bits:o}", item.full))
                    });
                }
                Dialog::Owner { item, uid, gid, recursive } => {
                    let i = self.active;
                    let mut refresh = [false; 2];
                    refresh[i] = true;
                    let recursive = recursive && item.is_dir();
                    self.spawn(engine, "Chown", None, refresh, Some((i, vec![item.full.clone()])), move |e, _| {
                        fm::chown(e, &vm, &item.full, uid, gid, recursive).map(|_| format!("{}:{uid}:{gid}", item.full))
                    });
                }
                Dialog::Message(_) => {}
            },
        }
    }

    /// 6.9.2 `FMProgressForm`: "i/N", total bar, current file, file bar, Cancel. Short operations show a spinner.
    fn progress(&mut self, ctx: &egui::Context, lang: &Lang) {
        let Some(j) = &self.job else { return };
        let (title, prog, counted) = (j.title.clone(), j.prog.clone(), j.counted);
        egui::Modal::new(egui::Id::unique("fm_progress")).show(ctx, |ui| {
            ui.set_width(497.0);
            ui.label(RichText::new(&title).strong());
            if !counted {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label("…");
                });
                return;
            }
            let (i, t, tot, f, file) = prog.snapshot();
            ui.label(format!("{i}/{t}"));
            ui.add(egui::ProgressBar::new(tot).desired_height(24.0).show_percentage());
            ui.add(egui::Label::new(file).wrap());
            ui.add(egui::ProgressBar::new(f).desired_height(24.0).show_percentage());
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let c = prog.cancelled();
                if ui.add_enabled(!c, Button::new(lang.t("sbCancel.Text", "Cancel")).min_size(vec2(75.0, 23.0))).clicked() {
                    prog.cancel.store(true, Ordering::Relaxed);
                }
            });
        });
    }
}

fn context_menu(ui: &mut Ui, lang: &Lang, android: bool) -> Option<&'static str> {
    let mut pick = None;
    for (k, en, id) in [
        ("bbiCreateFolder.Caption", "Create Folder", "folder"),
        ("bbiCreateFile.Caption", "Create File", "file"),
        ("bbiOpen.Caption", "Open", "open"),
        ("bbiRename.Caption", "Rename", "rename"),
        ("bbiDelete.Caption", "Delete", "delete"),
    ] {
        if ui.button(lang.t(k, en)).clicked() {
            pick = Some(id);
        }
    }
    if android {
        if ui.button(lang.t("bbiChangeOwner.Caption", "Change owner")).clicked() {
            pick = Some("owner");
        }
        if ui.button(lang.t("bbiChangePermissions.Caption", "Change permissions")).clicked() {
            pick = Some("perms");
        }
    }
    if pick.is_some() {
        ui.close();
    }
    pick
}

fn ok_cancel(ui: &mut Ui, lang: &Lang, result: &mut Option<bool>) {
    ui.horizontal(|ui| {
        if ui.add(Button::new(lang.t("sbCancel.Text", "Cancel")).min_size(vec2(75.0, 25.0))).clicked() {
            *result = Some(false);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(Button::new(RichText::new("OK").strong()).min_size(vec2(75.0, 25.0))).clicked() {
                *result = Some(true);
            }
        });
    });
}

fn name_row(ui: &mut Ui, lang: &Lang, name: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([95.0, 20.0], egui::Label::new(format!("{}:", lang.t("lcNameTitle.Text", "Name"))));
        let mut n = name.to_owned();
        ui.add_enabled(false, TextEdit::singleline(&mut n).desired_width(f32::INFINITY));
    });
}

fn owner_combo(ui: &mut Ui, id: &str, v: &mut u32, packages: &[(u32, String)]) {
    let label = |u: u32| -> String {
        bst_android::fs::uid_name(u)
            .map(|n| format!("{u}  {n}"))
            .or_else(|| packages.iter().find(|(p, _)| *p == u).map(|(_, n)| format!("{u}  {n}")))
            .unwrap_or_else(|| u.to_string())
    };
    egui::ComboBox::from_id_salt(id).width(216.0).selected_text(label(*v)).height(320.0).show_ui(ui, |ui| {
        for (u, n) in bst_android::fs::AIDS {
            ui.selectable_value(v, *u, format!("{u}  {n}"));
        }
        ui.separator();
        for (u, n) in packages {
            ui.selectable_value(v, *u, format!("{u}  {n}"));
        }
    });
}

fn paint_button_bg(ui: &Ui, rect: Rect, r: &egui::Response) {
    let v = ui.visuals();
    let w = if r.hovered() { &v.widgets.hovered } else { &v.widgets.inactive };
    ui.painter().rect(rect, CornerRadius::same(2), w.weak_bg_fill, w.bg_stroke, egui::StrokeKind::Inside);
}

/// Five-pointed star (6.9.2 `star_empty/filled_16x16` when no extracted icons are present).
fn star(p: &egui::Painter, rect: Rect, filled: bool, c: Color32) {
    let ctr = rect.center();
    let (ro, ri) = (7.0f32, 3.0f32);
    let pts: Vec<egui::Pos2> = (0..10)
        .map(|k| {
            let a = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::PI / 5.0;
            let r = if k % 2 == 0 { ro } else { ri };
            pos2(ctr.x + a.cos() * r, ctr.y + a.sin() * r)
        })
        .collect();
    if filled {
        for k in 0..10 {
            p.add(egui::Shape::convex_polygon(vec![ctr, pts[k], pts[(k + 1) % 10]], c, Stroke::NONE));
        }
    } else {
        let mut closed = pts.clone();
        closed.push(pts[0]);
        p.add(egui::Shape::line(closed, Stroke::new(1.3, c)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_format() {
        assert_eq!(fmt_size(-1, "Folder"), "Folder");
        assert_eq!(fmt_size(0, "Folder"), "0");
        assert_eq!(fmt_size(1234, "F"), "1,234");
        assert_eq!(fmt_size(1234567, "F"), "1,234,567");
        assert_eq!(fmt_size(123, "F"), "123");
    }
}
