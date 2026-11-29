//! Video stabilization in three levels.
//!
//! Like vid.stab (the usual open-source stabilizer, which this FFmpeg build does not include):
//! 1. Measure each frame's motion once per video from its proxy and cache it.
//! 2. Smooth the camera path; the level sets how much (and how much zoom it may use).
//! 3. Per output frame, rotate and move a slightly zoomed window to follow the smooth path,
//!    warping the rendered frame with sub-pixel precision (see [`warp`]).
//!
//! Corrections are stored relative to the picture, so the 720p preview and a 4K export at any
//! frame rate get the same result. Each frame's correction is limited so the zoomed window never
//! leaves the picture: no black corners.
use crate::{
    media::{tool, JobControl},
    model::Media,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Level {
    #[default]
    Off,
    Minimal,
    Standard,
    Maximum,
}
impl Level {
    pub const ALL: [Level; 4] = [Level::Off, Level::Minimal, Level::Standard, Level::Maximum];
    pub fn label(self) -> &'static str {
        match self {
            Level::Off => "Off",
            Level::Minimal => "Minimal",
            Level::Standard => "Standard",
            Level::Maximum => "Maximum",
        }
    }
    /// Share of the picture given up (zoom) to make room for corrections.
    pub fn margin(self) -> f32 {
        match self {
            Level::Off => 0.0,
            Level::Minimal => 0.05,
            Level::Standard => 0.10,
            Level::Maximum => 0.15,
        }
    }
    /// Smoothing of the camera path: Gaussian sigma in frames at 30 fps.
    fn sigma(self) -> f32 {
        match self {
            Level::Off => 0.0,
            // Wind sway and handheld drift are slow (about 0.5–2 swings a second); these
            // windows remove them, the stronger levels also slow drift.
            Level::Minimal => 45.0,
            Level::Standard => 75.0,
            Level::Maximum => 120.0,
        }
    }
}

/// Analysis width; motion is measured on a grayscale copy of the proxy. A tripod rocking in
/// the wind moves the picture by about a pixel at 1920 wide, so this must resolve fractions of
/// a pixel: 640 wide with sub-pixel matching resolves about 0.05 px (0.15 px at 1920).
const WIDTH: usize = 640;
const MOTION: &str = "stabilize-motion-v2.bin";

/// Per-frame motion of the picture content from the previous frame: pixels at the analysis size
/// (x right, y down) and radians clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
}

/// Correction for one frame, relative to the picture: window offset as a fraction of the picture
/// width / height, and rotation in radians (clockwise).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Correction {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
}

pub fn path(media: &Media) -> PathBuf {
    let key = format!(
        "{:x}",
        Sha256::digest(
            media
                .proxy
                .file_name()
                .unwrap_or_default()
                .as_encoded_bytes()
        )
    );
    media
        .proxy
        .with_file_name(format!("{}-{}", &key[..16], MOTION))
}
pub fn ready(media: &Media) -> bool {
    path(media).is_file()
}

fn size(media: &Media) -> (usize, usize) {
    let h = (WIDTH as f32 * media.height.max(1) as f32 / media.width.max(1) as f32 / 2.0).round()
        as usize
        * 2;
    (WIDTH, h.max(16))
}

