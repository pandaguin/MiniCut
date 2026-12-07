use minicut::{
    export::{self, Encoder, Format, Settings},
    media::{self, JobControl},
    model::{Media, Project},
};
use std::{fs, path::PathBuf, process::Command};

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

/// Requires FFmpeg. A clip whose first sound track MiniCut cannot use (as an iPhone's spatial
/// audio track) exports the sound of the track it chose, not the first one.
#[test]
fn export_uses_the_chosen_sound_track() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/audio-track");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let original = root.join("two tracks.mov");
    // Stream 1 holds 0.2, stream 2 holds -0.3.
    ffmpeg(&[
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=gray:s=320x180:r=30:d=2",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.2|0.2:s=48000:d=2",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=-0.3|-0.3:s=48000:d=2",
        "-map",
        "0",
        "-map",
        "1",
        "-map",
        "2",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-c:a",
        "pcm_f32le",
        "-shortest",
        original.to_str().unwrap(),
    ]);
    let mut project = Project::default();
    let id = project.alloc_id();
    project.media.push(Media {
        id,
        original: original.clone(),
        proxy: original.clone(),
        name: "two tracks".into(),
        duration: 60,
        width: 320,
        height: 180,
        has_audio: true,
        source_rate: None,
        thumbnail: Default::default(),
        hdr: None,
        audio_track: Some(2),
    });
    project.append(id);
    project.clips[0].effects.limiter = false;
    let wav = root.join("out.wav");
    let settings = Settings {
        format: Format::Wav,
        encoder: Encoder::X264,
        ..Settings::default()
    };
    export::run(
        &export::timeline(&project, None),
        &settings,
        &wav,
        &JobControl::default(),
    )
    .unwrap();
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(&wav)
        .args(["-f", "f32le", "-ac", "2", "-ar", "48000", "-"])
        .output()
        .unwrap();
    let samples: Vec<f32> = out
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let middle = samples[samples.len() / 2];
    assert!((middle + 0.3).abs() < 1e-3, "{middle}");
}
