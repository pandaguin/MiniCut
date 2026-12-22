use crate::model::{ticks, Media, Project};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::UNIX_EPOCH,
};

pub fn tool(name: &str) -> PathBuf {
    if let Ok(dir) = std::env::var("MINICUT_FFMPEG_DIR") {
        let path = PathBuf::from(dir).join(name);
        if path.is_file() {
            return path;
        }
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let path = Path::new(dir).join(name);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from(name)
}
pub fn support_dir() -> PathBuf {
    if let Ok(path) = std::env::var("MINICUT_DATA_DIR") {
        return path.into();
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Library/Application Support/MiniCut")
}
pub fn cache_dir() -> PathBuf {
    if let Ok(path) = std::env::var("MINICUT_CACHE_DIR") {
        return path.into();
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Library/Caches/MiniCut/proxies-v1")
}
pub fn check_tools() -> Result<(), String> {
    for name in ["ffmpeg", "ffprobe"] {
        let result = Command::new(tool(name))
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !result.is_ok_and(|s| s.success()) {
            return Err(format!(
                "{name} is unavailable. Install FFmpeg, then reopen MiniCut."
            ));
        }
    }
    Ok(())
}

/// One child per slot. Cancellation closes pipes; worker threads always reap children.
#[derive(Clone, Default)]
pub struct ProcessSlot(pub Arc<Mutex<Option<Child>>>);
impl ProcessSlot {
    pub fn kill(&self) {
        if let Some(child) = self.0.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }
    /// Waits without holding the slot, so `kill` from another thread is never blocked.
    pub fn reap(&self) -> bool {
        loop {
            {
                let mut slot = self.0.lock().unwrap();
                let Some(child) = slot.as_mut() else {
                    return false;
                };
                match child.try_wait() {
                    Ok(None) => {}
                    Ok(Some(status)) => {
                        slot.take();
                        return status.success();
                    }
                    Err(_) => {
                        slot.take();
                        return false;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}
#[derive(Clone, Default)]
pub struct JobControl {
    pub cancelled: Arc<AtomicBool>,
    pub process: ProcessSlot,
    pub progress: Arc<Mutex<(String, f32)>>,
    pub detail: Arc<Mutex<String>>,
    children: Arc<Mutex<Vec<ProcessSlot>>>,
}

#[derive(Clone, Copy)]
enum ProxyMode {
    HardwareDecodeEncode,
    HardwareEncode,
    Software,
}
impl ProxyMode {
    fn label(self) -> &'static str {
        match self {
            Self::HardwareDecodeEncode => "Hardware decode + encode",
            Self::HardwareEncode => "Hardware encode",
            Self::Software => "Software conversion",
        }
    }
    fn log_name(self) -> &'static str {
        match self {
            Self::HardwareDecodeEncode => "decode-encode.log",
            Self::HardwareEncode => "encode.log",
            Self::Software => "software.log",
        }
    }
}

/// `tone_map` is the [`crate::hdr::filter`] for HDR originals; `audio` the stream specifier
/// of the sound track to keep, or `None` when there is none FFmpeg can decode.
fn proxy_command(
    original: &Path,
    mode: ProxyMode,
    tone_map: Option<&str>,
    audio: Option<&str>,
) -> Command {
    let mut command = Command::new(tool("ffmpeg"));
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-y",
        "-threads",
        "4",
    ]);
    if matches!(mode, ProxyMode::HardwareDecodeEncode) {
        // Returning CPU frames preserves FFmpeg's rotation support for phone footage.
        // VideoToolbox does the expensive source decoding; only reduced-rate frames
        // reach the scaler. Unsupported decoders fall back through the modes below.
        command.args(["-hwaccel", "videotoolbox"]);
    }
    let size = "fps=30,scale=w='min(1280,iw)':h='min(720,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2:flags=fast_bilinear";
    let filter = match tone_map {
        Some(tone_map) => format!(
            "{size},{tone_map},scale=out_color_matrix=bt709:out_range=tv,setsar=1,format=yuv420p"
        ),
        None => format!("{size},setsar=1,format=yuv420p"),
    };
    command.arg("-i").arg(original).args(["-map", "0:v:0"]);
    if let Some(audio) = audio {
        command.args(["-map", &format!("0:{audio}")]);
    }
    command
        .args(["-sn", "-dn", "-filter_threads", "2", "-vf"])
        .arg(filter);
    if tone_map.is_some() {
        command.args([
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
        ]);
    }
    if matches!(mode, ProxyMode::Software) {
        command.args([
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "25", "-threads", "2",
        ]);
    } else {
        command.args([
            "-c:v",
            "h264_videotoolbox",
            "-b:v",
            "1800k",
            "-allow_sw",
            "0",
        ]);
    }
    command
}

fn progress_detail(done: f64, duration: f64, speed: Option<f64>) -> String {
    let percent = (done / duration * 100.0).clamp(0.0, 99.0) as u32;
    if let Some(speed) = speed.filter(|s| s.is_finite() && *s > 0.0) {
        let remaining = ((duration - done).max(0.0) / speed).ceil() as u64;
        if remaining >= 60 {
            format!("Proxy {percent}% · ~{}m left", remaining.div_ceil(60))
        } else {
            format!("Proxy {percent}% · ~{remaining}s left")
        }
    } else {
        format!("Proxy {percent}%")
    }
}
impl JobControl {
    pub fn track(&self, process: &ProcessSlot) {
        let mut children = self.children.lock().unwrap();
        children.retain(|p| p.0.lock().unwrap().is_some());
        children.push(process.clone());
        if self.is_cancelled() {
            process.kill();
        }
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.process.kill();
        for process in self.children.lock().unwrap().iter() {
            process.kill();
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

pub struct Probe {
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    pub audio: bool,
    pub hdr: Option<crate::hdr::Transfer>,
    /// The sound track to use, by stream index, when the first audio track cannot be decoded.
    pub audio_track: Option<u32>,
    pub rate: Option<crate::rate::FrameRate>,
}
/// The first audio track's stream index, and the first one `decodable` accepts: an iPhone's
/// spatial audio (APAC) track may come before its stereo AAC one, and FFmpeg has no APAC
/// decoder.
pub fn sound_track(
    streams: &[Value],
    decodable: impl Fn(&str) -> bool,
) -> (Option<u32>, Option<u32>) {
    let audio: Vec<&Value> = streams
        .iter()
        .filter(|s| s["codec_type"] == "audio")
        .collect();
    let index = |s: &&Value| s["index"].as_u64().map(|i| i as u32);
    let first = audio.first().and_then(index);
    let usable = audio
        .iter()
        .find(|s| decodable(s["codec_name"].as_str().unwrap_or("")))
        .and_then(index);
    (first, usable)
}
/// Whether this FFmpeg can decode `codec`, by `ffmpeg -codecs` (read once).
pub fn can_decode(codec: &str) -> bool {
    static DECODABLE: std::sync::OnceLock<Option<Vec<String>>> = std::sync::OnceLock::new();
    let list = DECODABLE.get_or_init(|| {
        let out = Command::new(tool("ffmpeg"))
            .args(["-hide_banner", "-codecs"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        // Rows look like " DEA.L. aac  AAC (Advanced Audio Coding)" after a "-------" line.
        let rows = text.split_once("-------")?.1;
        Some(
            rows.lines()
                .filter_map(|l| {
                    let mut parts = l.split_whitespace();
                    let flags = parts.next()?;
                    let name = parts.next()?;
                    flags.starts_with('D').then(|| name.to_string())
                })
                .collect(),
        )
    });
    // Without the list, assume it can: FFmpeg's own error is the fallback.
    list.as_ref().is_none_or(|l| l.iter().any(|c| c == codec))
}
pub fn probe(path: &Path) -> Result<Probe, String> {
    let out = Command::new(tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "Could not read {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let json: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let streams = json["streams"]
        .as_array()
        .ok_or("No media streams found.")?;
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .ok_or("This file has no video track.")?;
    let seconds = video["duration"]
        .as_str()
        .or(json["format"]["duration"].as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .ok_or("Could not read the video duration.")?;
    if !seconds.is_finite() || seconds <= 0.0 || seconds > 7.0 * 86400.0 {
        return Err("Unsupported video duration.".into());
    }
    let width = video["width"].as_u64().unwrap_or(0) as u32;
    let height = video["height"].as_u64().unwrap_or(0) as u32;
    if width == 0 || height == 0 {
        return Err("Could not read the video dimensions.".into());
    }
    let (first_sound, sound) = sound_track(streams, can_decode);
    Ok(Probe {
        seconds,
        width,
        height,
        audio: sound.is_some(),
        audio_track: sound.filter(|&i| Some(i) != first_sound),
        rate: video["avg_frame_rate"]
            .as_str()
            .and_then(crate::rate::FrameRate::parse)
            .or_else(|| {
                video["r_frame_rate"]
                    .as_str()
                    .and_then(crate::rate::FrameRate::parse)
            }),
        hdr: crate::hdr::Transfer::from_ffprobe(video["color_transfer"].as_str()),
    })
}

fn import_folder(path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let original =
        fs::canonicalize(path).map_err(|e| format!("Cannot access {}: {e}", path.display()))?;
    let meta = fs::metadata(&original).map_err(|e| e.to_string())?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|t| t.as_nanos())
        .unwrap_or(0);
    let hash = format!(
        "{:x}",
        Sha256::digest(format!(
            "proxy-v1|{}|{}|{}",
            original.display(),
            meta.len(),
            modified
        ))
    );
    let folder = cache_dir().join(hash);
    fs::create_dir_all(&folder).map_err(|e| format!("Cannot create the proxy cache: {e}"))?;
    Ok((original, folder))
}

/// What kind of file a path is, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Image,
    Audio,
}
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "heic", "heif", "webp", "tif", "tiff", "bmp", "gif",
];
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "m4a", "aac", "flac", "aiff", "aif", "ogg", "opus", "wv", "caf",
];
pub fn kind_of(path: &Path) -> Kind {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        Kind::Image
    } else if AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        Kind::Audio
    } else {
        Kind::Video
    }
}
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "m4v", "mkv", "avi", "webm", "mts", "m2ts"];
/// Whether a file's extension is one MiniCut imports.
pub fn is_media_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    [VIDEO_EXTENSIONS, IMAGE_EXTENSIONS, AUDIO_EXTENSIONS]
        .iter()
        .any(|list| list.contains(&ext.as_str()))
}
/// Folders macOS shows as single files; their insides belong to other apps.
const PACKAGES: &[&str] = &[
    "app",
    "bundle",
    "framework",
    "plugin",
    "photoslibrary",
    "photolibrary",
    "imovielibrary",
    "fcpbundle",
    "tvlibrary",
    "musiclibrary",
    "lrdata",
    "minicut",
];
/// Replaces each folder among `paths` with the video, images and audio inside it and its
/// subfolders, in name order (so "clip 2" comes before "clip 10"). Hidden files, hidden
/// folders, packages such as `.app` or `.photoslibrary`, and links to folders are skipped.
/// Files given directly are kept as they are. Also returns the folders that held no media.
pub fn expand_folders(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    fn walk(folder: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        let mut entries: Vec<_> = entries
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .collect();
        entries.sort_by(|a, b| {
            natural_order(
                &a.file_name().to_string_lossy(),
                &b.file_name().to_string_lossy(),
            )
        });
        for entry in entries {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let package = path
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .is_some_and(|e| PACKAGES.contains(&e.as_str()));
                if !package {
                    walk(&path, out);
                }
            } else if is_media_file(&path) && fs::metadata(&path).is_ok_and(|m| m.is_file()) {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    let mut empty = Vec::new();
    for path in paths {
        if path.is_dir() {
            let before = files.len();
            walk(&path, &mut files);
            if files.len() == before {
                empty.push(path);
            }
        } else {
            files.push(path);
        }
    }
    (files, empty)
}
/// Compares names the way Finder lists them: case aside, and runs of digits by their value.
fn natural_order(a: &str, b: &str) -> std::cmp::Ordering {
    fn runs(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.to_lowercase().chars() {
            let digit = c.is_ascii_digit();
            match out.last_mut() {
                Some((d, run)) if *d == digit => run.push(c),
                _ => out.push((digit, c.to_string())),
            }
        }
        out
    }
    let (x, y) = (runs(a), runs(b));
    for (p, q) in x.iter().zip(&y) {
        let order = match (p, q) {
            ((true, m), (true, n)) => {
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                m.len().cmp(&n.len()).then_with(|| m.cmp(n))
            }
            _ => p.1.cmp(&q.1),
        };
        if order.is_ne() {
            return order;
        }
    }
    x.len().cmp(&y.len()).then_with(|| a.cmp(b))
}
/// Width and height of a still image.
pub fn image_size(path: &Path) -> Result<(u32, u32), String> {
    let out = Command::new(tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
        ])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (w, h) = text
        .trim()
        .split_once('x')
        .ok_or("Could not read the image.")?;
    match (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
        (Ok(w), Ok(h)) if w > 0 && h > 0 => Ok((w, h)),
        _ => Err("Could not read the image size.".into()),
    }
}
/// Images get a PNG proxy that fits 1280×720 and a timeline thumbnail. As a source they are
/// endless: clips made from them are stills of any length.
pub fn import_image(path: &Path, control: &JobControl) -> Result<Media, String> {
    let (original, folder) = import_folder(path)?;
    let name = original
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    *control.progress.lock().unwrap() = (name.clone(), -1.0);
    let (w, h) = image_size(&original).map_err(|e| format!("{name}: {e}"))?;
    let proxy = folder.join("image.png");
    let thumbnail = folder.join("thumb.rgb");
    // Fit 1280×720, even sizes.
    let scale = (1280.0 / w as f64).min(720.0 / h as f64).min(1.0);
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    let (pw, ph) = (even(w as f64 * scale), even(h as f64 * scale));
    let run = |args: Vec<String>| -> Result<(), String> {
        let out = Command::new(tool("ffmpeg"))
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "{name}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    };
    let input = original.to_string_lossy().into_owned();
    if !proxy.exists() {
        run([
            "-v",
            "error",
            "-y",
            "-i",
            &input,
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={pw}:{ph}:flags=lanczos"),
            // Transparency is kept: an image on the top track lets the picture below show.
            "-pix_fmt",
            "rgba",
        ]
        .iter()
        .map(|s| s.to_string())
        .chain([proxy.to_string_lossy().into_owned()])
        .collect())?;
    }
    if !thumbnail.exists() {
        run([
            "-v",
            "error",
            "-y",
            "-i",
            &input,
            "-frames:v",
            "1",
            "-vf",
            "scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
        ]
        .iter()
        .map(|s| s.to_string())
        .chain([thumbnail.to_string_lossy().into_owned()])
        .collect())?;
    }
    Ok(Media {
        id: 0,
        name,
        original,
        proxy,
        thumbnail,
        hdr: None,
        audio_track: None,
        width: pw,
        height: ph,
        duration: crate::model::MAX_STILL,
        has_audio: false,
        source_rate: None,
    })
}
/// Imports any supported file: video, image or audio.
pub fn import_any(path: &Path, control: &JobControl) -> Result<Media, String> {
    match kind_of(path) {
        Kind::Image => import_image(path, control),
        Kind::Audio => import_audio(path, control),
        Kind::Video => import(path, control),
    }
}

/// Audio-only imports share the lossless 48 kHz cache used by export.
pub fn import_audio(path: &Path, control: &JobControl) -> Result<Media, String> {
    let (original, folder) = import_folder(path)?;
    let probe = Command::new(tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=index,duration:format=duration",
            "-of",
            "json",
        ])
        .arg(&original)
        .output()
        .map_err(|e| e.to_string())?;
    let info: Value =
        serde_json::from_slice(&probe.stdout).map_err(|_| "Could not read the audio file.")?;
    let stream = info["streams"]
        .get(0)
        .ok_or("This file has no audio track.")?;
    let seconds = stream["duration"]
        .as_str()
        .or(info["format"]["duration"].as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0. && *s <= 7. * 86400.)
        .ok_or("Unsupported audio duration.")?;
    let media = Media {
        id: 0,
        name: original
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        original,
        proxy: folder.join("audio-only.wv"),
        thumbnail: folder.join("audio-only.rgb"),
        hdr: None,
        audio_track: None,
        width: 1,
        height: 1,
        duration: ticks(seconds).max(1),
        has_audio: true,
        source_rate: None,
    };
    crate::voice::prepare_source(&media, control)?;
    Ok(media)
}
pub fn import(path: &Path, control: &JobControl) -> Result<Media, String> {
    let (original, folder) = import_folder(path)?;
    let proxy = folder.join("proxy.mp4");
    let thumbnail = folder.join("thumb.rgb");
    let name = original
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    *control.progress.lock().unwrap() = (name.clone(), 0.0);
    let input = probe(&original)?;
    let info = if proxy.exists() {
        probe(&proxy).ok()
    } else {
        None
    };
    let info = match info {
        Some(info) => info,
        None => {
            // HDR footage is tone-mapped to Rec.709 as its proxy is made.
            let tone_map = input.hdr.map(crate::hdr::filter).transpose()?;
            if control.is_cancelled() {
                return Err("Import cancelled.".into());
            }
            let temporary = folder.join("proxy.part.mp4");
            // Prefer hardware for both sides of the conversion, with compatibility
            // fallbacks. Each failed attempt has its own diagnostic log.
            let mut encoded = false;
            let mut last_error_path = folder.join("encode.log");
            for mode in [
                ProxyMode::HardwareDecodeEncode,
                ProxyMode::HardwareEncode,
                ProxyMode::Software,
            ] {
                if control.is_cancelled() {
                    break;
                }
                *control.detail.lock().unwrap() = format!("Proxy · {}", mode.label());
                control.progress.lock().unwrap().1 = 0.0;
                last_error_path = folder.join(mode.log_name());
                let log = File::create(&last_error_path).map_err(|e| e.to_string())?;
                let audio = input.audio.then(|| {
                    input
                        .audio_track
                        .map_or_else(|| "a:0".to_string(), |i| i.to_string())
                });
                let mut cmd = proxy_command(&original, mode, tone_map.as_deref(), audio.as_deref());
                cmd.args([
                    "-g",
                    "15",
                    "-bf",
                    "0",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "128k",
                    "-ac",
                    "2",
                    "-ar",
                    "48000",
                    "-af",
                    "aresample=async=1:first_pts=0",
                    "-movflags",
                    "+faststart",
                    "-progress",
                    "pipe:1",
                ])
                .arg(&temporary)
                .stdout(Stdio::piped())
                .stderr(log);
                let mut child = cmd.spawn().map_err(|e| e.to_string())?;
                let stdout = child.stdout.take().ok_or("No encoder output.")?;
                *control.process.0.lock().unwrap() = Some(child);
                if control.is_cancelled() {
                    control.process.kill();
                }
                let mut done = 0.0;
                let mut speed = None;
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if control.is_cancelled() {
                        control.process.kill();
                        break;
                    }
                    if let Some(us) = line
                        .strip_prefix("out_time_us=")
                        .and_then(|s| s.parse::<f64>().ok())
                    {
                        done = us / 1e6;
                        control.progress.lock().unwrap().1 =
                            (us / 1e6 / input.seconds).clamp(0.0, 1.0) as f32;
                    }
                    if let Some(value) = line.strip_prefix("speed=") {
                        speed = value.trim().trim_end_matches('x').parse::<f64>().ok();
                    }
                    if line.starts_with("progress=") {
                        *control.detail.lock().unwrap() = if done >= input.seconds - 0.05 {
                            "Finishing proxy…".into()
                        } else {
                            progress_detail(done, input.seconds, speed)
                        };
                    }
                }
                encoded = control.process.reap();
                if encoded {
                    let _ = fs::write(folder.join("pipeline.txt"), mode.label());
                    break;
                }
            }
            if control.is_cancelled() {
                let _ = fs::remove_file(&temporary);
                return Err("Import cancelled.".into());
            }
            if !encoded {
                let detail = fs::read_to_string(&last_error_path).unwrap_or_default();
                let _ = fs::remove_file(&temporary);
                return Err(format!(
                    "Could not create a proxy for {name}. {}",
                    detail.chars().take(1500).collect::<String>()
                ));
            }
            let verified = probe(&temporary)?;
            fs::rename(&temporary, &proxy).map_err(|e| e.to_string())?;
            verified
        }
    };
    if !thumbnail.exists() && !control.is_cancelled() {
        let _ = Command::new(tool("ffmpeg"))
            .args(["-v", "error", "-nostdin", "-y", "-threads", "1"])
            .arg("-i")
            .arg(&proxy)
            .args([
                "-frames:v",
                "1",
                "-vf",
                "scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
            ])
            .arg(&thumbnail)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    Ok(Media {
        id: 0,
        original,
        proxy,
        thumbnail,
        hdr: input.hdr,
        audio_track: input.audio_track,
        name,
        duration: ticks(info.seconds).max(1),
        width: info.width,
        height: info.height,
        has_audio: info.audio,
        source_rate: input.rate,
    })
}

pub fn save_project(project: &Project, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(project).map_err(|e| e.to_string())?;
    if bytes.len() > 128 * 1024 * 1024 {
        return Err("Project file is too large to save safely.".into());
    }
    let temporary = path.with_extension("minicut.tmp");
    let mut file = File::create(&temporary).map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    fs::rename(temporary, path).map_err(|e| e.to_string())
}
pub fn load_project(path: &Path) -> Result<Project, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > 128 * 1024 * 1024 {
        return Err("Project file is too large.".into());
    }
    let mut project: Project = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    project.validate()?;
    Ok(project)
}

/// Best-effort 8 GiB cache limit. Never evict footage belonging to the open project.
pub fn prune_cache(project: &Project) {
    let Ok(entries) = fs::read_dir(cache_dir()) else {
        return;
    };
    let pinned: Vec<_> = project
        .media
        .iter()
        .filter_map(|m| m.proxy.parent())
        .collect();
    let mut folders = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let size = fs::read_dir(&path)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum::<u64>();
        total += size;
        if !pinned.contains(&path.as_path()) {
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            folders.push((modified, path, size));
        }
    }
    folders.sort_by_key(|f| f.0);
    for (_, path, size) in folders {
        if total <= 8 * 1024 * 1024 * 1024 {
            break;
        }
        if fs::remove_dir_all(path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_expand_to_their_media_in_name_order() {
        let root = std::env::temp_dir().join(format!("minicut-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in [
            "Trip 2024.05/Day 2",
            ".hidden",
            "Old.photoslibrary",
            "Empty/Nothing",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "Trip 2024.05/clip 10.MOV",
            "Trip 2024.05/clip 2.mov",
            "Trip 2024.05/notes.txt",
            "Trip 2024.05/.DS_Store",
            "Trip 2024.05/Day 2/song.m4a",
            "Trip 2024.05/Day 2/Photo.HEIC",
            ".hidden/a.mp4",
            "Old.photoslibrary/b.jpg",
            "Empty/Nothing/readme.md",
        ] {
            fs::write(root.join(file), b"").unwrap();
        }
        let loose = root.join("loose.xyz");
        let (files, empty) = expand_folders(vec![
            root.join("Trip 2024.05"),
            loose.clone(),
            root.join("Empty"),
        ]);
        let names: Vec<_> = files
            .iter()
            .map(|p| {
                p.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            [
                "Trip 2024.05/clip 2.mov",
                "Trip 2024.05/clip 10.MOV",
                "Trip 2024.05/Day 2/Photo.HEIC",
                "Trip 2024.05/Day 2/song.m4a",
                "loose.xyz",
            ]
        );
        assert_eq!(empty, [root.join("Empty")]);
        let (all, _) = expand_folders(vec![root.clone()]);
        assert!(all.iter().all(|p| !p.starts_with(root.join(".hidden"))));
        assert!(all
            .iter()
            .all(|p| !p.starts_with(root.join("Old.photoslibrary"))));
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn an_undecodable_first_sound_track_is_passed_over() {
        // As ffprobe lists an iPhone 16 clip with spatial audio.
        let streams: Vec<Value> = serde_json::from_str(
            r#"[{"index":0,"codec_type":"video","codec_name":"hevc"},
                {"index":1,"codec_type":"audio","codec_name":"apple_apac"},
                {"index":2,"codec_type":"audio","codec_name":"aac"},
                {"index":3,"codec_type":"data","codec_name":"none"}]"#,
        )
        .unwrap();
        assert_eq!(
            sound_track(&streams, |c| c != "apple_apac"),
            (Some(1), Some(2))
        );
        assert_eq!(sound_track(&streams, |_| true), (Some(1), Some(1)));
        assert_eq!(sound_track(&streams, |_| false), (Some(1), None));
        assert_eq!(sound_track(&streams[..1], |_| true), (None, None));
        if check_tools().is_ok() {
            assert!(can_decode("aac"));
            assert!(!can_decode("apple_apac"));
        }
    }
    #[test]
    fn names_sort_like_finder() {
        let mut names = ["IMG_10.jpg", "img_9.jpg", "IMG_0011.jpg", "b", "A", "a 1"];
        names.sort_by(|a, b| natural_order(a, b));
        assert_eq!(
            names,
            ["A", "a 1", "b", "img_9.jpg", "IMG_10.jpg", "IMG_0011.jpg"]
        );
    }
    #[test]
    fn proxy_eta_uses_conversion_speed_and_handles_unknown_values() {
        assert_eq!(
            progress_detail(300.0, 600.0, Some(5.0)),
            "Proxy 50% · ~1m left"
        );
        assert_eq!(
            progress_detail(500.0, 600.0, Some(5.0)),
            "Proxy 83% · ~20s left"
        );
        assert_eq!(progress_detail(100.0, 600.0, Some(f64::NAN)), "Proxy 16%");
        assert_eq!(progress_detail(100.0, 600.0, Some(0.0)), "Proxy 16%");
    }
}
