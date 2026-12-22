use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};

pub const FPS: f64 = 30.0;
pub type Tick = i64;
pub fn seconds(t: Tick) -> f64 {
    t as f64 / FPS
}
pub fn ticks(s: f64) -> Tick {
    (s * FPS).round().max(0.0) as Tick
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub temperature: f32,
    pub tint: f32,
    pub shadows: f32,
    pub highlights: f32,
    /// Stops of light, −2 to +2.
    pub exposure: f32,
    /// 0 to 1: darker corners.
    pub vignette: f32,
    /// 0 to 1: contrast-adaptive sharpening.
    pub sharpen: f32,
    /// 0 to 1: video noise reduction.
    pub denoise: f32,
    pub volume_db: f32,
    pub noise_reduction: f32,
    /// The point EQ of 0.14. Earlier EQ settings (`eq`, `eq_curve`) are ignored when loading.
    pub equalizer: crate::equalizer::Equalizer,
    /// Off hears the clip without any EQ (new or earlier), keeping its settings.
    pub eq_on: bool,
    pub grading: crate::grading::Grading,
    /// Before 0.12 the only compressor setting (0 = off); read from old projects, never written.
    #[serde(skip_serializing)]
    pub compression: f32,
    pub compressor: bool,
    pub compressor_profile: crate::dynamics::Profile,
    pub compressor_amount: f32,
    pub limiter: bool,
    pub limiter_gain_db: f32,
    pub ceiling_db: f32,
    pub normalize: bool,
    pub loudness_target: crate::dynamics::Target,
    pub transform: crate::transform::Transform,
    pub stabilize: crate::stabilize::Level,
    /// Playback speed of a main-track clip: 2 plays twice as fast, 0.5 at half speed. Sound
    /// keeps its pitch. Changed with [`Project::set_speed`], which also rescales the clip.
    pub speed: f32,
}
/// Slowest and fastest clip speeds.
pub const MIN_SPEED: f32 = 0.25;
pub const MAX_SPEED: f32 = 4.0;
impl Default for Effects {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            vibrance: 0.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: 0.0,
            highlights: 0.0,
            exposure: 0.0,
            vignette: 0.0,
            sharpen: 0.0,
            denoise: 0.0,
            volume_db: 0.0,
            noise_reduction: 0.0,
            equalizer: Default::default(),
            eq_on: true,
            grading: crate::grading::Grading::default(),
            compression: 0.0,
            compressor: false,
            compressor_profile: Default::default(),
            compressor_amount: 0.5,
            limiter: true,
            limiter_gain_db: 0.0,
            ceiling_db: -1.0,
            normalize: false,
            loudness_target: Default::default(),
            transform: Default::default(),
            stabilize: Default::default(),
            speed: 1.0,
        }
    }
}
impl Effects {
    pub fn sanitize(&mut self) {
        fn clamp(v: &mut f32, min: f32, max: f32, fallback: f32) {
            *v = if v.is_finite() {
                v.clamp(min, max)
            } else {
                fallback
            };
        }
        clamp(&mut self.brightness, -0.5, 0.5, 0.0);
        clamp(&mut self.contrast, 0.5, 1.5, 1.0);
        clamp(&mut self.saturation, 0.0, 2.0, 1.0);
        clamp(&mut self.vibrance, -1.0, 1.0, 0.0);
        for v in [
            &mut self.temperature,
            &mut self.tint,
            &mut self.shadows,
            &mut self.highlights,
        ] {
            clamp(v, -1.0, 1.0, 0.0);
        }
        clamp(&mut self.exposure, -2.0, 2.0, 0.0);
        for v in [&mut self.vignette, &mut self.sharpen, &mut self.denoise] {
            clamp(v, 0.0, 1.0, 0.0);
        }
        clamp(&mut self.volume_db, -60.0, 24.0, 0.0);
        clamp(&mut self.noise_reduction, 0.0, 1.0, 0.0);
        clamp(&mut self.compression, 0.0, 1.0, 0.0);
        if self.compression > 0.001 {
            self.compressor = true;
            self.compressor_amount = self.compression;
        }
        self.compression = 0.0;
        clamp(&mut self.compressor_amount, 0.0, 1.0, 0.5);
        clamp(&mut self.limiter_gain_db, 0.0, 18.0, 0.0);
        clamp(&mut self.ceiling_db, -12.0, 0.0, -1.0);
        clamp(&mut self.speed, MIN_SPEED, MAX_SPEED, 1.0);
        self.grading.sanitize();
        self.transform.sanitize();
        self.equalizer.sanitize();
    }
    /// Stages at their neutral value are left out: they would not change the picture but each
    /// costs a full pass (colorbalance also converts to RGB), which matters most at 4K export.
    pub fn video_filter(&self) -> String {
        let mut stages = Vec::new();
        // Noise is removed first, before anything amplifies it.
        if self.denoise > 0.0 {
            let a = self.denoise;
            stages.push(format!(
                "hqdn3d={:.3}:{:.3}:{:.3}:{:.3}",
                4.0 * a,
                3.0 * a,
                6.0 * a,
                4.5 * a
            ));
        }
        if self.exposure != 0.0 {
            stages.push(format!("exposure=exposure={:.3}", self.exposure));
        }
        if self.brightness != 0.0 || self.contrast != 1.0 || self.saturation != 1.0 {
            stages.push(format!(
                "eq=brightness={}:contrast={}:saturation={}",
                self.brightness, self.contrast, self.saturation
            ));
        }
        if self.vibrance != 0.0 {
            stages.push(format!("vibrance=intensity={}", self.vibrance));
        }
        if self.shadows != 0.0
            || self.tint != 0.0
            || self.temperature != 0.0
            || self.highlights != 0.0
        {
            stages.push(format!(
                "colorbalance=rs={}:gs={}:bs={}:gm={}:rm={}:bm={}:rh={}:gh={}:bh={}",
                self.shadows * 0.15,
                self.shadows * 0.15,
                self.shadows * 0.15,
                self.tint * 0.12,
                self.temperature * 0.12,
                -self.temperature * 0.12,
                self.highlights * 0.15,
                self.highlights * 0.15,
                self.highlights * 0.15
            ));
        }
        if self.sharpen > 0.0 {
            stages.push(format!("cas=strength={:.3}", self.sharpen));
        }
        // Last, so the corners darken whatever the picture became.
        if self.vignette > 0.0 {
            stages.push(format!("vignette=angle={:.4}", self.vignette * 1.2));
        }
        if stages.is_empty() {
            "null".into()
        } else {
            stages.join(",")
        }
    }
    /// The FFmpeg part of the sound: the equalizer. Noise reduction blends in a cleaned copy
    /// (see `voice`); compressor, gain and limiter run in `dynamics`.
    pub fn audio_filter(&self) -> String {
        self.equalizer
            .filter()
            .filter(|_| self.eq_on)
            .unwrap_or_else(|| "anull".into())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub id: u64,
    pub original: PathBuf,
    pub proxy: PathBuf,
    pub name: String,
    pub duration: Tick,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
    #[serde(default)]
    pub source_rate: Option<crate::rate::FrameRate>,
    #[serde(default)]
    pub thumbnail: PathBuf,
    /// The original is HDR: its proxy is already tone-mapped, and export tone-maps it too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr: Option<crate::hdr::Transfer>,
    /// The original's sound track, by stream index, when its first track cannot be decoded
    /// (an iPhone's spatial audio track, for one). The proxy keeps only the track used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_track: Option<u32>,
}

impl Media {
    /// The original's sound track as a stream specifier after `input:`: `a` for the first
    /// audio track, or the index of the track MiniCut chose.
    pub fn audio_spec(&self) -> String {
        self.audio_track
            .map_or_else(|| "a:0".to_string(), |i| i.to_string())
    }
    pub fn audio_only(&self) -> bool {
        self.proxy
            .file_name()
            .is_some_and(|name| name == "audio-only.wv")
    }
    /// A still image (its proxy is a scaled-down PNG). Its clips hold the picture.
    pub fn is_image(&self) -> bool {
        self.proxy
            .file_name()
            .is_some_and(|name| name == "image.png")
    }
}

/// How long an image lasts when it is added to the timeline: two seconds.
pub const IMAGE: Tick = 60;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    pub media_id: u64,
    pub source_in: Tick,
    pub duration: Tick,
    pub effects: Effects,
    #[serde(default)]
    pub transitions: crate::transitions::Transitions,
    /// A still frame: shows the frame at `source_in` for its whole duration, without sound.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub still: bool,
}

