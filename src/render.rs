//! Bounded render spans: one clip or one two-clip transition, never the whole edit.
use crate::{
    dynamics::{self, Lane, Limiter, Mixer},
    media::tool,
    model::{seconds, Clip, Media, Project, Tick},
    rate::FrameRate,
    transitions,
};
use std::process::Command;

mod overlay;

#[derive(Clone)]
pub struct Input {
    pub media: Media,
    pub clip: Clip,
    pub local: Tick,
}
/// An image layer over the main picture, with its pixels made on first use.
#[derive(Clone)]
pub struct Layer {
    pub input: Input,
    pub item: crate::tracks::Item,
    pixels: std::sync::Arc<std::sync::OnceLock<Option<std::sync::Arc<OverlayPixels>>>>,
}
/// An image layer drawn at the frame's size: RGB colors and an alpha mask (0 = see-through).
pub struct OverlayPixels {
    pub rgb: Vec<u8>,
    pub alpha: Vec<u8>,
}
impl OverlayPixels {
    /// Lays the image over `frame` at `opacity`. Its colors are premultiplied by its
    /// transparency, so only the picture below is weighed by it.
    pub fn blend(&self, frame: &mut [u8], opacity: f32) {
        let k = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        for ((px, src), &a) in frame
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(self.rgb.as_chunks::<3>().0)
            .zip(&self.alpha)
        {
            if a == 0 {
                continue;
            }
            // How much of the picture below stays, out of 255 * 255.
            let w = a as u32 * k;
            if w >= 255 * 255 {
                px.copy_from_slice(src);
                continue;
            }
            for (c, s) in px.iter_mut().zip(src) {
                *c = ((*c as u32 * (65025 - w) + *s as u32 * k * 255 + 32512) / 65025).min(255)
                    as u8;
            }
        }
    }
}
#[derive(Clone)]
pub struct Plan {
    pub start: Tick,
    pub end: Tick,
    pub width: usize,
    pub height: usize,
    pub inputs: Vec<Input>,
    pub progress: Tick,
    pub crossfade: Tick,
    /// Export renders: decode originals with high-quality scaling at any size.
    pub export: bool,
    pub broll: Option<Input>,
    /// An image on the top track: a layer drawn over the main picture.
    pub overlay: Option<Layer>,
    pub extra: Option<Input>,
    pub title: Option<crate::tracks::Item>,
    curves: [crate::tracks::Curve; 2],
}
impl Plan {
    pub fn at(project: &Project, time: Tick) -> Option<Self> {
        let mut plan = Self::primary(project, time)?;
        plan.curves = project.tracks.curves.clone();
        for item in &project.tracks.items {
            if item.start > time {
                plan.end = plan.end.min(item.start);
                continue;
            }
            if item.end() <= time {
                continue;
            }
            plan.end = plan.end.min(item.end());
            use crate::tracks::Kind;
            if item.kind == Kind::Text {
                plan.title = Some(item.clone());
                continue;
            }
            let media = project.media(item.media?)?.clone();
            // The item's own picture and sound settings, as for a main-track clip.
            let clip = item.as_clip(project)?;
            let input = Input {
                media,
                clip,
                local: time - item.start,
            };
            if item.kind == Kind::Broll && input.media.is_image() {
                plan.overlay = Some(Layer {
                    input,
                    item: item.clone(),
                    pixels: Default::default(),
                });
            } else if item.kind == Kind::Broll {
                plan.broll = Some(input);
            } else {
                plan.extra = Some(input);
            }
        }
        Some(plan)
    }
    fn primary(project: &Project, time: Tick) -> Option<Self> {
        if time < 0 || time >= project.duration() {
            return None;
        }
        let canvas = project.canvas();
        let input = |clip: &Clip, local| {
            Some(Input {
                media: project.media(clip.media_id)?.clone(),
                clip: clip.clone(),
                local,
            })
        };
        let mut cut = 0;
        for pair in project.clips.windows(2) {
            let a = &pair[0];
            let b = &pair[1];
            cut += a.duration;
            let d = a.transitions.crossfade;
            let begin = cut - d / 2;
            let end = begin + d;
            if d > 0 && time >= begin && time < end {
                return Some(Self {
                    start: time,
                    end,
                    width: canvas.0 as usize,
                    height: canvas.1 as usize,
                    inputs: vec![input(a, a.duration + time - cut)?, input(b, time - cut)?],
                    progress: time - begin,
                    crossfade: d,
                    export: false,
                    broll: None,
                    overlay: None,
                    extra: None,
                    title: None,
                    curves: Default::default(),
                });
            }
        }
        let (i, start) = project.at(time)?;
        let clip = &project.clips[i];
        Some(Self {
            start: time,
            end: start + clip.duration - clip.transitions.crossfade / 2,
            width: canvas.0 as usize,
            height: canvas.1 as usize,
            inputs: vec![input(clip, time - start)?],
            progress: 0,
            crossfade: 0,
            export: false,
            broll: None,
            overlay: None,
            extra: None,
            title: None,
            curves: Default::default(),
        })
    }
    /// The image layer's colors and transparency at this plan's size, made once per span
    /// (it is a still) and kept for the next few spans and seeks.
    fn overlay_pixels(&self, layer: &Layer) -> Option<std::sync::Arc<OverlayPixels>> {
        layer
            .pixels
            .get_or_init(|| {
                overlay::pixels(
                    &layer.input,
                    &layer.item,
                    self.width,
                    self.height,
                    self.export,
                )
                .ok()
            })
            .clone()
    }
    pub fn remaining(&self) -> Tick {
        self.end - self.start
    }
    pub fn has_audio(&self) -> bool {
        self.extra.is_some() || self.inputs.iter().any(|i| i.media.has_audio)
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.width == 0 || self.height == 0 || self.width > 1280 || self.height > 720 {
            return Err("Invalid proxy dimensions. Rebuild this proxy.".into());
        }
        let layer = self.overlay.as_ref().map(|l| &l.input);
        for input in self
            .inputs
            .iter()
            .chain(&self.broll)
            .chain(&self.extra)
            .chain(layer)
        {
            if !input.media.proxy.is_file() {
                return Err("Proxy is missing. Reconnect the source drive and rebuild it.".into());
            }
        }
        Ok(())
    }
    pub fn video_commands(&self, frames: Tick) -> Result<Vec<Command>, String> {
        self.video_commands_at(frames, FrameRate::FPS30, 0.0)
    }
    /// `offset` is the fractional timeline tick of the first global output frame in this span.
    pub fn video_commands_at(
        &self,
        frames: Tick,
        rate: FrameRate,
        offset: f64,
    ) -> Result<Vec<Command>, String> {
        let picture = self
            .broll
            .as_ref()
            .map(std::slice::from_ref)
            .unwrap_or(&self.inputs);
        picture.iter().map(|input| {
            // An audio file on the main track shows black.
            if input.media.audio_only() {
                let mut command=Command::new(tool("ffmpeg"));
                command.args(["-v","error","-nostdin","-f","lavfi","-i",&format!("color=c=black:s={}x{}:r={}",self.width,self.height,rate.ffmpeg()),"-frames:v",&frames.to_string(),"-pix_fmt","rgb24","-f","rawvideo","pipe:1"]);
                return Ok(command);
            }
            // A still decodes its one frame and holds it.
            let still=input.clip.still;
            let speed=input.clip.speed();
            let desired=input.clip.source_at(input.local as f64+offset);
            let start=desired.clamp(0.0,(input.media.duration as f64-30.0/rate.value()).max(0.0));
            let lead=if still {0} else {((-desired).max(0.0)/speed*rate.value()/30.0).ceil().min((frames-1).max(0) as f64) as i64};
            let hold=if still {"trim=end_frame=1,"} else {""};
            // A faster clip shows its frames for less time: retime before picking frames.
            let pts=if speed==1.0 {"setpts=PTS-STARTPTS".to_string()} else {format!("setpts=(PTS-STARTPTS)/{speed}")};
            let grade=crate::grading::video_filter(&input.clip.effects)?;
            let (w,h)=(self.width,self.height);
            // Crop boxes apply to the fitted picture; the warp moves the whole padded frame.
            let (crop,warp)=input.clip.effects.transform.filters((w,h),self.export);
            // An HDR original is tone-mapped first; its proxy already is.
            let tone_map=match input.media.hdr {
                Some(t) if self.export && input.media.original!=input.media.proxy => format!("{},",crate::hdr::filter(t)?),
                _ => String::new(),
            };
            let filter=if self.export {
                format!("{pts},fps={},{hold}{tone_map}scale={w}:{h}:force_original_aspect_ratio=decrease:flags=lanczos+accurate_rnd+full_chroma_int,{grade},{crop},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,{warp},setsar=1,tpad=start={lead}:start_mode=clone:stop={frames}:stop_mode=clone",rate.ffmpeg())
            } else {
                format!("{pts},fps=30,{hold}{grade},scale={w}:{h}:force_original_aspect_ratio=decrease:flags=fast_bilinear,{crop},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,{warp},setsar=1,tpad=start={lead}:start_mode=clone:stop={frames}:stop_mode=clone")
            };
            let mut command=Command::new(tool("ffmpeg"));
            let (source,threads)=if self.export {(&input.media.original,"0")} else {(&input.media.proxy,"2")};
            command.args(["-v","error","-nostdin","-threads",threads,"-ss",&format!("{:.9}",start/30.0)]).arg("-i").arg(source)
                .args(["-an","-sn","-dn","-filter_threads",if self.export {"0"} else {"2"},"-vf",&filter,"-frames:v",&frames.to_string(),"-pix_fmt","rgb24","-f","rawvideo","pipe:1"]);
            Ok(command)
        }).collect()
    }
    fn stabilized(&self, i: usize) -> bool {
        // The second picture of a crossfade; a top-track item has none.
        if self.broll.is_some() {
            return false;
        }
        self.inputs
            .get(i)
            .is_some_and(|input| input.clip.effects.stabilize != crate::stabilize::Level::Off)
    }
    /// Applies input `i`'s stabilization to its frame at `offset` ticks into this span.
    fn stabilize(&self, i: usize, offset: f64, frame: &mut [u8]) {
        // Under a top-track item, the picture is the item's: use its own stabilization.
        let input = match &self.broll {
            Some(broll) if i == 0 => broll,
            _ => match self.inputs.get(i) {
                Some(input) => input,
                None => return,
            },
        };
        let level = input.clip.effects.stabilize;
        let tick = input.clip.source_at(input.local as f64 + offset);
        if let Some(mut c) = crate::stabilize::correction(&input.media, level, tick) {
            // The picture is flipped before the correction is applied.
            let t = &input.clip.effects.transform;
            if t.flip_h {
                c.x = -c.x;
                c.angle = -c.angle;
            }
            if t.flip_v {
                c.y = -c.y;
                c.angle = -c.angle;
            }
            let aspect = input.media.width as f32 / input.media.height.max(1) as f32;
            crate::stabilize::warp(
                frame,
                (self.width, self.height),
                aspect,
                &input.clip.effects.transform,
                c,
                level.margin(),
            );
        }
    }
    pub fn compose(&self, index: Tick, first: &mut [u8], second: Option<&[u8]>) {
        self.compose_at(index as f64, first, second);
    }
    pub fn compose_at(&self, offset: f64, first: &mut [u8], second: Option<&[u8]>) {
        // Stabilize each clip's frame before blending: each has its own correction.
        if self.broll.is_none() {
            self.stabilize(0, offset, first);
            let mut steadied;
            let second = match second {
                Some(frame) if self.stabilized(1) => {
                    steadied = frame.to_vec();
                    self.stabilize(1, offset, &mut steadied);
                    Some(&steadied[..])
                }
                other => other,
            };
            if let Some(second) = second {
                let mix = ((self.progress as f64 + offset) / (self.crossfade - 1).max(1) as f64)
                    .clamp(0.0, 1.0) as f32;
                for (a, b) in first.iter_mut().zip(second) {
                    *a = (*a as f32 * (1.0 - mix) + *b as f32 * mix).round() as u8;
                }
            } else {
                let input = &self.inputs[0];
                let opacity = transitions::opacity_at(
                    input.clip.transitions,
                    input.local as f64 + offset,
                    input.clip.duration,
                )
                .clamp(0.0, 1.0);
                if opacity < 1.0 {
                    for value in first.iter_mut() {
                        *value = (*value as f32 * opacity).round() as u8;
                    }
                }
            }
        }
        if let Some(layer) = &self.overlay {
            let opacity = layer
                .item
                .overlay_opacity(layer.input.local as f64 + offset);
            if opacity > 0.0 {
                if let Some(pixels) = self.overlay_pixels(layer) {
                    pixels.blend(first, opacity);
                }
            }
        }
        if let Some(text) = &self.title {
            let local = (self.start - text.start) as f64 + offset;
            crate::tracks::paint_title_faded(
                text,
                self.width,
                self.height,
                first,
                text.title_opacity(local),
            );
        }
    }
    /// Decodes this span's sound before dynamics: two channels per input, starting with up to
    /// `WARM_UP` of the clip's own earlier sound (so detectors are settled when the span starts)
    /// and ending with the limiter's lookahead. `mixer` turns it into the heard stereo.
    pub fn audio_command(&self) -> Command {
        let mut command = Command::new(tool("ffmpeg"));
        command.args(["-v", "error", "-nostdin", "-filter_complex_threads", "1"]);
        let frames = self.mixer().input_frames();
        let mut filters = Vec::new();
        let mut next = 0;
        for (i, input) in self.inputs.iter().chain(self.extra.iter()).enumerate() {
            let warm = warm_up(input);
            // Where decoding starts in the source, and the silence before it.
            let speed = input.clip.speed();
            let start = input.clip.source_in + input.clip.source_ticks(input.local - warm);
            let silent = !input.media.has_audio
                || input.clip.still
                || start >= input.media.duration
                || start + input.clip.source_ticks(self.remaining() + warm) <= 0;
            let source = if silent {
                command.args(["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo"]);
                next += 1;
                format!("[{}:a]aformat=channel_layouts=stereo", next - 1)
            } else {
                crate::voice::add_source(
                    &mut command,
                    &input.media,
                    &input.clip.effects,
                    seconds(start.max(0)),
                    &mut next,
                    self.export,
                )
            };
            let before = if silent {
                0
            } else {
                ((-start).max(0) as f64 / speed).round() as Tick
            };
            let lead = (WARM_UP - warm + before) * 1600;
            filters.push(format!(
                "{source}{},{},aresample=48000,aformat=sample_fmts=flt:channel_layouts=stereo,\
                 adelay={lead}S:all=1,apad,atrim=end_sample={frames}[a{i}]",
                tempo(speed),
                input.clip.effects.audio_filter()
            ));
        }
        let count = self.inputs.len() + usize::from(self.extra.is_some());
        let channels = count * 2;
        if count > 1 {
            let labels = (0..count).map(|i| format!("[a{i}]")).collect::<String>();
            filters.push(format!("{labels}amerge=inputs={count}[out]"));
        } else {
            filters.push("[a0]anull[out]".into());
        }
        command.args([
            "-filter_complex",
            &filters.join(";"),
            "-map",
            "[out]",
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            &channels.to_string(),
            "-ar",
            "48000",
            "-f",
            "f32le",
            "pipe:1",
        ]);
        command
    }
    /// The span's heard stereo sound in one go (tests and short spans).
    pub fn render_audio(&self) -> Result<Vec<f32>, String> {
        let output = self
            .audio_command()
            .stderr(std::process::Stdio::piped())
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        let input: Vec<f32> = output
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let mut out = Vec::new();
        self.mixer().process(&input, &mut out, None);
        Ok(out)
    }
    /// The span's compressor, normalize gain, volume, limiter, fades and crossfade, fed with
    /// `audio_command`'s output.
    pub fn mixer(&self) -> Mixer {
        let lanes = self
            .inputs
            .iter()
            .chain(self.extra.iter())
            .enumerate()
            .map(|(i, input)| {
                let e = &input.clip.effects;
                let volume = dynamics::gain(e.volume_db);
                let normalize = crate::loudness::gain(&input.media, &input.clip);
                let (t, duration, local) =
                    (input.clip.transitions, input.clip.duration, input.local);
                let auxiliary = i >= self.inputs.len();
                let (crossfade, progress) =
                    (if auxiliary { 0 } else { self.crossfade }, self.progress);
                let fade = move |n: u64| {
                    let mut g =
                        transitions::audio_gain(t, local * 1600 + n as i64, duration) as f32;
                    if crossfade > 0 {
                        let mix = ((n as i64 + progress * 1600) as f32
                            / ((crossfade - 1).max(1) * 1600) as f32)
                            .clamp(0.0, 1.0);
                        g *= if i == 0 { 1.0 - mix } else { mix };
                    }
                    g
                };
                let mut lane = Lane::new(
                    crate::loudness::compressor(e),
                    dynamics::gain(normalize) * volume,
                    volume,
                    e.limiter
                        .then(|| Limiter::new(e.limiter_gain_db, e.ceiling_db)),
                    Box::new(fade),
                );
                let curve = &self.curves[usize::from(auxiliary)];
                if !curve.0.is_empty() {
                    lane.automation = Some((curve.clone(), self.start));
                }
                lane
            })
            .collect();
        Mixer::new(
            lanes,
            (WARM_UP * 1600) as u64,
            self.remaining() as u64 * 1600,
        )
    }
}

/// Sound heard before the span only to settle the compressor and limiter: up to half a
/// second, never from before the clip.
const WARM_UP: Tick = 15;
fn warm_up(input: &Input) -> Tick {
    input.local.clamp(0, WARM_UP)
}

/// Filters that play sound `speed` times as fast at the same pitch. `atempo` takes 0.5–2
/// per stage, so wider speeds chain two.
pub fn tempo(speed: f64) -> String {
    if (speed - 1.0).abs() < 1e-6 {
        return String::new();
    }
    let mut stages = Vec::new();
    let mut rest = speed;
    while rest > 2.0 {
        stages.push(2.0);
        rest /= 2.0;
    }
    while rest < 0.5 {
        stages.push(0.5);
        rest /= 0.5;
    }
    stages.push(rest);
    stages.iter().map(|s| format!(",atempo={s}")).collect()
}
