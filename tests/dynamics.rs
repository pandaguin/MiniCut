use minicut::{
    dynamics::{self, Loudness, Profile, Target},
    export::{self, Format, Settings},
    loudness,
    media::{self, JobControl},
    model::Project,
    render::Plan,
};
use std::{fs, path::PathBuf, process::Command};

fn decode(path: &std::path::Path) -> Vec<f32> {
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "f32le", "-ac", "2", "-ar", "48000", "-"])
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}
fn measure(samples: &[f32]) -> (f32, f32) {
    let mut m = Loudness::new(true);
    for f in samples.as_chunks::<2>().0 {
        m.process(f[0], f[1]);
    }
    (m.integrated(), dynamics::db(m.peak))
}

/// A quiet, uneven speech-like clip comes out at the loudness target with true peaks under
/// the ceiling, the same in preview and export; Bypass hears it unprocessed.
#[test]
fn compressor_normalize_and_limiter_reach_the_target_in_preview_and_export() {
    media::check_tools().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/dynamics");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let input = root.join("talk.mov");
    // Syllable-like bursts that swell and fade, with loud accents: about −30 LUFS.
    let voice = "aevalsrc='(0.04+0.25*gt(sin(2*PI*0.4*t),0.9))*(0.5+0.5*sin(2*PI*3*t))*(sin(2*PI*180*t)+0.4*sin(2*PI*1400*t))':s=48000:d=8";
    let status = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("color=c=gray:s=320x180:r=30:d=8")
        .args(["-f", "lavfi", "-i", voice])
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "pcm_s24le",
        ])
        .args(["-shortest"])
        .arg(&input)
        .status()
        .unwrap();
    assert!(status.success());
    let mut media = media::import(&input, &JobControl::default()).unwrap();
    let mut project = Project::default();
    media.id = project.alloc_id();
    let id = media.id;
    project.media.push(media.clone());
    project.append(id);
    let e = &mut project.clips[0].effects;
    e.compressor = true;
    e.compressor_profile = Profile::Voice;
    e.compressor_amount = 0.5;
    e.normalize = true;
    e.loudness_target = Target::Streaming;
    e.limiter = true;
    e.ceiling_db = -1.0;
    let clip = project.clips[0].clone();
    assert!(loudness::wanted(&media, &clip));
    let measured = loudness::measure(&media, &clip, &JobControl::default()).unwrap();
    assert!(!loudness::wanted(&media, &clip));
    let gain = Target::Streaming.gain(&measured).unwrap();
    println!("measured {measured:?}, gain {gain:+.1} dB");
    assert!(gain > 6.0, "test clip should be quiet: {measured:?}");

    // Preview of the whole clip.
    let plan = Plan::at(&project, 0).unwrap();
    let preview = plan.render_audio().unwrap();
    let (loud, peak) = measure(&preview);
    println!("preview {loud:.2} LUFS, {peak:.2} dBTP");
    assert!((loud + 14.0).abs() < 1.0, "preview loudness {loud}");
    assert!(peak <= -0.9, "preview true peak {peak}");

    // Export: same numbers, nearly the same samples.
    let wav = root.join("out.wav");
    let settings = Settings {
        format: Format::Wav,
        ..Settings::default()
    };
    export::run(
        &export::timeline(&project, None),
        &settings,
        &wav,
        &JobControl::default(),
    )
    .unwrap();
    let exported = decode(&wav);
    assert_eq!(exported.len(), preview.len());
    let (loud, peak) = measure(&exported);
    println!("export {loud:.2} LUFS, {peak:.2} dBTP");
    assert!((loud + 14.0).abs() < 1.0 && peak <= -0.9);
    let worst = preview
        .iter()
        .zip(&exported)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(worst < 1e-3, "preview and export differ by {worst}");

    // Bypass: the sound without compressor, normalize and limiter, aligned with the processed one.
    let mut input = Vec::new();
    let raw = plan.audio_command().output().unwrap().stdout;
    input.extend(
        raw.as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b)),
    );
    let (mut wet, mut dry) = (Vec::new(), Vec::new());
    plan.mixer().process(&input, &mut wet, Some(&mut dry));
    assert_eq!(wet, preview);
    let (loud, _) = measure(&dry);
    println!("bypass {loud:.2} LUFS");
    assert!(loud < -20.0, "bypass {loud}");
}
