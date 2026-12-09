//! Noise reduction with DeepFilterNet3.
//!
//! Each video's lossless source audio is cleaned once, in the background, into a cached FLAC next to
//! the proxy. Playback and measurement then blend original and cleaned audio per clip; the
//! Noise reduction amount only sets that blend, so it applies instantly and never restarts a
//! filter at cuts. Until a cleaned copy exists, clips play their original audio.
use crate::{
    media::{tool as ffmpeg_tool, JobControl, ProcessSlot},
    model::{Effects, Media},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const FILE: &str = "voice-source-dfn3-v2.flac";
const SOURCE: &str = "source-audio-f32-v1.wv";

/// Cleaned copy of the media's lossless source audio (may not exist yet).
pub fn path(media: &Media) -> PathBuf {
    cache_file(media, FILE)
}
pub fn ready(media: &Media) -> bool {
    media.has_audio && path(media).is_file()
}
/// Whether this clip asks for noise reduction at all.
pub fn wanted(effects: &Effects) -> bool {
    effects.noise_reduction > 0.001
}
/// Share of the original signal for a Noise reduction amount: 0 keeps the original, 1 leaves
/// the original 36 dB down (DeepFilterNet's own attenuation limit works the same way).
pub fn original_weight(amount: f32) -> f64 {
    if amount <= 0.001 {
        1.0
    } else {
        10f64.powf(-1.8 * amount.clamp(0.0, 1.0) as f64)
    }
}

/// The bundled `deep-filter` tool: inside the app bundle, then `MINICUT_DEEPFILTER`, then the
/// build cache used during development.
pub fn tool() -> PathBuf {
    if let Ok(path) = std::env::var("MINICUT_DEEPFILTER") {
        return path.into();
    }
    if let Some(bundled) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("deep-filter")))
        .filter(|p| p.is_file())
    {
        return bundled;
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join(".build/deps/deep-filter-0.5.6-aarch64-apple-darwin")
}

