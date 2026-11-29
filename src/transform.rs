//! Crop, size, rotation and position of a clip's picture.
//!
//! Everything is stored relative to the frame, so the proxy preview and a full-resolution export
//! produce the same composition: position is a fraction of the frame size, crop is a fraction of
//! the picture, and size and rotation are relative to the picture's fitted size and center.
//! Crop works like a trim: the removed edges become black and the rest stays in place.
use serde::{Deserialize, Serialize};

pub const MIN_SCALE: f32 = 0.1;
pub const MAX_SCALE: f32 = 4.0;
/// Each side may remove at most this much; opposite sides together leave at least 5%.
pub const MAX_CROP: f32 = 0.9;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    #[default]
    Free,
    Original,
    Wide,
    Standard,
    Square,
    Vertical,
    Portrait,
}
impl Aspect {
    pub const ALL: [Aspect; 7] = [
        Aspect::Free,
        Aspect::Original,
        Aspect::Wide,
        Aspect::Standard,
        Aspect::Square,
        Aspect::Vertical,
        Aspect::Portrait,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Aspect::Free => "Free",
            Aspect::Original => "Original",
            Aspect::Wide => "16:9",
            Aspect::Standard => "4:3",
            Aspect::Square => "1:1",
            Aspect::Vertical => "9:16",
            Aspect::Portrait => "4:5",
        }
    }
    /// Width / height of the kept picture, or `None` when free.
    pub fn ratio(self, picture: f32) -> Option<f32> {
        match self {
            Aspect::Free => None,
            Aspect::Original => Some(picture),
            Aspect::Wide => Some(16.0 / 9.0),
            Aspect::Standard => Some(4.0 / 3.0),
            Aspect::Square => Some(1.0),
            Aspect::Vertical => Some(9.0 / 16.0),
            Aspect::Portrait => Some(4.0 / 5.0),
        }
    }
}

/// Crop sides, in the order of [`Transform::crop`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left = 0,
    Top = 1,
    Right = 2,
    Bottom = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// Size relative to the picture fitted in the frame.
    pub scale: f32,
    /// Degrees, clockwise.
    pub rotation: f32,
    /// Offset of the picture's center, as a fraction of the frame width / height.
    pub x: f32,
    pub y: f32,
    /// Removed fraction of the picture: left, top, right, bottom.
    pub crop: [f32; 4],
    /// Aspect ratio the crop is locked to.
    pub aspect: Aspect,
    /// Mirrored left to right / upside down, before crop, size and rotation.
    pub flip_h: bool,
    pub flip_v: bool,
}
impl Default for Transform {
    fn default() -> Self {
        Self {
            scale: 1.0,
            rotation: 0.0,
            x: 0.0,
            y: 0.0,
            crop: [0.0; 4],
            aspect: Aspect::Free,
            flip_h: false,
            flip_v: false,
        }
    }
}

pub type Point = (f32, f32);

impl Transform {
    pub fn is_identity(&self) -> bool {
        self.scale == 1.0
            && self.rotation == 0.0
            && self.x == 0.0
            && self.y == 0.0
            && self.crop == [0.0; 4]
            && !self.flip_h
            && !self.flip_v
    }
    fn moves(&self) -> bool {
        self.scale != 1.0 || self.rotation != 0.0 || self.x != 0.0 || self.y != 0.0
    }
    pub fn sanitize(&mut self) {
        let fix = |v: f32, min: f32, max: f32, fallback: f32| {
            if v.is_finite() {
                v.clamp(min, max)
            } else {
                fallback
            }
        };
        self.scale = fix(self.scale, MIN_SCALE, MAX_SCALE, 1.0);
        self.rotation = fix(self.rotation, -180.0, 180.0, 0.0);
        self.x = fix(self.x, -1.0, 1.0, 0.0);
        self.y = fix(self.y, -1.0, 1.0, 0.0);
        for side in &mut self.crop {
            *side = fix(*side, 0.0, MAX_CROP, 0.0);
        }
        for (a, b) in [(0, 2), (1, 3)] {
            let over = self.crop[a] + self.crop[b] - 0.95;
            if over > 0.0 {
                self.crop[a] -= over / 2.0;
                self.crop[b] -= over / 2.0;
            }
        }
    }

