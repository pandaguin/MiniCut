//! HDR footage (PQ or HLG, BT.2020) tone-mapped to SDR Rec.709.
//!
//! FFmpeg builds without zimg or libplacebo cannot tone-map, so MiniCut does it with a 3D LUT
//! that it writes itself: swscale turns the BT.2020 picture into full-range RGB, the LUT maps
//! that HDR signal to Rec.709, and the frames are tagged as Rec.709 from there on.
use serde::{Deserialize, Serialize};
use std::{fmt::Write as _, fs, path::PathBuf};

/// How an HDR picture encodes light.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transfer {
    /// Perceptual quantizer (SMPTE ST 2084): HDR10, Dolby Vision base layers.
    Pq,
    /// Hybrid log-gamma (ARIB STD-B67): iPhone, Pixel and broadcast HDR.
    Hlg,
}

impl Transfer {
    /// The transfer of an ffprobe `color_transfer`, when it is an HDR one.
    pub fn from_ffprobe(name: Option<&str>) -> Option<Self> {
        match name? {
            "smpte2084" => Some(Self::Pq),
            "arib-std-b67" => Some(Self::Hlg),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Pq => "pq",
            Self::Hlg => "hlg",
        }
    }
    /// Display light of a BT.2020 HDR signal, relative to HDR reference white (203 nits).
    fn linear(self, rgb: [f64; 3]) -> [f64; 3] {
        match self {
            Self::Pq => rgb.map(|e| pq_nits(e) / REFERENCE_WHITE),
            Self::Hlg => {
                let scene = rgb.map(hlg_scene);
                // BT.2100's OOTF for a 1000-nit display: system gamma 1.2 on luminance.
                let y = 0.2627 * scene[0] + 0.6780 * scene[1] + 0.0593 * scene[2];
                let gain = HLG_PEAK * y.max(0.0).powf(0.2) / REFERENCE_WHITE;
                scene.map(|c| c * gain)
            }
        }
    }
}

/// HDR reference (diffuse) white in nits, per BT.2408: it becomes SDR white.
const REFERENCE_WHITE: f64 = 203.0;
/// The display peak HLG assumes, and the highlight that PQ is compressed from.
const HLG_PEAK: f64 = 1000.0;
/// Light below this (relative to white) is left as it is; above it, highlights roll off.
const KNEE: f64 = 0.7;
/// Points per side of the LUT: enough for PQ's steep low end.
const SIZE: usize = 65;

fn pq_nits(e: f64) -> f64 {
    let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
    let (c1, c2, c3) = (
        3424.0 / 4096.0,
        2413.0 / 4096.0 * 32.0,
        2392.0 / 4096.0 * 32.0,
    );
    let p = e.clamp(0.0, 1.0).powf(1.0 / m2);
    10000.0 * ((p - c1).max(0.0) / (c2 - c3 * p)).powf(1.0 / m1)
}

fn hlg_scene(e: f64) -> f64 {
    let (a, b, c) = (0.17883277, 0.28466892, 0.55991073);
    let e = e.clamp(0.0, 1.0);
    if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - c) / a).exp() + b) / 12.0
    }
}

/// Compresses light above the knee so that `peak` lands on SDR white (extended Reinhard).
fn roll_off(x: f64, peak: f64) -> f64 {
    if x <= KNEE {
        return x;
    }
    let e = (x - KNEE) / (1.0 - KNEE);
    let w = (peak - KNEE) / (1.0 - KNEE);
    (KNEE + (1.0 - KNEE) * e * (1.0 + e / (w * w)) / (1.0 + e)).min(1.0)
}

fn bt709_oetf(l: f64) -> f64 {
    let l = l.clamp(0.0, 1.0);
    if l < 0.018 {
        4.5 * l
    } else {
        1.099 * l.powf(0.45) - 0.099
    }
}

