//! Optional timeline layers use the primary edit's clock.
use crate::model::{Project, Tick};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Broll,
    Audio,
    Text,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub kind: Kind,
    pub start: Tick,
    pub duration: Tick,
    pub source_in: Tick,
    pub media: Option<u64>,
    pub text: String,
    #[serde(default)]
    pub typography: Typography,
    /// Picture and sound settings, as on main-track clips (not used by titles).
    #[serde(default)]
    pub effects: crate::model::Effects,
    /// How an image on the top track sits over the main picture.
    #[serde(default, skip_serializing_if = "Overlay::is_default")]
    pub overlay: Overlay,
}
/// An image on the top track is a layer over the main picture: how solid it is, how it fades
/// in and out, and which plain background, if any, is taken out. Transparent parts of the
/// image itself always let the picture below show through.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    pub opacity: f32,
    pub fade_in: Tick,
    pub fade_out: Tick,
    pub key: Key,
}
impl Default for Overlay {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            fade_in: 0,
            fade_out: 0,
            key: Key::None,
        }
    }
}
impl Overlay {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
/// A plain background color to make transparent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Key {
    #[default]
    None,
    White,
    Black,
}
impl Key {
    /// The FFmpeg filter that turns this background transparent, with a soft edge.
    pub fn filter(self) -> &'static str {
        match self {
            Key::None => "",
            Key::White => "colorkey=0xFFFFFF:0.12:0.08,",
            Key::Black => "colorkey=0x000000:0.12:0.08,",
        }
    }
}
impl Item {
    pub fn end(&self) -> Tick {
        self.start.saturating_add(self.duration)
    }
    /// Shortens a title's or an image's fades to fit after it was shortened.
    pub fn fit_fades(&mut self) {
        let t = &mut self.typography;
        t.fade_out = t.fade_out.min(self.duration);
        t.fade_in = t.fade_in.min(self.duration - t.fade_out);
        let o = &mut self.overlay;
        o.fade_out = o.fade_out.min(self.duration);
        o.fade_in = o.fade_in.min(self.duration - o.fade_out);
    }
    /// How visible a title is `local` ticks after it starts, with its fades.
    pub fn title_opacity(&self, local: f64) -> f32 {
        let fades = crate::transitions::Transitions {
            fade_in: self.typography.fade_in,
            fade_out: self.typography.fade_out,
            ..Default::default()
        };
        crate::transitions::opacity_at(fades, local, self.duration).clamp(0.0, 1.0)
    }
    /// How visible an image layer is `local` ticks after it starts: its opacity and fades.
    pub fn overlay_opacity(&self, local: f64) -> f32 {
        let fades = crate::transitions::Transitions {
            fade_in: self.overlay.fade_in,
            fade_out: self.overlay.fade_out,
            ..Default::default()
        };
        (crate::transitions::opacity_at(fades, local, self.duration) * self.overlay.opacity)
            .clamp(0.0, 1.0)
    }
    /// This item seen as a clip, for rendering and the inspector.
    pub fn as_clip(&self, p: &Project) -> Option<crate::model::Clip> {
        let media = p.media(self.media?)?;
        Some(crate::model::Clip {
            id: self.id,
            media_id: media.id,
            source_in: self.source_in,
            duration: self.duration,
            effects: self.effects.clone(),
            transitions: Default::default(),
            still: media.is_image(),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Typography {
    pub font: usize,
    pub size: f32,
    pub position: [f32; 2],
    pub color: [u8; 3],
    pub shadow: bool,
    pub subtitle: String,
    pub subtitle_enabled: bool,
    pub subtitle_size: f32,
    pub background: Backdrop,
    pub decoration: Decoration,
    pub alignment: TextAlignment,
    /// Ticks the title takes to appear and to disappear.
    pub fade_in: Tick,
    pub fade_out: Tick,
    /// How solid the lettering (with its shadow and decoration) and the background are,
    /// from 0 (invisible) to 1.
    pub opacity: f32,
    pub background_opacity: f32,
    /// Distance from one line to the next within the title or subtitle, as a multiple of
    /// the type size.
    pub line_height: f32,
}
/// Line heights the panel offers; 1.2 is the default.
pub const LINE_HEIGHT: std::ops::RangeInclusive<f32> = 0.7..=2.5;
pub const DEFAULT_LINE_HEIGHT: f32 = 1.2;
impl Default for Typography {
    fn default() -> Self {
        Self {
            font: 0,
            size: 0.074,
            position: [0.5, 0.82],
            color: [255; 3],
            shadow: true,
            subtitle: String::new(),
            subtitle_enabled: false,
            subtitle_size: 0.038,
            background: Backdrop::None,
            decoration: Decoration::None,
            alignment: TextAlignment::Center,
            fade_in: 0,
            fade_out: 0,
            opacity: 1.0,
            background_opacity: 1.0,
            line_height: DEFAULT_LINE_HEIGHT,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backdrop {
    #[default]
    None,
    Black,
    White,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decoration {
    #[default]
    None,
    Rule,
    Accent,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlignment {
    Left,
    #[default]
    Center,
    Right,
}
impl TextAlignment {
    fn fraction(self) -> f32 {
        match self {
            Self::Left => 0.0,
            Self::Center => 0.5,
            Self::Right => 1.0,
        }
    }
}
pub const TEXT_STYLES: [&str; 6] = [
    "Simple",
    "Caption",
    "Paper",
    "Editorial",
    "Underline",
    "Accent",
];
impl Typography {
    pub fn apply_preset(&mut self, index: usize) {
        self.font = 0;
        self.size = 0.074;
        self.color = [255; 3];
        self.shadow = true;
        self.background = Backdrop::None;
        self.decoration = Decoration::None;
        match index {
            1 => {
                self.font = 3;
                self.background = Backdrop::Black;
                self.shadow = false;
            }
            2 => {
                self.font = 2;
                self.background = Backdrop::White;
                self.color = [24; 3];
                self.shadow = false;
            }
            3 => {
                self.font = 1;
                self.size = 0.095;
                self.subtitle_enabled = true;
            }
            4 => {
                self.decoration = Decoration::Rule;
                self.subtitle_enabled = true;
            }
            5 => {
                self.background = Backdrop::Black;
                self.decoration = Decoration::Accent;
                self.shadow = false;
                self.subtitle_enabled = true;
            }
            _ => {}
        }
    }
}
pub const FONTS: [&str; 5] = ["Modern", "Serif", "Classic", "Rounded", "Mono"];
fn font_bytes(index: usize) -> &'static [u8] {
    use std::sync::OnceLock;
    static FONTS: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        ["Georgia.ttf", "Arial.ttf", "Arial Rounded Bold.ttf"]
            .iter()
            .map(|name| {
                std::fs::read(std::path::Path::new("/System/Library/Fonts/Supplemental").join(name))
                    .unwrap_or_default()
            })
            .collect()
    });
    match index {
        1..=3 if !fonts[index - 1].is_empty() => &fonts[index - 1],
        4 => epaint_default_fonts::HACK_REGULAR,
        _ => epaint_default_fonts::UBUNTU_LIGHT,
    }
}
struct TitleLine<'a> {
    text: &'a str,
    size: f32,
    width: f32,
    top: f32,
}
struct TitleLayout<'a> {
    lines: Vec<TitleLine<'a>>,
    width: f32,
    height: f32,
    padding: f32,
    extra: f32,
}
fn title_layout<'a>(text: &'a str, style: &'a Typography, w: f32, h: f32) -> TitleLayout<'a> {
    use ab_glyph::{Font, FontRef, ScaleFont};
    let font = FontRef::try_from_slice(font_bytes(style.font)).unwrap();
    let mut lines = Vec::new();
    let mut top = 0.;
    let mut width = 0.0_f32;
    for (value, size) in [
        (text, style.size),
        (
            if style.subtitle_enabled {
                &style.subtitle
            } else {
                ""
            },
            style.subtitle_size,
        ),
    ] {
        if value.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            top += h * 0.015;
        }
        let size = (h * size).max(3.);
        let scaled = font.as_scaled(size);
        for (i, text) in value.lines().enumerate() {
            if i > 0 {
                top += size * style.line_height;
            }
            let line_width = text
                .chars()
                .map(|ch| scaled.h_advance(font.glyph_id(ch)))
                .sum::<f32>();
            width = width.max(line_width);
            lines.push(TitleLine {
                text,
                size,
                width: line_width,
                top,
            });
        }
        // Room for the last line itself, as before line height was adjustable.
        top += size * DEFAULT_LINE_HEIGHT;
    }
    let padding = if style.background == Backdrop::None {
        0.
    } else {
        h * 0.025
    };
    let extra = if style.decoration == Decoration::Rule {
        h * 0.025
    } else {
        0.
    };
    let height = top + 2. * padding + extra;
    let width = width + 2. * padding;
    let factor = (w * 0.94 / width.max(1.))
        .min(h * 0.94 / height.max(1.))
        .min(1.);
    for line in &mut lines {
        line.size *= factor;
        line.width *= factor;
        line.top *= factor;
    }
    TitleLayout {
        lines,
        width: width * factor,
        height: height * factor,
        padding: padding * factor,
        extra: extra * factor,
    }
}
/// After an edit that changes a title's width (its words, size or font), moves it so the
/// side it is aligned to stays put: a left-aligned title grows to the right, a right-aligned
/// one to the left. A centred title, a moved one or a change of alignment is left alone.
pub fn keep_aligned_edge(old: &Item, new: &mut Item, w: f32, h: f32) {
    let (a, b) = (&old.typography, &mut new.typography);
    if a.alignment != b.alignment
        || b.alignment == TextAlignment::Center
        || a.position != b.position
        || w <= 0.0
    {
        return;
    }
    let before = title_size(&old.text, a, w, h).0;
    let after = title_size(&new.text, b, w, h).0;
    // +1 keeps the left edge, -1 the right.
    let side = 1.0 - 2.0 * b.alignment.fraction();
    b.position[0] = (b.position[0] + side * (after - before) / 2.0 / w).clamp(0.0, 1.0);
}
pub fn title_size(text: &str, style: &Typography, w: f32, h: f32) -> (f32, f32, f32) {
    let l = title_layout(text, style, w, h);
    (
        l.width,
        l.height,
        l.lines.first().map_or(h * style.size, |line| line.size),
    )
}
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tracks {
    pub items: Vec<Item>,
    pub curves: [Curve; 2],
}
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve(pub Vec<(Tick, f32)>);
impl Curve {
    pub fn at(&self, t: f64) -> f32 {
        let i = self.0.partition_point(|p| p.0 as f64 <= t);
        match (i.checked_sub(1).map(|i| self.0[i]), self.0.get(i)) {
            (Some((a, x)), Some(&(b, y))) => x + (y - x) * ((t - a as f64) / (b - a) as f64) as f32,
            (Some(p), _) => p.1,
            (_, Some(p)) => p.1,
            _ => 0.0,
        }
    }
    pub fn put(&mut self, t: Tick, db: f32) {
        match self.0.binary_search_by_key(&t, |p| p.0) {
            Ok(i) => self.0[i].1 = db,
            Err(i) => self.0.insert(i, (t, db)),
        }
    }
    pub fn insert(&mut self, t: Tick) {
        self.put(t, self.at(t as f64));
    }
}
impl Tracks {
    /// Makes room for `amount` ticks inserted on the main track at `at`: items starting there
    /// or later move right with the clips after the insertion, and so does the volume
    /// envelope, which holds its level across the new stretch. An item already playing at
    /// `at` stays where it is.
    pub fn shift_from(&mut self, at: Tick, amount: Tick) {
        if amount <= 0 {
            return;
        }
        for item in &mut self.items {
            if item.start >= at {
                item.start += amount;
            }
        }
        for curve in &mut self.curves {
            if curve.0.iter().all(|p| p.0 < at) {
                continue;
            }
            let level = curve.at(at as f64);
            for point in &mut curve.0 {
                if point.0 >= at {
                    point.0 += amount;
                }
            }
            curve.put(at, level);
            curve.put(at + amount, level);
        }
    }
    /// Closes the gap left by removing `a..b` from the main track: items after it move left
    /// with the clips that follow, items wholly inside it go with the removed footage, and
    /// items partly inside it lose the part that was removed. The volume envelope closes up
    /// the same way.
    pub fn remove_span(&mut self, a: Tick, b: Tick) {
        let amount = b - a;
        if amount <= 0 {
            return;
        }
        self.items.retain(|i| !(i.start >= a && i.end() <= b));
        for item in &mut self.items {
            let end = item.end();
            if item.start >= b {
                item.start -= amount;
            } else if item.start >= a {
                // Starts inside: its first part went with the footage.
                let cut = b - item.start;
                if item.kind != Kind::Text {
                    item.source_in += cut;
                }
                item.start = a;
                item.duration -= cut;
            } else if end > a {
                // Started before: it loses what overlapped, keeping its own start.
                item.duration -= end.min(b) - a;
            }
            item.fit_fades();
        }
        for curve in &mut self.curves {
            if curve.0.iter().all(|p| p.0 < a) {
                continue;
            }
            let level = curve.at(b as f64);
            curve.0.retain(|p| p.0 < a || p.0 > b);
            for point in &mut curve.0 {
                if point.0 > b {
                    point.0 -= amount;
                }
            }
            curve.put(a, level);
        }
    }
    /// A main-track clip at `start` now plays for `new` ticks instead of `old` (its speed
    /// changed): what starts on it moves to the same point of its footage, and what comes
    /// after it moves by the difference. Items keep their length where there is room, and
    /// are shortened where they would now run into the next item or past `total`.
    /// Follows clips rearranged on the main track: `moves` holds each clip's old start, length
    /// and new start. An item goes with the clip it starts over and keeps its length; where
    /// that brings items on one track together, the earlier one is shortened. The volume
    /// envelope stays where it is.
    pub fn rearrange(&mut self, moves: &[(Tick, Tick, Tick)], total: Tick) {
        for item in &mut self.items {
            if let Some((old, _, new)) = moves
                .iter()
                .find(|(old, len, _)| *old <= item.start && item.start < old + len)
            {
                item.start = item.start - old + new;
            }
        }
        let mut order: Vec<usize> = (0..self.items.len()).collect();
        order.sort_by_key(|&i| (self.items[i].kind as u8, self.items[i].start));
        for (n, &i) in order.iter().enumerate() {
            let next = order
                .get(n + 1)
                .map(|&j| &self.items[j])
                .filter(|j| j.kind == self.items[i].kind)
                .map_or(total, |j| j.start.min(total));
            let item = &mut self.items[i];
            item.duration = item.duration.min(next - item.start).max(1);
            item.fit_fades();
        }
    }
    pub fn retime(&mut self, start: Tick, old: Tick, new: Tick, total: Tick) {
        if old <= 0 || old == new {
            return;
        }
        let end = start + old;
        let map = |t: Tick| {
            if t >= end {
                t + new - old
            } else if t > start {
                start + ((t - start) as f64 * new as f64 / old as f64).round() as Tick
            } else {
                t
            }
        };
        for item in &mut self.items {
            item.start = map(item.start);
        }
        // No overlaps on a track, and nothing past the end.
        let mut order: Vec<usize> = (0..self.items.len()).collect();
        order.sort_by_key(|&i| (self.items[i].kind as u8, self.items[i].start));
        for (n, &i) in order.iter().enumerate() {
            let next = order
                .get(n + 1)
                .map(|&j| &self.items[j])
                .filter(|j| j.kind == self.items[i].kind)
                .map_or(total, |j| j.start.min(total));
            let item = &mut self.items[i];
            item.duration = item.duration.min(next - item.start).max(1);
            item.fit_fades();
        }
        for curve in &mut self.curves {
            let points = std::mem::take(&mut curve.0);
            for (t, v) in points {
                curve.put(map(t), v);
            }
        }
    }
    pub fn validate_item(&self, p: &Project, item: &Item) -> Result<(), String> {
        if item.start < 0
            || item.duration < 1
            || item.source_in < 0
            || item.start.checked_add(item.duration).is_none()
        {
            return Err("Invalid layer interval.".into());
        }
        if self.items.iter().any(|x| {
            x.id != item.id && x.kind == item.kind && x.start < item.end() && item.start < x.end()
        }) {
            return Err("This interval overlaps another item on the track.".into());
        }
        if item.kind == Kind::Text {
            if item.text.chars().count() > 256
                || item.typography.subtitle.chars().count() > 256
                || !(0.015..=0.3).contains(&item.typography.subtitle_size)
                || !(0.015..=0.3).contains(&item.typography.size)
                || item
                    .typography
                    .position
                    .iter()
                    .any(|x| !x.is_finite() || !(0.0..=1.0).contains(x))
                || item.typography.font >= FONTS.len()
                || !LINE_HEIGHT.contains(&item.typography.line_height)
                || !(0.0..=1.0).contains(&item.typography.opacity)
                || !(0.0..=1.0).contains(&item.typography.background_opacity)
                || item.typography.fade_in < 0
                || item.typography.fade_out < 0
                || item.typography.fade_in + item.typography.fade_out > item.duration
            {
                return Err("Use up to 256 characters and valid text settings.".into());
            }
        } else {
            let m = item
                .media
                .and_then(|id| p.media(id))
                .ok_or("Missing layer media.")?;
            if item
                .source_in
                .checked_add(item.duration)
                .is_none_or(|t| t > m.duration)
                || item.kind == Kind::Broll && m.audio_only()
                || item.kind == Kind::Audio && !m.has_audio
            {
                return Err("Choose a valid source interval for this track.".into());
            }
            let o = &item.overlay;
            if !(0.0..=1.0).contains(&o.opacity)
                || o.fade_in < 0
                || o.fade_out < 0
                || o.fade_in + o.fade_out > item.duration
            {
                return Err("Use valid opacity and fades for this image.".into());
            }
        }
        Ok(())
    }
    // Map layers and both gain envelopes into the concatenated selection.
    pub fn extract(&self, ranges: &[(Tick, Tick)]) -> Self {
        let mut out = Self::default();
        let mut dest = 0;
        for &(a, b) in ranges {
            for item in &self.items {
                let lo = a.max(item.start);
                let hi = b.min(item.end());
                if lo < hi {
                    let mut x = item.clone();
                    x.start = dest + lo - a;
                    x.source_in += lo - item.start;
                    x.duration = hi - lo;
                    x.fit_fades();
                    out.items.push(x);
                }
            }
            for (curve, new) in self.curves.iter().zip(&mut out.curves) {
                if curve.0.is_empty() {
                    continue;
                }
                new.put(dest, curve.at(a as f64));
                for &(t, v) in &curve.0 {
                    if t > a && t < b {
                        new.put(dest + t - a, v);
                    }
                }
                new.put(dest + b - a - 1, curve.at((b - 1) as f64));
            }
            dest += b - a;
        }
        out
    }
}

/// Sparse antialiased title mask shared by preview and export.
/// Paints a title at `opacity`, for its fades: blended over the frame below.
pub fn paint_title_faded(item: &Item, w: usize, h: usize, rgb: &mut [u8], opacity: f32) {
    if opacity <= 0.0 {
        return;
    }
    if opacity >= 1.0 {
        return paint_title(item, w, h, rgb);
    }
    let below = rgb.to_vec();
    paint_title(item, w, h, rgb);
    for (c, b) in rgb.iter_mut().zip(below) {
        if *c != b {
            *c = (b as f32 + (*c as f32 - b as f32) * opacity).round() as u8;
        }
    }
}
pub fn paint_title(item: &Item, w: usize, h: usize, rgb: &mut [u8]) {
    use ab_glyph::{point, Font, FontRef, ScaleFont};
    type Mask = (String, Typography, usize, usize, Vec<(usize, u8)>);
    thread_local! {static MASK:std::cell::RefCell<Option<Mask>>=const{std::cell::RefCell::new(None)};}
    MASK.with_borrow_mut(|cache| {
        let style = &item.typography;
        if cache
            .as_ref()
            .is_none_or(|c| c.0 != item.text || c.1 != *style || c.2 != w || c.3 != h)
        {
            let font = FontRef::try_from_slice(font_bytes(style.font)).unwrap();
            let layout = title_layout(&item.text, style, w as f32, h as f32);
            let mut mask = Vec::new();
            for line in &layout.lines {
                let scaled = font.as_scaled(line.size);
                let content_left =
                    style.position[0] * w as f32 - layout.width / 2. + layout.padding;
                let available = layout.width - 2.0 * layout.padding;
                let mut x = content_left + (available - line.width) * style.alignment.fraction();
                let y = style.position[1] * h as f32 - layout.height / 2.
                    + layout.padding
                    + line.top
                    + scaled.ascent();
                for ch in line.text.chars() {
                    let id = font.glyph_id(ch);
                    if let Some(g) =
                        font.outline_glyph(id.with_scale_and_position(line.size, point(x, y)))
                    {
                        let b = g.px_bounds();
                        g.draw(|dx, dy, a| {
                            let px = b.min.x as i32 + dx as i32;
                            let py = b.min.y as i32 + dy as i32;
                            if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                                mask.push((3 * (py as usize * w + px as usize), (a * 255.) as u8));
                            }
                        });
                    }
                    x += scaled.h_advance(id);
                }
            }
            *cache = Some((item.text.clone(), style.clone(), w, h, mask));
        }
        let layout = title_layout(&item.text, style, w as f32, h as f32);
        if !layout.lines.is_empty() {
            let left = style.position[0] * w as f32 - layout.width / 2.;
            let top = style.position[1] * h as f32 - layout.height / 2.;
            let bounds = [left, top, layout.width, layout.height];
            match style.background {
                Backdrop::Black => paint_box(
                    rgb,
                    w,
                    h,
                    bounds,
                    h as f32 * 0.012,
                    [12, 12, 14],
                    style.background_opacity,
                ),
                Backdrop::White => paint_box(
                    rgb,
                    w,
                    h,
                    bounds,
                    h as f32 * 0.012,
                    [250, 248, 244],
                    style.background_opacity,
                ),
                Backdrop::None => {}
            }
            match style.decoration {
                Decoration::Rule => paint_box(
                    rgb,
                    w,
                    h,
                    [
                        left + layout.padding
                            + (layout.width - 2.0 * layout.padding)
                                * 0.6
                                * style.alignment.fraction(),
                        top + layout.height - layout.padding - layout.extra * 0.5,
                        (layout.width - 2.0 * layout.padding) * 0.4,
                        (h as f32 * 0.002).max(1.),
                    ],
                    0.,
                    style.color,
                    style.opacity,
                ),
                Decoration::Accent => paint_box(
                    rgb,
                    w,
                    h,
                    [
                        left,
                        top + layout.height * 0.15,
                        (h as f32 * 0.006).max(1.),
                        layout.height * 0.7,
                    ],
                    0.,
                    [232, 188, 109],
                    style.opacity,
                ),
                Decoration::None => {}
            }
        }
        for shadow in [true, false] {
            if shadow && !style.shadow {
                continue;
            }
            let shift = if shadow {
                3 * (w + 1) * (h / 360 + 1)
            } else {
                0
            };
            for &(i, a) in &cache.as_ref().unwrap().4 {
                if let Some(pixel) = rgb.get_mut(i + shift..i + shift + 3) {
                    for (c, color) in pixel.iter_mut().zip(style.color) {
                        let alpha = (a as f32 * style.opacity.clamp(0.0, 1.0)).round() as u32;
                        *c = (((*c as u32) * (255 - alpha)
                            + if shadow { 0 } else { color as u32 * alpha })
                            / 255) as u8;
                    }
                }
            }
        }
    });
}

// Rasterize only the title's small occupied area, at the actual output resolution.
fn paint_box(
    rgb: &mut [u8],
    w: usize,
    h: usize,
    bounds: [f32; 4],
    radius: f32,
    color: [u8; 3],
    opacity: f32,
) {
    let opacity = opacity.clamp(0.0, 1.0);
    if opacity == 0.0 {
        return;
    }
    let [left, top, width, height] = bounds;
    let radius = radius.min(width / 2.).min(height / 2.);
    for y in (top.floor().max(0.) as usize)..((top + height).ceil().max(0.) as usize).min(h) {
        for x in (left.floor().max(0.) as usize)..((left + width).ceil().max(0.) as usize).min(w) {
            let dx = ((x as f32 + 0.5 - left - width / 2.).abs() - width / 2. + radius).max(0.);
            let dy = ((y as f32 + 0.5 - top - height / 2.).abs() - height / 2. + radius).max(0.);
            let alpha = opacity
                * if radius == 0. {
                    1.
                } else {
                    (radius + 0.5 - dx.hypot(dy)).clamp(0., 1.)
                };
            for (c, value) in rgb[(y * w + x) * 3..(y * w + x) * 3 + 3]
                .iter_mut()
                .zip(color)
            {
                *c = (*c as f32 * (1. - alpha) + value as f32 * alpha).round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod text_tests {
    use super::*;
    #[test]
    fn old_titles_keep_defaults_and_new_styles_survive_serialization() {
        let old: Typography = serde_json::from_str(
            r#"{"font":1,"size":0.08,"position":[0.4,0.6],"color":[255,255,255],"shadow":true}"#,
        )
        .unwrap();
        assert!(!old.subtitle_enabled);
        assert_eq!(old.alignment, TextAlignment::Center);
        assert_eq!(old.background, Backdrop::None);
        let mut style = old.clone();
        style.subtitle = "Smaller".into();
        style.apply_preset(5);
        style.alignment = TextAlignment::Right;
        let restored: Typography =
            serde_json::from_slice(&serde_json::to_vec(&style).unwrap()).unwrap();
        assert_eq!(style, restored);
        let h = title_size("Title", &style, 640., 360.).1;
        style.subtitle_size *= 2.;
        assert!(title_size("Title", &style, 640., 360.).1 > h);
    }
    #[test]
    fn title_and_subtitle_share_the_selected_alignment() {
        let mut item = Item {
            id: 1,
            kind: Kind::Text,
            start: 0,
            duration: 30,
            source_in: 0,
            media: None,
            text: "HHHHHH".into(),
            typography: Typography {
                font: 4,
                size: 0.15,
                subtitle_enabled: true,
                subtitle: "HH".into(),
                subtitle_size: 0.075,
                position: [0.5, 0.5],
                shadow: false,
                ..Default::default()
            },
            effects: Default::default(),
            overlay: Default::default(),
        };
        for alignment in [
            TextAlignment::Left,
            TextAlignment::Center,
            TextAlignment::Right,
        ] {
            item.typography.alignment = alignment;
            let layout = title_layout(&item.text, &item.typography, 640., 360.);
            let split = (180. - layout.height / 2. + layout.lines[1].top) as usize;
            let mut rgb = vec![0; 640 * 360 * 3];
            paint_title(&item, 640, 360, &mut rgb);
            let bounds = |a: usize, b: usize| {
                let mut min = 640;
                let mut max = 0;
                for y in a..b {
                    for x in 0..640 {
                        if rgb[(y * 640 + x) * 3] > 128 {
                            min = min.min(x);
                            max = max.max(x);
                        }
                    }
                }
                assert!(max > min);
                (min as f32, max as f32)
            };
            let (a, b) = bounds(0, split);
            let (c, d) = bounds(split, 360);
            let difference = match alignment {
                TextAlignment::Left => (a - c).abs(),
                TextAlignment::Center => ((a + b - c - d) / 2.).abs(),
                TextAlignment::Right => (b - d).abs(),
            };
            assert!(difference <= 2.0, "{alignment:?}: {difference}");
        }
    }
    #[test]
    fn line_height_spreads_lines_and_old_titles_keep_theirs() {
        let mut style = Typography::default();
        let lines = |style: &Typography| {
            let l = title_layout("One\nTwo\nThree", style, 1920., 1080.);
            (l.lines[1].top - l.lines[0].top, l.height)
        };
        let (gap, height) = lines(&style);
        assert!((gap - 1080. * style.size * 1.2).abs() < 0.5);
        style.line_height = 2.0;
        let (wide, taller) = lines(&style);
        assert!((wide / gap - 2.0 / 1.2).abs() < 0.01);
        // Two gaps grew; the room for the last line stays.
        assert!((taller - height - 2.0 * (wide - gap)).abs() < 0.5);
        // A single line is the same height whatever the spacing.
        let one = |s: &Typography| title_layout("One", s, 1920., 1080.).height;
        assert_eq!(one(&style), one(&Typography::default()));
        // Titles saved before line height existed get the old spacing.
        let old: Typography = serde_json::from_str(r#"{"size":0.08}"#).unwrap();
        assert_eq!(old.line_height, DEFAULT_LINE_HEIGHT);
    }
    #[test]
    fn aligned_titles_keep_their_side_as_the_words_change() {
        let edge = |item: &Item| {
            let (w, ..) = title_size(&item.text, &item.typography, 1280., 720.);
            let x = item.typography.position[0] * 1280.;
            (x - w / 2., x + w / 2.)
        };
        for (alignment, keep_left) in [(TextAlignment::Left, true), (TextAlignment::Right, false)] {
            let old = Item {
                id: 1,
                kind: Kind::Text,
                start: 0,
                duration: 30,
                source_in: 0,
                media: None,
                text: "Hi".into(),
                typography: Typography {
                    alignment,
                    position: [0.4, 0.5],
                    ..Default::default()
                },
                effects: Default::default(),
                overlay: Default::default(),
            };
            let mut new = old.clone();
            new.text = "Hello there, everyone".into();
            keep_aligned_edge(&old, &mut new, 1280., 720.);
            let ((l0, r0), (l1, r1)) = (edge(&old), edge(&new));
            if keep_left {
                assert!((l0 - l1).abs() < 0.5 && r1 > r0 + 100.);
            } else {
                assert!((r0 - r1).abs() < 0.5 && l1 < l0 - 100.);
            }
        }
        // Centred titles still grow from the middle.
        let old = Item {
            id: 1,
            kind: Kind::Text,
            start: 0,
            duration: 30,
            source_in: 0,
            media: None,
            text: "Hi".into(),
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
        };
        let mut new = old.clone();
        new.text = "Hello".into();
        keep_aligned_edge(&old, &mut new, 1280., 720.);
        assert_eq!(new.typography.position, old.typography.position);
    }
    #[test]
    fn titles_fade_in_and_out() {
        let mut item = Item {
            id: 1,
            kind: Kind::Text,
            start: 100,
            duration: 60,
            source_in: 0,
            media: None,
            text: "Fade".into(),
            typography: Typography {
                fade_in: 15,
                fade_out: 30,
                ..Default::default()
            },
            effects: Default::default(),
            overlay: Default::default(),
        };
        assert_eq!(item.title_opacity(0.0), 0.0);
        assert_eq!(item.title_opacity(14.0), 1.0);
        assert!((item.title_opacity(7.0) - 0.5).abs() < 0.01);
        assert_eq!(item.title_opacity(30.0), 1.0);
        assert_eq!(item.title_opacity(59.0), 0.0);
        // Painted at half opacity, white text lands halfway between the frame and white.
        item.typography.shadow = false;
        let brightest_of = |item: &Item, opacity| {
            let mut frame = vec![0; 320 * 180 * 3];
            paint_title_faded(item, 320, 180, &mut frame, opacity);
            *frame.iter().max().unwrap()
        };
        let full = brightest_of(&item, 1.0) as i32;
        assert_eq!(brightest_of(&item, 0.0), 0);
        assert!(full > 200);
        assert!((brightest_of(&item, 0.5) as i32 - full / 2).abs() <= 1);
        // Half-transparent lettering and an invisible background.
        item.typography.opacity = 0.5;
        assert!((brightest_of(&item, 1.0) as i32 - full / 2).abs() <= 1);
        item.typography.opacity = 1.0;
        item.typography.background = Backdrop::White;
        item.typography.background_opacity = 0.0;
        assert_eq!(brightest_of(&item, 1.0) as i32, full);
        item.typography.background_opacity = 1.0;
        let mut frame = vec![0; 320 * 180 * 3];
        paint_title(&item, 320, 180, &mut frame);
        assert!(frame.as_chunks::<3>().0.contains(&[250, 248, 244]));
        item.typography.background = Backdrop::None;
        // Fades longer than the title are refused.
        let p = Project::default();
        assert!(p.tracks.validate_item(&p, &item).is_ok());
        item.typography.fade_in = 31;
        assert!(p.tracks.validate_item(&p, &item).is_err());
    }
    #[test]
    fn backgrounds_subtitles_and_decorations_render_inside_the_drag_bounds() {
        let mut item = Item {
            id: 1,
            kind: Kind::Text,
            start: 0,
            duration: 30,
            source_in: 0,
            media: None,
            text: "A quiet moment".into(),
            typography: Typography {
                position: [0.5, 0.5],
                subtitle: "Somewhere along the way".into(),
                subtitle_size: 0.045,
                ..Default::default()
            },
            effects: Default::default(),
            overlay: Default::default(),
        };
        let mut mosaic = vec![0; 960 * 360 * 3];
        for preset in 0..6 {
            item.typography.apply_preset(preset);
            let mut frame = [65, 80, 85].repeat(320 * 180);
            paint_title(&item, 320, 180, &mut frame);
            assert!(frame.as_chunks::<3>().0.iter().any(|c| *c != [65, 80, 85]));
            let (w, h, _) = title_size(&item.text, &item.typography, 320., 180.);
            for (i, pixel) in frame.as_chunks::<3>().0.iter().enumerate() {
                if *pixel == [65, 80, 85] {
                    continue;
                }
                let x = (i % 320) as f32;
                let y = (i / 320) as f32;
                assert!((x - 160.).abs() <= w / 2. + 3. && (y - 90.).abs() <= h / 2. + 3.);
            }
            if preset == 1 || preset == 5 {
                assert!(frame.as_chunks::<3>().0.contains(&[12, 12, 14]));
            }
            for y in 0..180 {
                let start = ((preset / 3 * 180 + y) * 960 + preset % 3 * 320) * 3;
                mosaic[start..start + 960].copy_from_slice(&frame[y * 960..(y + 1) * 960]);
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".build/test-media");
        std::fs::create_dir_all(&root).unwrap();
        // PPM is an inspection artifact, generated from the actual title renderer.
        let ppm: Vec<u8> = b"P6
960 360
255
"
        .to_vec()
        .into_iter()
        .chain(mosaic)
        .collect();
        std::fs::write(root.join("text-styles.ppm"), ppm).unwrap();
    }
}
