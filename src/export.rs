//! Export renders the edit from the original videos with the same span pipeline as playback, so
//! the file matches the preview: grading, looks, fades, crossfades and the full audio chain.
//! One span is decoded at a time and its frames are streamed into a single encoder, which keeps
//! memory bounded with duration. Frame buffers still grow with output resolution.
use crate::{
    media::{self, tool, JobControl, ProcessSlot},
    model::{seconds, Project},
    rate::FrameRate,
    render::Plan,
    transitions, voice,
};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// H.264 + AAC in MP4, set up for YouTube.
    Video,
    Mp3,
    Wav,
}
impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Video => "mp4",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    High,
    Standard,
    Smaller,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    /// Apple VideoToolbox: several times faster, slightly less efficient.
    Hardware,
    /// x264 `slow`: best quality per bit, slower.
    X264,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub format: Format,
    /// Short side of the picture in pixels; `None` keeps the source size.
    pub resolution: Option<u32>,
    /// None follows the first exported clip's source rate.
    pub frame_rate: Option<FrameRate>,
    pub quality: Quality,
    pub encoder: Encoder,
    pub mp3_kbps: u32,
    pub wav_bits: u16,
    pub selection_only: bool,
    /// Render videos whose original is offline from their 720p proxy instead of failing.
    pub proxies_for_offline: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            format: Format::Video,
            resolution: None,
            frame_rate: None,
            quality: Quality::High,
            encoder: Encoder::Hardware,
            mp3_kbps: 320,
            wav_bits: 24,
            selection_only: false,
            proxies_for_offline: false,
        }
    }
}
pub const AUDIO_KBPS: u32 = 384;

pub fn source_rate(project: &Project) -> FrameRate {
    project
        .clips
        .first()
        .and_then(|c| project.media(c.media_id))
        .and_then(|m| {
            media::probe(&m.original)
                .ok()
                .and_then(|p| p.rate)
                .or(m.source_rate)
        })
        .filter(|r| r.valid())
        .unwrap_or_default()
}
pub fn output_rate(project: &Project, settings: &Settings) -> FrameRate {
    settings
        .frame_rate
        .filter(|r| r.valid())
        .unwrap_or_else(|| source_rate(project))
}
pub fn offline_for(project: &Project, format: Format) -> Vec<String> {
    let used: HashSet<_> = project
        .clips
        .iter()
        .map(|c| c.media_id)
        .chain(
            project
                .tracks
                .items
                .iter()
                .filter(|i| i.kind == crate::tracks::Kind::Audio)
                .filter_map(|i| i.media),
        )
        .collect();
    let picture = if format == Format::Video {
        picture_sources(project)
    } else {
        HashSet::new()
    };
    project
        .media
        .iter()
        .filter(|m| {
            !m.original.is_file()
                && (picture.contains(&m.id)
                    || used.contains(&m.id) && m.has_audio && !voice::source_ready(m))
        })
        .map(|m| m.name.clone())
        .collect()
}

