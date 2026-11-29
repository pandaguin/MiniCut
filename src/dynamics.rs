//! Compressor, true-peak limiter and loudness meter, run on 48 kHz stereo samples.
//!
//! These run in MiniCut rather than in FFmpeg so preview and export share one implementation,
//! the panel can show gain reduction while playing, and Bypass can switch instantly.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const RATE: f32 = 48000.0;

fn coefficient(ms: f32) -> f32 {
    (-1.0 / (ms * 0.001 * RATE)).exp()
}
pub fn db(gain: f32) -> f32 {
    20.0 * gain.max(1e-9).log10()
}
pub fn gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Compressor character. Amount sets how far below full scale compression starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Profile {
    Gentle,
    #[default]
    Voice,
    Podcast,
    Music,
}
impl Profile {
    pub const ALL: [Self; 4] = [Self::Gentle, Self::Voice, Self::Podcast, Self::Music];
    pub fn label(self) -> &'static str {
        match self {
            Self::Gentle => "Gentle",
            Self::Voice => "Voice",
            Self::Podcast => "Podcast",
            Self::Music => "Music",
        }
    }
    /// Ratio, attack ms, release ms, knee dB.
    pub fn params(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Gentle => (2.0, 15.0, 180.0, 10.0),
            Self::Voice => (3.0, 8.0, 120.0, 8.0),
            Self::Podcast => (5.0, 4.0, 80.0, 6.0),
            Self::Music => (2.0, 30.0, 300.0, 12.0),
        }
    }
    pub fn describe(self) -> &'static str {
        match self {
            Self::Gentle => "Light 2:1 leveling with a slow, soft response; keeps speech natural.",
            Self::Voice => {
                "3:1 with a medium attack: evens out speech while keeping consonants clear."
            }
            Self::Podcast => "5:1 with a fast attack: dense, upfront, radio-like speech.",
            Self::Music => {
                "2:1 with a slow attack and release: keeps music's punch and avoids pumping."
            }
        }
    }
}

/// Where compression starts for an amount from 0 to 1.
pub fn threshold(amount: f32) -> f32 {
    -8.0 - 28.0 * amount.clamp(0.0, 1.0)
}

pub struct Compressor {
    threshold: f32,
    ratio: f32,
    knee: f32,
    attack: f32,
    release: f32,
    makeup: f32,
    level: f32,
    envelope: f32,
    /// Current gain reduction in dB (zero or negative).
    pub reduction: f32,
}
impl Compressor {
    pub fn new(profile: Profile, amount: f32) -> Self {
        let (ratio, attack, release, knee) = profile.params();
        let mut c = Self {
            threshold: threshold(amount),
            ratio,
            knee,
            attack: coefficient(attack),
            release: coefficient(release),
            makeup: 0.0,
            level: 0.0,
            envelope: 0.0,
            reduction: 0.0,
        };
        // Automatic makeup: half of the reduction a full-scale signal would get.
        c.makeup = gain(-0.5 * c.curve(0.0));
        c
    }
    /// Static gain change in dB for an input level in dBFS (soft knee).
    fn curve(&self, x: f32) -> f32 {
        let over = x - self.threshold;
        let slope = 1.0 / self.ratio - 1.0;
        if 2.0 * over < -self.knee {
            0.0
        } else if 2.0 * over.abs() <= self.knee {
            slope * (over + self.knee / 2.0).powi(2) / (2.0 * self.knee)
        } else {
            slope * over
        }
    }
    /// Gain to apply to this stereo frame (linked).
    pub fn process(&mut self, l: f32, r: f32) -> f32 {
        // Peak level with a 10 ms decay so the detector does not follow each waveform cycle.
        let peak = l.abs().max(r.abs());
        self.level = if peak > self.level {
            peak
        } else {
            self.level * LEVEL_DECAY
        };
        let target = self.curve(db(self.level));
        let k = if target < self.envelope {
            self.attack
        } else {
            self.release
        };
        self.envelope = k * self.envelope + (1.0 - k) * target;
        self.reduction = self.envelope;
        gain(self.envelope) * self.makeup
    }
}
const LEVEL_DECAY: f32 = 0.997_919; // exp(-1 / (10 ms × 48 kHz))

