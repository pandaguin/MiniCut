use serde::{Deserialize, Serialize};
use std::fmt;

/// Rational output rate. Timeline edit positions remain in 1/30 s ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRate {
    pub num: u32,
    pub den: u32,
}
impl Default for FrameRate {
    fn default() -> Self {
        Self::FPS30
    }
}
impl FrameRate {
    pub const FPS30: Self = Self { num: 30, den: 1 };
    pub const COMMON: [Self; 8] = [
        Self {
            num: 24000,
            den: 1001,
        },
        Self { num: 24, den: 1 },
        Self { num: 25, den: 1 },
        Self {
            num: 30000,
            den: 1001,
        },
        Self::FPS30,
        Self { num: 50, den: 1 },
        Self {
            num: 60000,
            den: 1001,
        },
        Self { num: 60, den: 1 },
    ];
    pub fn valid(self) -> bool {
        self.num > 0 && self.den > 0 && (1.0..=240.0).contains(&self.value())
    }
    pub fn parse(text: &str) -> Option<Self> {
        let (n, d) = text.split_once('/')?;
        let r = Self {
            num: n.parse().ok()?,
            den: d.parse().ok()?,
        };
        r.valid().then_some(r)
    }
    pub fn value(self) -> f64 {
        self.num as f64 / self.den as f64
    }
    pub fn ffmpeg(self) -> String {
        format!("{}/{}", self.num, self.den)
    }
    /// First output frame at or after a timeline tick. Global rounding prevents drift at cuts.
    pub fn frame_at(self, tick: i64) -> i64 {
        ((tick.max(0) as i128 * self.num as i128 + 30 * self.den as i128 - 1)
            / (30 * self.den as i128)) as i64
    }
    pub fn tick_at(self, frame: i64) -> f64 {
        frame as f64 * 30.0 * self.den as f64 / self.num as f64
    }
}
impl fmt::Display for FrameRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.num.is_multiple_of(self.den) {
            write!(f, "{}", self.num / self.den)
        } else {
            write!(f, "{:.3}", self.value())
        }
    }
}
