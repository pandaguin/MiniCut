//! Normalize: each clip's loudness is measured once in the background, after noise reduction,
//! EQ and compressor, and cached by those settings. The gain then follows the chosen target.
use crate::{
    dynamics::{self, Compressor, Loudness, Measurement},
    media::{tool, JobControl},
    model::{seconds, Clip, Effects, Media},
};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
};

fn file() -> PathBuf {
    crate::media::cache_dir().join("loudness-v1.json")
}
fn cache() -> &'static Mutex<HashMap<String, Measurement>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Measurement>>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(
            fs::read(file())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default(),
        )
    })
}

/// Everything that shapes the measured sound. Volume, limiter and fades come later.
pub fn key(media: &Media, clip: &Clip) -> String {
    let e = &clip.effects;
    let text = format!(
        "{}|{}|{}|{}|{}|{:?}|{}|{:?}|{}|{}",
        media.proxy.display(),
        media.duration,
        clip.source_in,
        clip.source_ticks(clip.duration),
        e.eq_on,
        e.equalizer,
        if crate::voice::wanted(e) {
            e.noise_reduction
        } else {
            0.0
        },
        e.compressor_profile,
        e.compressor,
        e.compressor_amount
    );
    // FNV-1a: stable across runs, unlike the standard hasher.
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The latest measurement used for each clip, so a clip keeps its level while its new
/// settings are measured.
fn latest() -> &'static Mutex<HashMap<u64, Measurement>> {
    static LATEST: OnceLock<Mutex<HashMap<u64, Measurement>>> = OnceLock::new();
    LATEST.get_or_init(Default::default)
}

pub fn measured(media: &Media, clip: &Clip) -> Option<Measurement> {
    let m = cache().lock().unwrap().get(&key(media, clip)).copied();
    if let Some(m) = m {
        latest().lock().unwrap().insert(clip.id, m);
    }
    m
}

/// Clips that normalize but have no measurement for their current settings.
pub fn wanted(media: &Media, clip: &Clip) -> bool {
    clip.effects.normalize && media.has_audio && !clip.still && measured(media, clip).is_none()
}

/// Normalize gain in dB for this clip now (zero until measured).
pub fn gain(media: &Media, clip: &Clip) -> f32 {
    if !clip.effects.normalize {
        return 0.0;
    }
    measured(media, clip)
        .or_else(|| latest().lock().unwrap().get(&clip.id).copied())
        .and_then(|m| clip.effects.loudness_target.gain(&m))
        .unwrap_or(0.0)
}

pub fn compressor(effects: &Effects) -> Option<Compressor> {
    effects
        .compressor
        .then(|| Compressor::new(effects.compressor_profile, effects.compressor_amount))
}

/// Measures the clip and caches the result.
pub fn measure(media: &Media, clip: &Clip, control: &JobControl) -> Result<Measurement, String> {
    let key = key(media, clip);
    crate::voice::prepare_source(media, control)?;
    if crate::voice::wanted(&clip.effects) {
        crate::voice::build(media, control)?;
    }
    let mut command = Command::new(tool("ffmpeg"));
    command.args(["-v", "error", "-nostdin"]);
    let source = crate::voice::add_source(
        &mut command,
        media,
        &clip.effects,
        seconds(clip.source_in),
        &mut 0,
        false,
    );
    // The sound is measured at its own speed: tempo changes leave loudness as it is.
    let frames = clip.source_ticks(clip.duration) as u64 * 1600;
    let filter = format!(
        "{source},atrim=end_sample={frames},{}[out]",
        clip.effects.audio_filter()
    );
    let mut child = command
        .args(["-vn", "-sn", "-dn", "-filter_complex", &filter])
        .args([
            "-map", "[out]", "-ac", "2", "-ar", "48000", "-f", "f32le", "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("Cannot measure audio.")?;
    *control.process.0.lock().unwrap() = Some(child);
    if control.is_cancelled() {
        control.process.kill();
    }
    let mut compressor = compressor(&clip.effects);
    let mut meter = Loudness::new(true);
    let mut bytes = vec![0u8; 1 << 16];
    let mut carry = Vec::new();
    let mut done = 0u64;
    loop {
        let n = out.read(&mut bytes).unwrap_or(0);
        if n == 0 || control.is_cancelled() {
            break;
        }
        carry.extend_from_slice(&bytes[..n]);
        let whole = carry.len() - carry.len() % 8;
        for frame in carry[..whole].as_chunks::<8>().0 {
            let l = f32::from_le_bytes(frame[..4].try_into().unwrap());
            let r = f32::from_le_bytes(frame[4..].try_into().unwrap());
            let g = compressor.as_mut().map_or(1.0, |c| c.process(l, r));
            meter.process(l * g, r * g);
        }
        carry.drain(..whole);
        done += whole as u64 / 8;
        *control.progress.lock().unwrap() = (
            "Measuring loudness".into(),
            (done as f32 / frames.max(1) as f32).min(1.0),
        );
    }
    let success = control.process.reap();
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    if !success {
        return Err("Could not measure this clip’s audio.".into());
    }
    let loudness = meter.integrated();
    let peak = dynamics::db(meter.peak);
    let m = Measurement {
        loudness: loudness.is_finite().then_some(loudness),
        peak: (peak > -90.0).then_some(peak),
    };
    let mut cache = cache().lock().unwrap();
    cache.insert(key, m);
    if let Ok(bytes) = serde_json::to_vec(&*cache) {
        let path = file();
        let _ = fs::create_dir_all(crate::media::cache_dir());
        let temporary = path.with_extension("tmp");
        if fs::write(&temporary, bytes).is_ok() {
            let _ = fs::rename(temporary, path);
        }
    }
    Ok(m)
}