/// Interpolation phases for true-peak detection (4× oversampling, 16 taps each).
const TAPS: usize = 16;
fn phases() -> [[f32; TAPS]; 3] {
    let mut out = [[0.0; TAPS]; 3];
    for (p, phase) in out.iter_mut().enumerate() {
        let f = (p + 1) as f32 / 4.0;
        let mut sum = 0.0;
        for (k, tap) in phase.iter_mut().enumerate() {
            // Sample k sits at offset (k - 7) from the left neighbor of the interpolated point.
            let t = f - (k as f32 - 7.0);
            let sinc = if t.abs() < 1e-6 {
                1.0
            } else {
                (std::f32::consts::PI * t).sin() / (std::f32::consts::PI * t)
            };
            let window = 0.5 + 0.5 * (std::f32::consts::PI * t / 8.5).cos();
            *tap = sinc * window;
            sum += *tap;
        }
        for tap in phase.iter_mut() {
            *tap /= sum;
        }
    }
    out
}

/// Lookahead limiter that keeps 4×-oversampled (true) peaks at or under the ceiling.
/// The output is delayed by `DELAY` frames; gain never jumps, so it adds no clicks.
pub struct Limiter {
    drive: f32,
    ceiling: f32,
    release: f32,
    phases: [[f32; TAPS]; 3],
    history: VecDeque<(f32, f32)>,
    delay: VecDeque<(f32, f32)>,
    minimum: VecDeque<(u64, f32)>,
    average: VecDeque<f32>,
    sum: f64,
    envelope: f32,
    index: u64,
    /// Current gain reduction in dB (zero or negative).
    pub reduction: f32,
}
const LOOKAHEAD: usize = 240; // 5 ms
pub const DELAY: usize = LOOKAHEAD + TAPS / 2;
impl Limiter {
    pub fn new(drive_db: f32, ceiling_db: f32) -> Self {
        Self {
            drive: gain(drive_db),
            ceiling: gain(ceiling_db),
            release: coefficient(100.0),
            phases: phases(),
            history: VecDeque::from(vec![(0.0, 0.0); TAPS]),
            delay: VecDeque::from(vec![(0.0, 0.0); DELAY]),
            minimum: VecDeque::new(),
            average: VecDeque::from(vec![1.0; LOOKAHEAD]),
            sum: LOOKAHEAD as f64,
            envelope: 1.0,
            index: 0,
            reduction: 0.0,
        }
    }
    fn true_peak(&self) -> f32 {
        // Between history[7] and history[8].
        let mut peak = self.history[7].0.abs().max(self.history[7].1.abs());
        for phase in &self.phases {
            let (mut l, mut r) = (0.0, 0.0);
            for (tap, (a, b)) in phase.iter().zip(&self.history) {
                l += tap * a;
                r += tap * b;
            }
            peak = peak.max(l.abs()).max(r.abs());
        }
        peak
    }
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let (l, r) = (l * self.drive, r * self.drive);
        self.history.pop_front();
        self.history.push_back((l, r));
        self.delay.push_back((l, r));
        let (dl, dr) = self.delay.pop_front().unwrap();
        // Gain each detected peak needs, then the minimum over the lookahead window...
        let peak = self.true_peak();
        let needed = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };
        let i = self.index;
        self.index += 1;
        while self.minimum.back().is_some_and(|(_, v)| *v >= needed) {
            self.minimum.pop_back();
        }
        self.minimum.push_back((i, needed));
        while self
            .minimum
            .front()
            .is_some_and(|(j, _)| *j + (LOOKAHEAD as u64) < i)
        {
            self.minimum.pop_front();
        }
        let low = self.minimum.front().map_or(1.0, |(_, v)| *v);
        // ...falling at once, recovering with the release...
        self.envelope = if low < self.envelope {
            low
        } else {
            low + (self.envelope - low) * self.release
        };
        // ...and averaged over the lookahead, which turns the drop into a smooth ramp that
        // is complete by the time the peak leaves the delay line.
        self.sum += self.envelope as f64 - self.average.pop_front().unwrap() as f64;
        self.average.push_back(self.envelope);
        if self.index.is_multiple_of(65536) {
            self.sum = self.average.iter().map(|v| *v as f64).sum();
        }
        let g = ((self.sum / LOOKAHEAD as f64) as f32).min(1.0);
        self.reduction = db(g);
        (dl * g, dr * g)
    }
}