/// One HDR R′G′B′ value (BT.2020, full range) as SDR Rec.709 R′G′B′.
pub fn map(transfer: Transfer, rgb: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = transfer.linear(rgb);
    // BT.2020 primaries to BT.709.
    let mut c = [
        1.6605 * r - 0.5876 * g - 0.0728 * b,
        -0.1246 * r + 1.1329 * g - 0.0083 * b,
        -0.0182 * r - 0.1006 * g + 1.1187 * b,
    ];
    // Colours outside Rec.709 lose saturation, keeping their luminance, rather than clipping.
    let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let low = c.iter().copied().fold(f64::INFINITY, f64::min);
    if low < 0.0 {
        if y > 0.0 {
            let t = y / (y - low);
            c = c.map(|v| y + t * (v - y));
        } else {
            c = [0.0; 3];
        }
    }
    // Roll off by the brightest channel, so hues stay put as highlights compress.
    let high = c.iter().copied().fold(0.0, f64::max);
    if high > KNEE {
        let peak = HLG_PEAK / REFERENCE_WHITE;
        let scale = roll_off(high, peak) / high;
        c = c.map(|v| v * scale);
    }
    c.map(bt709_oetf)
}

/// The text of the tone-mapping LUT, in the Adobe/Resolve `.cube` format.
pub fn cube(transfer: Transfer) -> String {
    let mut out = format!(
        "TITLE \"MiniCut {} to Rec.709\"\nLUT_3D_SIZE {SIZE}\n",
        transfer.name()
    );
    let step = 1.0 / (SIZE - 1) as f64;
    for b in 0..SIZE {
        for g in 0..SIZE {
            for r in 0..SIZE {
                let [x, y, z] = map(
                    transfer,
                    [r as f64 * step, g as f64 * step, b as f64 * step],
                );
                let _ = writeln!(out, "{x:.6} {y:.6} {z:.6}");
            }
        }
    }
    out
}

/// The tone-mapping LUT for `transfer`, written into the cache the first time it is needed.
pub fn lut_path(transfer: Transfer) -> Result<PathBuf, String> {
    let dir = crate::media::cache_dir();
    let path = dir.join(format!("tonemap-{}-v1.cube", transfer.name()));
    if !path.is_file() {
        fs::create_dir_all(&dir).map_err(|e| format!("Cannot create the cache: {e}"))?;
        let part = dir.join(format!(
            "tonemap-{}-v1.{}.part",
            transfer.name(),
            std::process::id()
        ));
        fs::write(&part, cube(transfer)).map_err(|e| e.to_string())?;
        fs::rename(&part, &path).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

/// FFmpeg filters that turn decoded HDR frames into Rec.709 RGB, tagged as such.
pub fn filter(transfer: Transfer) -> Result<String, String> {
    let lut = crate::grading::escape_filter_path(&lut_path(transfer)?);
    Ok(format!(
        "scale=in_color_matrix=bt2020:out_range=pc,format=gbrp16le,\
         lut3d=file={lut}:interp=tetrahedral,\
         setparams=range=pc:color_primaries=bt709:color_trc=bt709:colorspace=bt709"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_white_becomes_sdr_white_and_black_stays_black() {
        for t in [Transfer::Pq, Transfer::Hlg] {
            assert_eq!(map(t, [0.0; 3]), [0.0; 3]);
        }
        // 203 nits in PQ is a signal of about 0.58; HLG puts it at 75%.
        let pq_white = map(Transfer::Pq, [0.5806; 3]);
        let hlg_white = map(Transfer::Hlg, [0.75; 3]);
        for v in pq_white.into_iter().chain(hlg_white) {
            assert!((0.88..=1.0).contains(&v), "{v}");
        }
        // Highlights stay in range and keep increasing.
        let a = map(Transfer::Pq, [0.7; 3])[0];
        let b = map(Transfer::Pq, [0.75; 3])[0];
        assert!(a < b && b <= 1.0);
        // A saturated BT.2020 green stays green rather than clipping to black or white.
        let [r, g, b] = map(Transfer::Hlg, [0.0, 0.75, 0.0]);
        assert!(g > r && g > b && g > 0.5);
    }

    #[test]
    fn transfers_come_from_ffprobe_and_the_cube_has_every_point() {
        assert_eq!(
            Transfer::from_ffprobe(Some("smpte2084")),
            Some(Transfer::Pq)
        );
        assert_eq!(
            Transfer::from_ffprobe(Some("arib-std-b67")),
            Some(Transfer::Hlg)
        );
        assert_eq!(Transfer::from_ffprobe(Some("bt709")), None);
        assert_eq!(Transfer::from_ffprobe(None), None);
        let cube = cube(Transfer::Hlg);
        assert_eq!(cube.lines().count(), 2 + SIZE * SIZE * SIZE);
        assert_eq!(
            serde_json::to_string(&Some(Transfer::Hlg)).unwrap(),
            "\"hlg\""
        );
    }
}
