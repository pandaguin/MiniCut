use minicut::{
    media::{self, JobControl},
    model::{Media, Project},
    render::Plan,
    voice,
};
use std::{fs, path::PathBuf, process::Command};

fn rms_db(samples: &[f32]) -> f64 {
    let mean = samples.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / samples.len() as f64;
    10.0 * mean.max(1e-20).log10()
}
fn audio(plan: &Plan) -> Vec<f32> {
    let samples = plan.render_audio().unwrap();
    assert_eq!(samples.len(), plan.remaining() as usize * 1600 * 2);
    samples
}
fn frames(path: &PathBuf) -> usize {
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-ac", "2", "-ar", "48000", "-f", "s16le", "-"])
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout.len() / 4
}

/// Requires FFmpeg, macOS `say` and the pinned deep-filter tool (scripts/build.sh fetches it).
#[test]
fn cleaned_copy_is_aligned_cached_and_blended_by_amount() {
    assert!(
        voice::tool().is_file(),
        "Run scripts/build.sh once to fetch deep-filter"
    );
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/voice");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let speech = root.join("speech.aiff");
    let _ = Command::new("say")
        .args(["-v", "Samantha", "-o"])
        .arg(&speech)
        .arg("Noise reduction keeps this sentence clear while the hiss goes away.")
        .status();
    let info = Command::new(media::tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(&speech)
        .output()
        .unwrap();
    let spoken = String::from_utf8_lossy(&info.stdout)
        .trim()
        .parse::<f64>()
        .is_ok_and(|d| d > 1.0);
    if !spoken {
        eprintln!("Speech synthesis unavailable; using a tone fixture for alignment/cache tests. Speech preservation requires a listening test.");
        assert!(Command::new(media::tool("ffmpeg"))
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=180:sample_rate=48000:duration=5",
                "-c:a",
                "pcm_s16be"
            ])
            .arg(&speech)
            .status()
            .unwrap()
            .success());
    }
    // 2 s of noise only, then speech over the same noise, as AAC like a proxy.
    let proxy = root.join("proxy.m4a");
    let output = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-y", "-i"])
        .arg(&speech)
        .args([
            "-f",
            "lavfi",
            "-i",
            "anoisesrc=color=pink:amplitude=0.08:r=48000:d=8:seed=3",
            "-filter_complex",
            "[0]aresample=48000,adelay=2000:all=1,apad[s];[s][1]amix=inputs=2:normalize=0:duration=shortest,pan=stereo|c0=c0|c1=c0",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
        ])
        .arg(&proxy)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut project = Project::default();
    let id = project.alloc_id();
    let media = Media {
        id,
        original: proxy.clone(),
        proxy: proxy.clone(),
        name: "voice".into(),
        duration: 240,
        width: 160,
        height: 90,
        has_audio: true,
        source_rate: None,
        thumbnail: Default::default(),
        hdr: None,
        audio_track: None,
    };
    project.media.push(media.clone());
    project.append(id);
    project.clips[0].effects.limiter = false;

    // Off: the cleaned copy is neither made nor used.
    let plain = audio(&Plan::at(&project, 0).unwrap());
    assert!(!voice::ready(&media));

    let cleaned = voice::build(&media, &JobControl::default()).unwrap();
    assert!(voice::ready(&media));
    assert_eq!(frames(&cleaned), frames(&proxy));
    let modified = fs::metadata(&cleaned).unwrap().modified().unwrap();
    voice::build(&media, &JobControl::default()).unwrap();
    assert_eq!(
        fs::metadata(&cleaned).unwrap().modified().unwrap(),
        modified
    );
    let cached_dry = audio(&Plan::at(&project, 0).unwrap());
    assert!(cached_dry
        .iter()
        .zip(&plain)
        .skip(1024 * 2)
        .all(|(a, b)| (a - b).abs() < 2e-7));

    project.clips[0].effects.noise_reduction = 1.0;
    let full = audio(&Plan::at(&project, 0).unwrap());
    let noise = |s: &[f32]| rms_db(&s[(0.3 * 96000.0) as usize..(1.7 * 96000.0) as usize]);
    let voice_part = |s: &[f32]| rms_db(&s[(2.5 * 96000.0) as usize..(5.5 * 96000.0) as usize]);
    assert!(
        noise(&plain) - noise(&full) > 15.0,
        "{} -> {}",
        noise(&plain),
        noise(&full)
    );
    assert!(
        !spoken || (voice_part(&plain) - voice_part(&full)).abs() < 4.0,
        "{} -> {}",
        voice_part(&plain),
        voice_part(&full)
    );
    project.clips[0].effects.noise_reduction = 0.5;
    let half = audio(&Plan::at(&project, 0).unwrap());
    assert!(noise(&half) < noise(&plain) - 6.0 && noise(&half) > noise(&full) + 3.0);

    // Seeking into the clip matches continuous playback.
    let seek = audio(&Plan::at(&project, 90).unwrap());
    // AAC needs one frame (1024 samples) to settle after a seek, with or without the
    // cleaned copy; from then on, the blend matches continuous playback exactly.
    for (a, b) in seek.iter().zip(&half[90 * 1600 * 2..]).skip(1024 * 2) {
        assert!((a - b).abs() < 1e-4);
    }

    // Normalize measures the blended audio.
    let measured =
        minicut::loudness::measure(&media, &project.clips[0], &JobControl::default()).unwrap();
    assert!(measured.loudness.is_some_and(|l| (-70.0..0.0).contains(&l)));
}
