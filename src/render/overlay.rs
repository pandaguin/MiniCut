//! An image on the top track drawn at the frame's size, ready to lay over the main picture.
//!
//! Two one-frame decodes share one geometry (fit, crop, size, position, rotation): one gives
//! the colors, premultiplied by transparency so edges scale cleanly, the other the
//! transparency itself. Everything outside the image, cropped away or keyed out has
//! transparency 0, so the picture below shows there.
use super::{Input, OverlayPixels};
use crate::{media::tool, tracks::Item};
use std::{
    collections::VecDeque,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

/// The last few layers made: scrubbing and replaying the same span reuse them.
static CACHE: Mutex<VecDeque<(String, Arc<OverlayPixels>)>> = Mutex::new(VecDeque::new());
const KEEP: usize = 6;

pub fn pixels(
    input: &Input,
    item: &Item,
    width: usize,
    height: usize,
    export: bool,
) -> Result<Arc<OverlayPixels>, String> {
    let source = source(input, export);
    let effects = &input.clip.effects;
    let grade = crate::grading::video_filter(effects)?;
    let (crop, warp) = effects.transform.filters((width, height), export);
    let flags = if export {
        "lanczos+accurate_rnd+full_chroma_int"
    } else {
        "bilinear"
    };
    let fit = format!(
        "scale={width}:{height}:force_original_aspect_ratio=decrease:flags={flags},{crop},\
         pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,{warp},setsar=1"
    );
    let key = item.overlay.key.filter();
    let color = format!("format=rgba,{key}premultiply=inplace=1,format=rgb24,{grade},{fit}");
    let alpha = format!("format=rgba,{key}alphaextract,format=rgb24,{fit}");
    let id = format!("{}|{color}|{alpha}|{width}x{height}", source.display());
    if let Some((_, hit)) = CACHE.lock().unwrap().iter().find(|(k, _)| *k == id) {
        return Ok(hit.clone());
    }
    let rgb = decode(&source, &color, width, height)?;
    // One channel of the gray mask is enough.
    let alpha = decode(&source, &alpha, width, height)?
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| p[0])
        .collect();
    let made = Arc::new(OverlayPixels { rgb, alpha });
    let mut cache = CACHE.lock().unwrap();
    cache.push_front((id, made.clone()));
    cache.truncate(KEEP);
    Ok(made)
}

/// The original for export. For preview the proxy, unless it lost the image's transparency
/// (made before proxies kept it) and the original may have some.
fn source(input: &Input, export: bool) -> PathBuf {
    let m = &input.media;
    if export && m.original.is_file() {
        return m.original.clone();
    }
    let may_be_transparent = m
        .original
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            ["png", "webp", "tif", "tiff", "gif", "heic", "avif"]
                .contains(&e.to_ascii_lowercase().as_str())
        });
    if !png_has_alpha(&m.proxy) && may_be_transparent && m.original.is_file() {
        m.original.clone()
    } else {
        m.proxy.clone()
    }
}

/// Whether a PNG stores transparency: its color type, the 26th byte, is gray or RGB with alpha.
fn png_has_alpha(path: &Path) -> bool {
    let mut head = [0u8; 26];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && head.starts_with(b"\x89PNG")
        && matches!(head[25], 4 | 6)
}

fn decode(source: &Path, filter: &str, width: usize, height: usize) -> Result<Vec<u8>, String> {
    let out = Command::new(tool("ffmpeg"))
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(source)
        .args([
            "-frames:v",
            "1",
            "-vf",
            filter,
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() || out.stdout.len() != width * height * 3 {
        return Err("Could not draw the image layer.".into());
    }
    Ok(out.stdout)
}
