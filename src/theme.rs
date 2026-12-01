//! Appearance: dark, light or following the system, and the accent color.
//!
//! The interface is designed in dark colors. Every interface color passes through [`c`], which
//! re-tints the accent family (the sage greens) to the chosen accent, and in light mode turns
//! dark into light: deep backgrounds become cool off-whites, light text becomes dark.
use eframe::egui::{self, Color32, Stroke};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

/// Accent colors to choose from, as they look in dark mode. Light mode darkens them.
pub const ACCENTS: [(&str, Color32); 8] = [
    ("Sage", Color32::from_rgb(190, 215, 179)),
    ("Mint", Color32::from_rgb(150, 220, 192)),
    ("Sky", Color32::from_rgb(150, 198, 238)),
    ("Lavender", Color32::from_rgb(192, 180, 240)),
    ("Rose", Color32::from_rgb(238, 172, 196)),
    ("Coral", Color32::from_rgb(242, 170, 146)),
    ("Amber", Color32::from_rgb(236, 200, 128)),
    ("Lime", Color32::from_rgb(200, 226, 132)),
];
/// The accent name for a color typed as a hex code.
pub const CUSTOM: &str = "Custom";

/// "#4FA3D9", "4fa3d9" or "#4AD" as a color.
pub fn parse_hex(text: &str) -> Option<Color32> {
    let digits = text.trim().trim_start_matches('#');
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let full: String = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 => digits.to_string(),
        _ => return None,
    };
    let v = u32::from_str_radix(&full, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}
pub fn hex(color: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b())
}

/// The accent until one is chosen: Lavender, the light purple of the app icon.
pub const DEFAULT_ACCENT: Color32 = ACCENTS[3].1;
/// The color the interface was designed around.
pub const SAGE: Color32 = Color32::from_rgb(190, 215, 179);

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    /// Name of the accent in [`ACCENTS`], or "Custom".
    pub accent: String,
    /// The custom accent as a hex code, "#RRGGBB", as it looks in dark mode.
    pub custom: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            // The light purple of the app icon.
            accent: "Lavender".into(),
            custom: "#C0B4F0".into(),
        }
    }
}
impl Settings {
    fn file() -> PathBuf {
        minicut::media::support_dir().join("Settings.json")
    }
    pub fn load() -> Self {
        fs::read(Self::file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        let _ = fs::create_dir_all(minicut::media::support_dir());
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = fs::write(Self::file(), bytes);
        }
    }
    pub fn accent_color(&self) -> Color32 {
        if self.accent == CUSTOM {
            return parse_hex(&self.custom).unwrap_or(DEFAULT_ACCENT);
        }
        ACCENTS
            .iter()
            .find(|(n, _)| *n == self.accent)
            .map_or(DEFAULT_ACCENT, |(_, c)| *c)
    }
    /// Whether the interface is light now, given the system's appearance.
    pub fn is_light(&self, system: Option<egui::Theme>) -> bool {
        match self.appearance {
            Appearance::Light => true,
            Appearance::Dark => false,
            Appearance::System => system == Some(egui::Theme::Light),
        }
    }
}

static LIGHT: AtomicBool = AtomicBool::new(false);
static ACCENT: AtomicU32 = AtomicU32::new(0xC0B4F0); // DEFAULT_ACCENT

/// Makes `light` and `accent` the current look. Returns true when it changed.
pub fn set(light: bool, accent: Color32) -> bool {
    let rgb = (accent.r() as u32) << 16 | (accent.g() as u32) << 8 | accent.b() as u32;
    let changed = LIGHT.swap(light, Ordering::Relaxed) != light;
    changed | (ACCENT.swap(rgb, Ordering::Relaxed) != rgb)
}
pub fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}
fn accent_choice() -> Color32 {
    let rgb = ACCENT.load(Ordering::Relaxed);
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn hsl(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (
        c.r() as f32 / 255.,
        c.g() as f32 / 255.,
        c.b() as f32 / 255.,
    );
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.;
    let d = max - min;
    if d < 1e-6 {
        return (0., 0., l);
    }
    let s = d / (1. - (2. * l - 1.).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.)
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    } * 60.;
    (h, s.min(1.), l)
}
fn from_hsl(h: f32, s: f32, l: f32, a: u8) -> Color32 {
    let c = (1. - (2. * l - 1.).abs()) * s;
    let x = c * (1. - ((h / 60.).rem_euclid(2.) - 1.).abs());
    let m = l - c / 2.;
    let (r, g, b) = match (h.rem_euclid(360.) / 60.) as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let byte = |v: f32| ((v + m).clamp(0., 1.) * 255.).round() as u8;
    Color32::from_rgba_unmultiplied(byte(r), byte(g), byte(b), a)
}

