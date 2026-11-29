//! Point-based equalizer: bell points plus a shelf-or-cut at each end, like GarageBand or
//! Logic. The summed response is drawn in the panel and sent to FFmpeg's linear-phase
//! `firequalizer` as one curve, so what you see is what you hear.
use serde::{Deserialize, Serialize};

pub const MIN_HZ: f32 = 20.0;
pub const MAX_HZ: f32 = 20000.0;
/// Bell and shelf gains reach ±18 dB; below that an end becomes a cut.
pub const RANGE: f32 = 18.0;
pub const MAX_BANDS: usize = 8;

/// A bell around `hz`. `width` is the width in octaves where the bell is at half its gain;
/// `plateau` turns its pointed top (0) into a flat top (1) of the same width.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub hz: f32,
    pub gain: f32,
    pub width: f32,
    pub plateau: f32,
}
impl Band {
    pub fn new(hz: f32, gain: f32, width: f32, plateau: f32) -> Self {
        Self {
            hz,
            gain,
            width,
            plateau,
        }
    }
    fn db(&self, f: f32) -> f32 {
        let d = (f / self.hz).log2().abs() / (self.width / 2.0);
        let n = 2.0 + 10.0 * self.plateau;
        self.gain * (-std::f32::consts::LN_2 * d.powf(n)).exp()
    }
    /// Width in Hz of the bell's half-gain region: what the filter must resolve.
    fn bandwidth(&self) -> f32 {
        let h = self.width / 2.0;
        self.hz * (2f32.powf(h) - 2f32.powf(-h)) / (1.0 + 2.0 * self.plateau)
    }
}

/// The low or high end: a shelf of `gain` from the corner `hz` outward, or a cut (high-pass
/// at the low end, low-pass at the high end). `slope` sets how sharp the corner is; for a
/// cut it is the order, 6 dB per octave each.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub hz: f32,
    pub gain: f32,
    pub cut: bool,
    pub slope: f32,
}
impl Edge {
    pub fn neutral(&self) -> bool {
        !self.cut && self.gain.abs() < 0.01
    }
    /// `outside` is how far beyond the corner `f` is: corner/f at the low end, f/corner at the high.
    fn db(&self, outside: f32) -> f32 {
        let r = outside.powf(2.0 * self.slope);
        if self.cut {
            -10.0 * (1.0 + r).log10()
        } else {
            self.gain * r / (1.0 + r)
        }
    }
    fn bandwidth(&self) -> f32 {
        let k = 1.0 / self.slope;
        self.hz * (2f32.powf(k) - 2f32.powf(-k))
    }
    pub fn describe(&self, low: bool) -> String {
        let hz = hertz(self.hz);
        if self.cut {
            format!(
                "{} cut {hz} · {:.0} dB/oct",
                if low { "Low" } else { "High" },
                self.slope * 6.0
            )
        } else {
            format!(
                "{} shelf {hz} · {:+.1} dB",
                if low { "Low" } else { "High" },
                self.gain
            )
        }
    }
}

