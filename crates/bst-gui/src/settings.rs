//! `settings.json` (doc 08). Same property names as 6.9.2; unknown properties are preserved.
//! Stored in `%LOCALAPPDATA%\BSTweakerReborn\`; on first start 6.9.2's `%LOCALAPPDATA%\BSTweaker\settings.json`
//! is imported (read only, never written).

use serde_json::{Map, Value};
use std::path::PathBuf;

pub fn app_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("BSTweakerReborn")
}

fn legacy_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join("BSTweaker").join("settings.json"))
}

pub struct Settings {
    obj: Map<String, Value>,
    pub imported_from_692: bool,
}

impl Settings {
    pub fn path() -> PathBuf {
        app_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let read = |p: PathBuf| std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok());
        if let Some(Value::Object(obj)) = read(Self::path()) {
            return Self { obj, imported_from_692: false };
        }
        if let Some(Value::Object(obj)) = legacy_path().and_then(read) {
            return Self { obj, imported_from_692: true };
        }
        Self { obj: Map::new(), imported_from_692: false }
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(app_dir())?;
        let tmp = Self::path().with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&Value::Object(self.obj.clone())).unwrap_or_default())?;
        std::fs::rename(tmp, Self::path())
    }

    fn str(&self, k: &str) -> Option<&str> {
        self.obj.get(k).and_then(Value::as_str)
    }
    fn int(&self, k: &str) -> Option<i64> {
        self.obj.get(k).and_then(Value::as_i64)
    }
    fn set(&mut self, k: &str, v: Value) {
        self.obj.insert(k.to_owned(), v);
    }

    pub fn theme(&self) -> &str {
        self.str("Theme").unwrap_or("Dark 1")
    }
    pub fn set_theme(&mut self, v: &str) {
        self.set("Theme", v.into());
    }
    pub fn language(&self) -> &str {
        self.str("Language").unwrap_or("English")
    }
    pub fn set_language(&mut self, v: &str) {
        self.set("Language", v.into());
    }
    pub fn adb_auto_restart(&self) -> bool {
        self.obj.get("AdbAutoRestart").and_then(Value::as_bool).unwrap_or(true)
    }
    pub fn set_adb_auto_restart(&mut self, v: bool) {
        self.set("AdbAutoRestart", v.into());
    }
    /// Render the File Manager inside the main window (with a Back button) instead of a separate OS window.
    pub fn fm_in_window(&self) -> bool {
        self.obj.get("FmInWindow").and_then(Value::as_bool).unwrap_or(true)
    }
    pub fn set_fm_in_window(&mut self, v: bool) {
        self.set("FmInWindow", v.into());
    }
    /// 6.9.2 `StartPosX/Y`, clamped ≥ 0, default 10/10.
    pub fn start_pos(&self) -> (f32, f32) {
        let c = |k| self.int(k).unwrap_or(10).max(0) as f32;
        (c("StartPosX"), c("StartPosY"))
    }
    pub fn set_start_pos(&mut self, x: f32, y: f32) {
        self.set("StartPosX", (x.max(0.0) as i64).into());
        self.set("StartPosY", (y.max(0.0) as i64).into());
    }
    /// File Manager last paths, 6.9.2 names `FmLastPathLeft` / `FmLastPathRight` (empty = first drive / `/`).
    pub fn fm_paths(&self) -> (String, String) {
        (self.str("FmLastPathLeft").unwrap_or("").to_owned(), self.str("FmLastPathRight").unwrap_or("").to_owned())
    }
    pub fn set_fm_paths(&mut self, left: &str, right: &str) {
        self.set("FmLastPathLeft", left.into());
        self.set("FmLastPathRight", right.into());
    }
    /// 6.9.2 `FavouritesFolders` (Windows and Android paths in one list).
    pub fn favourites(&self) -> Vec<String> {
        self.obj.get("FavouritesFolders").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default()
    }
    pub fn set_favourites(&mut self, v: &[String]) {
        self.set("FavouritesFolders", Value::Array(v.iter().map(|s| Value::String(s.clone())).collect()));
    }
    /// New: registry suffix of the BlueStacks install to manage (6.9.2 used the `Emulator` enum instead).
    pub fn oem(&self) -> &str {
        self.str("Oem").unwrap_or("_nxt")
    }
    pub fn set_oem(&mut self, v: &str) {
        self.set("Oem", v.into());
    }
    /// 6.9.2 `ApiAddress` / `ApiPort` / `ApiKey` (HTTP API, defaults 127.0.0.1:8888, "key").
    pub fn web_config(&self) -> bst_engine::web::WebConfig {
        let d = bst_engine::web::WebConfig::default();
        bst_engine::web::WebConfig {
            address: self.str("ApiAddress").unwrap_or(&d.address).to_owned(),
            port: self.int("ApiPort").and_then(|p| u16::try_from(p).ok()).unwrap_or(d.port),
            key: self.str("ApiKey").map(str::to_owned).unwrap_or(d.key),
        }
    }
    /// 6.9.2 `CheckUpdateIndex`: 0 day, 1 week (default), 2 month, 3 disabled.
    pub fn check_update_index(&self) -> usize {
        self.int("CheckUpdateIndex").filter(|i| (0..=3).contains(i)).unwrap_or(1) as usize
    }
    pub fn set_check_update_index(&mut self, v: usize) {
        self.set("CheckUpdateIndex", (v as i64).into());
    }

    // New (not in 6.9.2): global UI appearance. Applied live every frame; saved to settings.json.
    /// UI size: "Small" | "Medium" (default) | "Large". Drives the egui zoom factor.
    pub fn ui_size(&self) -> &str {
        self.str("UiSize").unwrap_or("Medium")
    }
    pub fn set_ui_size(&mut self, v: &str) {
        self.set("UiSize", v.into());
    }
    pub fn ui_size_factor(&self) -> f32 {
        match self.ui_size() {
            "Small" => 0.85,
            "Large" => 1.20,
            _ => 1.0,
        }
    }
    /// UI density: "Dense" | "Normal" (default) | "Relaxed". Scales spacing and list row heights.
    pub fn ui_density(&self) -> &str {
        self.str("UiDensity").unwrap_or("Normal")
    }
    pub fn set_ui_density(&mut self, v: &str) {
        self.set("UiDensity", v.into());
    }
    pub fn ui_density_factor(&self) -> f32 {
        match self.ui_density() {
            "Dense" => 0.78,
            "Relaxed" => 1.28,
            _ => 1.0,
        }
    }
    /// Mouse-wheel scroll speed: "Slow" (egui default) | "Normal" (default, faster) | "Fast".
    pub fn scroll_speed(&self) -> &str {
        self.str("ScrollSpeed").unwrap_or("Normal")
    }
    pub fn set_scroll_speed(&mut self, v: &str) {
        self.set("ScrollSpeed", v.into());
    }
    /// Multiplier applied to the per-frame scroll delta (works for both line- and pixel-unit input,
    /// unlike egui's `line_scroll_speed`). "Slow" = 1.0 (egui default feel).
    pub fn scroll_speed_mul(&self) -> f32 {
        match self.scroll_speed() {
            "Slow" => 1.8,
            "Fast" => 4.5,
            "Very Fast" => 7.5,
            _ => 3.0,
        }
    }
}
