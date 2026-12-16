//! Vector icons drawn with the painter, plus a small bundled bitmap set. The GUI ships its own icons; an
//! optional set can be baked in at compile time by dropping PNGs in `bst-gui/icons/` (see `build.rs`) — e.g.
//! 6.9.2's DevExpress icons, which can't be committed. No icons are read from disk at runtime.

use eframe::egui::{self, pos2, vec2, Color32, ColorImage, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions};

// `BUNDLED_ICONS: &[(&str, &[u8])]` — PNGs found in `bst-gui/icons/` at compile time (may be empty).
include!(concat!(env!("OUT_DIR"), "/bundled_icons.rs"));

/// The app icon for window title bars / Alt-Tab (the exe's file icon is embedded separately by `build.rs`).
pub fn app_icon() -> Option<std::sync::Arc<egui::IconData>> {
    static ICON: std::sync::OnceLock<Option<std::sync::Arc<egui::IconData>>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let img = image::load_from_memory(include_bytes!("../assets/app-icon-256.png")).ok()?.into_rgba8();
        let (width, height) = img.dimensions();
        Some(std::sync::Arc::new(egui::IconData { rgba: img.into_raw(), width, height }))
    })
    .clone()
}

fn bundled(name: &str) -> Option<&'static [u8]> {
    BUNDLED_ICONS.iter().find(|(n, _)| *n == name).map(|(_, b)| *b)
}

/// 6.9.2 recolours its link icons to pure green / red (`ChangeColor(0,255,0)` / `(255,0,0)`).
pub const LINK_ON: Color32 = Color32::from_rgb(0, 255, 0);
pub const LINK_OFF: Color32 = Color32::from_rgb(255, 0, 0);

/// Bitmap icons: our own masters, optionally overridden by a set baked in at compile time from `bst-gui/icons/`.
pub struct IconSet {
    pub link_on: TextureHandle,
    pub link_off: TextureHandle,
    pub start: Option<TextureHandle>,
    pub stop: Option<TextureHandle>,
    pub trash: Option<TextureHandle>,
    pub restart: Option<TextureHandle>,
    pub star_empty: Option<TextureHandle>,
    pub star_filled: Option<TextureHandle>,
    /// File Manager button icon (our list glyph, or 6.9.2's `column` when baked in).
    pub column: Option<TextureHandle>,
    /// Names that came from the compile-time `bst-gui/icons/` set (for the log).
    pub overridden: Vec<&'static str>,
}

/// PNG → white image with the original alpha, so a tint gives 6.9.2's `ChangeColor` result.
fn decode_mask(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let px: Vec<u8> = img.pixels().flat_map(|p| [255, 255, 255, p[3]]).collect();
    Some(ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px))
}

impl IconSet {
    pub fn load(ctx: &egui::Context) -> Self {
        let mut overridden = Vec::new();
        let mut load = |name: &'static str, own: Option<&[u8]>| -> Option<TextureHandle> {
            // a PNG baked in from bst-gui/icons/ overrides our own asset; otherwise use `own` (None → vector).
            let baked = bundled(name);
            if baked.is_some() {
                overridden.push(name);
            }
            let img = baked.or(own).and_then(decode_mask)?;
            Some(ctx.load_texture(name, img, TextureOptions::LINEAR))
        };
        let link_on = load("link_connected", Some(include_bytes!("../assets/link_connected.png"))).expect("built-in icon");
        let link_off = load("link_disconnected", Some(include_bytes!("../assets/link_disconnected.png"))).expect("built-in icon");
        let start = load("start", None);
        let stop = load("stop", None);
        let trash = load("trash", None);
        let restart = load("restart", None);
        let star_empty = load("star_empty", None);
        let star_filled = load("star_filled", None);
        let column = load("column", Some(include_bytes!("../assets/column.png")));
        Self { link_on, link_off, start, stop, trash, restart, star_empty, star_filled, column, overridden }
    }

    pub fn link(&self, p: &Painter, r: Rect, connected: bool, size: f32) {
        let (t, c) = if connected { (&self.link_on, LINK_ON) } else { (&self.link_off, LINK_OFF) };
        bitmap(p, t, r, size, c);
    }
}