/// ITU-R BS.1770 K-weighting for one channel at 48 kHz.
#[derive(Clone, Copy, Default)]
struct KWeight {
    s: [f64; 4],
}
impl KWeight {
    fn process(&mut self, x: f32) -> f64 {
        const B1: [f64; 3] = [
            1.535_124_859_586_97,
            -2.691_696_189_406_38,
            1.198_392_810_852_85,
        ];
        const A1: [f64; 2] = [-1.690_659_293_182_41, 0.732_480_774_215_85];
        const B2: [f64; 3] = [1.0, -2.0, 1.0];
        const A2: [f64; 2] = [-1.990_047_454_833_98, 0.990_072_250_366_21];
        let x = x as f64;
        let y = B1[0] * x + self.s[0];
        self.s[0] = B1[1] * x - A1[0] * y + self.s[1];
        self.s[1] = B1[2] * x - A1[1] * y;
        let z = B2[0] * y + self.s[2];
        self.s[2] = B2[1] * y - A2[0] * z + self.s[3];
        self.s[3] = B2[2] * y - A2[1] * z;
        z
    }
}

/// Loudness in LUFS: momentary (400 ms), short-term (3 s) and integrated (gated).
pub struct Loudness {
    filters: [KWeight; 2],
    /// Mean square per 100 ms step.
    steps: VecDeque<f64>,
    step: f64,
    count: usize,
    /// 400 ms block powers for integrated loudness.
    blocks: Vec<f64>,
    pub peak: f32,
    phases: [[f32; TAPS]; 3],
    history: VecDeque<(f32, f32)>,
    true_peaks: bool,
}
const STEP: usize = 4800;
fn lufs(power: f64) -> f32 {
    if power <= 0.0 {
        f32::NEG_INFINITY
    } else {
        (-0.691 + 10.0 * power.log10()) as f32
    }
}
impl Loudness {
    /// `true_peaks` also tracks the 4×-oversampled peak (for measurement, not meters).
    pub fn new(true_peaks: bool) -> Self {
        Self {
            filters: [KWeight::default(); 2],
            steps: VecDeque::new(),
            step: 0.0,
            count: 0,
            blocks: Vec::new(),
            peak: 0.0,
            phases: phases(),
            history: VecDeque::from(vec![(0.0, 0.0); TAPS]),
            true_peaks,
        }
    }
    pub fn process(&mut self, l: f32, r: f32) {
        let (a, b) = (self.filters[0].process(l), self.filters[1].process(r));
        self.step += a * a + b * b;
        self.count += 1;
        if self.true_peaks {
            self.history.pop_front();
            self.history.push_back((l, r));
            let mut peak = l.abs().max(r.abs());
            for phase in &self.phases {
                let (mut x, mut y) = (0.0, 0.0);
                for (tap, (a, b)) in phase.iter().zip(&self.history) {
                    x += tap * a;
                    y += tap * b;
                }
                peak = peak.max(x.abs()).max(y.abs());
            }
            self.peak = self.peak.max(peak);
        } else {
            self.peak = self.peak.max(l.abs()).max(r.abs());
        }
        if self.count == STEP {
            self.steps.push_back(self.step / STEP as f64);
            self.step = 0.0;
            self.count = 0;
            if self.steps.len() > 30 {
                self.steps.pop_front();
            }
            if self.steps.len() >= 4 {
                let n = self.steps.len();
                self.blocks
                    .push(self.steps.range(n - 4..).sum::<f64>() / 4.0);
            }
        }
    }
    fn mean(&self, steps: usize) -> f32 {
        let n = self.steps.len().min(steps);
        if n == 0 {
            return f32::NEG_INFINITY;
        }
        lufs(self.steps.range(self.steps.len() - n..).sum::<f64>() / n as f64)
    }
    pub fn momentary(&self) -> f32 {
        self.mean(4)
    }
    pub fn short_term(&self) -> f32 {
        self.mean(30)
    }
    /// Gated integrated loudness (absolute −70 LUFS, relative −10 LU).
    pub fn integrated(&self) -> f32 {
        let loud: Vec<f64> = self
            .blocks
            .iter()
            .copied()
            .filter(|p| lufs(*p) > -70.0)
            .collect();
        if loud.is_empty() {
            return f32::NEG_INFINITY;
        }
        let gate = lufs(loud.iter().sum::<f64>() / loud.len() as f64) - 10.0;
        let kept: Vec<f64> = loud.into_iter().filter(|p| lufs(*p) > gate).collect();
        lufs(kept.iter().sum::<f64>() / kept.len() as f64)
    }
}