/// Canonical paths plus inode identity cover symlinks, case aliases and hard links.
pub fn protect_sources(project: &Project, out: &Path) -> Result<(), String> {
    fn same(a: &Path, b: &Path) -> bool {
        if a == b {
            return true;
        }
        if let (Ok(a), Ok(b)) = (a.canonicalize(), b.canonicalize()) {
            if a == b {
                return true;
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if let (Ok(a), Ok(b)) = (fs::metadata(a), fs::metadata(b)) {
                return a.dev() == b.dev() && a.ino() == b.ino();
            }
        }
        false
    }
    for m in &project.media {
        for path in [
            &m.original,
            &m.proxy,
            &voice::source_path(m),
            &voice::path(m),
        ] {
            if same(path, out) {
                return Err("Choose a different filename: this destination is a source or cached media file used by the project.".into());
            }
        }
    }
    Ok(())
}

/// The clips to export, in timeline order. A crossfade survives only between two exported
/// neighbors; other transitions stay with their clip.
pub fn timeline(project: &Project, selection: Option<&HashSet<u64>>) -> Project {
    let mut p = project.clone();
    if let Some(ids) = selection {
        let keep: Vec<bool> = p.clips.iter().map(|c| ids.contains(&c.id)).collect();
        for i in 0..p.clips.len() {
            if keep[i] && !keep.get(i + 1).copied().unwrap_or(false) {
                p.clips[i].transitions.crossfade = 0;
            }
        }
        let mut cursor = 0;
        let ranges = p
            .clips
            .iter()
            .zip(&keep)
            .filter_map(|(c, k)| {
                let start = cursor;
                cursor += c.duration;
                k.then_some((start, cursor))
            })
            .collect::<Vec<_>>();
        let mut continuous: Vec<(i64, i64)> = Vec::new();
        for (a, b) in ranges {
            match continuous.last_mut() {
                Some((_, end)) if *end == a => *end = b,
                _ => continuous.push((a, b)),
            }
        }
        p.tracks = project.tracks.extract(&continuous);
        for item in &mut p.tracks.items {
            item.id = p.next_id;
            p.next_id += 1;
        }
        p.clips = p
            .clips
            .into_iter()
            .zip(keep)
            .filter_map(|(c, k)| k.then_some(c))
            .collect();
        transitions::reconcile(&mut p);
    }
    p
}

/// Names of used videos whose original file is not reachable (e.g. the drive is disconnected).
pub fn offline(project: &Project) -> Vec<String> {
    offline_for(project, Format::Video)
}
fn picture_sources(project: &Project) -> HashSet<u64> {
    project
        .clips
        .iter()
        .map(|c| c.media_id)
        .chain(
            project
                .tracks
                .items
                .iter()
                .filter(|i| i.kind == crate::tracks::Kind::Broll)
                .filter_map(|i| i.media),
        )
        .collect()
}

/// Full-resolution frame size: the first clip's source size in the project's shape.
pub fn source_size(project: &Project) -> Option<(u32, u32)> {
    first_source_size(project).map(|size| project.frame_size(size))
}
/// Frame size of the first clip's source, in the same orientation as its proxy.
fn first_source_size(project: &Project) -> Option<(u32, u32)> {
    // The first clip with a picture: audio files on the main track show black.
    let media = project
        .clips
        .iter()
        .filter_map(|c| project.media(c.media_id))
        .find(|m| !m.audio_only())?;
    let (pw, ph) = (media.width, media.height);
    let size = if media.is_image() {
        media::image_size(&media.original).map(|(width, height)| media::Probe {
            seconds: 0.0,
            width,
            height,
            audio: false,
            hdr: None,
            audio_track: None,
            rate: None,
        })
    } else {
        media::probe(&media.original)
    };
    match size {
        Ok(probe) => {
            let (w, h) = (probe.width, probe.height);
            Some(if (w >= h) == (pw >= ph) {
                (w, h)
            } else {
                (h, w)
            })
        }
        Err(_) => Some((pw, ph)),
    }
}

/// Output size for a short side of `resolution` pixels, keeping the source aspect ratio.
pub fn output_size(source: (u32, u32), resolution: Option<u32>) -> (u32, u32) {
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    let (w, h) = (source.0 as f64, source.1 as f64);
    match resolution {
        None => (even(w), even(h)),
        Some(short) => {
            let scale = short as f64 / w.min(h);
            (even(w * scale), even(h * scale))
        }
    }
}

/// Video bitrate in kbps: YouTube's SDR recommendation for the size at 24–30 fps, scaled by quality.
pub fn video_kbps(size: (u32, u32), quality: Quality) -> u32 {
    let short = size.0.min(size.1);
    let base = match short {
        s if s >= 2160 => 40_000.0,
        s if s >= 1440 => 16_000.0,
        s if s >= 1080 => 8_000.0,
        s if s >= 720 => 5_000.0,
        _ => 2_500.0,
    };
    let factor = match quality {
        Quality::High => 1.5,
        Quality::Standard => 1.0,
        Quality::Smaller => 0.6,
    };
    (base * factor) as u32
}

pub fn target_kbps(size: (u32, u32), quality: Quality, rate: FrameRate) -> u32 {
    let base = video_kbps(size, quality);
    if rate.value() > 30.1 {
        base * 3 / 2
    } else {
        base
    }
}

/// Approximate file size in bytes.
pub fn estimate_bytes(project: &Project, settings: &Settings, size: (u32, u32)) -> u64 {
    let secs = seconds(project.duration());
    let bits_per_second = match settings.format {
        Format::Video => {
            (target_kbps(size, settings.quality, output_rate(project, settings)) + AUDIO_KBPS)
                as f64
                * 1000.0
        }
        Format::Mp3 => settings.mp3_kbps as f64 * 1000.0,
        Format::Wav => 48_000.0 * 2.0 * settings.wav_bits as f64,
    };
    (secs * bits_per_second / 8.0) as u64
}

fn encoder_args(settings: &Settings, size: (u32, u32), rate: FrameRate) -> Vec<String> {
    let kbps = target_kbps(size, settings.quality, rate);
    let mut args: Vec<String> = match settings.encoder {
        Encoder::Hardware => vec![
            "-c:v".into(),
            "h264_videotoolbox".into(),
            "-profile:v".into(),
            "high".into(),
            "-b:v".into(),
            format!("{kbps}k"),
            "-maxrate".into(),
            format!("{}k", kbps * 3 / 2),
            "-bufsize".into(),
            format!("{}k", kbps * 2),
            "-allow_sw".into(),
            "1".into(),
        ],
        Encoder::X264 => vec![
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "slow".into(),
            "-profile:v".into(),
            "high".into(),
            "-crf".into(),
            match settings.quality {
                Quality::High => "17",
                Quality::Standard => "20",
                Quality::Smaller => "23",
            }
            .into(),
            "-maxrate".into(),
            format!("{}k", kbps * 2),
            "-bufsize".into(),
            format!("{}k", kbps * 4),
            "-bf".into(),
            "2".into(),
            "-x264-params".into(),
            "open-gop=0".into(),
        ],
    };
    // YouTube: closed GOP of half the frame rate, progressive 4:2:0, Rec.709, fast start.
    args.extend(
        [
            "-g",
            &((rate.value() / 2.0).round() as u32).max(1).to_string(),
            "-vf",
            "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_range",
            "tv",
            "-c:a",
            "aac",
            "-b:a",
            &format!("{AUDIO_KBPS}k"),
            "-ar",
            "48000",
            "-ac",
            "2",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ]
        .map(String::from),
    );
    args
}

/// Renders `project` (already narrowed by [`timeline`]) to `out`.
pub fn run(
    project: &Project,
    settings: &Settings,
    out: &Path,
    control: &JobControl,
) -> Result<(), String> {
    protect_sources(project, out)?;
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    let mut project = project.clone();
    if project.clips.is_empty() {
        return Err("Nothing to export.".into());
    }
    let missing = offline_for(&project, settings.format);
    if !missing.is_empty() && (!settings.proxies_for_offline || settings.format != Format::Video) {
        return Err(format!("The original of {} is offline. Reconnect its drive, or allow video proxies if lossless audio is already cached.",missing.join(", ")));
    }
    // Resolve the source rate before substituting any offline video with a proxy.
    let mut settings = settings.clone();
    settings.frame_rate = Some(output_rate(&project, &settings));
    // Main clips and the optional tracks' items, each with its own effects.
    let clips = project.all_clips();
    let used: HashSet<_> = clips.iter().map(|c| c.media_id).collect();
    for m in project
        .media
        .iter()
        .filter(|m| used.contains(&m.id) && m.has_audio)
    {
        voice::prepare_source(m, control)?;
        if clips
            .iter()
            .any(|c| c.media_id == m.id && voice::wanted(&c.effects))
        {
            voice::build(m, control)?;
        }
    }
    // Stabilized videos need their motion analysis (made from the proxy, so offline is fine).
    for m in project.media.iter().filter(|m| {
        used.contains(&m.id)
            && clips
                .iter()
                .any(|c| c.media_id == m.id && c.effects.stabilize != crate::stabilize::Level::Off)
    }) {
        crate::stabilize::analyze(m, control)?;
    }
    // Normalized clips need their loudness for the current settings.
    for clip in &clips {
        if let Some(m) = project.media(clip.media_id) {
            if crate::loudness::wanted(m, clip) {
                crate::loudness::measure(m, clip, control)?;
            }
        }
    }
    if settings.proxies_for_offline {
        for m in &mut project.media {
            if !m.original.is_file() {
                m.original = m.proxy.clone();
            }
        }
    }
    // Private directories: concurrent app instances never remove one another's work.
    let work = crate::jobs::Scratch::new(&media::cache_dir(), "export")?;
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let destination = crate::jobs::Scratch::new(parent, ".minicut-export")?;
    let part = destination
        .0
        .join(format!("result.{}", settings.format.extension()));
    render(&project, &settings, &part, &work.0, control)?;
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    protect_sources(&project, out)?;
    fs::rename(&part, out).map_err(|e| e.to_string())
}

fn progress(control: &JobControl, label: &str, value: f32, detail: String) {
    *control.progress.lock().unwrap() = (label.into(), value.clamp(0.0, 1.0));
    *control.detail.lock().unwrap() = detail;
}

fn render(
    project: &Project,
    settings: &Settings,
    part: &Path,
    work: &Path,
    control: &JobControl,
) -> Result<(), String> {
    let total = project.duration();
    let rate = settings.frame_rate.unwrap_or_default();
    let total_frames = rate.frame_at(total);
    let video = settings.format == Format::Video;
    let audio_share = if video { 0.1 } else { 0.9 };
    // 1. Sound for the whole range, span by span, from the originals.
    let audio = work.join("audio.f32");
    let mut file = fs::File::create(&audio).map_err(|e| e.to_string())?;
    let mut cursor = 0;
    while cursor < total {
        let mut plan = Plan::at(project, cursor).ok_or("Nothing to export at this position.")?;
        plan.export = true;
        let mut command = plan.audio_command();
        let samples = capture_audio(
            &mut command,
            plan.mixer(),
            control,
            &mut file,
            "Could not render the audio.",
        )?;
        if samples != plan.remaining() as u64 * 1600 * 2 {
            return Err("Audio rendering ended early. Is the original complete?".into());
        }
        cursor = plan.end;
        progress(
            control,
            "Exporting audio",
            audio_share * cursor as f32 / total as f32,
            String::new(),
        );
    }
    drop(file);
    let log = work.join("encode.log");
    let raw_audio = ["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"];
    if !video {
        let mut command = Command::new(tool("ffmpeg"));
        command
            .args(["-v", "error", "-nostdin", "-y"])
            .args(raw_audio)
            .arg(&audio);
        match settings.format {
            Format::Mp3 => command.args([
                "-c:a",
                "libmp3lame",
                "-b:a",
                &format!("{}k", settings.mp3_kbps),
                "-f",
                "mp3",
            ]),
            _ if settings.wav_bits == 16 => command.args([
                "-af",
                "aresample=dither_method=triangular",
                "-c:a",
                "pcm_s16le",
                "-f",
                "wav",
            ]),
            _ => command.args(["-c:a", "pcm_s24le", "-f", "wav"]),
        };
        progress(control, "Encoding audio", audio_share, String::new());
        return finish(command.arg(part), control, &log);
    }
    // 2. Picture: one span at a time into a single encoder that also muxes the sound.
    let size = output_size(
        source_size(project).ok_or("Nothing to export.")?,
        settings.resolution,
    );
    let mut command = Command::new(tool("ffmpeg"));
    command
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24"])
        .args(["-s", &format!("{}x{}", size.0, size.1)])
        .args(["-framerate", &rate.ffmpeg(), "-i", "pipe:0"])
        .args(raw_audio)
        .arg(&audio)
        .args(["-map", "0:v:0", "-map", "1:a:0"])
        .args(encoder_args(settings, size, rate))
        .arg(part)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).map_err(|e| e.to_string())?);
    let mut encoder = command.spawn().map_err(|e| e.to_string())?;
    let mut sink = encoder.stdin.take().ok_or("Cannot start the encoder.")?;
    *control.process.0.lock().unwrap() = Some(encoder);
    if control.is_cancelled() {
        control.process.kill();
    }
    let frame = size.0 as usize * size.1 as usize * 3;
    let mut done = 0;
    let mut cursor = 0;
    let streamed = (|| -> Result<(), String> {
        while cursor < total {
            let mut plan =
                Plan::at(project, cursor).ok_or("Nothing to export at this position.")?;
            plan.export = true;
            (plan.width, plan.height) = (size.0 as usize, size.1 as usize);
            let first = rate.frame_at(plan.start);
            let frames = rate.frame_at(plan.end) - first;
            let offset = rate.tick_at(first) - plan.start as f64;
            if frames == 0 {
                cursor = plan.end;
                continue;
            }
            let slots: Vec<ProcessSlot> =
                plan.inputs.iter().map(|_| ProcessSlot::default()).collect();
            let decoded = (|| -> Result<(), String> {
                let mut readers = Vec::new();
                for (mut decoder, slot) in plan
                    .video_commands_at(frames, rate, offset)?
                    .into_iter()
                    .zip(&slots)
                {
                    let mut child = decoder
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                        .map_err(|e| e.to_string())?;
                    readers.push(child.stdout.take().ok_or("Cannot read the video.")?);
                    *slot.0.lock().unwrap() = Some(child);
                    control.track(slot);
                }
                let mut second = vec![0u8; if readers.len() == 2 { frame } else { 0 }];
                for index in 0..frames {
                    if control.is_cancelled() {
                        return Err("Cancelled".into());
                    }
                    let mut rgb = vec![0u8; frame];
                    readers[0]
                        .read_exact(&mut rgb)
                        .map_err(|_| "Video decoding ended early. Is the original complete?")?;
                    if readers.len() == 2 {
                        readers[1]
                            .read_exact(&mut second)
                            .map_err(|_| "Transition decoding ended early.")?;
                    }
                    plan.compose_at(
                        offset + rate.tick_at(index),
                        &mut rgb,
                        (readers.len() == 2).then_some(&second[..]),
                    );
                    sink.write_all(&rgb).map_err(|_| "The encoder stopped.")?;
                    done += 1;
                    if done % 15 == 0 {
                        progress(
                            control,
                            "Exporting video",
                            audio_share + (1.0 - audio_share) * done as f32 / total_frames as f32,
                            format!(
                                "{} / {}",
                                (done as f64 / rate.value()) as u32,
                                seconds(total) as u32
                            ),
                        );
                    }
                }
                Ok(())
            })();
            for slot in &slots {
                slot.kill();
                slot.reap();
            }
            decoded?;
            cursor = plan.end;
        }
        Ok(())
    })();
    drop(sink);
    if streamed.is_err() {
        control.process.kill();
    }
    let encoded = control.process.reap();
    if streamed
        .as_ref()
        .is_err_and(|e| e == "The encoder stopped.")
    {
        return Err(format!(
            "{} Try x264 in Export if Apple hardware is unavailable.",
            encoder_error(&log)
        ));
    }
    streamed?;
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    if !encoded {
        return Err(encoder_error(&log));
    }
    Ok(())
}

