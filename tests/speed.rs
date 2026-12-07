use minicut::{
    export::{self, Encoder, Settings},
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

/// Grey level of the frame at `time` seconds.
fn grey_at(path: &Path, time: f64) -> u8 {
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-ss", &time.to_string(), "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "crop=8:8,scale=1:1,format=gray",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(out.status.success() && !out.stdout.is_empty());
    out.stdout[0]
}

fn stream_seconds(path: &Path, stream: &str) -> f64 {
    let out = Command::new(media::tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-select_streams",
            stream,
            "-show_entries",
            "stream=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

/// Requires FFmpeg. A clip at 2× takes half as long and shows later footage sooner; one at
/// 0.5× takes twice as long. Picture and sound keep the same length.
#[test]
fn sped_up_and_slowed_clips_export_at_their_speed() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/speed");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let original = root.join("ramp.mov");
    // Brighter every frame.
    ffmpeg(&[
        "-y",
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=320x180:r=30:d=4,geq=lum='16+50*T':cb=128:cr=128",
        "-f",
        "lavfi",
        "-i",
        "sine=f=440:r=48000:d=4",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-qp",
        "0",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-shortest",
        original.to_str().unwrap(),
    ]);
    let mut media = media::import(&original, &JobControl::default()).unwrap();
    let mut project = Project::default();
    media.id = project.alloc_id();
    let id = media.id;
    project.media.push(media);
    project.append(id);
    project.split(60);
    let (a, b) = (project.clips[0].id, project.clips[1].id);
    assert!(project.set_speed(a, 2.0));
    assert!(project.set_speed(b, 0.5));
    // 2 s of footage in 1 s, then 2 s in 4 s.
    assert_eq!(project.duration(), 150);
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
    for stream in ["v:0", "a:0"] {
        let seconds = stream_seconds(&out, stream);
        assert!((seconds - 5.0).abs() < 0.1, "{stream}: {seconds}");
    }
    // 0.5 s in at 2× shows 1 s of footage; 3 s in is 2 s into the 0.5× clip, which started
    // at 2 s of footage: 3 s.
    for (at, source) in [(0.5, 1.0), (3.0, 3.0), (4.0, 3.5)] {
        let (got, want) = (grey_at(&out, at), grey_at(&original, source));
        assert!(got.abs_diff(want) <= 6, "{at}s: {got} vs {want}");
    }
}