/// Loudness target for Normalize.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Target {
    /// Peaks at −1 dBTP, whatever the loudness.
    Peak,
    #[default]
    Streaming,
    Podcast,
    Broadcast,
}
impl Target {
    pub const ALL: [Self; 4] = [Self::Streaming, Self::Podcast, Self::Broadcast, Self::Peak];
    pub fn label(self) -> &'static str {
        match self {
            Self::Peak => "Peak −1 dB",
            Self::Streaming => "−14 LUFS",
            Self::Podcast => "−16 LUFS",
            Self::Broadcast => "−23 LUFS",
        }
    }
    pub fn describe(self) -> &'static str {
        match self {
            Self::Peak => "Raise or lower each clip until its highest peak is at −1 dBTP. Loudness then depends on the material.",
            Self::Streaming => "YouTube, Spotify and most streaming: −14 LUFS integrated.",
            Self::Podcast => "Podcasts and Apple: −16 LUFS integrated, a little more headroom.",
            Self::Broadcast => "EBU R 128 broadcast: −23 LUFS integrated.",
        }
    }
    /// Gain that brings a measured clip to this target.
    pub fn gain(self, m: &Measurement) -> Option<f32> {
        let g = match self {
            Self::Peak => -1.0 - m.peak?,
            Self::Streaming => -14.0 - m.loudness?,
            Self::Podcast => -16.0 - m.loudness?,
            Self::Broadcast => -23.0 - m.loudness?,
        };
        Some(g.clamp(-40.0, 30.0))
    }
}

/// A clip's sound after compression, before normalize gain, volume and limiter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    /// Integrated LUFS, if the clip has measurable sound.
    pub loudness: Option<f32>,
    /// True peak in dBTP.
    pub peak: Option<f32>,
}

/// What the meters show for the sound being heard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meter {
    pub compressor: f32,
    pub limiter: f32,
    pub peak: f32,
    pub loudness: f32,
    pub bypass_peak: f32,
    pub bypass_loudness: f32,
}
impl Default for Meter {
    fn default() -> Self {
        Self {
            compressor: 0.0,
            limiter: 0.0,
            peak: f32::NEG_INFINITY,
            loudness: f32::NEG_INFINITY,
            bypass_peak: f32::NEG_INFINITY,
            bypass_loudness: f32::NEG_INFINITY,
        }
    }
}

/// One clip's dynamics in a span. `fade` gives the clip's gain (fades, crossfade share) for
/// each output frame.
pub struct Lane {
    pub automation: Option<(crate::tracks::Curve, i64)>,
    pub compressor: Option<Compressor>,
    /// Normalize gain times volume (linear).
    pub gain: f32,
    /// Volume alone, for the bypassed sound.
    pub volume: f32,
    pub limiter: Option<Limiter>,
    /// Delay lines matching the limiter's: the processed sound without a limiter, and the dry sound.
    wet: VecDeque<(f32, f32)>,
    dry: VecDeque<(f32, f32)>,
    pub fade: Box<dyn Fn(u64) -> f32 + Send>,
}
impl Lane {
    pub fn new(
        compressor: Option<Compressor>,
        gain: f32,
        volume: f32,
        limiter: Option<Limiter>,
        fade: Box<dyn Fn(u64) -> f32 + Send>,
    ) -> Self {
        Self {
            compressor,
            gain,
            volume,
            limiter,
            automation: None,
            wet: VecDeque::from(vec![(0.0, 0.0); DELAY]),
            dry: VecDeque::from(vec![(0.0, 0.0); DELAY]),
            fade,
        }
    }
}