/// The tint of light mode's neutrals: a cool slate blue, kept faint.
const LIGHT_HUE: f32 = 215.;
const LIGHT_SATURATION: f32 = 0.16;

/// An interface color, designed for dark mode with the sage accent, in the current look.
pub fn c(color: Color32) -> Color32 {
    convert(color, light(), accent_choice())
}

/// An interface color in a given look (for previews of looks other than the current one).
pub fn convert(color: Color32, light: bool, accent: Color32) -> Color32 {
    if !light && accent == SAGE {
        return color;
    }
    if color == SAGE && !light {
        return accent;
    }
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let (mut h, mut s, mut l) = hsl(Color32::from_rgb(r, g, b));
    // The sage family: greens tinted toward the accent.
    let (sage_h, sage_s, sage_l) = hsl(SAGE);
    if (80.0..=140.0).contains(&h) && s > 0.05 {
        let (ah, as_, al) = hsl(accent);
        h = ah;
        s = (s * as_ / sage_s).min(1.0);
        // Bright accent tones follow the accent's own lightness.
        l = (l + (al - sage_l) * (l / sage_l).min(1.0)).clamp(0., 1.);
        let _ = sage_h;
    }
    if light {
        if s < 0.12 {
            // Neutrals become cool off-whites and slate greys rather than plain white.
            l = (1.04 - 1.023 * l).clamp(0., 1.);
            h = LIGHT_HUE;
            s = LIGHT_SATURATION;
        } else {
            // Colors keep some brightness: bright accents become mid tones that read on
            // off-white, dark tinted fills become pale tints.
            l = (0.98 - 0.78 * l).clamp(0., 1.);
        }
    }
    from_hsl(h, s, l, a)
}

pub fn bg() -> Color32 {
    c(Color32::from_rgb(21, 23, 24))
}
/// Behind the panels: the title bar and the gaps between panels. Black in dark mode; in light
/// mode a cool tone a step deeper than the panels, so they sit on it like cards.
pub fn backdrop() -> Color32 {
    backdrop_in(light())
}
/// [`backdrop`] in a given look.
pub fn backdrop_in(light: bool) -> Color32 {
    if light {
        from_hsl(LIGHT_HUE, LIGHT_SATURATION, 0.86, 255)
    } else {
        Color32::BLACK
    }
}
pub fn panel() -> Color32 {
    c(Color32::from_rgb(27, 29, 30))
}
pub fn rule() -> Color32 {
    c(Color32::from_rgb(47, 50, 51))
}
pub fn muted() -> Color32 {
    c(Color32::from_rgb(145, 151, 150))
}
pub fn accent() -> Color32 {
    c(SAGE)
}

/// Shared geometry and type hierarchy for the editing workspace.
pub const INSPECTOR_WIDTH: f32 = 286.0;
pub fn heading() -> Color32 {
    c(Color32::from_rgb(231, 233, 232))
}
pub fn subheading() -> Color32 {
    c(Color32::from_rgb(193, 198, 196))
}
pub fn workspace_frame(padding: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(panel())
        .stroke(Stroke::new(1.0_f32, c(Color32::from_rgb(45, 48, 49))))
        .corner_radius(9)
        .inner_margin(padding)
        .outer_margin(4)
}
/// Keep panel sizing outside the rounded frame: egui's SidePanel minimum width
/// otherwise counts the outer margin twice and clips the right-hand corners.
pub fn workspace(ui: &mut egui::Ui, padding: i8, contents: impl FnOnce(&mut egui::Ui)) {
    workspace_frame(padding).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        contents(ui);
    });
}
pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(c(Color32::from_rgb(33, 35, 36)))
        .stroke(Stroke::new(1.0_f32, c(Color32::from_rgb(44, 47, 48))))
        .corner_radius(7)
        .inner_margin(10)
}
pub fn panel_title(ui: &mut egui::Ui, title: &str) {
    ui.label(
        egui::RichText::new(title)
            .size(15.0)
            .strong()
            .color(heading()),
    );
}