/// Lossless 32-bit float WavPack cache, aligned to the same 48 kHz timeline as the proxy.
pub fn source_path(media: &Media) -> PathBuf {
    if media.audio_only() {
        return media.proxy.clone();
    }
    cache_file(media, SOURCE)
}
fn cache_file(media: &Media, name: &str) -> PathBuf {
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
    media.proxy.with_file_name(format!(
        "{}-{}.{}",
        Path::new(name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy(),
        &key[..16],
        Path::new(name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
    ))
}
pub fn source_ready(media: &Media) -> bool {
    source_path(media).is_file()
}

/// Decode from the original only. A missing original is never silently replaced by its proxy.
pub fn prepare_source(media: &Media, control: &JobControl) -> Result<PathBuf, String> {
    let target = source_path(media);
    crate::jobs::prepare(&target, control, || {
        if target.is_file() {
            return Ok(target.clone());
        }
        if !media.original.is_file() {
            return Err(format!(
                "{} is offline. Reconnect its drive to prepare lossless audio.",
                media.name
            ));
        }
        *control.progress.lock().unwrap() = ("Preparing lossless audio".into(), -1.0);
        let work = crate::jobs::Scratch::new(
            target.parent().ok_or("Invalid audio cache path")?,
            "audio.part",
        )?;
        let part = work.0.join(SOURCE);
        run(
            Command::new(ffmpeg_tool("ffmpeg"))
                .args(["-v", "error", "-nostdin", "-y", "-i"])
                .arg(&media.original)
                .args([
                    "-map",
                    &format!("0:{}", media.audio_spec()),
                    "-vn",
                    "-sn",
                    "-dn",
                    "-ac",
                    "2",
                    "-ar",
                    "48000",
                    "-af",
                    // Even blocks: WavPack refuses a first block under 128 samples, which an
                    // MP3 resampled to 48 kHz can start with. Regrouping keeps every sample.
                    "aresample=48000:async=1:first_pts=0,asetnsamples=n=4800:p=0",
                    "-c:a",
                    "wavpack",
                    "-sample_fmt",
                    "fltp",
                ])
                .arg(&part),
            control,
            "Could not prepare lossless source audio.",
        )?;
        if control.is_cancelled() {
            return Err("Cancelled".into());
        }
        fs::rename(part, &target).map_err(|e| e.to_string())?;
        Ok(target.clone())
    })
}

/// Playback uses the lossless cache when available. Export/measurement prepare it first.
pub fn add_source(
    command: &mut Command,
    media: &Media,
    effects: &Effects,
    start: f64,
    next: &mut usize,
    original: bool,
) -> String {
    let format = "asetpts=PTS-STARTPTS,aresample=48000,aformat=channel_layouts=stereo";
    let mut input = |command: &mut Command, file: &Path| {
        command
            .args(["-threads", "1", "-ss", &format!("{start:.9}")])
            .arg("-i")
            .arg(file);
        *next += 1;
        *next - 1
    };
    let lossless = source_path(media);
    // The lossless copy and the proxy hold one sound track; the original may hold several.
    let (source, track) = if lossless.is_file() {
        (&lossless, "a:0".to_string())
    } else if original {
        (&media.original, media.audio_spec())
    } else {
        (&media.proxy, "a:0".to_string())
    };
    let original = input(command, source);
    if !(wanted(effects) && ready(media)) {
        return format!("[{original}:{track}]{format}");
    }
    let cleaned = input(command, &path(media));
    let w = original_weight(effects.noise_reduction);
    format!(
        "[{original}:{track}]{format}[src{original}];[{cleaned}:a]{format}[cln{original}];\
         [src{original}][cln{original}]amix=inputs=2:weights='{w:.6} {:.6}':normalize=0:duration=first",
        1.0 - w
    )
}

/// Frames per processed chunk. One pass over a whole video peaks near 2 GB for 27 minutes;
/// bounded chunks keep decoded audio and model memory independent of recording length.
const CHUNK: usize = 90 * 48000;
/// Audio before each chunk that only warms up the model's recurrent state. Its state settles
/// slowly; 10 s keeps chunked output within about -30 dB (peak) of one uninterrupted pass.
const WARMUP: usize = 10 * 48000;
/// Audio after each chunk; the tool's output ends 1440 frames early (lookahead).
const TAIL: usize = 4800;
/// Seam crossfade between chunks.
const FADE: usize = 2400;

/// Makes the cleaned copy once. Callers share preparation; speed depends on the machine.
pub fn build(media: &Media, control: &JobControl) -> Result<PathBuf, String> {
    let target = path(media);
    crate::jobs::prepare(&target, control, || {
        if target.is_file() || !media.has_audio {
            return Ok(target.clone());
        }
        let tool = tool();
        if !tool.is_file() {
            return Err(
                "Voice cleanup is unavailable: the bundled deep-filter tool is missing.".into(),
            );
        }
        let source = prepare_source(media, control)?;
        let work = crate::jobs::Scratch::new(
            target.parent().ok_or("Invalid audio cache path")?,
            "voice.part",
        )?;
        fs::create_dir(work.0.join("out")).map_err(|e| e.to_string())?;
        let encoder = ProcessSlot::default();
        let result = clean(&source, control, &tool, &work.0, &encoder, &target);
        encoder.kill();
        encoder.reap();
        result.map(|()| target.clone())
    })
}

fn clean(
    source_audio: &Path,
    control: &JobControl,
    tool: &Path,
    work: &Path,
    encoder: &ProcessSlot,
    target: &Path,
) -> Result<(), String> {
    let raw = work.join("audio.raw");
    run(
        Command::new(ffmpeg_tool("ffmpeg"))
            .args(["-v", "error", "-nostdin", "-y", "-i"])
            .arg(source_audio)
            .args([
                "-vn", "-sn", "-dn", "-map", "0:a:0", "-ac", "2", "-ar", "48000",
            ])
            .args(["-f", "f32le"])
            .arg(&raw),
        control,
        "Could not read this video’s audio.",
    )?;
    let total = (fs::metadata(&raw).map_err(|e| e.to_string())?.len() / 8) as usize;
    if total == 0 {
        return Err("This video has no readable audio.".into());
    }
    let part = work.join(FILE);
    let mut child = Command::new(ffmpeg_tool("ffmpeg"))
        .args([
            "-v", "error", "-nostdin", "-y", "-f", "s16le", "-ar", "48000", "-ac", "2",
        ])
        .args(["-i", "pipe:0", "-c:a", "flac"])
        .arg(&part)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut sink = child
        .stdin
        .take()
        .ok_or("Cannot store the cleaned audio.")?;
    *encoder.0.lock().unwrap() = Some(child);
    control.track(encoder);
    let mut source = fs::File::open(&raw).map_err(|e| e.to_string())?;
    let mut joiner = Joiner::default();
    let chunks = total.div_ceil(CHUNK);
    for index in 0..chunks {
        let (start, end) = (index * CHUNK, ((index + 1) * CHUNK).min(total));
        let from = start.saturating_sub(WARMUP);
        let to = (end + TAIL).min(total);
        let mut samples = vec![0f32; (to - from + if to == total { TAIL } else { 0 }) * 2];
        source
            .seek(SeekFrom::Start(from as u64 * 8))
            .map_err(|e| e.to_string())?;
        let mut bytes = vec![0u8; (to - from) * 8];
        source.read_exact(&mut bytes).map_err(|e| e.to_string())?;
        for (sample, b) in samples.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *sample = f32::from_le_bytes(*b);
        }
        let input = work.join("chunk.wav");
        write_float_wav(&input, &samples)?;
        // -D compensates the model's lookahead, keeping the result sample-aligned.
        run(
            Command::new(tool)
                .arg("-D")
                .arg("-o")
                .arg(work.join("out"))
                .arg(&input),
            control,
            "Noise reduction failed while cleaning this video’s audio.",
        )?;
        let cleaned = read_wav(&work.join("out/chunk.wav"))?;
        let ready = joiner.push(&cleaned, from, start, end, index + 1 == chunks)?;
        let bytes: Vec<u8> = ready.iter().flat_map(|s| s.to_le_bytes()).collect();
        sink.write_all(&bytes)
            .map_err(|_| "Could not store the cleaned audio.")?;
        *control.progress.lock().unwrap() =
            ("Noise reduction".into(), (index + 1) as f32 / chunks as f32);
    }
    drop(sink);
    if !encoder.reap() || joiner.written != total {
        return Err("Could not store the cleaned audio.".into());
    }
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    fs::rename(&part, target).map_err(|e| e.to_string())
}

/// Stitches chunk outputs into one stream with a linear crossfade at each seam.
#[derive(Default)]
struct Joiner {
    /// Interleaved stereo frames of the previous chunk awaiting the seam fade.
    held: Vec<i16>,
    written: usize,
}
impl Joiner {
    /// `cleaned` starts at frame `from`; returns frames ready to write for `start..end`.
    fn push(
        &mut self,
        cleaned: &[i16],
        from: usize,
        start: usize,
        end: usize,
        last: bool,
    ) -> Result<Vec<i16>, String> {
        let begin = if self.held.is_empty() {
            start
        } else {
            start - self.held.len() / 2
        };
        if begin < from || (end - from) * 2 > cleaned.len() {
            return Err("Noise reduction returned an unexpected length.".into());
        }
        let frame = |t: usize| &cleaned[(t - from) * 2..(t - from) * 2 + 2];
        let mut out = Vec::with_capacity((end - begin) * 2);
        let fade = self.held.len() / 2;
        for (i, t) in (begin..start).enumerate() {
            let k = (i as f32 + 0.5) / fade as f32;
            for c in 0..2 {
                let mixed = self.held[i * 2 + c] as f32 * (1.0 - k) + frame(t)[c] as f32 * k;
                out.push(mixed.round().clamp(-32768.0, 32767.0) as i16);
            }
        }
        let keep = if last {
            end
        } else {
            end - FADE.min(end - start)
        };
        for t in start..keep {
            out.extend_from_slice(frame(t));
        }
        self.held = (keep..end).flat_map(|t| frame(t).to_vec()).collect();
        self.written += out.len() / 2;
        Ok(out)
    }
}

// DeepFilterNet accepts float input but its pinned CLI emits 16-bit PCM. Preserve that
// output losslessly; do not quantize the source before inference.
fn write_float_wav(path: &Path, samples: &[f32]) -> Result<(), String> {
    let data = (samples.len() * 4) as u32;
    let mut bytes = Vec::with_capacity(44 + data as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 0x0002_0003, 48000, 384000, 0x0020_0008] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
fn write_wav(path: &Path, samples: &[i16]) -> Result<(), String> {
    let data = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + data as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 0x0002_0001, 48000, 192000, 0x0010_0004] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    fs::write(path, bytes).map_err(|e| e.to_string())
}

/// Reads 16-bit stereo 48 kHz PCM, the format `deep-filter` writes for such input.
fn read_wav(path: &Path) -> Result<Vec<i16>, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let bad = || "Noise reduction returned unreadable audio.".to_string();
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad());
    }
    let mut at = 12;
    let mut format = None;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = at + 8;
        match &bytes[at..at + 4] {
            b"fmt " if size >= 16 && body + 16 <= bytes.len() => {
                let field = |o: usize| u16::from_le_bytes([bytes[body + o], bytes[body + o + 1]]);
                let rate = u32::from_le_bytes(bytes[body + 4..body + 8].try_into().unwrap());
                format = Some((field(0), field(2), rate, field(14)));
            }
            b"data" => {
                if format != Some((1, 2, 48000, 16)) {
                    return Err(bad());
                }
                let end = (body + size).min(bytes.len());
                return Ok(bytes[body..end]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| i16::from_le_bytes(*b))
                    .collect());
            }
            _ => {}
        }
        at = body + size + (size & 1);
    }
    Err(bad())
}