/// Mixes a span's lanes. Input frames carry two channels per lane: `skip` frames of warm-up
/// (heard before the span starts, only to settle the detectors), then the span, then `DELAY`
/// frames that flush the limiter's lookahead.
pub struct Mixer {
    pub lanes: Vec<Lane>,
    skip: u64,
    total: u64,
    frame: u64,
    meter: [Loudness; 2],
    reduction: [f32; 2],
}
impl Mixer {
    pub fn new(lanes: Vec<Lane>, skip: u64, frames: u64) -> Self {
        Self {
            lanes,
            skip: skip + DELAY as u64,
            total: frames,
            frame: 0,
            meter: [Loudness::new(false), Loudness::new(false)],
            reduction: [0.0; 2],
        }
    }
    pub fn channels(&self) -> usize {
        self.lanes.len() * 2
    }
    /// Frames of input the decoder must supply.
    pub fn input_frames(&self) -> u64 {
        self.skip + self.total
    }
    pub fn done(&self) -> bool {
        self.frame >= self.skip + self.total
    }
    /// Processes interleaved input; appends stereo output (and the bypassed sound, if asked).
    pub fn process(
        &mut self,
        input: &[f32],
        out: &mut Vec<f32>,
        mut bypass: Option<&mut Vec<f32>>,
    ) {
        let channels = self.channels();
        for frame in input.chunks_exact(channels) {
            if self.done() {
                return;
            }
            let heard = self.frame >= self.skip;
            let index = self.frame.saturating_sub(self.skip);
            let (mut l, mut r, mut bl, mut br) = (0.0, 0.0, 0.0, 0.0);
            for (lane, x) in self.lanes.iter_mut().zip(frame.as_chunks::<2>().0) {
                let (mut a, mut b) = (x[0], x[1]);
                if let Some(c) = &mut lane.compressor {
                    let g = c.process(a, b);
                    a *= g;
                    b *= g;
                }
                let trim = lane.automation.as_ref().map_or(1.0, |(curve, start)| {
                    let offset = self.frame as f64 - (self.skip - DELAY as u64) as f64;
                    gain(curve.at(*start as f64 + offset / 1600.))
                });
                a *= trim;
                b *= trim;
                a *= lane.gain;
                b *= lane.gain;
                let (a, b) = match &mut lane.limiter {
                    Some(limiter) => limiter.process(a, b),
                    None => {
                        lane.wet.push_back((a, b));
                        lane.wet.pop_front().unwrap()
                    }
                };
                // The bypassed sound, delayed like the processed sound so switching is seamless.
                let raw = if bypass.is_some() {
                    lane.dry.push_back((x[0] * trim, x[1] * trim));
                    lane.dry.pop_front().unwrap()
                } else {
                    (0.0, 0.0)
                };
                if let Some(c) = &lane.compressor {
                    self.reduction[0] = self.reduction[0].min(c.reduction);
                }
                if let Some(limiter) = &lane.limiter {
                    self.reduction[1] = self.reduction[1].min(limiter.reduction);
                }
                if heard {
                    let f = (lane.fade)(index);
                    l += a * f;
                    r += b * f;
                    bl += raw.0 * lane.volume * f;
                    br += raw.1 * lane.volume * f;
                }
            }
            self.frame += 1;
            if !heard {
                continue;
            }
            out.extend([l, r]);
            self.meter[0].process(l, r);
            if let Some(b) = bypass.as_deref_mut() {
                b.extend([bl, br]);
                self.meter[1].process(bl, br);
            }
        }
    }
    /// Meter readings since the last call.
    pub fn take_meter(&mut self) -> Meter {
        let m = Meter {
            compressor: self.reduction[0],
            limiter: self.reduction[1],
            peak: db(std::mem::take(&mut self.meter[0].peak)),
            loudness: self.meter[0].momentary(),
            bypass_peak: db(std::mem::take(&mut self.meter[1].peak)),
            bypass_loudness: self.meter[1].momentary(),
        };
        self.reduction = [0.0; 2];
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, amplitude: f32, frames: usize) -> Vec<(f32, f32)> {
        (0..frames)
            .map(|n| {
                let v = amplitude * (2.0 * std::f32::consts::PI * hz * n as f32 / RATE).sin();
                (v, v)
            })
            .collect()
    }

