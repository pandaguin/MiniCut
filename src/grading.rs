use crate::{media, model::Effects};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io::Write};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wheel {
    pub hue: f32,
    pub saturation: f32,
    pub range: f32,
}
impl Default for Wheel {
    fn default() -> Self {
        Self {
            hue: 0.0,
            saturation: 0.0,
            range: 0.5,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grading {
    pub wheels: [Wheel; 4],
    pub preset: u8,
    pub mix: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lut_id: Option<String>,
    #[serde(skip)]
    pub lut: Option<std::sync::Arc<crate::lut::Cube>>,
}
impl Default for Grading {
    fn default() -> Self {
        Self {
            wheels: [Wheel::default(); 4],
            preset: 0,
            mix: 1.0,
            lut_id: None,
            lut: None,
        }
    }
}
// Append only: the numeric IDs are persisted in existing projects.
pub const PRESETS: [&str; 13] = [
    "Original",
    "Warm film",
    "Cool dusk",
    "Soft fade",
    "Mono",
    "Stock 250D",
    "Stock 500T",
    "Portrait 400",
    "Reversal 100",
    "Expired",
    "Home movie",
    "Mono silver",
    "Mono contrast",
];
pub const PRESET_DESCRIPTIONS: [&str; 13] = [
    "Unstyled color; your other adjustments remain active",
    "A gentle warm cast",
    "A gentle cool cast",
    "Lifted blacks and softened contrast",
    "Neutral black and white",
    "DAEDAL Film & Mono · Stock 250D · Rec.709 creative LUT",
    "DAEDAL Film & Mono · Stock 500T · Rec.709 creative LUT",
    "DAEDAL Film & Mono · Portrait 400 · Rec.709 creative LUT",
    "DAEDAL Film & Mono · Reversal 100 · Rec.709 creative LUT",
    "DAEDAL Film & Mono · Expired · Rec.709 creative LUT",
    "DAEDAL Film & Mono · Home Movie · Rec.709 creative LUT",
    "DAEDAL Film & Mono · Mono Silver · Rec.709 creative LUT",
    "DAEDAL Film & Mono · Mono Contrast · Rec.709 creative LUT",
];
impl Grading {
    pub fn sanitize(&mut self) {
        fn finite(v: f32, fallback: f32) -> f32 {
            if v.is_finite() {
                v
            } else {
                fallback
            }
        }
        if self.preset as usize >= PRESETS.len() {
            self.preset = 0;
        }
        self.mix = finite(self.mix, 1.0).clamp(0.0, 1.0);
        for w in &mut self.wheels {
            w.hue = finite(w.hue, 0.0).rem_euclid(360.0);
            w.saturation = finite(w.saturation, 0.0).clamp(0.0, 1.0);
            w.range = finite(w.range, 0.5).clamp(0.0, 1.0);
        }
    }
    pub fn active(&self) -> bool {
        ((self.preset != 0 || self.lut_id.is_some()) && self.mix > 0.0)
            || self.wheels.iter().any(|w| w.saturation > 0.0)
    }
    /// Smooth luminance masks. Range widens each tonal region; Global varies
    /// from protecting black/white to including the complete luminance range.
    pub fn weight(index: usize, luma: f32, range: f32) -> f32 {
        let smooth = |a: f32, b: f32, x: f32| {
            let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        match index {
            0 => range + (1.0 - range) * (1.0 - (2.0 * luma - 1.0).powi(2)),
            1 => 1.0 - smooth(0.0, 0.2 + 0.75 * range, luma),
            2 => 1.0 - smooth(0.0, 0.15 + 0.85 * range, (luma - 0.5).abs() * 2.0),
            _ => smooth(0.8 - 0.75 * range, 1.0, luma),
        }
    }
    pub fn transform(&self, input: [f32; 3]) -> [f32; 3] {
        let [r, g, b] = input;
        let luma = r * 0.2126 + g * 0.7152 + b * 0.0722;
        let look = if let Some(lut) = &self.lut {
            lut.sample(input)
        } else {
            match self.preset {
                1 => [r * 1.04 + 0.018, g * 1.01 + 0.005, b * 0.95],
                2 => [r * 0.96, g * 1.01 + 0.004, b * 1.04 + 0.012],
                3 => [r * 0.88 + 0.065, g * 0.88 + 0.06, b * 0.88 + 0.055],
                4 => [luma; 3],
                5..=12 => crate::lut::bundled()[self.preset as usize - 5].sample(input),
                _ => input,
            }
        };
        let mut out = std::array::from_fn(|i| input[i] + (look[i] - input[i]) * self.mix);
        for (index, w) in self.wheels.iter().enumerate() {
            // Opponent color direction with zero luminance offset.
            let hue = w.hue.to_radians();
            let rgb = [hue.cos(), (hue - 2.0943952).cos(), (hue + 2.0943952).cos()];
            let y = rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
            let amount = w.saturation * 0.22 * Self::weight(index, luma, w.range);
            for i in 0..3 {
                out[i] += (rgb[i] - y) * amount;
            }
        }
        out.map(|v| v.clamp(0.0, 1.0))
    }
}

/// LUT generation happens on the decoder worker, never on the UI thread.
/// Film looks use 33³ samples; legacy looks retain 17³. Both use tetrahedral interpolation.
pub fn video_filter(effects: &Effects) -> Result<String, String> {
    if effects.grading.lut_id.is_some() && effects.grading.lut.is_none() {
        return Err("The selected LUT is missing from the project.".into());
    }
    let base = effects.video_filter();
    if !effects.grading.active() {
        return Ok(base);
    }
    let json = serde_json::to_vec(&effects.grading).map_err(|e| e.to_string())?;
    let key = format!("{:x}", Sha256::digest(&json));
    let dir = media::cache_dir().join("grading-v2");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{key}.cube"));
    if !path.is_file() {
        // Unique temporary files allow cancelled/restarted decoders to overlap safely.
        let temp = dir.join(format!(
            "{key}-{}-{:?}.part",
            std::process::id(),
            std::thread::current().id()
        ));
        let mut file = std::io::BufWriter::new(fs::File::create(&temp).map_err(|e| e.to_string())?);
        let size = effects
            .grading
            .lut
            .as_ref()
            .map_or(if effects.grading.preset >= 5 { 33 } else { 17 }, |lut| {
                lut.size().max(33)
            });
        writeln!(
            file,
            "TITLE \"MiniCut grading\"\nLUT_3D_SIZE {size}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1"
        )
        .map_err(|e| e.to_string())?;
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    let out = effects.grading.transform([
                        r as f32 / (size - 1) as f32,
                        g as f32 / (size - 1) as f32,
                        b as f32 / (size - 1) as f32,
                    ]);
                    writeln!(file, "{:.6} {:.6} {:.6}", out[0], out[1], out[2])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        fs::rename(&temp, &path).map_err(|e| e.to_string())?;
        // A bounded cache of grading combinations, separate from media proxies.
        let mut entries: Vec<_> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "cube") && e.path() != path)
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        entries.sort_by_key(|e| e.0);
        let excess = entries.len().saturating_sub(127);
        for (_, old) in entries.into_iter().take(excess) {
            let _ = fs::remove_file(old);
        }
    }
    let escaped = escape_filter_path(&path);
    Ok(format!("{base},lut3d=file={escaped}:interp=tetrahedral"))
}

/// A file path as a filter option value, escaped for FFmpeg's option and filtergraph parsers.
pub fn escape_filter_path(path: &std::path::Path) -> String {
    path.to_string_lossy()
        .chars()
        .flat_map(|c| {
            let option = if "\\':".contains(c) {
                format!("\\{c}")
            } else {
                c.to_string()
            };
            option
                .chars()
                .flat_map(|x| {
                    if "\\'[],;".contains(x) {
                        vec!['\\', x]
                    } else {
                        vec![x]
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neutral_is_identity_and_ranges_select_tones() {
        let g = Grading::default();
        assert_eq!(g.transform([0.2, 0.5, 0.8]), [0.2, 0.5, 0.8]);
        assert!(Grading::weight(1, 0.1, 0.5) > Grading::weight(1, 0.9, 0.5));
        assert!(Grading::weight(3, 0.9, 0.5) > Grading::weight(3, 0.1, 0.5));
        assert!(Grading::weight(2, 0.5, 0.5) > Grading::weight(2, 0.1, 0.5));
        assert!(Grading::weight(1, 0.4, 1.0) > Grading::weight(1, 0.4, 0.0));
        let mut g = g;
        g.wheels[1].saturation = 0.5;
        assert_ne!(g.transform([0.2; 3]), [0.2; 3]);
        assert_eq!(g.transform([1.0; 3]), [1.0; 3]);
    }
}