/// Measures the video's motion once (from its proxy) and caches it.
pub fn analyze(media: &Media, control: &JobControl) -> Result<PathBuf, String> {
    let target = path(media);
    crate::jobs::prepare(&target, control, || {
        if target.is_file() {
            return Ok(target.clone());
        }
        if !media.proxy.is_file() {
            return Err(format!(
                "{}: the proxy is missing; rebuild it first.",
                media.name
            ));
        }
        let (w, h) = size(media);
        let mut child = Command::new(tool("ffmpeg"))
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(&media.proxy)
            .args(["-an", "-sn", "-dn", "-vf"])
            .arg(format!("fps=30,scale={w}:{h}:flags=area,format=gray"))
            .args(["-f", "rawvideo", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut out = child.stdout.take().ok_or("Cannot read the video.")?;
        *control.process.0.lock().unwrap() = Some(child);
        let total = media.duration.max(1) as f32;
        let mut motions = Vec::with_capacity(media.duration.max(0) as usize + 1);
        let mut previous: Option<Pyramid> = None;
        let mut reference: Option<(Pyramid, Motion)> = None;
        let mut position = Motion::default();
        let mut since = 0;
        let mut frame = vec![0u8; w * h];
        loop {
            if control.is_cancelled() {
                control.process.kill();
                break;
            }
            if out.read_exact(&mut frame).is_err() {
                break;
            }
            let current = Pyramid::new(Gray {
                w,
                h,
                px: frame.clone(),
            });
            // Measure against a reference frame, re-anchored each second or when motion grows
            // large: per-frame errors then do not add up into drift within that second.
            let (motion, anchor) = match (&reference, &previous) {
                (Some((r, at)), Some(p)) => {
                    let relative = estimate(r, &current);
                    // Block search covers ±3 px around the global shift; a tilt moves the edges
                    // by angle × half-width, so keep the reference only while that stays small.
                    let edge = relative.angle.abs() * w as f32 / 2.0;
                    if since < 30 && relative.x.hypot(relative.y) < 16.0 && edge < 2.0 {
                        let m = Motion {
                            x: at.x + relative.x - position.x,
                            y: at.y + relative.y - position.y,
                            angle: at.angle + relative.angle - position.angle,
                        };
                        (m, false)
                    } else {
                        (estimate(p, &current), true)
                    }
                }
                _ => (Motion::default(), true),
            };
            position = Motion {
                x: position.x + motion.x,
                y: position.y + motion.y,
                angle: position.angle + motion.angle,
            };
            motions.push(motion);
            since += 1;
            if anchor {
                reference = Some((current.clone(), position));
                since = 1;
            }
            previous = Some(current);
            if motions.len() % 30 == 0 {
                *control.progress.lock().unwrap() = (
                    "Analyzing motion".into(),
                    (motions.len() as f32 / total).min(1.0),
                );
            }
        }
        let decoded = control.process.reap();
        if control.is_cancelled() {
            return Err("Cancelled".into());
        }
        if !decoded || motions.is_empty() {
            return Err(format!("{}: could not analyze its motion.", media.name));
        }
        let mut bytes = Vec::with_capacity(16 + motions.len() * 12);
        bytes.extend_from_slice(b"MCS1");
        for v in [w as u32, h as u32, motions.len() as u32] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        for m in &motions {
            for v in [m.x, m.y, m.angle] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let part = target.with_extension(format!("part-{}", std::process::id()));
        fs::write(&part, bytes).map_err(|e| e.to_string())?;
        fs::rename(&part, &target).map_err(|e| e.to_string())?;
        Ok(target.clone())
    })
}

/// Reads cached motion: analysis size and per-frame motion.
pub fn load(media: &Media) -> Option<((usize, usize), Vec<Motion>)> {
    let bytes = fs::read(path(media)).ok()?;
    if bytes.len() < 16 || &bytes[..4] != b"MCS1" {
        return None;
    }
    let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    let (w, h, count) = (word(4) as usize, word(8) as usize, word(12) as usize);
    if bytes.len() != 16 + count * 12 || w == 0 || h == 0 {
        return None;
    }
    let float = |i: usize| f32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    let motions = (0..count)
        .map(|n| {
            let at = 16 + n * 12;
            Motion {
                x: float(at),
                y: float(at + 4),
                angle: float(at + 8),
            }
        })
        .filter(|m| m.x.is_finite() && m.y.is_finite() && m.angle.is_finite())
        .collect::<Vec<_>>();
    (motions.len() == count).then_some(((w, h), motions))
}

/// Smooths the camera path and returns per-frame corrections (index = proxy frame at 30 fps).
pub fn corrections(size: (usize, usize), motions: &[Motion], level: Level) -> Vec<Correction> {
    let n = motions.len();
    if level == Level::Off || n == 0 {
        return vec![Correction::default(); n];
    }
    // Cumulative content position: where the content has drifted to by each frame.
    let mut path = Vec::with_capacity(n);
    let (mut x, mut y, mut a) = (0.0f32, 0.0f32, 0.0f32);
    for m in motions {
        x += m.x;
        y += m.y;
        a += m.angle;
        path.push((x, y, a));
    }
    let sigma = level.sigma();
    let radius = (sigma * 3.0).ceil() as isize;
    let weights: Vec<f32> = (-radius..=radius)
        .map(|k| (-(k * k) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let (w, h) = (size.0 as f32, size.1 as f32);
    let margin = level.margin();
    (0..n)
        .map(|i| {
            let (mut sx, mut sy, mut sa, mut total) = (0.0, 0.0, 0.0, 0.0);
            for (k, weight) in (-radius..=radius).zip(&weights) {
                let j = i as isize + k;
                if j >= 0 && (j as usize) < n {
                    let p = path[j as usize];
                    sx += p.0 * weight;
                    sy += p.1 * weight;
                    sa += p.2 * weight;
                    total += weight;
                }
            }
            let p = path[i];
            // The window follows the content's deviation from the smooth path.
            let c = Correction {
                x: (p.0 - sx / total) / w,
                y: (p.1 - sy / total) / h,
                angle: p.2 - sa / total,
            };
            fit(c, margin, w / h)
        })
        .collect()
}

/// Limits a correction so the zoomed, moved and rotated window stays inside the picture.
/// Rotation may use half of the margin; the shift gets whatever room the rotation leaves on each
/// axis. (Scaling the whole correction instead lets a small tilt of a wide picture cancel the
/// shift too, since its far corners swing up and down the most.)
fn fit(c: Correction, margin: f32, aspect: f32) -> Correction {
    // Picture is aspect × 1 (height units); the window is (1 - margin) of it.
    let (hw, hh) = ((1.0 - margin) * aspect / 2.0, (1.0 - margin) / 2.0);
    let (room_x, room_y) = (aspect / 2.0 - hw, 0.5 - hh);
    // Small-angle extents: a tilt of θ widens the window by hh·θ across and hw·θ down.
    let max_angle = (0.5 * room_x / hh).min(0.5 * room_y / hw);
    let angle = c.angle.clamp(-max_angle, max_angle);
    let (sin, cos) = angle.abs().sin_cos();
    let free_x = (aspect / 2.0 - (hw * cos + hh * sin)).max(0.0);
    let free_y = (0.5 - (hw * sin + hh * cos)).max(0.0);
    Correction {
        x: (c.x * aspect).clamp(-free_x, free_x) / aspect,
        y: c.y.clamp(-free_y, free_y),
        angle,
    }
}

/// Per-video corrections, computed once per level and shared by every span that renders it.
fn cached(media: &Media, level: Level) -> Option<Arc<Vec<Correction>>> {
    type Cache = Mutex<HashMap<(PathBuf, Level), Arc<Vec<Correction>>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let key = (path(media), level);
    let cache = CACHE.get_or_init(Default::default);
    if let Some(found) = cache.lock().unwrap().get(&key) {
        return Some(found.clone());
    }
    let (size, motions) = load(media)?;
    let found = Arc::new(corrections(size, &motions, level));
    let mut cache = cache.lock().unwrap();
    if cache.len() > 32 {
        cache.clear();
    }
    cache.insert(key, found.clone());
    Some(found)
}

fn sample(corrections: &[Correction], tick: f64) -> Correction {
    let last = corrections.len().saturating_sub(1);
    let t = tick.clamp(0.0, last as f64);
    let (i, f) = (t.floor() as usize, (t - t.floor()) as f32);
    let (a, b) = (corrections[i], corrections[(i + 1).min(last)]);
    Correction {
        x: a.x + (b.x - a.x) * f,
        y: a.y + (b.y - a.y) * f,
        angle: a.angle + (b.angle - a.angle) * f,
    }
}

/// Correction for the frame showing source tick `tick` (30 fps ticks, fractional for other
/// export rates). `None` when off or not analyzed yet.
pub fn correction(media: &Media, level: Level, tick: f64) -> Option<Correction> {
    if level == Level::Off {
        return None;
    }
    let corrections = cached(media, level)?;
    (!corrections.is_empty()).then(|| sample(&corrections, tick))
}

/// Applies a correction to a rendered frame (RGB, `size` pixels) in place, with sub-pixel
/// precision. FFmpeg's crop can only move by whole pixels (by two on 4:2:0 video), which is
/// coarser than the sway it should remove, so the warp happens here.
///
/// The correction acts on the source picture, before the clip's own transform: the zoomed
/// window is rotated and moved about the picture's center, then shown through `transform`.
pub fn warp(
    frame: &mut [u8],
    size: (usize, usize),
    picture_aspect: f32,
    transform: &crate::transform::Transform,
    c: Correction,
    margin: f32,
) {
    let (w, h) = size;
    if w == 0 || h == 0 || frame.len() < w * h * 3 {
        return;
    }
    let canvas = (w as f32, h as f32);
    let center = (canvas.0 / 2.0, canvas.1 / 2.0);
    let [_, _, pw, ph] = crate::transform::Transform::picture(canvas, picture_aspect);
    let keep = 1.0 - margin;
    let (sin, cos) = c.angle.sin_cos();
    // Shown point → the point of the rendered frame that holds its content.
    let source_of = |q: (f32, f32)| {
        let p = transform.unmap(canvas, q);
        let (ux, uy) = ((p.0 - center.0) * keep, (p.1 - center.1) * keep);
        let v = (
            center.0 + cos * ux - sin * uy + c.x * pw,
            center.1 + sin * ux + cos * uy + c.y * ph,
        );
        transform.map(canvas, v)
    };
    // The mapping is affine: origin and two unit steps define it.
    let o = source_of((0.5, 0.5));
    let dx = {
        let p = source_of((1.5, 0.5));
        (p.0 - o.0, p.1 - o.1)
    };
    let dy = {
        let p = source_of((0.5, 1.5));
        (p.0 - o.0, p.1 - o.1)
    };
    let source = frame.to_vec();
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 8);
    let rows = h.div_ceil(threads);
    std::thread::scope(|scope| {
        for (chunk, band) in frame[..w * h * 3].chunks_mut(rows * w * 3).enumerate() {
            let source = &source;
            scope.spawn(move || {
                for (r, row) in band.chunks_mut(w * 3).enumerate() {
                    let y = (chunk * rows + r) as f32;
                    let (mut sx, mut sy) = (o.0 + dy.0 * y - 0.5, o.1 + dy.1 * y - 0.5);
                    for pixel in row.as_chunks_mut::<3>().0 {
                        let fx = sx.clamp(0.0, (w - 1) as f32);
                        let fy = sy.clamp(0.0, (h - 1) as f32);
                        let (x0, y0) = (fx as usize, fy as usize);
                        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                        let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
                        let at =
                            |x: usize, y: usize, ch: usize| source[(y * w + x) * 3 + ch] as f32;
                        for (ch, value) in pixel.iter_mut().enumerate() {
                            let top = at(x0, y0, ch) * (1.0 - ax) + at(x1, y0, ch) * ax;
                            let bottom = at(x0, y1, ch) * (1.0 - ax) + at(x1, y1, ch) * ax;
                            *value = (top * (1.0 - ay) + bottom * ay).round() as u8;
                        }
                        sx += dx.0;
                        sy += dx.1;
                    }
                }
            });
        }
    });
}

// ---- Motion estimation -------------------------------------------------------------------------

#[derive(Clone)]
struct Gray {
    w: usize,
    h: usize,
    px: Vec<u8>,
}
impl Gray {
    fn at(&self, x: usize, y: usize) -> i32 {
        self.px[y * self.w + x] as i32
    }
    fn half(&self) -> Gray {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let s = self.at(2 * x, 2 * y)
                    + self.at(2 * x + 1, 2 * y)
                    + self.at(2 * x, 2 * y + 1)
                    + self.at(2 * x + 1, 2 * y + 1);
                px[y * w + x] = (s / 4) as u8;
            }
        }
        Gray { w, h, px }
    }
}
/// Full analysis size and three halvings, for coarse-to-fine matching.
#[derive(Clone)]
struct Pyramid {
    levels: [Gray; 4],
}
impl Pyramid {
    fn new(full: Gray) -> Self {
        let half = full.half();
        let quarter = half.half();
        let eighth = quarter.half();
        Pyramid {
            levels: [full, half, quarter, eighth],
        }
    }
}

/// Block difference of `a` at (ax, ay) and `b` shifted by (dx, dy): sum of absolute differences,
/// or of squares (`squared`), sampling every `step` pixels.
#[allow(clippy::too_many_arguments)]
fn block_cost(
    a: &Gray,
    b: &Gray,
    (ax, ay): (i32, i32),
    (dx, dy): (i32, i32),
    (w, h): (i32, i32),
    step: usize,
    squared: bool,
) -> Option<u64> {
    let (bx, by) = (ax + dx, ay + dy);
    if ax < 0 || ay < 0 || bx < 0 || by < 0 {
        return None;
    }
    if (ax + w) as usize > a.w || (ay + h) as usize > a.h {
        return None;
    }
    if (bx + w) as usize > b.w || (by + h) as usize > b.h {
        return None;
    }
    let mut sum = 0u64;
    for y in (0..h as usize).step_by(step) {
        let ra = (ay as usize + y) * a.w + ax as usize;
        let rb = (by as usize + y) * b.w + bx as usize;
        for x in (0..w as usize).step_by(step) {
            let d = a.px[ra + x] as i64 - b.px[rb + x] as i64;
            sum += if squared {
                (d * d) as u64
            } else {
                d.unsigned_abs()
            };
        }
    }
    Some(sum)
}

/// Best shift of the central area within ±`range` of `guess`.
fn global_shift(a: &Gray, b: &Gray, guess: (i32, i32), range: i32, step: usize) -> (i32, i32) {
    let border = range + guess.0.abs().max(guess.1.abs()) + 2;
    let area = (a.w as i32 - 2 * border, a.h as i32 - 2 * border);
    if area.0 < 8 || area.1 < 8 {
        return guess;
    }
    let mut best = (u64::MAX, guess);
    for dy in -range..=range {
        for dx in -range..=range {
            let d = (guess.0 + dx, guess.1 + dy);
            if let Some(cost) = block_cost(a, b, (border, border), d, area, step, false) {
                // Between near-equal matches (repetitive texture), prefer the smaller motion.
                let distance = (d.0 * d.0 + d.1 * d.1) as u64;
                let cost = cost + cost / 50 * distance / (range * range).max(1) as u64;
                if cost < best.0 {
                    best = (cost, d);
                }
            }
        }
    }
    best.1
}

/// Motion of the content from `prev` to `cur`: a global shift found coarse to fine through the
/// pyramid, then 24×24 blocks refined around it with sub-pixel precision (from squared
/// differences, which do not pull small motions toward whole pixels), then a robust fit of
/// translation + rotation.
fn estimate(prev: &Pyramid, cur: &Pyramid) -> Motion {
    // Eighth size: ±5 px (±40 at analysis size); then refine ±2 at each finer level.
    let mut g = global_shift(&prev.levels[3], &cur.levels[3], (0, 0), 5, 1);
    for level in [2, 1] {
        g = global_shift(
            &prev.levels[level],
            &cur.levels[level],
            (g.0 * 2, g.1 * 2),
            2,
            level,
        );
    }
    let (gx, gy) = (g.0 * 2, g.1 * 2);
    let (a, b) = (&prev.levels[0], &cur.levels[0]);
    let size = 24;
    let mut found = Vec::new();
    let (cols, rows) = (10, 6);
    for r in 0..rows {
        for c in 0..cols {
            let ax = (a.w as i32 - size) * (c * 2 + 1) / (cols * 2);
            let ay = (a.h as i32 - size) * (r * 2 + 1) / (rows * 2);
            // Skip flat blocks: their match is meaningless.
            let mut mean = 0i32;
            for y in 0..size {
                for x in 0..size {
                    mean += a.at((ax + x) as usize, (ay + y) as usize);
                }
            }
            mean /= size * size;
            let mut contrast = 0i32;
            for y in 0..size {
                for x in 0..size {
                    contrast += (a.at((ax + x) as usize, (ay + y) as usize) - mean).abs();
                }
            }
            if contrast < size * size * 4 {
                continue;
            }
            let cost = |d: (i32, i32), squared: bool| {
                block_cost(a, b, (ax, ay), d, (size, size), 1, squared)
            };
            let mut best: Option<(u64, (i32, i32))> = None;
            for dy in -3..=3 {
                for dx in -3..=3 {
                    let d = (gx + dx, gy + dy);
                    if let Some(s) = cost(d, false) {
                        if best.is_none_or(|bst| s < bst.0) {
                            best = Some((s, d));
                        }
                    }
                }
            }
            let Some((_, (dx, dy))) = best else { continue };
            // Sub-pixel: parabola through squared-difference costs on each axis.
            let refine = |minus: Option<u64>, zero: Option<u64>, plus: Option<u64>| match (
                minus, zero, plus,
            ) {
                (Some(m), Some(z), Some(p)) => {
                    let (m, z, p) = (m as f64, z as f64, p as f64);
                    let d = m - 2.0 * z + p;
                    if d > 0.0 {
                        ((m - p) / (2.0 * d)).clamp(-0.5, 0.5) as f32
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            let center = cost((dx, dy), true);
            let fx = refine(cost((dx - 1, dy), true), center, cost((dx + 1, dy), true));
            let fy = refine(cost((dx, dy - 1), true), center, cost((dx, dy + 1), true));
            let p = ((ax + size / 2) as f32, (ay + size / 2) as f32);
            found.push((p, (dx as f32 + fx, dy as f32 + fy)));
        }
    }
    if found.len() < 3 {
        return Motion {
            x: gx as f32,
            y: gy as f32,
            angle: 0.0,
        };
    }
    let center = (a.w as f32 / 2.0, a.h as f32 / 2.0);
    let mut points = found;
    let mut motion = Motion::default();
    for _ in 0..4 {
        motion = fit_motion(&points, center);
        let mut residuals: Vec<f32> = points
            .iter()
            .map(|(p, d)| residual(&motion, *p, *d, center))
            .collect();
        residuals.sort_by(|x, y| x.total_cmp(y));
        let limit = (residuals[residuals.len() / 2] * 2.0).max(0.12);
        let kept: Vec<_> = points
            .iter()
            .copied()
            .filter(|(p, d)| residual(&motion, *p, *d, center) <= limit)
            .collect();
        if kept.len() < 3 || kept.len() == points.len() {
            break;
        }
        points = kept;
    }
    // Rotation needs enough agreeing blocks spread across the picture; flat or repetitive
    // scenes fall back to a shift (the median), and implausible tilts are ignored.
    let xs = points.iter().map(|(p, _)| p.0);
    let spread = xs.clone().fold(f32::MIN, f32::max) - xs.fold(f32::MAX, f32::min);
    if points.len() < 8 || spread < a.w as f32 * 0.4 || motion.angle.abs() > 0.03 {
        let median = |mut v: Vec<f32>| {
            v.sort_by(|x, y| x.total_cmp(y));
            v[v.len() / 2]
        };
        return Motion {
            x: median(points.iter().map(|(_, d)| d.0).collect()),
            y: median(points.iter().map(|(_, d)| d.1).collect()),
            angle: 0.0,
        };
    }
    motion
}

type Pair = ((f32, f32), (f32, f32));

/// Least squares for small rotations: d = t + angle · (-(py - cy), px - cx).
fn fit_motion(points: &[Pair], center: (f32, f32)) -> Motion {
    let n = points.len() as f32;
    let (mut mx, mut my, mut px, mut py) = (0.0, 0.0, 0.0, 0.0);
    for ((x, y), (dx, dy)) in points {
        px += x - center.0;
        py += y - center.1;
        mx += dx;
        my += dy;
    }
    let (mx, my, px, py) = (mx / n, my / n, px / n, py / n);
    let (mut num, mut den) = (0.0, 0.0);
    for ((x, y), (dx, dy)) in points {
        let (rx, ry) = (x - center.0 - px, y - center.1 - py);
        num += -ry * (dx - mx) + rx * (dy - my);
        den += rx * rx + ry * ry;
    }
    let angle = if den > 0.0 { num / den } else { 0.0 };
    // Translation of the picture center.
    Motion {
        x: mx + angle * py,
        y: my - angle * px,
        angle,
    }
}

fn residual(m: &Motion, p: (f32, f32), d: (f32, f32), center: (f32, f32)) -> f32 {
    let (rx, ry) = (p.0 - center.0, p.1 - center.1);
    let (ex, ey) = (m.x - m.angle * ry, m.y + m.angle * rx);
    ((d.0 - ex).powi(2) + (d.1 - ey).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn textured(w: usize, h: usize, shift: (f32, f32), angle: f32) -> Pyramid {
        // Smooth, non-repeating value noise (like natural detail), sampled after a rotation about
        // the center and a shift.
        let lattice = |x: i32, y: i32| {
            let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
            h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
            (h >> 24) as f32
        };
        let value = |x: f32, y: f32| {
            let mut total = 0.0;
            for (cell, weight) in [(9.0f32, 0.6f32), (3.5, 0.4)] {
                let (u, v) = (x / cell, y / cell);
                let (i, j) = (u.floor() as i32, v.floor() as i32);
                let (fu, fv) = (u - u.floor(), v - v.floor());
                let (su, sv) = (fu * fu * (3.0 - 2.0 * fu), fv * fv * (3.0 - 2.0 * fv));
                let top = lattice(i, j) * (1.0 - su) + lattice(i + 1, j) * su;
                let bottom = lattice(i, j + 1) * (1.0 - su) + lattice(i + 1, j + 1) * su;
                total += (top * (1.0 - sv) + bottom * sv) * weight;
            }
            total as u8
        };
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let (sin, cos) = angle.sin_cos();
        let mut px = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                // Inverse map: output point → content point.
                let (dx, dy) = (x as f32 - cx - shift.0, y as f32 - cy - shift.1);
                let (ux, uy) = (cos * dx + sin * dy + cx, -sin * dx + cos * dy + cy);
                px[y * w + x] = value(ux, uy);
            }
        }
        Pyramid::new(Gray { w, h, px })
    }

    #[test]
    fn estimates_known_shift_and_rotation() {
        let a = textured(640, 360, (0.0, 0.0), 0.0);
        let b = textured(640, 360, (3.4, -2.2), 0.01);
        let m = estimate(&a, &b);
        assert!((m.x - 3.4).abs() < 0.4 && (m.y + 2.2).abs() < 0.4, "{m:?}");
        assert!((m.angle - 0.01).abs() < 0.004, "{m:?}");
        // Wind sway on a tripod: a fraction of a pixel must not be rounded toward zero.
        let c = textured(640, 360, (0.3, -0.2), 0.0);
        let m = estimate(&a, &c);
        assert!(
            (m.x - 0.3).abs() < 0.08 && (m.y + 0.2).abs() < 0.08,
            "{m:?}"
        );
    }

    #[test]
    fn corrections_smooth_the_path_and_never_leave_the_picture() {
        // A steady pan with jitter: the correction removes the jitter, not the pan.
        let motions: Vec<Motion> = (0..300)
            .map(|i| Motion {
                x: 1.0 + if i % 2 == 0 { 3.0 } else { -3.0 },
                y: 0.0,
                angle: if i % 3 == 0 { 0.004 } else { -0.002 },
            })
            .collect();
        for level in [Level::Minimal, Level::Standard, Level::Maximum] {
            let c = corrections((320, 180), &motions, level);
            assert_eq!(c.len(), 300);
            // Mid-clip, the window offset alternates with the jitter (±3 px of 320).
            let swing = (c[150].x - c[151].x).abs() * 320.0;
            assert!(swing > 2.0 && swing < 7.0, "{level:?} {swing}");
            for k in &c {
                assert_eq!(fit(*k, level.margin(), 16.0 / 9.0), *k, "{level:?} {k:?}");
            }
        }
        // A huge drift is limited by the margin.
        let drift: Vec<Motion> = (0..120)
            .map(|i| Motion {
                x: if i == 60 { 200.0 } else { 0.0 },
                ..Default::default()
            })
            .collect();
        let c = corrections((320, 180), &drift, Level::Minimal);
        assert!(c.iter().all(|k| k.x.abs() <= 0.025 + 1e-4), "{:?}", c[60]);
        assert!(corrections((320, 180), &motions, Level::Off)
            .iter()
            .all(|k| *k == Correction::default()));
    }
}