impl Clip {
    /// How fast the clip plays its source; a still has no speed.
    pub fn speed(&self) -> f64 {
        if self.still {
            1.0
        } else {
            self.effects.speed.clamp(MIN_SPEED, MAX_SPEED) as f64
        }
    }
    /// Source ticks played in `ticks` of the timeline.
    pub fn source_ticks(&self, ticks: Tick) -> Tick {
        (ticks as f64 * self.speed()).round() as Tick
    }
    /// Source position, in ticks, `local` timeline ticks into the clip.
    pub fn source_at(&self, local: f64) -> f64 {
        if self.still {
            self.source_in as f64
        } else {
            self.source_in as f64 + local * self.speed()
        }
    }
}

/// Default length of a still frame added with F: 1.5 s.
pub const STILL: Tick = 45;
/// Longest a still frame can be stretched: ten minutes.
pub const MAX_STILL: Tick = 30 * 600;

/// Session-only selection; primary identifies the most recently selected clip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipSelection {
    pub primary: Option<u64>,
    pub ids: HashSet<u64>,
}
impl ClipSelection {
    pub fn single(id: Option<u64>) -> Self {
        let mut s = Self::default();
        s.set(id);
        s
    }
    pub fn set(&mut self, id: Option<u64>) {
        self.primary = id;
        self.ids = id.into_iter().collect();
    }
    pub fn replace(&mut self, ids: impl IntoIterator<Item = u64>) {
        let ids: Vec<_> = ids.into_iter().collect();
        self.primary = ids.last().copied();
        self.ids = ids.into_iter().collect();
    }
    pub fn toggle(&mut self, id: u64) {
        if self.ids.remove(&id) {
            if self.primary == Some(id) {
                self.primary = self.ids.iter().min().copied();
            }
        } else {
            self.ids.insert(id);
            self.primary = Some(id);
        }
    }
    pub fn retain(&mut self, project: &Project) {
        let existing: HashSet<_> = project.clips.iter().map(|c| c.id).collect();
        self.ids.retain(|id| existing.contains(id));
        if self.primary.is_none_or(|id| !self.ids.contains(&id)) {
            self.primary = project
                .clips
                .iter()
                .find(|c| self.ids.contains(&c.id))
                .map(|c| c.id);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// Shown in the title bar; by default the date the project was created.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tracks: crate::tracks::Tracks,
    pub version: u32,
    pub media: Vec<Media>,
    pub clips: Vec<Clip>,
    pub next_id: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<std::sync::Arc<crate::lut::Cube>>,
    /// The frame's shape for preview and export. Original (and Free, the stored default)
    /// keeps the first clip's own shape.
    #[serde(default, skip_serializing_if = "keeps_source_shape")]
    pub aspect: crate::transform::Aspect,
    /// Where the playhead was when the project was saved, so it opens there again. Only
    /// written and read with the file: edits and undo leave it alone.
    #[serde(default, skip_serializing_if = "is_start")]
    pub playhead: Tick,
}
fn is_start(t: &Tick) -> bool {
    *t == 0
}
/// Rounded to an even number of pixels, at least 2.
fn even(v: f32) -> u32 {
    ((v / 2.0).round() as u32 * 2).max(2)
}
fn keeps_source_shape(aspect: &crate::transform::Aspect) -> bool {
    use crate::transform::Aspect;
    matches!(aspect, Aspect::Free | Aspect::Original)
}
impl Default for Project {
    fn default() -> Self {
        Self {
            name: String::new(),
            version: 1,
            tracks: Default::default(),
            media: vec![],
            clips: vec![],
            next_id: 1,
            looks: vec![],
            aspect: Default::default(),
            playhead: 0,
        }
    }
}
impl Project {
    /// Keep one asset per table; clip and history clones share its allocation.
    pub fn add_look(&mut self, look: std::sync::Arc<crate::lut::Cube>) -> Result<(), String> {
        if self.looks.iter().any(|l| l.id() == look.id()) {
            return Ok(());
        }
        if self.looks.len() >= 64
            || self.looks.iter().map(|l| l.nodes()).sum::<usize>() + look.nodes() > 1_000_000
        {
            return Err(
                "This project has reached its imported LUT limit (64 looks or one million color samples)."
                    .into(),
            );
        }
        self.looks.push(look);
        self.version = self.version.max(2);
        Ok(())
    }
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    pub fn duration(&self) -> Tick {
        self.clips.iter().map(|c| c.duration).sum()
    }
    pub fn media(&self, id: u64) -> Option<&Media> {
        self.media.iter().find(|m| m.id == id)
    }
    pub fn append(&mut self, media_id: u64) -> Option<u64> {
        let media = self.media(media_id)?;
        if media.audio_only() {
            return None;
        }
        if media.is_image() {
            return self.insert_clip(media_id, Tick::MAX);
        }
        let duration = media.duration;
        if duration < 1 {
            return None;
        }
        let id = self.alloc_id();
        self.clips.push(Clip {
            id,
            media_id,
            source_in: 0,
            duration,
            effects: Effects::default(),
            transitions: Default::default(),
            still: false,
        });
        Some(id)
    }
    /// Half-open timeline intervals: an exact cut belongs to the clip on its right.
    /// Width / height of the frame, for a first picture of shape `source`.
    pub fn frame_ratio(&self, source: f32) -> f32 {
        self.aspect.ratio(source).unwrap_or(source)
    }
    /// The frame for a first picture of `source` size: the same short side, in the
    /// project's shape. Sizes are even, as video encoders need.
    pub fn frame_size(&self, source: (u32, u32)) -> (u32, u32) {
        if keeps_source_shape(&self.aspect) {
            return source;
        }
        let ratio = self.frame_ratio(source.0 as f32 / source.1.max(1) as f32);
        let short = source.0.min(source.1) as f32;
        let (w, h) = if ratio >= 1.0 {
            (short * ratio, short)
        } else {
            (short, short / ratio)
        };
        (even(w), even(h))
    }
    /// The preview's frame size: from the first clip with a picture (not an audio file), in
    /// the project's shape, within that picture's size.
    pub fn canvas(&self) -> (u32, u32) {
        let first = self
            .clips
            .iter()
            .filter_map(|c| self.media(c.media_id))
            .find(|m| !m.audio_only())
            .map_or((1280, 720), |m| (m.width, m.height));
        self.frame_within(first)
    }
    /// The largest frame of the project's shape that fits in `bounds` (the preview's limit).
    pub fn frame_within(&self, bounds: (u32, u32)) -> (u32, u32) {
        if keeps_source_shape(&self.aspect) {
            return bounds;
        }
        let (bw, bh) = (bounds.0 as f32, bounds.1.max(1) as f32);
        let ratio = self.frame_ratio(bw / bh);
        if ratio >= bw / bh {
            (even(bw), even(bw / ratio))
        } else {
            (even(bh * ratio), even(bh))
        }
    }
    pub fn at(&self, time: Tick) -> Option<(usize, Tick)> {
        if time < 0 {
            return None;
        }
        let mut start = 0;
        for (index, clip) in self.clips.iter().enumerate() {
            if time < start + clip.duration {
                return Some((index, start));
            }
            start += clip.duration;
        }
        None
    }
    pub fn split(&mut self, time: Tick) -> bool {
        let Some((index, start)) = self.at(time) else {
            return false;
        };
        let offset = time - start;
        if offset < 1 || offset >= self.clips[index].duration {
            return false;
        }
        let mut right = self.clips[index].clone();
        right.id = self.alloc_id();
        if !right.still {
            right.source_in += right.source_ticks(offset);
        }
        right.duration -= offset;
        right.transitions.fade_in = 0;
        right.transitions.audio_fade_in = 0;
        self.clips[index].transitions.fade_out = 0;
        self.clips[index].transitions.audio_fade_out = 0;
        self.clips[index].transitions.crossfade = 0;
        self.clips[index].duration = offset;
        self.clips.insert(index + 1, right);
        crate::transitions::reconcile(self);
        true
    }
    pub fn split_range(&mut self, a: Tick, b: Tick) -> bool {
        let lo = a.min(b).clamp(0, self.duration());
        let hi = a.max(b).clamp(0, self.duration());
        if hi <= lo {
            return false;
        }
        let right = self.split(hi);
        self.split(lo) || right
    }
    /// Crop intersecting source intervals; vector order provides ripple with no gaps.
    pub fn delete_range(&mut self, a: Tick, b: Tick) -> bool {
        let lo = a.min(b).clamp(0, self.duration());
        let hi = a.max(b).clamp(0, self.duration());
        if hi <= lo {
            return false;
        }
        self.split_range(lo, hi);
        let mut start = 0;
        let ids = self
            .clips
            .iter()
            .filter_map(|clip| {
                let remove = start >= lo && start < hi;
                start += clip.duration;
                remove.then_some(clip.id)
            })
            .collect();
        self.delete_clips(&ids);
        true
    }
    /// Main-track clips and the picture and sound items of the optional tracks, as clips:
    /// everything whose effects need preparing (voice cleanup, motion, loudness).
    pub fn all_clips(&self) -> Vec<Clip> {
        self.clips
            .iter()
            .cloned()
            .chain(self.tracks.items.iter().filter_map(|i| i.as_clip(self)))
            .collect()
    }
    /// Adds `media` to the main track at the cut nearest `at` (0 is the start; past the end
    /// is the end). Images become 2-second stills. Returns the new clip's id.
    pub fn insert_clip(&mut self, media: u64, at: Tick) -> Option<u64> {
        let m = self.media(media)?;
        let (image, length) = (m.is_image(), m.duration);
        let mut cut = 0;
        let mut index = self.clips.len();
        let mut best = Tick::MAX;
        for (i, c) in std::iter::once(0)
            .chain(self.clips.iter().map(|c| c.duration))
            .enumerate()
        {
            cut += c;
            if (cut - at).abs() < best {
                best = (cut - at).abs();
                index = i;
            }
        }
        let id = self.alloc_id();
        let duration = if image { IMAGE } else { length };
        // Titles, top-track pictures, music and volume points after the cut move with it.
        let cut: Tick = self.clips[..index].iter().map(|c| c.duration).sum();
        self.tracks.shift_from(cut, duration);
        self.clips.insert(
            index,
            Clip {
                id,
                media_id: media,
                source_in: 0,
                duration,
                effects: Effects::default(),
                transitions: Default::default(),
                still: image,
            },
        );
        if image {
            self.version = self.version.max(9);
        }
        crate::transitions::reconcile(self);
        Some(id)
    }
    /// Inserts several items one after another, from the cut nearest `at`. Returns the new
    /// clips' ids.
    pub fn insert_clips(&mut self, media: &[u64], at: Tick) -> Vec<u64> {
        let mut at = at;
        let mut ids = Vec::new();
        for &m in media {
            let Some(id) = self.insert_clip(m, at) else {
                continue;
            };
            // The next goes right after this one.
            let mut start = 0;
            for clip in &self.clips {
                start += clip.duration;
                if clip.id == id {
                    break;
                }
            }
            at = start;
            ids.push(id);
        }
        ids
    }
    /// Removes library items and every clip and track item made from them. Returns how many
    /// clips and track items went with them.
    pub fn remove_media(&mut self, ids: &HashSet<u64>) -> usize {
        let clips: HashSet<u64> = self
            .clips
            .iter()
            .filter(|c| ids.contains(&c.media_id))
            .map(|c| c.id)
            .collect();
        let items = self.tracks.items.len();
        self.tracks
            .items
            .retain(|i| i.media.is_none_or(|m| !ids.contains(&m)));
        let removed = clips.len() + items - self.tracks.items.len();
        if !clips.is_empty() {
            self.delete_clips(&clips);
        }
        self.media.retain(|m| !ids.contains(&m.id));
        removed
    }
    /// F: holds the frame under the playhead for [`STILL`] ticks, then playback continues
    /// where it was. At the very end it holds the last frame. Returns the new clip's id.
    pub fn insert_still(&mut self, time: Tick) -> Option<u64> {
        // The clip whose frame is held, the frame, and where the still goes.
        let (template, frame, index) = match self.at(time) {
            Some((i, start)) => {
                let c = self.clips[i].clone();
                let frame = if c.still {
                    c.source_in
                } else {
                    c.source_in + c.source_ticks(time - start)
                };
                if time > start && self.split(time) {
                    (c, frame, i + 1)
                } else {
                    (c, frame, i)
                }
            }
            None if time >= self.duration() => {
                let c = self.clips.last()?.clone();
                let frame = if c.still {
                    c.source_in
                } else {
                    c.source_in + c.source_ticks(c.duration) - 1
                };
                (c, frame, self.clips.len())
            }
            None => return None,
        };
        let id = self.alloc_id();
        // Still frames are format 9: older versions would play the source instead.
        self.version = self.version.max(9);
        let cut: Tick = self.clips[..index].iter().map(|c| c.duration).sum();
        self.tracks.shift_from(cut, STILL);
        self.clips.insert(
            index,
            Clip {
                id,
                source_in: frame,
                duration: STILL,
                still: true,
                transitions: Default::default(),
                ..template
            },
        );
        crate::transitions::reconcile(self);
        Some(id)
    }
    pub fn trim_before(&mut self, time: Tick) -> Option<Tick> {
        let (_, start) = self.at(time)?;
        self.delete_range(start, time).then_some(start)
    }
    /// C removes the portion immediately before the playhead. On an existing
    /// cut it removes the preceding clip; at the timeline end, the last clip.
    pub fn cut_before(&mut self, time: Tick) -> Option<Tick> {
        if time <= 0 || time > self.duration() {
            return None;
        }
        let (_, start) = self.at(time - 1)?;
        self.delete_range(start, time).then_some(start)
    }
    /// X, the mirror of C: removes the portion from the playhead to the end of the clip under
    /// it, and the clips after it ripple left. The playhead stays where it was.
    pub fn cut_after(&mut self, time: Tick) -> Option<Tick> {
        let (index, start) = self.at(time)?;
        let end = start + self.clips[index].duration;
        self.delete_range(time, end).then_some(time)
    }
    /// Moves the clips in `ids`, keeping their order, to the cut at `at` (a time on the
    /// timeline as it is now). Returns whether the order changed. Crossfades survive only
    /// between clips that are still next to each other; items on the other tracks go with the
    /// clip they start over (see [`Tracks::rearrange`]).
    pub fn move_clips(&mut self, ids: &HashSet<u64>, at: Tick) -> bool {
        let order: Vec<u64> = self.clips.iter().map(|c| c.id).collect();
        let starts = |clips: &[Clip]| -> std::collections::HashMap<u64, (Tick, Tick)> {
            let mut t = 0;
            clips
                .iter()
                .map(|c| {
                    t += c.duration;
                    (c.id, (t - c.duration, c.duration))
                })
                .collect()
        };
        let was = starts(&self.clips);
        let joins: HashSet<(u64, u64)> = order.windows(2).map(|p| (p[0], p[1])).collect();
        // The clips before the cut.
        let mut index = 0;
        let mut start = 0;
        while index < self.clips.len() && start < at {
            start += self.clips[index].duration;
            index += 1;
        }
        let ahead = self.clips[..index]
            .iter()
            .filter(|c| ids.contains(&c.id))
            .count();
        let (moved, mut rest): (Vec<Clip>, Vec<Clip>) = std::mem::take(&mut self.clips)
            .into_iter()
            .partition(|c| ids.contains(&c.id));
        if moved.is_empty() {
            self.clips = rest;
            return false;
        }
        let place = index - ahead;
        rest.splice(place..place, moved);
        self.clips = rest;
        if self.clips.iter().map(|c| c.id).eq(order.iter().copied()) {
            return false;
        }
        // Titles, music and top-track pictures go with the footage they were over.
        let now = starts(&self.clips);
        let moves: Vec<(Tick, Tick, Tick)> = now
            .iter()
            .map(|(id, (new, len))| (was[id].0, *len, *new))
            .collect();
        let total = self.duration();
        self.tracks.rearrange(&moves, total);
        for i in 0..self.clips.len() {
            let next = self.clips.get(i + 1).map(|c| c.id);
            if next.is_none_or(|n| !joins.contains(&(self.clips[i].id, n))) {
                self.clips[i].transitions.crossfade = 0;
            }
        }
        crate::transitions::reconcile(self);
        true
    }
    pub fn delete_clips(&mut self, ids: &HashSet<u64>) -> Option<Tick> {
        let joins: std::collections::HashMap<_, _> = self
            .clips
            .windows(2)
            .map(|pair| (pair[0].id, pair[1].id))
            .collect();
        let mut start = 0;
        let mut first = None;
        let mut gaps = Vec::new();
        self.clips.retain(|clip| {
            let remove = ids.contains(&clip.id);
            if remove && first.is_none() {
                first = Some(start);
            }
            if remove {
                gaps.push((start, start + clip.duration));
            }
            start += clip.duration;
            !remove
        });
        // The other tracks close up with the main track, latest gap first.
        for &(a, b) in gaps.iter().rev() {
            self.tracks.remove_span(a, b);
        }
        for i in 0..self.clips.len() {
            let next = self.clips.get(i + 1).map(|c| c.id);
            if joins.get(&self.clips[i].id).copied() != next {
                self.clips[i].transitions.crossfade = 0;
            }
        }
        crate::transitions::reconcile(self);
        first
    }
    /// Positive delta moves an edge right. Adjacent clips ripple; source bounds
    /// and a minimum one-frame duration prevent gaps and invalid source reads.
    pub fn trim_edge(&mut self, id: u64, left: bool, delta: Tick) -> Option<Tick> {
        let index = self.clips.iter().position(|c| c.id == id)?;
        let clip = &self.clips[index];
        let media_end = self.media(clip.media_id)?.duration;
        // A still has no source range: either edge only changes its length.
        let applied = if clip.still {
            if left {
                delta.clamp(clip.duration - MAX_STILL, clip.duration - 1)
            } else {
                delta.clamp(1 - clip.duration, MAX_STILL - clip.duration)
            }
        } else if left {
            // In timeline ticks: a faster clip reaches the source start sooner.
            let speed = clip.speed();
            let earliest = -((clip.source_in as f64 / speed).floor() as Tick);
            delta.clamp(earliest, clip.duration - 1)
        } else {
            let longest = ((media_end - clip.source_in) as f64 / clip.speed()).floor() as Tick;
            delta.clamp(1 - clip.duration, longest - clip.duration)
        };
        let clip = &mut self.clips[index];
        let old = clip.duration;
        if left {
            if !clip.still {
                let moved = clip.source_ticks(applied);
                clip.source_in = (clip.source_in + moved).max(0);
            }
            clip.duration -= applied;
        } else {
            clip.duration += applied;
        }
        // The other tracks follow the footage: trimming removes time, extending adds it, at
        // the start of the clip for its left edge and at its end for the right.
        let start: Tick = self.clips[..index].iter().map(|c| c.duration).sum();
        let edge = if left {
            start
        } else {
            start + old.min(old + applied)
        };
        let change = if left { -applied } else { applied };
        if change > 0 {
            self.tracks.shift_from(edge, change);
        } else {
            self.tracks.remove_span(edge, edge - change);
        }
        crate::transitions::reconcile(self);
        Some(applied)
    }
    /// Plays a main-track clip at `speed`, keeping the stretch of source it shows: at 2× it
    /// takes half as long on the timeline, and the clips after it ripple. Returns whether it
    /// changed. A still has no speed.
    pub fn set_speed(&mut self, id: u64, speed: f32) -> bool {
        let speed = if speed.is_finite() {
            speed.clamp(MIN_SPEED, MAX_SPEED)
        } else {
            1.0
        };
        let Some(index) = self.clips.iter().position(|c| c.id == id) else {
            return false;
        };
        let clip = &self.clips[index];
        let Some(media_end) = self.media(clip.media_id).map(|m| m.duration) else {
            return false;
        };
        if clip.still || clip.effects.speed == speed {
            return false;
        }
        let span = clip.source_ticks(clip.duration);
        let mut duration = ((span as f64 / speed as f64).round() as Tick).max(1);
        // Never past the end of the source.
        while duration > 1
            && clip.source_in + (duration as f64 * speed as f64).round() as Tick > media_end
        {
            duration -= 1;
        }
        let old = self.clips[index].duration;
        let clip = &mut self.clips[index];
        clip.effects.speed = speed;
        clip.duration = duration;
        // The other tracks keep to the footage: titles over the clip stay on the same moment.
        let start: Tick = self.clips[..index].iter().map(|c| c.duration).sum();
        let total = self.duration();
        self.tracks.retime(start, old, duration, total);
        // Speed is format 15: older versions would play these clips at normal speed.
        self.version = self.version.max(15);
        crate::transitions::reconcile(self);
        true
    }
    pub fn delete_clip(&mut self, id: u64) -> Option<Tick> {
        let mut start = 0;
        for (i, clip) in self.clips.iter().enumerate() {
            if clip.id == id {
                self.tracks.remove_span(start, start + clip.duration);
                self.clips.remove(i);
                if i > 0 {
                    self.clips[i - 1].transitions.crossfade = 0;
                }
                crate::transitions::reconcile(self);
                return Some(start);
            }
            start += clip.duration;
        }
        None
    }
    pub fn validate(&mut self) -> Result<(), String> {
        if !(1..=18).contains(&self.version) {
            return Err("This project uses a different MiniCut version.".into());
        }
        if self.media.len() > 10_000 || self.clips.len() > 100_000 {
            return Err("Project is too large.".into());
        }
        let mut ids = std::collections::HashSet::new();
        for m in &self.media {
            if !ids.insert(m.id)
                || m.duration < 1
                || m.duration > 30 * 86400 * 7
                || m.width == 0
                || m.height == 0
            {
                return Err("Invalid media in project.".into());
            }
        }
        for clip in &self.clips {
            let media = self
                .media(clip.media_id)
                .ok_or("A clip refers to missing media.")?;
            let range = if clip.still {
                clip.source_in < media.duration && clip.duration <= MAX_STILL
            } else {
                clip.source_in
                    .checked_add(clip.source_ticks(clip.duration))
                    .is_some_and(|end| end <= media.duration)
            };
            if !ids.insert(clip.id) || clip.source_in < 0 || clip.duration < 1 || !range {
                return Err("Invalid clip range in project.".into());
            }
        }
        for item in &self.tracks.items {
            if !ids.insert(item.id) {
                return Err("Duplicate track item ID.".into());
            }
            self.tracks.validate_item(self, item)?;
        }
        for curve in &self.tracks.curves {
            if curve.0.windows(2).any(|p| p[0].0 >= p[1].0)
                || curve
                    .0
                    .iter()
                    .any(|(t, v)| *t < 0 || !(-60.0..=12.0).contains(v))
            {
                return Err("Invalid automation points.".into());
            }
        }
        self.next_id = ids
            .into_iter()
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("Invalid ID.")?;
        if self.looks.len() > 64 || self.looks.iter().map(|l| l.nodes()).sum::<usize>() > 1_000_000
        {
            return Err("This project contains too many imported LUT samples.".into());
        }
        for clip in &mut self.clips {
            // A compression amount from before 0.12 becomes the format 7 compressor.
            if clip.effects.compression > 0.001 {
                self.version = self.version.max(7);
            }
            clip.effects.sanitize();
            clip.effects.grading.lut = if let Some(id) = &clip.effects.grading.lut_id {
                Some(
                    self.looks
                        .iter()
                        .find(|l| l.id() == id)
                        .ok_or("A clip refers to a missing LUT.")?
                        .clone(),
                )
            } else {
                None
            };
        }
        crate::transitions::reconcile(self);
        Ok(())
    }
}

#[derive(Default)]
pub struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
}
impl History {
    pub fn record(&mut self, before: Project, after: &Project) {
        if &before == after {
            return;
        }
        self.undo.push(before);
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    pub fn undo(&mut self, project: &mut Project) -> bool {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(project, previous));
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self, project: &mut Project) -> bool {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(project, next));
            true
        } else {
            false
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn project() -> Project {
        let mut p = Project::default();
        let id = p.alloc_id();
        p.media.push(Media {
            id,
            original: "original.mov".into(),
            proxy: "proxy.mp4".into(),
            thumbnail: PathBuf::new(),
            hdr: None,
            audio_track: None,
            name: "Test".into(),
            duration: 300,
            width: 1280,
            height: 720,
            has_audio: true,
            source_rate: None,
        });
        p.append(id);
        p
    }
    #[test]
    fn other_tracks_move_with_inserts_and_deletes_on_the_main_track() {
        use crate::tracks::{Item, Kind};
        let mut p = project();
        p.split(100);
        p.split(200);
        let media = p.media[0].id;
        // A title at 150, a picture from 50 to 130 and music from 210.
        for (kind, start, duration) in [
            (Kind::Text, 150, 30),
            (Kind::Broll, 50, 80),
            (Kind::Audio, 210, 60),
        ] {
            let id = p.alloc_id();
            p.tracks.items.push(Item {
                id,
                kind,
                start,
                duration,
                source_in: 0,
                media: (kind != Kind::Text).then_some(media),
                text: "Hi".into(),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
        }
        p.tracks.curves[1].put(0, 0.0);
        p.tracks.curves[1].put(250, -10.0);
        let spans = |p: &Project| -> Vec<_> {
            p.tracks
                .items
                .iter()
                .map(|i| (i.start, i.duration, i.source_in))
                .collect()
        };
        // 300 ticks inserted at the cut at 100: what starts there or later moves 300 on.
        let original = p.clone();
        p.insert_clip(media, 100).unwrap();
        assert_eq!(spans(&p), [(450, 30, 0), (50, 80, 0), (510, 60, 0)]);
        assert_eq!(p.tracks.curves[1].at(550.0), -10.0);
        assert!((p.tracks.curves[1].at(100.0) - p.tracks.curves[1].at(400.0)).abs() < 1e-4);
        assert!(p.validate().is_ok());
        // Deleting it brings everything back, except that the picture, which was already
        // playing across the cut, loses the part that overlapped the removed clip.
        let id = p.clips[1].id;
        p.delete_clips(&HashSet::from([id]));
        assert_eq!(spans(&p), [(150, 30, 0), (50, 50, 0), (210, 60, 0)]);
        assert_eq!(p.clips, original.clips);
        assert_eq!(p.tracks.curves[1].at(250.0), -10.0);
        assert!(p.validate().is_ok());
        // Deleting 100..200: the title inside goes, the picture that ran into it is cut short
        // and the music moves back 100.
        let id = p.clips[1].id;
        p.delete_clips(&HashSet::from([id]));
        assert_eq!(spans(&p), [(50, 50, 0), (110, 60, 0)]);
        assert!(p.validate().is_ok());
        // Removing 0..60 trims the start of the picture that began inside it.
        p.delete_range(0, 60);
        assert_eq!(spans(&p), [(0, 40, 10), (50, 60, 0)]);
        assert!(p.validate().is_ok());
    }
    #[test]
    fn other_tracks_follow_trims_and_speed_changes() {
        use crate::tracks::{Item, Kind};
        let mut p = project();
        p.split(100);
        p.split(200);
        let media = p.media[0].id;
        // A title over the middle clip at 150 and music from 220.
        for (kind, start, duration) in [(Kind::Text, 150, 30), (Kind::Audio, 220, 60)] {
            let id = p.alloc_id();
            p.tracks.items.push(Item {
                id,
                kind,
                start,
                duration,
                source_in: 0,
                media: (kind != Kind::Text).then_some(media),
                text: "Hi".into(),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
        }
        let spans = |p: &Project| -> Vec<_> {
            p.tracks
                .items
                .iter()
                .map(|i| (i.start, i.duration))
                .collect()
        };
        let (first, middle) = (p.clips[0].id, p.clips[1].id);
        let original = p.clone();
        // Trimming 20 off the end of the first clip pulls everything after it back 20.
        assert_eq!(p.trim_edge(first, false, -20), Some(-20));
        assert_eq!(spans(&p), [(130, 30), (200, 60)]);
        // Extending it again pushes them back out.
        assert_eq!(p.trim_edge(first, false, 20), Some(20));
        assert_eq!(spans(&p), spans(&original));
        // Trimming the middle clip's start by 60 removes 100..160: the title loses its first
        // 10 ticks and the music moves back 60.
        assert_eq!(p.trim_edge(middle, true, 60), Some(60));
        assert_eq!(spans(&p), [(100, 20), (160, 60)]);
        assert!(p.validate().is_ok());
        // At 2× the middle clip lasts half as long: the title halfway into it stays halfway,
        // and the music moves up by the time saved.
        let mut p = original.clone();
        assert!(p.set_speed(middle, 2.0));
        assert_eq!(spans(&p), [(125, 30), (170, 60)]);
        // At half speed the title is still halfway in and the music moves out.
        let mut p = original.clone();
        assert!(p.set_speed(middle, 0.5));
        assert_eq!(spans(&p), [(200, 30), (320, 60)]);
        assert!(p.validate().is_ok());
    }
    #[test]
    fn clips_move_to_a_cut_keeping_their_order() {
        let mut p = project();
        p.split(100);
        p.split(200);
        let ids: Vec<u64> = p.clips.iter().map(|c| c.id).collect();
        let order = |p: &Project| p.clips.iter().map(|c| c.id).collect::<Vec<_>>();
        p.clips[0].transitions.crossfade = 10;
        // The first clip to the end.
        assert!(p.move_clips(&HashSet::from([ids[0]]), 300));
        assert_eq!(order(&p), [ids[1], ids[2], ids[0]]);
        // Its crossfade went with its old neighbour.
        assert_eq!(p.clips[2].transitions.crossfade, 0);
        // Back to the start.
        assert!(p.move_clips(&HashSet::from([ids[0]]), 0));
        assert_eq!(order(&p), ids);
        // Two clips together keep their order; onto their own place nothing changes.
        assert!(p.move_clips(&HashSet::from([ids[0], ids[2]]), 100));
        assert_eq!(order(&p), [ids[0], ids[2], ids[1]]);
        assert!(!p.move_clips(&HashSet::from([ids[0], ids[2]]), 100));
        assert!(!p.move_clips(&HashSet::from([ids[0]]), 0));
        assert_eq!(p.duration(), 300);
        assert!(p.validate().is_ok());
        // Items on the other tracks travel with the clip they start over.
        let mut p = project();
        p.split(100);
        p.split(200);
        let ids: Vec<u64> = p.clips.iter().map(|c| c.id).collect();
        for start in [10, 120, 250] {
            let id = p.alloc_id();
            p.tracks.items.push(crate::tracks::Item {
                id,
                kind: crate::tracks::Kind::Text,
                start,
                duration: 30,
                source_in: 0,
                media: None,
                text: "Hi".into(),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
        }
        let starts = |p: &Project| p.tracks.items.iter().map(|i| i.start).collect::<Vec<_>>();
        // First clip to the end: its title goes to 210, the others move back 100.
        assert!(p.move_clips(&HashSet::from([ids[0]]), 300));
        assert_eq!(starts(&p), [210, 20, 150]);
        assert!(p.move_clips(&HashSet::from([ids[0]]), 0));
        assert_eq!(starts(&p), [10, 120, 250]);
        assert!(p.validate().is_ok());
    }
    #[test]
    fn speed_rescales_a_clip_and_keeps_its_footage() {
        let mut p = project();
        p.split(100);
        let (a, b) = (p.clips[0].id, p.clips[1].id);
        // Twice as fast: the first 100 ticks of source now take 50, and the rest ripples.
        assert!(p.set_speed(a, 2.0));
        assert_eq!((p.clips[0].duration, p.clips[0].effects.speed), (50, 2.0));
        assert_eq!(p.clips[1].source_in, 100);
        assert_eq!(p.duration(), 250);
        assert_eq!(p.version, 15);
        // Splitting halfway cuts the source halfway too.
        p.split(25);
        assert_eq!((p.clips[1].source_in, p.clips[1].duration), (50, 25));
        // Half speed doubles the length; the source end is never passed.
        assert!(p.set_speed(b, 0.5));
        let last = p.clips.last().unwrap();
        assert_eq!((last.source_in, last.duration), (100, 400));
        let id = last.id;
        assert!(p.validate().is_ok());
        // Trimming the right edge stops at the end of the footage.
        p.trim_edge(id, false, 1000);
        assert_eq!(p.clips.last().unwrap().duration, 400);
        p.trim_edge(id, true, 40);
        let last = p.clips.last().unwrap();
        assert_eq!((last.source_in, last.duration), (120, 360));
        // Out-of-range speeds are clamped and reload as they were saved.
        assert!(p.set_speed(a, 100.0));
        assert_eq!(p.clips[0].effects.speed, MAX_SPEED);
        let json = serde_json::to_string(&p).unwrap();
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(back.clips[0].effects.speed, MAX_SPEED);
    }
    #[test]
    fn insert_clip_goes_to_the_nearest_cut_and_images_become_stills() {
        let mut p = project();
        p.split(100);
        p.split(200);
        // Cuts at 0, 100, 200, 300: 140 is nearest 100.
        p.insert_clip(1, 140).unwrap();
        let starts: Vec<_> = p.clips.iter().map(|c| (c.source_in, c.duration)).collect();
        assert_eq!(starts, [(0, 100), (0, 300), (100, 100), (200, 100)]);
        p.insert_clip(1, 0).unwrap();
        assert_eq!(p.clips[0].duration, 300);
        let id = p.alloc_id();
        p.media.push(Media {
            id,
            proxy: "cache/x/image.png".into(),
            duration: MAX_STILL,
            has_audio: false,
            ..p.media[0].clone()
        });
        let still = p.insert_clip(id, Tick::MAX).unwrap();
        let last = p.clips.last().unwrap();
        assert_eq!((last.id, last.still, last.duration), (still, true, IMAGE));
        let appended = p.append(id).unwrap();
        assert!(p
            .clips
            .iter()
            .any(|c| c.id == appended && c.still && c.duration == IMAGE));
        assert!(p.validate().is_ok());
    }
    #[test]
    fn stills_hold_a_frame_then_the_clip_continues() {
        let mut p = project();
        p.clips[0].effects.brightness = 0.2;
        // Mid-clip: split there, a 1.5 s still of that frame, then the rest from the same frame.
        let id = p.insert_still(100).unwrap();
        let shape: Vec<_> = p
            .clips
            .iter()
            .map(|c| (c.source_in, c.duration, c.still))
            .collect();
        assert_eq!(
            shape,
            [(0, 100, false), (100, STILL, true), (100, 200, false)]
        );
        assert_eq!(p.clips[1].id, id);
        assert_eq!(p.clips[1].effects.brightness, 0.2);
        assert_eq!(p.duration(), 300 + STILL);
        assert!(p.version >= 9);
        // At a cut: no split, the still shows the next clip's first frame.
        let mut q = project();
        q.split(100);
        q.insert_still(100).unwrap();
        assert_eq!((q.clips[1].source_in, q.clips[1].still), (100, true));
        assert_eq!(q.clips.len(), 3);
        // At the end: the last frame, after the last clip.
        let mut r = project();
        r.insert_still(300).unwrap();
        assert_eq!((r.clips[1].source_in, r.clips[1].still), (299, true));
        // Splitting or trimming a still keeps its frame; it can grow past the source's end.
        let still = r.clips[1].id;
        assert_eq!(r.trim_edge(still, false, 600), Some(600));
        assert_eq!(r.clips[1].duration, STILL + 600);
        assert_eq!(r.trim_edge(still, true, -30), Some(-30));
        assert_eq!(r.clips[1].source_in, 299);
        r.split(300 + 10);
        assert!(r.clips[1..].iter().all(|c| c.still && c.source_in == 299));
        assert!(r.validate().is_ok());
        // A still over another still holds the same frame.
        let mut t = project();
        t.insert_still(50);
        t.insert_still(60);
        assert!(t.clips[1..3].iter().all(|c| c.still && c.source_in == 50));
    }
    #[test]
    fn split_retains_source_and_effects() {
        let mut p = project();
        p.clips[0].effects.brightness = 0.2;
        assert!(p.split(90));
        assert_eq!(p.duration(), 300);
        assert_eq!(p.clips[1].source_in, 90);
        assert_eq!(p.clips[1].duration, 210);
        assert_eq!(p.clips[1].effects.brightness, 0.2);
        assert_ne!(p.clips[0].id, p.clips[1].id);
    }
    #[test]
    fn boundary_splits_are_noops() {
        let mut p = project();
        assert!(!p.split(0));
        assert!(!p.split(300));
        assert!(!p.split(-2));
        assert!(!p.split(900));
        assert_eq!(p.clips.len(), 1);
    }
    #[test]
    fn box_delete_ripples_and_preserves_offsets() {
        let mut p = project();
        p.split(120);
        p.split(180);
        assert!(p.delete_range(240, 60));
        assert_eq!(p.duration(), 120);
        assert_eq!(p.clips.len(), 2);
        assert_eq!(p.clips[1].source_in, 240);
        assert_eq!(p.at(60), Some((1, 60)));
    }
    #[test]
    fn option_click_only_trims_current_clip() {
        let mut p = project();
        p.split(150);
        assert_eq!(p.trim_before(210), Some(150));
        assert_eq!(p.duration(), 240);
        assert_eq!(p.clips[0].duration, 150);
        assert_eq!(p.clips[1].source_in, 210);
    }
    #[test]
    fn reverse_box_splits_twice_without_deleting() {
        let mut p = project();
        assert!(p.split_range(210, 60));
        assert_eq!(
            p.clips.iter().map(|c| c.duration).collect::<Vec<_>>(),
            vec![60, 150, 90]
        );
    }
    #[test]
    fn full_delete_and_undo_round_trip() {
        let mut p = project();
        let original = p.clone();
        let mut h = History::default();
        p.delete_range(-10, 1000);
        h.record(original.clone(), &p);
        assert_eq!(p.duration(), 0);
        assert!(h.undo(&mut p));
        assert_eq!(p, original);
        assert!(h.redo(&mut p));
        assert!(p.clips.is_empty());
    }
    #[test]
    fn repeated_edits_never_create_gaps_or_zero_length_clips() {
        let mut p = project();
        for n in 0..80 {
            let t = (n * 71) % (p.duration().max(1));
            p.split(t);
            if n % 3 == 0 {
                p.delete_range(t, t + 2);
            }
            assert!(p.validate().is_ok());
            assert!(p.clips.iter().all(|c| c.duration > 0));
        }
    }
    #[test]
    fn old_effects_and_new_controls_round_trip() {
        // EQ settings from before 0.14 are dropped: those clips load flat.
        let old: Effects = serde_json::from_str(
            r#"{"eq":[1,2,3,4,5],"eq_curve":[7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7],"brightness":0.2}"#,
        )
        .unwrap();
        assert!(old.equalizer.is_flat() && old.audio_filter() == "anull");
        assert_eq!(old.brightness, 0.2);
        assert!(!old.grading.active());
        let mut p = project();
        p.clips[0].effects = old;
        p.clips[0].effects.equalizer = (crate::equalizer::PRESETS[1].build)();
        p.clips[0].effects.grading.wheels[2].hue = 245.0;
        p.clips[0].effects.grading.wheels[2].saturation = 0.4;
        let mut loaded: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        loaded.validate().unwrap();
        assert_eq!(p, loaded);
    }
    #[test]
    fn multiple_selection_toggles_and_bulk_delete_ripples_once() {
        let mut p = project();
        p.split(100);
        p.split(200);
        let ids: Vec<_> = p.clips.iter().map(|c| c.id).collect();
        let before = p.clone();
        let mut selected = ClipSelection::single(Some(ids[0]));
        selected.toggle(ids[2]);
        assert_eq!(selected.ids.len(), 2);
        selected.toggle(ids[0]);
        assert_eq!(selected.primary, Some(ids[2]));
        selected.toggle(ids[0]);
        assert_eq!(p.delete_clips(&selected.ids), Some(0));
        assert_eq!(p.clips.len(), 1);
        assert_eq!(p.clips[0].source_in, 100);
        assert_eq!(p.duration(), 100);
        selected.retain(&p);
        assert!(selected.ids.is_empty());
        assert_eq!(selected.primary, None);
        let mut history = History::default();
        history.record(before.clone(), &p);
        assert!(history.undo(&mut p));
        assert_eq!(p, before);
        selected.replace(p.clips.iter().map(|c| c.id));
        assert_eq!(selected.ids.len(), 3);
        p.delete_clips(&selected.ids);
        assert!(p.clips.is_empty());
    }
    #[test]
    fn c_removes_only_the_segment_before_the_header() {
        let mut p = project();
        p.split(100);
        p.split(200);
        assert_eq!(p.cut_before(0), None);
        assert_eq!(p.cut_before(150), Some(100));
        assert_eq!(
            p.clips
                .iter()
                .map(|c| (c.source_in, c.duration))
                .collect::<Vec<_>>(),
            vec![(0, 100), (150, 50), (200, 100)]
        );
        assert_eq!(p.cut_before(100), Some(0)); // At an existing cut, remove its left neighbor.
        assert_eq!(p.clips[0].source_in, 150);
        assert_eq!(p.cut_before(p.duration()), Some(50));
        assert_eq!(p.duration(), 50);
        p.validate().unwrap();
    }
    #[test]
    fn the_frame_shape_keeps_the_short_side_and_fits_the_preview() {
        use crate::transform::Aspect;
        let mut p = project();
        // Original (stored as Free) keeps the source.
        assert_eq!(p.frame_size((1920, 1080)), (1920, 1080));
        assert_eq!(p.frame_within((1280, 720)), (1280, 720));
        p.aspect = Aspect::Original;
        assert_eq!(p.frame_size((1920, 1080)), (1920, 1080));
        p.aspect = Aspect::Vertical;
        assert_eq!(p.frame_size((1920, 1080)), (1080, 1920));
        assert_eq!(p.frame_within((1280, 720)), (406, 720));
        p.aspect = Aspect::Square;
        assert_eq!(p.frame_size((1920, 1080)), (1080, 1080));
        assert_eq!(p.frame_within((1280, 720)), (720, 720));
        p.aspect = Aspect::Portrait;
        assert_eq!(p.frame_size((1920, 1080)), (1080, 1350));
        p.aspect = Aspect::Standard;
        assert_eq!(p.frame_size((1920, 1080)), (1440, 1080));
        assert_eq!(p.frame_within((1280, 720)), (960, 720));
        // A vertical source made wide keeps its short side too.
        p.aspect = Aspect::Wide;
        assert_eq!(p.frame_size((1080, 1920)), (1920, 1080));
        assert_eq!(p.frame_within((406, 720)), (406, 228));
        // The default is not written to the project file; a chosen shape is.
        let saved = |p: &Project| serde_json::to_value(p).unwrap().get("aspect").cloned();
        assert_eq!(saved(&p), Some(serde_json::json!("Wide")));
        p.aspect = Aspect::Free;
        assert_eq!(saved(&p), None);
        let plan = crate::render::Plan::at(&p, 0).unwrap();
        assert_eq!((plan.width, plan.height), (1280, 720));
        p.aspect = Aspect::Vertical;
        let plan = crate::render::Plan::at(&p, 0).unwrap();
        assert_eq!((plan.width, plan.height), (406, 720));
    }
    #[test]
    fn several_items_go_in_one_after_another_and_deleting_media_takes_its_clips() {
        let mut p = project();
        let mut other = p.media[0].clone();
        other.id = p.alloc_id();
        other.duration = 50;
        let second = other.id;
        p.media.push(other);
        p.split(100);
        // Dropped at 90: both go in at the cut at 100, in the order given.
        let ids = p.insert_clips(&[second, 1, second], 90);
        assert_eq!(ids.len(), 3);
        let shape: Vec<_> = p.clips.iter().map(|c| (c.media_id, c.duration)).collect();
        assert_eq!(
            shape,
            [(1, 100), (second, 50), (1, 300), (second, 50), (1, 200)]
        );
        p.tracks.items.push(crate::tracks::Item {
            id: 900,
            kind: crate::tracks::Kind::Broll,
            start: 0,
            duration: 50,
            source_in: 0,
            media: Some(second),
            text: String::new(),
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
        });
        assert_eq!(p.remove_media(&HashSet::from([second])), 3);
        assert_eq!(p.media.len(), 1);
        assert!(p.tracks.items.is_empty());
        assert!(p.clips.iter().all(|c| c.media_id == 1));
        assert_eq!(p.duration(), 600);
        p.validate().unwrap();
    }
    #[test]
    fn x_removes_only_the_segment_after_the_header() {
        let mut p = project();
        p.split(100);
        p.split(200);
        assert_eq!(p.cut_after(p.duration()), None);
        assert_eq!(p.cut_after(150), Some(150));
        assert_eq!(
            p.clips
                .iter()
                .map(|c| (c.source_in, c.duration))
                .collect::<Vec<_>>(),
            vec![(0, 100), (100, 50), (200, 100)]
        );
        assert_eq!(p.cut_after(100), Some(100)); // At an existing cut, remove the clip after it.
        assert_eq!(
            p.clips
                .iter()
                .map(|c| (c.source_in, c.duration))
                .collect::<Vec<_>>(),
            vec![(0, 100), (200, 100)]
        );
        assert_eq!(p.cut_after(0), Some(0));
        assert_eq!(p.duration(), 100);
        p.validate().unwrap();
    }
    #[test]
    fn corners_restore_source_and_respect_both_limits() {
        let mut p = project();
        p.delete_range(0, 60);
        p.delete_range(120, 240);
        let id = p.clips[0].id;
        p.clips[0].effects.volume_db = -6.0;
        assert_eq!((p.clips[0].source_in, p.clips[0].duration), (60, 120));
        assert_eq!(p.trim_edge(id, true, -500), Some(-60));
        assert_eq!((p.clips[0].source_in, p.clips[0].duration), (0, 180));
        assert_eq!(p.trim_edge(id, false, 500), Some(120));
        assert_eq!(p.duration(), 300);
        assert_eq!(p.clips[0].effects.volume_db, -6.0);
        assert_eq!(p.trim_edge(id, true, 500), Some(299));
        assert_eq!(p.duration(), 1);
        assert_eq!(p.trim_edge(id, false, -500), Some(0));
        p.validate().unwrap();
    }
    #[test]
    fn trim_ripples_neighbors_and_undo_restores_original_cut() {
        let mut p = project();
        p.split(100);
        p.split(200);
        let before = p.clone();
        let id = p.clips[1].id;
        assert_eq!(p.trim_edge(id, false, 30), Some(30));
        assert_eq!(p.at(230), Some((2, 230)));
        assert_eq!(p.clips[2].source_in, 200);
        let mut h = History::default();
        h.record(before.clone(), &p);
        h.undo(&mut p);
        assert_eq!(p, before);
    }
    #[test]
    fn project_round_trip() {
        let p = project();
        let data = serde_json::to_vec(&p).unwrap();
        let mut loaded: Project = serde_json::from_slice(&data).unwrap();
        loaded.validate().unwrap();
        assert_eq!(p, loaded);
    }
}