/// egui's own widget colors in the current look: MiniCut's dark design, passed through [`c`].
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.style()).clone();
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgb(19, 21, 22);
    v.window_fill = Color32::from_rgb(27, 29, 30);
    v.extreme_bg_color = Color32::from_rgb(21, 23, 24);
    v.selection.bg_fill = Color32::from_rgb(67, 83, 61);
    v.selection.stroke = Stroke::new(1.0_f32, SAGE);
    v.widgets.inactive.bg_fill = Color32::from_rgb(43, 46, 47);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = Color32::from_rgb(57, 63, 58);
    v.widgets.active.bg_fill = Color32::from_rgb(73, 87, 66);
    v.widgets.active.fg_stroke.color = SAGE;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(47, 50, 51));
    v.override_text_color = Some(Color32::from_rgb(222, 226, 223));
    // Every color through the theme.
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.bg_fill = c(w.bg_fill);
        w.weak_bg_fill = c(w.weak_bg_fill);
        w.bg_stroke.color = c(w.bg_stroke.color);
        w.fg_stroke.color = c(w.fg_stroke.color);
    }
    for color in [
        &mut v.panel_fill,
        &mut v.window_fill,
        &mut v.extreme_bg_color,
        &mut v.faint_bg_color,
        &mut v.code_bg_color,
        &mut v.hyperlink_color,
        &mut v.warn_fg_color,
        &mut v.error_fg_color,
        &mut v.selection.bg_fill,
        &mut v.selection.stroke.color,
        &mut v.window_stroke.color,
    ] {
        *color = c(*color);
    }
    v.override_text_color = v.override_text_color.map(c);
    if light() {
        v.window_shadow.color = Color32::from_black_alpha(40);
        v.popup_shadow.color = Color32::from_black_alpha(30);
    }
    style.visuals = v;
    ctx.set_style(style);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dark_sage_is_unchanged_and_light_mode_inverts_to_cool_off_white() {
        set(false, SAGE);
        assert_eq!(
            c(Color32::from_rgb(21, 23, 24)),
            Color32::from_rgb(21, 23, 24)
        );
        set(false, ACCENTS[2].1);
        assert_eq!(accent(), ACCENTS[2].1);
        set(true, SAGE);
        let bg = bg();
        assert!(bg.r() > 235 && bg.b() >= bg.r(), "{bg:?}");
        let text = c(Color32::from_gray(225));
        assert!(text.r() < 60, "{text:?}");
        set(false, SAGE);
    }
    #[test]
    fn lavender_is_the_default_accent() {
        let settings = Settings::default();
        assert_eq!(settings.accent, "Lavender");
        assert_eq!(settings.accent_color(), Color32::from_rgb(192, 180, 240));
        assert_eq!(parse_hex(&settings.custom), Some(DEFAULT_ACCENT));
        let unknown = Settings {
            accent: "Teal".into(),
            ..Settings::default()
        };
        assert_eq!(unknown.accent_color(), DEFAULT_ACCENT);
    }
    #[test]
    fn hex_codes_parse_long_and_short() {
        assert_eq!(
            parse_hex("#4FA3D9"),
            Some(Color32::from_rgb(0x4F, 0xA3, 0xD9))
        );
        assert_eq!(
            parse_hex("4fa3d9"),
            Some(Color32::from_rgb(0x4F, 0xA3, 0xD9))
        );
        assert_eq!(parse_hex("#4AD"), Some(Color32::from_rgb(0x44, 0xAA, 0xDD)));
        assert_eq!(parse_hex("#4FA3D"), None);
        assert_eq!(parse_hex("#GGGGGG"), None);
        assert_eq!(hex(Color32::from_rgb(0x4F, 0xA3, 0xD9)), "#4FA3D9");
        let settings = Settings {
            accent: CUSTOM.into(),
            custom: "#ff8800".into(),
            ..Settings::default()
        };
        assert_eq!(settings.accent_color(), Color32::from_rgb(255, 136, 0));
    }
}