pub fn hertz(hz: f32) -> String {
    if hz >= 1000.0 {
        format!("{:.1} kHz", hz / 1000.0)
    } else {
        format!("{hz:.0} Hz")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Equalizer {
    pub bands: Vec<Band>,
    pub low: Edge,
    pub high: Edge,
}
impl Default for Equalizer {
    fn default() -> Self {
        Self {
            bands: Vec::new(),
            low: Edge {
                hz: 80.0,
                gain: 0.0,
                cut: false,
                slope: 2.0,
            },
            high: Edge {
                hz: 12000.0,
                gain: 0.0,
                cut: false,
                slope: 2.0,
            },
        }
    }
}
impl Equalizer {
    pub fn is_flat(&self) -> bool {
        self.bands.iter().all(|b| b.gain.abs() < 0.01) && self.low.neutral() && self.high.neutral()
    }
    /// The whole curve in dB at `f` Hz.
    pub fn db(&self, f: f32) -> f32 {
        let mut db: f32 = self.bands.iter().map(|b| b.db(f)).sum();
        if !self.low.neutral() {
            db += self.low.db(self.low.hz / f);
        }
        if !self.high.neutral() {
            db += self.high.db(f / self.high.hz);
        }
        db
    }
    pub fn sanitize(&mut self) {
        fn clamp(v: &mut f32, min: f32, max: f32, fallback: f32) {
            *v = if v.is_finite() {
                v.clamp(min, max)
            } else {
                fallback
            };
        }
        self.bands.truncate(MAX_BANDS);
        for b in &mut self.bands {
            clamp(&mut b.hz, MIN_HZ, MAX_HZ, 1000.0);
            clamp(&mut b.gain, -RANGE, RANGE, 0.0);
            clamp(&mut b.width, 0.05, 6.0, 1.0);
            clamp(&mut b.plateau, 0.0, 1.0, 0.0);
        }
        for (e, hz) in [(&mut self.low, 80.0), (&mut self.high, 12000.0)] {
            clamp(&mut e.hz, MIN_HZ, MAX_HZ, hz);
            clamp(&mut e.gain, -RANGE, RANGE, 0.0);
            clamp(&mut e.slope, 1.0, 8.0, 2.0);
        }
    }
    /// The FFmpeg filter, or None when flat.
    pub fn filter(&self) -> Option<String> {
        if self.is_flat() {
            return None;
        }
        // The narrowest feature sets the FIR length: a quarter of its width in resolution.
        let mut narrowest = f32::MAX;
        for b in self.bands.iter().filter(|b| b.gain.abs() >= 0.01) {
            narrowest = narrowest.min(b.bandwidth());
        }
        for e in [&self.low, &self.high] {
            if !e.neutral() {
                narrowest = narrowest.min(e.bandwidth());
            }
        }
        // FFmpeg refuses more than about a third of a second at 48 kHz.
        let delay = (2.0 / narrowest).clamp(0.02, 0.33);
        // Twelve points per octave from 10 Hz to 24 kHz.
        // FFmpeg parses the entries as one nested expression and allows about 100, so the
        // curve is a third-octave grid plus points packed around each bell and corner.
        let mut features: Vec<(f32, f32)> = self
            .bands
            .iter()
            .filter(|b| b.gain.abs() >= 0.01)
            .map(|b| (b.hz, 1.5 * b.width))
            .collect();
        for e in [&self.low, &self.high] {
            if !e.neutral() {
                features.push((e.hz, 2.0 / e.slope));
            }
        }
        let per = if features.is_empty() {
            0
        } else {
            (55 / features.len()).clamp(4, 19)
        };
        let mut points: Vec<f32> = (0..=34).map(|i| 10.0 * 2f32.powf(i as f32 / 3.0)).collect();
        for (hz, reach) in features {
            for k in 0..per {
                let t = k as f32 / (per - 1) as f32 * 2.0 - 1.0;
                points.push(hz * 2f32.powf(t * reach));
            }
        }
        points.retain(|f| (10.0..=24000.0).contains(f));
        points.push(24000.0);
        points.sort_by(f32::total_cmp);
        points.dedup_by(|a, b| *a / *b < 1.002);
        // No entry at 0 Hz: the log-frequency scale has no place for it.
        let entries: Vec<String> = points
            .iter()
            .map(|f| format!("entry({f:.2},{:.3})", self.db(*f).max(-120.0)))
            .collect();
        Some(format!(
            "firequalizer=gain_entry='{}':scale=linlog:zero_phase=on:delay={delay:.3}",
            entries.join(";")
        ))
    }
}

pub struct Preset {
    pub name: &'static str,
    pub group: &'static str,
    pub describe: &'static str,
    pub build: fn() -> Equalizer,
}

fn eq(
    bands: &[(f32, f32, f32, f32)],
    low: Option<(f32, Option<f32>, f32)>,
    high: Option<(f32, Option<f32>, f32)>,
) -> Equalizer {
    let mut e = Equalizer {
        bands: bands
            .iter()
            .map(|&(hz, gain, width, plateau)| Band::new(hz, gain, width, plateau))
            .collect(),
        ..Default::default()
    };
    // (corner, Some(shelf gain) or None for a cut, slope)
    for (edge, spec) in [(&mut e.low, low), (&mut e.high, high)] {
        if let Some((hz, gain, slope)) = spec {
            *edge = Edge {
                hz,
                gain: gain.unwrap_or(0.0),
                cut: gain.is_none(),
                slope,
            };
        }
    }
    e
}

/// Starting points, mostly for speech recorded on phones and cameras.
pub const PRESETS: &[Preset] = &[
    Preset {
        name: "Flat",
        group: "",
        describe: "No equalization.",
        build: Equalizer::default,
    },
    Preset {
        name: "Voice clarity",
        group: "Voice",
        describe: "Removes rumble below 80 Hz, a little muddiness around 250 Hz, and lifts presence around 3.5 kHz and air above 10 kHz.",
        build: || eq(&[(250.0, -2.0, 1.5, 0.0), (3500.0, 3.0, 1.5, 0.3)], Some((80.0, None, 2.0)), Some((10000.0, Some(2.0), 1.0))),
    },
    Preset {
        name: "Deep voice",
        group: "Voice",
        describe: "For lower voices: cuts below 70 Hz, thins the boomy 200 Hz region and adds clarity at 3 kHz.",
        build: || eq(&[(200.0, -2.5, 1.2, 0.0), (3000.0, 2.5, 1.5, 0.2)], Some((70.0, None, 2.0)), Some((10000.0, Some(1.5), 1.0))),
    },
    Preset {
        name: "Bright voice",
        group: "Voice",
        describe: "For higher voices: cuts below 100 Hz, adds presence at 5 kHz with a small dip at 7.5 kHz against harsh S sounds, and air above 12 kHz.",
        build: || eq(&[(250.0, -2.0, 1.2, 0.0), (5000.0, 2.5, 1.5, 0.2), (7500.0, -1.5, 0.6, 0.0)], Some((100.0, None, 2.0)), Some((12000.0, Some(2.0), 1.0))),
    },
    Preset {
        name: "Podcast",
        group: "Voice",
        describe: "Close, radio-like speech: warmth at 150 Hz, less boxiness at 400 Hz, a broad presence lift at 4 kHz.",
        build: || eq(&[(150.0, 1.5, 1.0, 0.0), (400.0, -2.5, 1.2, 0.0), (4000.0, 3.0, 1.5, 0.4)], Some((90.0, None, 3.0)), Some((10000.0, Some(1.0), 1.0))),
    },
    Preset {
        name: "Wind and rumble",
        group: "Fix",
        describe: "A steep 24 dB/oct cut below 120 Hz for wind, handling noise and traffic rumble.",
        build: || eq(&[(250.0, -1.0, 1.0, 0.0)], Some((120.0, None, 4.0)), None),
    },
    Preset {
        name: "Room boom",
        group: "Fix",
        describe: "Tames the boomy low-mid build-up of small rooms around 180 Hz.",
        build: || eq(&[(180.0, -4.0, 1.2, 0.3)], Some((60.0, None, 2.0)), None),
    },
    Preset {
        name: "Hum 50 Hz",
        group: "Fix",
        describe: "Narrow cuts at 50 Hz mains hum and its harmonics (Europe, Africa, most of Asia).",
        build: || eq(&[(50.0, -18.0, 0.12, 0.0), (100.0, -14.0, 0.08, 0.0), (150.0, -10.0, 0.06, 0.0), (200.0, -8.0, 0.05, 0.0)], None, None),
    },
    Preset {
        name: "Hum 60 Hz",
        group: "Fix",
        describe: "Narrow cuts at 60 Hz mains hum and its harmonics (the Americas, parts of Asia).",
        build: || eq(&[(60.0, -18.0, 0.12, 0.0), (120.0, -14.0, 0.08, 0.0), (180.0, -10.0, 0.06, 0.0), (240.0, -8.0, 0.05, 0.0)], None, None),
    },
    Preset {
        name: "Sibilance",
        group: "Fix",
        describe: "Softens harsh S and T sounds around 7 kHz.",
        build: || eq(&[(7000.0, -5.0, 0.8, 0.4)], None, None),
    },
    Preset {
        name: "Telephone",
        group: "Character",
        describe: "Only 400 Hz to 3.4 kHz, like a phone call.",
        build: || eq(&[(1500.0, 3.0, 1.0, 0.0)], Some((400.0, None, 4.0)), Some((3400.0, None, 4.0))),
    },
    Preset {
        name: "Music",
        group: "Character",
        describe: "A gentle smile: more lows and highs, slightly less low-mid.",
        build: || eq(&[(400.0, -1.5, 2.0, 0.0)], Some((100.0, Some(3.0), 1.0)), Some((8000.0, Some(3.0), 1.0))),
    },
    Preset {
        name: "More bass",
        group: "Character",
        describe: "A +6 dB shelf below 120 Hz.",
        build: || eq(&[], Some((120.0, Some(6.0), 1.0)), None),
    },
    Preset {
        name: "Less bass",
        group: "Character",
        describe: "A −6 dB shelf below 150 Hz.",
        build: || eq(&[], Some((150.0, Some(-6.0), 1.0)), None),
    },
    Preset {
        name: "More treble",
        group: "Character",
        describe: "A +6 dB shelf above 6 kHz.",
        build: || eq(&[], None, Some((6000.0, Some(6.0), 1.0))),
    },
    Preset {
        name: "Less treble",
        group: "Character",
        describe: "A −6 dB shelf above 5 kHz.",
        build: || eq(&[], None, Some((5000.0, Some(-6.0), 1.0))),
    },
];

/// The preset this equalizer matches, if any.
pub fn preset_name(e: &Equalizer) -> Option<&'static str> {
    if e.is_flat() {
        return Some("Flat");
    }
    PRESETS.iter().find(|p| (p.build)() == *e).map(|p| p.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bells_have_their_gain_at_the_center_and_half_at_half_width() {
        let b = Band::new(1000.0, 6.0, 2.0, 0.0);
        let e = Equalizer {
            bands: vec![b],
            ..Default::default()
        };
        assert!((e.db(1000.0) - 6.0).abs() < 1e-4);
        assert!((e.db(2000.0) - 3.0).abs() < 1e-3);
        assert!((e.db(500.0) - 3.0).abs() < 1e-3);
        // A plateau keeps the same half-gain width but a flatter top.
        let flat = Equalizer {
            bands: vec![Band::new(1000.0, 6.0, 2.0, 1.0)],
            ..Default::default()
        };
        assert!((flat.db(2000.0) - 3.0).abs() < 1e-3);
        assert!(flat.db(1600.0) > 5.9 && e.db(1600.0) < 5.0);
        assert!(flat.db(8000.0).abs() < 0.01);
    }

    #[test]
    fn cuts_fall_at_their_slope_and_shelves_are_half_way_at_the_corner() {
        let e = Equalizer {
            low: Edge {
                hz: 100.0,
                gain: 0.0,
                cut: true,
                slope: 4.0,
            },
            ..Default::default()
        };
        assert!((e.db(100.0) + 3.01).abs() < 0.05);
        // 24 dB per octave well below the corner.
        assert!(((e.db(25.0) - e.db(12.5)) - 24.0).abs() < 0.3);
        assert!(e.db(1000.0) > -0.01);
        let s = Equalizer {
            high: Edge {
                hz: 8000.0,
                gain: 6.0,
                cut: false,
                slope: 1.0,
            },
            ..Default::default()
        };
        assert!((s.db(8000.0) - 3.0).abs() < 1e-3);
        assert!(s.db(20000.0) > 5.0 && s.db(500.0) < 0.05);
    }

    #[test]
    fn the_busiest_curve_stays_within_ffmpegs_expression_limit() {
        let mut e = Equalizer {
            bands: (0..MAX_BANDS)
                .map(|i| Band::new(40.0 * 2f32.powi(i as i32), -6.0, 0.05, 0.0))
                .collect(),
            ..Default::default()
        };
        e.low.cut = true;
        e.high.gain = 4.0;
        let entries = e.filter().unwrap().matches("entry(").count();
        assert!(entries <= 92, "{entries} entries");
    }
    #[test]
    fn flat_makes_no_filter_and_presets_are_sane() {
        assert!(Equalizer::default().filter().is_none());
        for p in PRESETS {
            let mut e = (p.build)();
            let before = e.clone();
            e.sanitize();
            assert_eq!(e, before, "{} is out of range", p.name);
            assert_eq!(preset_name(&e), Some(p.name));
            if p.name != "Flat" {
                let f = e.filter().unwrap();
                assert!(f.starts_with("firequalizer=") && !f.contains("inf") && !f.contains("NaN"));
            }
        }
    }
}