    /// The picture fitted (letterboxed) in a `canvas`-sized frame: x, y, width, height.
    pub fn picture(canvas: Point, aspect: f32) -> [f32; 4] {
        let (cw, ch) = canvas;
        let (w, h) = if aspect >= cw / ch {
            (cw, cw / aspect)
        } else {
            (ch * aspect, ch)
        };
        [(cw - w) / 2.0, (ch - h) / 2.0, w, h]
    }
    /// Maps an untransformed frame point to where it is shown.
    pub fn map(&self, canvas: Point, p: Point) -> Point {
        let (cx, cy) = (canvas.0 / 2.0, canvas.1 / 2.0);
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        let (dx, dy) = ((p.0 - cx) * self.scale, (p.1 - cy) * self.scale);
        (
            cx + self.x * canvas.0 + cos * dx - sin * dy,
            cy + self.y * canvas.1 + sin * dx + cos * dy,
        )
    }
    /// Inverse of [`Transform::map`].
    pub fn unmap(&self, canvas: Point, p: Point) -> Point {
        let (cx, cy) = (canvas.0 / 2.0, canvas.1 / 2.0);
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        let (dx, dy) = (p.0 - cx - self.x * canvas.0, p.1 - cy - self.y * canvas.1);
        (
            cx + (cos * dx + sin * dy) / self.scale,
            cy + (-sin * dx + cos * dy) / self.scale,
        )
    }
    /// Shown center of the picture (the rotation and scaling anchor).
    pub fn center(&self, canvas: Point) -> Point {
        self.map(canvas, (canvas.0 / 2.0, canvas.1 / 2.0))
    }
    /// Corners of the kept (cropped) picture as shown: top-left, top-right, bottom-right,
    /// bottom-left.
    pub fn corners(&self, canvas: Point, aspect: f32) -> [Point; 4] {
        let [x, y, w, h] = Self::picture(canvas, aspect);
        let [l, t, r, b] = self.crop;
        let (x0, x1) = (x + w * l, x + w * (1.0 - r));
        let (y0, y1) = (y + h * t, y + h * (1.0 - b));
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|p| self.map(canvas, p))
    }

    /// Sets one crop side, keeping a locked aspect ratio by adjusting the other axis around its
    /// current center (or this side, when the other axis has no room).
    pub fn set_crop(&mut self, side: Side, value: f32, picture: f32) {
        let i = side as usize;
        let opposite = (i + 2) % 4;
        self.crop[i] = value.clamp(0.0, MAX_CROP.min(0.95 - self.crop[opposite]).max(0.0));
        let Some(ratio) = self.aspect.ratio(picture) else {
            return;
        };
        let horizontal = matches!(side, Side::Left | Side::Right);
        let (keep, other) = if horizontal { (0, 1) } else { (1, 0) };
        let kept = 1.0 - self.crop[keep] - self.crop[keep + 2];
        // Kept width / height in picture fractions for the ratio: w*picture/h = ratio.
        let wanted = if horizontal {
            kept * picture / ratio
        } else {
            kept * ratio / picture
        };
        if wanted <= 1.0 {
            let offset = self.crop[other] - self.crop[other + 2];
            let total = 1.0 - wanted;
            let a = ((total + offset) / 2.0).clamp(0.0, total);
            self.crop[other] = a;
            self.crop[other + 2] = total - a;
        } else {
            for s in [other, other + 2] {
                self.crop[s] = 0.0;
            }
            let fit = if horizontal {
                ratio / picture
            } else {
                picture / ratio
            };
            self.crop[i] = (1.0 - fit - self.crop[opposite]).max(0.0);
        }
    }
    /// Fill: upright, and just large enough that the kept (cropped) picture covers the whole
    /// frame, centered. `canvas` and `picture` are width / height ratios.
    pub fn fill(&mut self, canvas: f32, picture: f32) {
        let (cw, ch) = (canvas, 1.0);
        let [_, _, pw, ph] = Self::picture((cw, ch), picture);
        let [l, t, r, b] = self.crop;
        let (kw, kh) = (pw * (1.0 - l - r), ph * (1.0 - t - b));
        let scale = (cw / kw).max(ch / kh).clamp(MIN_SCALE, MAX_SCALE);
        // The kept area's center, relative to the frame center, before scaling.
        let (dx, dy) = (pw * (l - r) / 2.0, ph * (t - b) / 2.0);
        self.rotation = 0.0;
        self.scale = scale;
        self.x = (-scale * dx / cw).clamp(-1.0, 1.0);
        self.y = (-scale * dy / ch).clamp(-1.0, 1.0);
    }
    /// Locks the crop to `aspect`, cutting the largest centered area of that shape.
    pub fn set_aspect(&mut self, aspect: Aspect, picture: f32) {
        self.aspect = aspect;
        let Some(ratio) = aspect.ratio(picture) else {
            return;
        };
        let (w, h) = if ratio > picture {
            (1.0, picture / ratio)
        } else {
            (ratio / picture, 1.0)
        };
        self.crop = [
            (1.0 - w) / 2.0,
            (1.0 - h) / 2.0,
            (1.0 - w) / 2.0,
            (1.0 - h) / 2.0,
        ];
    }

    /// FFmpeg filters for a frame-sized picture (after fitting and padding to `canvas`):
    /// black crop boxes, then one resample that scales, rotates and moves the frame.
    /// `fit_crop` goes right after fitting (before padding), `warp` after padding.
    pub fn filters(&self, canvas: (usize, usize), cubic: bool) -> (String, String) {
        let mut crop = Vec::new();
        // Flipped first, so crop sides are the sides you see.
        if self.flip_h {
            crop.push("hflip".to_string());
        }
        if self.flip_v {
            crop.push("vflip".to_string());
        }
        let [l, t, r, b] = self.crop;
        for (amount, area) in [
            (l, format!("x=0:y=0:w=iw*{l}:h=ih")),
            (t, format!("x=0:y=0:w=iw:h=ih*{t}")),
            (r, format!("x=iw*(1-{r}):y=0:w=iw*{r}+1:h=ih")),
            (b, format!("x=0:y=ih*(1-{b}):w=iw:h=ih*{b}+1")),
        ] {
            if amount > 0.0 {
                crop.push(format!("drawbox={area}:color=black:t=fill"));
            }
        }
        let crop = if crop.is_empty() {
            "null".into()
        } else {
            crop.join(",")
        };
        if !self.moves() {
            return (crop, "null".into());
        }
        // A 2-pixel black border is replicated outside the picture instead of its edge pixels.
        let border = 2.0;
        let (cw, ch) = (canvas.0 as f32, canvas.1 as f32);
        let (w, h) = (cw + 2.0 * border, ch + 2.0 * border);
        let corner = |x: f32, y: f32| {
            let (mx, my) = self.map((cw, ch), (x - border, y - border));
            (mx + border, my + border)
        };
        let points = [
            corner(0.0, 0.0),
            corner(w, 0.0),
            corner(0.0, h),
            corner(w, h),
        ];
        let coordinates = points
            .iter()
            .enumerate()
            .map(|(i, (x, y))| format!("x{i}={x:.3}:y{i}={y:.3}"))
            .collect::<Vec<_>>()
            .join(":");
        let warp = format!(
            "pad={w}:{h}:{border}:{border}:black,perspective={coordinates}:sense=destination:interpolation={},crop={}:{}:{border}:{border}",
            if cubic { "cubic" } else { "linear" },
            canvas.0,
            canvas.1,
        );
        (crop, warp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Point, b: Point) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn fill_covers_the_frame_with_the_kept_picture() {
        // A 4:3 picture in a 16:9 frame is fitted to the height; filling scales it to the width.
        let mut t = Transform::default();
        t.fill(16.0 / 9.0, 4.0 / 3.0);
        assert!((t.scale - 4.0 / 3.0).abs() < 1e-4 && t.x == 0.0 && t.y == 0.0);
        // A vertical 9:16 picture needs 16:9 / 9:16 = 3.16 times.
        let mut v = Transform::default();
        v.fill(16.0 / 9.0, 9.0 / 16.0);
        assert!((v.scale - (16.0 / 9.0) / (9.0 / 16.0)).abs() < 1e-3);
        // With the left half cropped away, the right half is doubled and moved to the center.
        let mut c = Transform {
            crop: [0.5, 0.0, 0.0, 0.0],
            rotation: 30.0,
            ..Default::default()
        };
        c.fill(16.0 / 9.0, 16.0 / 9.0);
        assert!((c.scale - 2.0).abs() < 1e-4 && c.rotation == 0.0);
        let canvas = (16.0, 9.0);
        let corners = c.corners(canvas, 16.0 / 9.0);
        assert!(
            near(corners[0], (0.0, -4.5)) && near(corners[2], (16.0, 13.5)),
            "{corners:?}"
        );
    }

    #[test]
    fn flips_come_first_and_count_as_a_change() {
        let t = Transform {
            flip_h: true,
            ..Default::default()
        };
        assert!(!t.is_identity());
        assert_eq!(t.filters((640, 360), false).0, "hflip");
        let both = Transform {
            flip_h: true,
            flip_v: true,
            crop: [0.1, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        assert!(both
            .filters((640, 360), false)
            .0
            .starts_with("hflip,vflip,drawbox"));
    }

    #[test]
    fn identity_needs_no_filters_and_maps_points_to_themselves() {
        let t = Transform::default();
        assert!(t.is_identity());
        assert_eq!(
            t.filters((1280, 720), false),
            ("null".into(), "null".into())
        );
        assert!(near(t.map((1280.0, 720.0), (10.0, 20.0)), (10.0, 20.0)));
        let corners = t.corners((1280.0, 720.0), 16.0 / 9.0);
        assert!(near(corners[0], (0.0, 0.0)) && near(corners[2], (1280.0, 720.0)));
        // A portrait picture is pillarboxed.
        let corners = t.corners((1280.0, 720.0), 9.0 / 16.0);
        assert!(near(corners[0], (640.0 - 202.5, 0.0)));
    }

    #[test]
    fn map_and_unmap_are_inverse_and_rotation_is_clockwise() {
        let t = Transform {
            scale: 0.5,
            rotation: 90.0,
            x: 0.1,
            y: -0.2,
            ..Default::default()
        };
        let canvas = (1000.0, 500.0);
        for p in [(0.0, 0.0), (300.0, 120.0), (1000.0, 500.0)] {
            assert!(near(t.unmap(canvas, t.map(canvas, p)), p));
        }
        // The right-middle point moves below the center after a clockwise quarter turn.
        let c = t.center(canvas);
        assert!(near(c, (600.0, 150.0)));
        let p = t.map(canvas, (1000.0, 250.0));
        assert!(near(p, (c.0, c.1 + 250.0)));
    }

    #[test]
    fn locked_crops_keep_their_shape() {
        let picture = 16.0 / 9.0;
        let mut t = Transform::default();
        t.set_aspect(Aspect::Square, picture);
        let kept =
            |t: &Transform| (1.0 - t.crop[0] - t.crop[2]) * picture / (1.0 - t.crop[1] - t.crop[3]);
        assert!((kept(&t) - 1.0).abs() < 1e-4);
        assert!((t.crop[1]).abs() < 1e-6 && (t.crop[0] - t.crop[2]).abs() < 1e-6);
        t.set_crop(Side::Left, t.crop[0] + 0.1, picture);
        assert!((kept(&t) - 1.0).abs() < 1e-4, "{:?}", t.crop);
        t.set_crop(Side::Bottom, 0.3, picture);
        assert!((kept(&t) - 1.0).abs() < 1e-4, "{:?}", t.crop);
        // Free crops move one side only.
        let mut free = Transform::default();
        free.set_crop(Side::Top, 0.2, picture);
        assert_eq!(free.crop, [0.0, 0.2, 0.0, 0.0]);
        // Opposite sides always leave some picture.
        free.set_crop(Side::Bottom, 0.9, picture);
        assert!(free.crop[1] + free.crop[3] <= 0.95 + 1e-6);
    }

    #[test]
    fn filters_crop_then_warp_the_frame() {
        let t = Transform {
            scale: 0.5,
            crop: [0.1, 0.0, 0.0, 0.2],
            ..Default::default()
        };
        let (crop, warp) = t.filters((640, 360), true);
        assert_eq!(crop.matches("drawbox").count(), 2);
        assert!(warp.contains("perspective=") && warp.contains("interpolation=cubic"));
        assert!(warp.ends_with("crop=640:360:2:2"));
        let crop_only = Transform {
            crop: [0.1, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        assert_eq!(crop_only.filters((640, 360), false).1, "null");
    }
}
