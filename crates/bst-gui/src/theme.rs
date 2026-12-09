//! Themes: the 20 entries of 6.9.2's theme combo (doc 04 "Themes").
//!
//! 6.9.2 maps them to DevExpress "Bezier" SVG palettes. The panel background and highlight colours are taken
//! from 6.9.2 itself (`RGB(20,25,28)` dark, `RGB(220,225,228)` light, highlight `ARGB(60,113,168,243)`); the accent
//! colours are approximations of the named palettes until reference screenshots exist (`re/docs/img/`).

use eframe::egui::{self, Color32, CornerRadius, Stroke, Theme, Visuals};

pub struct Palette {
    pub name: &'static str,
    /// DevExpress palette it stands in for.
    pub devexpress: &'static str,
    pub dark: bool,
    pub accent: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub const PALETTES: [Palette; 20] = [
    Palette { name: "Dark 1", devexpress: "MercuryIce", dark: true, accent: rgb(90, 176, 224) },
    Palette { name: "Dark 2", devexpress: "ArtHouse", dark: true, accent: rgb(232, 111, 94) },
    Palette { name: "Dark 3", devexpress: "Fireball", dark: true, accent: rgb(242, 107, 58) },
    Palette { name: "Dark 4", devexpress: "GhostShark", dark: true, accent: rgb(143, 163, 184) },
    Palette { name: "Dark 5", devexpress: "Volcano", dark: true, accent: rgb(224, 74, 47) },
    Palette { name: "Dark 6", devexpress: "WitchRave", dark: true, accent: rgb(155, 89, 208) },
    Palette { name: "Dark 7", devexpress: "Nebula", dark: true, accent: rgb(123, 104, 238) },
    Palette { name: "Dark 8", devexpress: "OfficeBlack", dark: true, accent: rgb(68, 136, 214) },
    Palette { name: "Dark 9", devexpress: "VSDark", dark: true, accent: rgb(0, 122, 204) },
    Palette { name: "Dark 10", devexpress: "TwentyGold", dark: true, accent: rgb(212, 175, 55) },
    Palette { name: "Light 1", devexpress: "OfficeColorful", dark: false, accent: rgb(43, 87, 154) },
    Palette { name: "Light 2", devexpress: "OfficeWhite", dark: false, accent: rgb(60, 120, 216) },
    Palette { name: "Light 3", devexpress: "OfficeDarkGray", dark: false, accent: rgb(90, 90, 90) },
    Palette { name: "Light 4", devexpress: "VS2019Blue", dark: false, accent: rgb(0, 122, 204) },
    Palette { name: "Light 5", devexpress: "VSBlue", dark: false, accent: rgb(30, 111, 191) },
    Palette { name: "Light 6", devexpress: "VSLight", dark: false, accent: rgb(14, 112, 192) },
    Palette { name: "Light 7", devexpress: "Vacuum", dark: false, accent: rgb(108, 122, 137) },
    Palette { name: "Light 8", devexpress: "GloomGloom", dark: false, accent: rgb(142, 68, 173) },
    Palette { name: "Light 9", devexpress: "PlasticSpace", dark: false, accent: rgb(22, 160, 133) },
    Palette { name: "Light 10", devexpress: "Grasshopper", dark: false, accent: rgb(106, 168, 79) },
];

pub fn index_of(name: &str) -> usize {
    PALETTES.iter().position(|p| p.name == name).unwrap_or(0)
}

/// Colours the custom-painted parts (grid, icons, status bar) need besides egui's visuals.
#[derive(Clone, Copy)]
pub struct Colors {
    pub bg: Color32,
    pub panel: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub accent: Color32,
    pub highlight: Color32,
    pub busy: Color32,
    pub green: Color32,
    pub red: Color32,
    /// `CustomSimpleButton.DotColor = Color.Lime` (needs a running, connected instance).
    pub lime: Color32,
    /// `Color.Red` dot (needs a stopped instance).
    pub dot_red: Color32,
    /// 6.9.2 `ThemeSource.MyHighlightColor` RGB, used to tint the start/stop/restart/column icons in every theme.
    pub icon: Color32,
}

pub fn colors(p: &Palette) -> Colors {
    if p.dark {
        Colors {
            bg: rgb(20, 25, 28),
            panel: rgb(30, 36, 40),
            text: rgb(222, 226, 230),
            weak: rgb(140, 148, 156),
            accent: p.accent,
            highlight: Color32::from_rgba_unmultiplied(113, 168, 243, 60),
            busy: rgb(44, 50, 55),
            green: rgb(76, 200, 110),
            red: rgb(232, 72, 72),
            lime: rgb(0, 255, 0),
            dot_red: rgb(255, 0, 0),
            icon: rgb(113, 168, 243),
        }
    } else {
        Colors {
            bg: rgb(220, 225, 228),
            panel: rgb(236, 239, 241),
            text: rgb(28, 32, 36),
            weak: rgb(100, 108, 116),
            accent: p.accent,
            highlight: Color32::from_rgba_unmultiplied(113, 168, 243, 60),
            busy: rgb(200, 205, 208),
            green: rgb(30, 150, 60),
            red: rgb(200, 40, 40),
            lime: rgb(0, 255, 0),
            dot_red: rgb(255, 0, 0),
            icon: rgb(113, 168, 243),
        }
    }
}

/// Flat, square-ish DevExpress-like look.
pub fn apply(ctx: &egui::Context, p: &Palette) -> Colors {
    let c = colors(p);
    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = c.bg;
    v.window_fill = c.panel;
    v.extreme_bg_color = if p.dark { rgb(14, 18, 20) } else { rgb(250, 251, 252) };
    v.faint_bg_color = c.panel;
    v.hyperlink_color = c.accent;
    v.selection.bg_fill = c.accent.gamma_multiply(0.55);
    v.selection.stroke = Stroke::new(1.0, c.text);
    v.window_corner_radius = CornerRadius::same(2);
    v.menu_corner_radius = CornerRadius::same(2);
    let r = CornerRadius::same(2);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, if p.dark { rgb(48, 56, 62) } else { rgb(190, 196, 200) });
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, c.text);
    v.widgets.inactive.bg_fill = c.panel;
    v.widgets.inactive.weak_bg_fill = c.panel;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, if p.dark { rgb(58, 66, 72) } else { rgb(180, 186, 190) });
    v.widgets.hovered.bg_fill = c.accent.gamma_multiply(0.35);
    v.widgets.hovered.weak_bg_fill = c.accent.gamma_multiply(0.35);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, c.accent);
    v.widgets.active.bg_fill = c.accent.gamma_multiply(0.6);
    v.widgets.active.weak_bg_fill = c.accent.gamma_multiply(0.6);
    v.widgets.active.bg_stroke = Stroke::new(1.0, c.accent);
    let theme = if p.dark { Theme::Dark } else { Theme::Light };
    ctx.set_visuals_of(theme, v);
    ctx.set_theme(theme);
    c
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        assert_eq!(super::index_of("Dark 1"), 0);
        assert_eq!(super::index_of("Light 10"), 19);
        assert_eq!(super::index_of("nope"), 0);
    }
}
