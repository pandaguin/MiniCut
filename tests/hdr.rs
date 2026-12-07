use minicut::{
    export::{self, Encoder, Settings},
    hdr::Transfer,
    media::{self, JobControl},
    model::Project,
};
use std::{fs, path::Path, path::PathBuf, process::Command};

fn ffmpeg(args: &[&str]) {
    let out = Command::new(media::tool("ffmpeg"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The RGB of the middle pixel of the frame at one second.
fn middle_pixel(path: &Path) -> [u8; 3] {
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-ss", "1", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "crop=2:2,scale=1:1,format=rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(out.status.success() && out.stdout.len() >= 3);
    [out.stdout[0], out.stdout[1], out.stdout[2]]
}

fn transfer_of(path: &Path) -> String {
    let out = Command::new(media::tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=color_transfer",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Requires FFmpeg with libx265. HLG footage, as from an iPhone, imports and exports as
/// Rec.709 with reference white near SDR white and greys still neutral.
#[test]
fn hlg_footage_is_tone_mapped_for_proxy_and_export() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/hdr");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let original = root.join("iphone hlg.mov");
    // 75% grey: HLG's reference white.
    ffmpeg(&[
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=0xBFBFBF:s=1920x1080:r=30:d=2",
        "-vf",
        "format=yuv420p10le",
        "-c:v",
        "libx265",
        "-preset",
        "ultrafast",
        "-x265-params",
        "colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc:log-level=error",
        "-color_primaries",
        "bt2020",
        "-color_trc",
        "arib-std-b67",
        "-colorspace",
        "bt2020nc",
        "-tag:v",
        "hvc1",
        original.to_str().unwrap(),
    ]);
    let mut media = media::import(&original, &JobControl::default()).unwrap();
    assert_eq!(media.hdr, Some(Transfer::Hlg));
    assert_eq!(transfer_of(&media.proxy), "bt709");
    let near_white =
        |[r, g, b]: [u8; 3]| (215..=245).contains(&g) && r.abs_diff(g) <= 3 && b.abs_diff(g) <= 3;
    let proxy = middle_pixel(&media.proxy);
    assert!(near_white(proxy), "proxy {proxy:?}");

    let mut project = Project::default();
    media.id = project.alloc_id();
    let id = media.id;
    project.media.push(media);
    project.append(id);
    let saved = serde_json::to_value(&project).unwrap();
    assert_eq!(saved["media"][0]["hdr"], "hlg");
    let out = root.join("out.mp4");
    let settings = Settings {
        encoder: Encoder::X264,
        ..Settings::default()
    };
    export::run(
        &export::timeline(&project, None),
        &settings,
        &out,
        &JobControl::default(),
    )
    .unwrap();
    let exported = middle_pixel(&out);
    assert!(near_white(exported), "export {exported:?}");
    assert!(
        proxy[1].abs_diff(exported[1]) <= 4,
        "{proxy:?} vs {exported:?}"
    );
}