fn run(command: &mut Command, control: &JobControl, failure: &str) -> Result<(), String> {
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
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
        Err(failure.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amount_maps_to_a_blend_that_is_off_at_zero_and_strong_at_one() {
        assert_eq!(original_weight(0.0), 1.0);
        assert!((20.0 * original_weight(0.5).log10() + 18.0).abs() < 1e-9);
        assert!((20.0 * original_weight(1.0).log10() + 36.0).abs() < 1e-9);
        assert!(original_weight(0.3) > original_weight(0.47));
    }

    #[test]
    fn chunks_join_back_into_the_exact_stream() {
        // Identity "cleaning": joining chunk outputs must reproduce the input exactly,
        // except inside seam fades, where both sides are identical anyway.
        let total = CHUNK * 2 + 12345;
        let signal: Vec<i16> = (0..total * 2)
            .map(|i| ((i * 7919) % 65536) as i16)
            .collect();
        let mut joiner = Joiner::default();
        let mut joined = Vec::new();
        let chunks = total.div_ceil(CHUNK);
        for index in 0..chunks {
            let (start, end) = (index * CHUNK, ((index + 1) * CHUNK).min(total));
            let from = start.saturating_sub(WARMUP);
            let to = (end + TAIL).min(total);
            // Like the tool: output is 1440 frames shorter than its input.
            let padded = to - from + if to == total { TAIL } else { 0 };
            let mut cleaned = signal[from * 2..to * 2].to_vec();
            cleaned.resize(padded * 2, 0);
            cleaned.truncate((padded - 1440) * 2);
            joined.extend(
                joiner
                    .push(&cleaned, from, start, end, index + 1 == chunks)
                    .unwrap(),
            );
        }
        assert_eq!(joiner.written, total);
        assert_eq!(joined.len(), signal.len());
        let off = joined
            .iter()
            .zip(&signal)
            .filter(|(a, b)| (**a as i32 - **b as i32).abs() > 1)
            .count();
        assert_eq!(off, 0);
    }

    #[test]
    fn wav_round_trip_matches_the_tool_format() {
        let dir = std::env::temp_dir().join(format!("minicut-wav-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        let samples: Vec<i16> = (-500..500).collect();
        write_wav(&path, &samples).unwrap();
        assert_eq!(read_wav(&path).unwrap(), samples);
        let _ = fs::remove_dir_all(dir);
    }
}