    #[test]
    fn loudness_matches_the_bs1770_reference_tone() {
        // Per BS.1770 a full-scale 1 kHz sine in one channel is −3.01 LUFS; a second channel
        // adds 3.01 dB, so −20 dBFS in both reads −20 LUFS.
        let mut m = Loudness::new(true);
        for (l, r) in sine(997.0, gain(-20.0), 48000 * 5) {
            m.process(l, r);
        }
        let expected = -20.0;
        assert!(
            (m.integrated() - expected).abs() < 0.2,
            "{}",
            m.integrated()
        );
        assert!((db(m.peak) + 20.0).abs() < 0.1);
    }

    #[test]
    fn limiter_holds_true_peaks_under_the_ceiling_without_clicks() {
        let mut limiter = Limiter::new(6.0, -1.0);
        let mut quiet = sine(220.0, 0.1, 4800);
        quiet.extend(sine(3000.0, 0.99, 9600));
        quiet.extend(sine(220.0, 0.1, 48000));
        let mut out = Vec::new();
        for (l, r) in &quiet {
            out.push(limiter.process(*l, *r));
        }
        let mut meter = Loudness::new(true);
        for (l, r) in &out {
            meter.process(*l, *r);
        }
        assert!(db(meter.peak) <= -0.95, "true peak {}", db(meter.peak));
        // Output is the input delayed by DELAY, scaled by a smooth gain: no large jumps.
        let biggest = out
            .windows(2)
            .map(|w| (w[1].0 - w[0].0).abs())
            .fold(0.0, f32::max);
        assert!(biggest < 0.5, "step {biggest}");
        // Quiet passages are untouched once the limiter has recovered.
        let tail = &out[out.len() - 2400..];
        let expected = &quiet[quiet.len() - 2400 - DELAY..quiet.len() - DELAY];
        for (a, b) in tail.iter().zip(expected) {
            assert!((a.0 - b.0 * gain(6.0)).abs() < 1e-3);
        }
    }

    #[test]
    fn compressor_reduces_loud_parts_more_than_quiet_ones() {
        let level = |amplitude: f32| {
            let mut c = Compressor::new(Profile::Voice, 0.5);
            let mut out = 0.0f32;
            // Settled level: the second half of a second of tone.
            for (n, (l, r)) in sine(200.0, amplitude, 48000).into_iter().enumerate() {
                let y = (l * c.process(l, r)).abs();
                if n >= 24000 {
                    out = out.max(y);
                }
            }
            db(out) - db(amplitude)
        };
        let (loud, quiet) = (level(0.9), level(0.02));
        assert!(loud < quiet - 8.0, "loud {loud}, quiet {quiet}");
    }

    #[test]
    fn mixer_skips_warm_up_and_flushes_the_lookahead() {
        let lane = Lane::new(
            None,
            1.0,
            1.0,
            Some(Limiter::new(0.0, -1.0)),
            Box::new(|_| 1.0),
        );
        let mut mixer = Mixer::new(vec![lane], 100, 1000);
        let input: Vec<f32> = (0..mixer.input_frames())
            .flat_map(|n| {
                let v = if n < 100 {
                    0.5
                } else {
                    (n - 100) as f32 * 1e-4
                };
                [v, v]
            })
            .collect();
        let (mut out, mut raw) = (Vec::new(), Vec::new());
        mixer.process(&input, &mut out, Some(&mut raw));
        assert_eq!(out.len(), 2000);
        assert!(mixer.done());
        // The first heard frame is the first span frame, in both outputs.
        assert!(raw[0].abs() < 1e-6 && (raw[200] - 0.01).abs() < 1e-6);
        assert!((out[200] - 0.01).abs() < 1e-4);
    }
}
