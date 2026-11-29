use minicut::{
    media::{self, JobControl},
    model::{Effects, Project},
};
use std::{fs, path::PathBuf, process::Command};

/// Requires FFmpeg. Synthetic fixtures only; never touches user footage or caches.
#[test]
fn proxy_filters_normalization_and_offline_source() {
    media::check_tools().expect("Install FFmpeg to run media integration tests");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media");
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let input = root.join("external drive clip.mov");
    assert!(Command::new(media::tool("ffmpeg"))
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1920x1080:rate=30:duration=3",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=3",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-threads",
            "2",
            "-c:a",
            "aac",
            "-shortest"
        ])
        .arg(&input)
        .status()
        .unwrap()
        .success());
    let mut media = media::import(&input, &JobControl::default()).unwrap();
    assert_eq!((media.width, media.height), (1280, 720));
    assert!(media.has_audio);
    assert!((media.duration - 90).abs() <= 1);
    assert!(media.proxy.is_file());
    assert_eq!(fs::metadata(&media.thumbnail).unwrap().len(), 160 * 90 * 3);
    let cached = media::import(&input, &JobControl::default()).unwrap();
    assert_eq!(cached.proxy, media.proxy);
    let mut project = Project::default();
    media.id = project.alloc_id();
    let id = media.id;
    project.media.push(media.clone());
    project.append(id);
    let measured =
        minicut::loudness::measure(&media, &project.clips[0], &JobControl::default()).unwrap();
    let gain = minicut::dynamics::Target::Peak.gain(&measured).unwrap();
    assert!(
        (14.0..24.0).contains(&gain),
        "Unexpected normalization gain: {gain}"
    );
    project.clips[0].effects = Effects {
        brightness: 0.1,
        contrast: 1.2,
        saturation: 1.2,
        vibrance: 0.1,
        temperature: 0.2,
        tint: -0.1,
        shadows: 0.1,
        highlights: -0.2,
        volume_db: gain,
        noise_reduction: 0.35,
        compressor: true,
        compressor_amount: 0.5,
        limiter: true,
        ceiling_db: -1.0,
        equalizer: (minicut::equalizer::PRESETS[1].build)(),
        ..Effects::default()
    };
    let clip = &project.clips[0];
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(&media.proxy)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &clip.effects.video_filter(),
            "-an",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout.len(), 1280 * 720 * 3);
    let audio = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(&media.proxy)
        .args([
            "-vn",
            "-af",
            &clip.effects.audio_filter(),
            "-ac",
            "2",
            "-ar",
            "48000",
            "-f",
            "f32le",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        audio.status.success(),
        "{}",
        String::from_utf8_lossy(&audio.stderr)
    );
    let peak = audio
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b).abs())
        .fold(0.0, f32::max);
    assert!(
        peak > 0.01 && peak <= 10.0f32.powf(-1.0 / 20.0) + 0.001,
        "Peak {peak}"
    );
    // Waveforms are actual signed peak envelopes, cached independently of imports.
    let wave = minicut::waveform::load_or_build(&media, &JobControl::default()).unwrap();
    assert!((295..=310).contains(&wave.peaks.len()));
    let peak = wave.span(0.5, 0.8);
    assert!(peak[0] < -0.05 && peak[1] > 0.05);
    assert_eq!(wave.span(100.0, 101.0), [0.0, 0.0]);
    let cached_wave = minicut::waveform::load_or_build(&media, &JobControl::default()).unwrap();
    assert_eq!(wave.peaks, cached_wave.peaks);
    let cancelled = JobControl::default();
    cancelled.cancel();
    let wave_cache = media.proxy.with_file_name("waveform-v1.bin");
    fs::remove_file(&wave_cache).unwrap();
    assert!(minicut::waveform::load_or_build(&media, &cancelled).is_err());
    assert!(!wave_cache.exists());
    minicut::waveform::load_or_build(&media, &JobControl::default()).unwrap();

    // A −12 dB point at the tone's frequency attenuates it by roughly four times,
    // proving that the drawn curve controls the real audio filter.
    let tone = |filter: &str| {
        let result = Command::new(media::tool("ffmpeg"))
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=1000:sample_rate=48000:duration=1",
                "-af",
                filter,
                "-f",
                "f32le",
                "-",
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect::<Vec<_>>()
    };
    let eq = Effects {
        equalizer: minicut::equalizer::Equalizer {
            bands: vec![minicut::equalizer::Band::new(1000.0, -12.0, 2.0, 0.0)],
            ..Default::default()
        },
        limiter: false,
        ..Effects::default()
    };
    let dry = tone("anull");
    let wet = tone(&eq.audio_filter());
    let rms = |samples: &[f32]| {
        (samples[4800..43200].iter().map(|v| v * v).sum::<f32>() / 38400.0).sqrt()
    };
    let attenuation = 20.0 * (rms(&wet) / rms(&dry)).log10();
    assert!(
        (attenuation + 12.0).abs() < 0.5,
        "EQ measured {attenuation} dB"
    );
    // Standalone FFmpeg may drop up to a filter block at the ends; MiniCut pads and trims each
    // span to its exact length (see the transition and dynamics tests).
    let difference = (wet.len() as i64 - dry.len() as i64).abs();
    assert!(difference <= 4096, "length changed by {difference}");

    // LUT paths with spaces and punctuation must survive both FFmpeg parsers.
    let lut_root = root.join("grade's [cache], test");
    std::env::set_var("MINICUT_CACHE_DIR", &lut_root);
    let mut graded = Effects::default();
    graded.grading.preset = 4;
    let filter = minicut::grading::video_filter(&graded).unwrap();
    let mono = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(&media.proxy)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &filter,
            "-an",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        mono.status.success(),
        "{}",
        String::from_utf8_lossy(&mono.stderr)
    );
    assert_eq!(mono.stdout.len(), 1280 * 720 * 3);
    let max_difference = mono
        .stdout
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| (*p.iter().max().unwrap() as i16 - *p.iter().min().unwrap() as i16).abs())
        .max()
        .unwrap();
    assert!(
        max_difference <= 2,
        "Mono LUT left colored pixels: {max_difference}"
    );
    graded.grading.preset = 1;
    graded.grading.wheels[1].hue = 210.0;
    graded.grading.wheels[1].saturation = 0.35;
    let filter = minicut::grading::video_filter(&graded).unwrap();
    let graded_frame = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(&media.proxy)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &filter,
            "-an",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        graded_frame.status.success(),
        "{}",
        String::from_utf8_lossy(&graded_frame.stderr)
    );
    assert_ne!(graded_frame.stdout, mono.stdout);
    // Every bundled film table must match FFmpeg's direct .cube interpretation.
    // The imported path uses the same color engine and remains valid after source removal.
    let render = |effects: &Effects| {
        let filter = minicut::grading::video_filter(effects).unwrap();
        let output = Command::new(media::tool("ffmpeg"))
            .args(["-v", "error", "-i"])
            .arg(&media.proxy)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &filter,
                "-an",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let mut sources: Vec<_> =
        fs::read_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/luts/daedal"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "cube"))
            .collect();
    sources.sort();
    for (i, source) in sources.iter().enumerate() {
        let mut effect = Effects::default();
        effect.grading.preset = 5 + i as u8;
        let baked = render(&effect);
        let direct = Command::new(media::tool("ffmpeg"))
            .args(["-v", "error", "-i"])
            .arg(&media.proxy)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &format!(
                    "{},lut3d=file='{}':interp=tetrahedral",
                    effect.video_filter(),
                    source.display()
                ),
                "-an",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap();
        assert!(
            direct.status.success(),
            "{}",
            String::from_utf8_lossy(&direct.stderr)
        );
        assert_eq!(baked.len(), direct.stdout.len());
        let difference = baked
            .iter()
            .zip(&direct.stdout)
            .map(|(a, b)| (*a as i16 - *b as i16).abs())
            .max()
            .unwrap();
        assert!(
            difference <= 2,
            "{} differs from direct LUT by {difference}",
            source.display()
        );
        let imported = minicut::lut::Cube::read(source).unwrap();
        effect.grading.preset = 0;
        effect.grading.lut_id = Some(imported.id().into());
        effect.grading.lut = Some(imported);
        assert_eq!(render(&effect), baked);
    }
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    project.clips[0].effects.grading = graded.grading;
    project.clips[0].effects.equalizer = eq.equalizer;
    let offline = root.join("disconnected.mov");
    fs::rename(&input, &offline).unwrap();
    assert!(media::probe(&media.proxy).is_ok());
    assert!(!media.original.exists());
    let save = root.join("test.minicut");
    media::save_project(&project, &save).unwrap();
    assert_eq!(media::load_project(&save).unwrap(), project);
    fs::rename(offline, input).unwrap();
    // An isolated session used for manual native UI testing.
    media::save_project(&project, &root.join("session/Autosave.minicut")).unwrap();
}
