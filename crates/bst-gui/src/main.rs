//! BSTweaker Reborn — desktop UI. Layout and behaviour follow BSTweaker 6.9.2 (`re/docs/04-ui.md`).
//!
//! Toolkit: egui/eframe (glow backend). Binary: `BSTweakerReborn.exe`. Command line (for testing / screenshots):
//!   BSTweakerReborn [--tab <Info|Root|Helpers|Device|Logs|Settings>] [--theme "Dark 1"] [--select <vm>] [--demo] [--file-manager]
//!                    [--screenshot <file.png>]   (captures the window after ~4 s and exits)
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod fm;
mod i18n;
mod icons;
mod logbuf;
mod settings;
mod theme;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId, TextStyle};
use std::sync::Arc;

fn parse_args() -> Result<app::Options, String> {
    let mut o = app::Options::default();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{a}: missing value"));
        match a.as_str() {
            "--screenshot" => o.screenshot = Some(val()?.into()),
            "--tab" => {
                let v = val()?;
                o.tab = Some(app::Tab::from_name(&v).ok_or_else(|| format!("unknown tab {v}"))?);
            }
            "--theme" => o.theme = Some(val()?),
            "--select" => o.select = Some(val()?),
            "--demo" => o.demo = true,
            "--file-manager" => o.file_manager = true,
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    Ok(o)
}

/// 6.9.2 uses Tahoma 10 pt. Use the system's Tahoma (or Segoe UI) when present; nothing is bundled.
fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let windir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    for name in ["tahoma.ttf", "segoeui.ttf"] {
        if let Ok(bytes) = std::fs::read(windir.join("Fonts").join(name)) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            fonts.families.entry(FontFamily::Proportional).or_default().insert(0, name.into());
            break;
        }
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, FontId::proportional(16.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 3.0);
    });
}

/// 6.9.2 `Program.Main`: named mutex, retried for up to 5 s (so a restart can wait for the old process), then
/// "Application has already running". Our mutex name differs from 6.9.2's `BSTweaker2`.
#[cfg(windows)]
fn single_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex};
    let name: Vec<u16> = "BSTweakerReborn\0".encode_utf16().collect();
    let t0 = std::time::Instant::now();
    loop {
        // the handle is intentionally leaked: it lives as long as the process
        let h = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
        if !h.is_null() && unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return true;
        }
        if !h.is_null() {
            unsafe {
                ReleaseMutex(h);
                windows_sys::Win32::Foundation::CloseHandle(h);
            }
        }
        if t0.elapsed() > std::time::Duration::from_secs(5) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(not(windows))]
fn single_instance() -> bool {
    true
}

#[cfg(windows)]
fn already_running_box() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    unsafe { MessageBoxW(std::ptr::null_mut(), w("Application has already running").as_ptr(), w("Warning").as_ptr(), MB_OK | MB_ICONERROR) };
}

#[cfg(not(windows))]
fn already_running_box() {
    eprintln!("Application has already running");
}

fn main() -> eframe::Result {
    let opts = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    // screenshot runs (testing) may overlap a real session
    if opts.screenshot.is_none() && !single_instance() {
        already_running_box();
        return Ok(());
    }
    let settings = settings::Settings::load();
    let (x, y) = settings.start_pos();
    // screenshot of the File Manager: embed it in the main window (egui only captures that one reliably)
    let embed_fm = opts.file_manager && opts.screenshot.is_some();
    let size = if embed_fm { [1000.0, 640.0] } else { [820.0, 420.0] };
    let title = format!("BSTweaker Reborn ({}) beta. Support BlueStacks 5.0 - 5.22", app::VERSION);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(&title)
        .with_inner_size(size)
        .with_min_inner_size([820.0, 420.0])
        .with_position([x, y]);
    if let Some(icon) = icons::app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let native = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "BSTweaker Reborn",
        native,
        Box::new(move |cc| {
            setup_fonts(&cc.egui_ctx);
            if embed_fm {
                cc.egui_ctx.set_embed_viewports(true);
            }
            Ok(Box::new(app::App::new(cc, opts, settings)))
        }),
    )
}