/// Runs a span's audio `command` through its `mixer`, appending the heard stereo to `file`;
/// returns the samples written.
fn capture_audio(
    command: &mut Command,
    mut mixer: crate::dynamics::Mixer,
    control: &JobControl,
    file: &mut fs::File,
    failure: &str,
) -> Result<u64, String> {
    use std::io::{Read, Write};
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or(failure)?;
    *control.process.0.lock().unwrap() = Some(child);
    if control.is_cancelled() {
        control.process.kill();
    }
    let frame = mixer.channels() * 4;
    let (mut bytes, mut carry, mut heard) = (vec![0u8; 1 << 16], Vec::new(), Vec::new());
    let mut written = 0u64;
    let mut failed = false;
    loop {
        let n = match out.read(&mut bytes) {
            Ok(n) => n,
            Err(_) => {
                failed = true;
                0
            }
        };
        if n == 0 {
            break;
        }
        carry.extend_from_slice(&bytes[..n]);
        let whole = carry.len() - carry.len() % frame;
        let input: Vec<f32> = carry[..whole]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        carry.drain(..whole);
        heard.clear();
        mixer.process(&input, &mut heard, None);
        let raw: Vec<u8> = heard.iter().flat_map(|v| v.to_le_bytes()).collect();
        if file.write_all(&raw).is_err() {
            failed = true;
            control.process.kill();
            break;
        }
        written += heard.len() as u64;
    }
    let success = control.process.reap();
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    if success && !failed {
        Ok(written)
    } else {
        Err(failure.into())
    }
}

fn finish(command: &mut Command, control: &JobControl, log: &Path) -> Result<(), String> {
    let child = command
        .stdout(Stdio::null())
        .stderr(fs::File::create(log).map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| e.to_string())?;
    *control.process.0.lock().unwrap() = Some(child);
    if control.is_cancelled() {
        control.process.kill();
    }
    let success = control.process.reap();
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    if success {
        Ok(())
    } else {
        Err(encoder_error(log))
    }
}

fn encoder_error(log: &Path) -> String {
    let text = fs::read_to_string(log).unwrap_or_default();
    match text.lines().find(|l| !l.trim().is_empty()) {
        Some(line) => format!("Export failed: {}", line.trim()),
        None => "Export failed while encoding.".into(),
    }
}

/// Suggested file name for an export.
pub fn file_name(project_path: Option<&Path>, format: Format) -> PathBuf {
    let stem = project_path
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "MiniCut export".into());
    PathBuf::from(format!("{stem}.{}", format.extension()))
}