/// Paint a mask texture centred in `r`, `size` px square, tinted.
pub fn bitmap(p: &Painter, t: &TextureHandle, r: Rect, size: f32, tint: Color32) {
    let dst = Rect::from_center_size(r.center(), vec2(size, size));
    p.image(t.id(), dst, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
}

pub fn play(p: &Painter, r: Rect, c: Color32) {
    let r = r.shrink(r.height() * 0.28);
    let pts = vec![r.left_top() + vec2(r.width() * 0.12, 0.0), pos2(r.right(), r.center().y), r.left_bottom() + vec2(r.width() * 0.12, 0.0)];
    p.add(Shape::convex_polygon(pts, c, Stroke::NONE));
}

pub fn stop(p: &Painter, r: Rect, c: Color32) {
    p.rect_filled(Rect::from_center_size(r.center(), vec2(r.height() * 0.4, r.height() * 0.4)), CornerRadius::same(1), c);
}

pub fn trash(p: &Painter, r: Rect, c: Color32) {
    let s = r.height() * 0.42;
    let body = Rect::from_center_size(r.center() + vec2(0.0, s * 0.12), vec2(s * 0.8, s));
    let st = Stroke::new(1.6, c);
    p.rect_stroke(body, CornerRadius::same(1), st, StrokeKind::Middle);
    let top = body.top() - s * 0.16;
    p.line_segment([pos2(body.left() - s * 0.15, top), pos2(body.right() + s * 0.15, top)], st);
    p.line_segment([pos2(r.center().x - s * 0.15, top - s * 0.14), pos2(r.center().x + s * 0.15, top - s * 0.14)], st);
    for k in [-0.18f32, 0.18] {
        let x = r.center().x + k * s;
        p.line_segment([pos2(x, body.top() + s * 0.2), pos2(x, body.bottom() - s * 0.2)], Stroke::new(1.2, c));
    }
}

pub fn restart(p: &Painter, r: Rect, c: Color32) {
    let ctr = r.center();
    let rad = r.height() * 0.24;
    let n = 20;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = 0.6 + (i as f32 / n as f32) * 5.0;
            ctr + vec2(a.cos(), a.sin()) * rad
        })
        .collect();
    let end = *pts.last().unwrap();
    p.add(Shape::line(pts, Stroke::new(1.8, c)));
    let tip = vec![end + vec2(rad * 0.45, -rad * 0.1), end + vec2(-rad * 0.1, -rad * 0.5), end + vec2(-rad * 0.15, rad * 0.35)];
    p.add(Shape::convex_polygon(tip, c, Stroke::NONE));
}

pub fn radio(p: &Painter, r: Rect, on: bool, c: Color32, fill: Color32) {
    let rad = 6.5;
    p.circle_stroke(r.center(), rad, Stroke::new(1.3, c));
    if on {
        p.circle_filled(r.center(), rad - 3.0, fill);
    }
}

pub fn check(p: &Painter, r: Rect, on: bool, c: Color32, fill: Color32) {
    let b = Rect::from_center_size(r.center(), vec2(13.0, 13.0));
    p.rect_stroke(b, CornerRadius::same(2), Stroke::new(1.3, c), StrokeKind::Middle);
    if on {
        p.rect_filled(b.shrink(1.0), CornerRadius::same(1), fill);
        let pts = vec![b.left_center() + vec2(2.8, 0.2), b.center_bottom() + vec2(-1.0, -3.0), b.right_top() + vec2(-2.6, 3.0)];
        p.add(Shape::line(pts, Stroke::new(1.8, Color32::WHITE)));
    }
}

/// List / details glyph (File Manager button) when no bitmap is available.
pub fn column(p: &Painter, r: Rect, c: Color32) {
    let s = r.height() * 0.5;
    let b = Rect::from_center_size(r.center(), vec2(s, s));
    let st = Stroke::new(1.4, c);
    for k in 0..3 {
        let y = b.top() + s * (0.15 + 0.35 * k as f32);
        p.rect_filled(Rect::from_min_size(pos2(b.left(), y - 1.3), vec2(3.0, 3.0)), CornerRadius::ZERO, c);
        p.line_segment([pos2(b.left() + 6.0, y), pos2(b.right(), y)], st);
    }
}

/// Small coloured dot in a button's corner: 6.9.2 `CustomSimpleButton.DotColor` (lime = needs a live VM).
pub fn dot(p: &Painter, r: Rect, c: Color32) {
    // CustomSimpleButton: 3×3 ellipse (+1 px pen) at (width − 8, 5)
    p.circle_filled(r.right_top() + vec2(-6.5, 6.5), 2.0, c);
}
