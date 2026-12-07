use minicut::{
    export::{self, Encoder, Format, Settings},
    media::{self, JobControl},
    model::{Media, Project},
    rate::FrameRate,
    voice,
};
use std::{collections::HashSet, fs, path::Path, process::Command, thread};

fn ffmpeg(args: &[&str]) {
    let o = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
fn probe(path: &Path) -> serde_json::Value {
    let o = Command::new(media::tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-show_streams",
            "-count_frames",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(o.status.success());
    serde_json::from_slice(&o.stdout).unwrap()
}
fn pcm(path: &Path) -> Vec<u8> {
    let o = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-f", "s32le", "-"])
        .output()
        .unwrap();
    assert!(o.status.success());
    o.stdout
}

fn float_pcm(path: &Path) -> Vec<u8> {
    let o = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-f", "f32le", "-"])
        .output()
        .unwrap();
    assert!(o.status.success());
    o.stdout
}

#[test]
fn source_audio_survives_export_and_cleanup_jobs_share_the_same_cache() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/fidelity");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let original = root.join("source.mov");
    let proxy = root.join("proxy.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=160x90:r=60:d=2,geq=r='mod(N*13,256)':g='mod(N*7,256)':b='mod(N*3,256)'",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.123456*sin(2*PI*440*t)|0.234567*sin(2*PI*300*t):s=48000:d=2",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "1",
        "-pix_fmt",
        "yuv420p",
        "-threads",
        "1",
        "-c:a",
        "pcm_s24le",
        "-shortest",
        original.to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-i",
        original.to_str().unwrap(),
        "-vf",
        "fps=30,scale=80:44",
        "-af",
        "volume=0.01",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-threads",
        "1",
        "-c:a",
        "aac",
        proxy.to_str().unwrap(),
    ]);
    let mut p = Project::default();
    let id = p.alloc_id();
    let m = Media {
        id,
        original: original.clone(),
        proxy: proxy.clone(),
        name: "Source".into(),
        duration: 60,
        width: 80,
        height: 44,
        has_audio: true,
        source_rate: Some(FrameRate { num: 60, den: 1 }),
        thumbnail: Default::default(),
        hdr: None,
        audio_track: None,
    };
    p.media.push(m.clone());
    p.append(id);
    p.clips[0].effects.limiter = false;
    let control = JobControl::default();
    let settings = Settings {
        encoder: Encoder::X264,
        ..Default::default()
    };
    // Same folder is fine; the exact source, symlink and hard-link aliases are protected.
    let bytes = fs::read(&original).unwrap();
    assert!(export::run(&p, &settings, &original, &control)
        .unwrap_err()
        .contains("different filename"));
    #[cfg(unix)]
    {
        let link = root.join("alias.mov");
        std::os::unix::fs::symlink(&original, &link).unwrap();
        assert!(export::protect_sources(&p, &link).is_err());
    }
    let link = root.join("hardlink.mov");
    fs::hard_link(&original, &link).unwrap();
    assert!(export::protect_sources(&p, &link).is_err());
    assert!(export::protect_sources(&p, &root.join("new-name.mp4")).is_ok());
    assert_eq!(fs::read(&original).unwrap(), bytes);
    // Float recordings can exceed 0 dBFS. The lossless source cache must not clip them
    // or reduce them to 16/24-bit integers before any effects are applied.
    let float_source = root.join("float.wav");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=1.25*sin(2*PI*440*t)|1.1*sin(2*PI*330*t):s=48000:d=0.2",
        "-c:a",
        "pcm_f32le",
        float_source.to_str().unwrap(),
    ]);
    let mut float_media = m.clone();
    float_media.original = float_source.clone();
    float_media.proxy = root.join("float-proxy.mp4");
    let float_cache = voice::prepare_source(&float_media, &control).unwrap();
    assert_eq!(float_pcm(&float_cache), float_pcm(&float_source));
    // Export has to prepare source audio, even with cleanup off. Proxy audio is 40 dB quieter.
    let wav = root.join("original-quality.wav");
    let audio_settings = Settings {
        format: Format::Wav,
        ..settings.clone()
    };
    export::run(&p, &audio_settings, &wav, &control).unwrap();
    assert_eq!(pcm(&wav), pcm(&original));
    assert_eq!(pcm(&voice::source_path(&m)), pcm(&original));
    assert_eq!(
        probe(&voice::source_path(&m))["streams"][0]["codec_name"],
        "wavpack"
    );
    // Two simultaneous consumers of the denoiser must produce one complete cache.
    let a = m.clone();
    let b = m.clone();
    let first = thread::spawn(move || voice::build(&a, &JobControl::default()));
    let second = thread::spawn(move || voice::build(&b, &JobControl::default()));
    assert_eq!(
        first.join().unwrap().unwrap(),
        second.join().unwrap().unwrap()
    );
    assert_eq!(pcm(&voice::path(&m)).len(), pcm(&original).len());
    p.clips[0].effects.noise_reduction = 0.5;
    // Normalize waits for a missing cleaned copy and measures the completed blend.
    fs::remove_file(voice::path(&m)).unwrap();
    let measured = minicut::loudness::measure(&m, &p.clips[0], &control).unwrap();
    assert!(voice::ready(&m));
    assert_eq!(
        measured,
        minicut::loudness::measure(&m, &p.clips[0], &control).unwrap()
    );
    p.clips[0].effects.noise_reduction = 0.0;
    // New 60 fps output must contain source frames unavailable in the 30 fps proxy.
    let video = root.join("source-rate.mp4");
    export::run(&p, &settings, &video, &control).unwrap();
    let info = probe(&video);
    let stream = &info["streams"][0];
    assert_eq!(stream["avg_frame_rate"], "60/1");
    assert_eq!(stream["nb_read_frames"], "120");
    let raw = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(&video)
        .args([
            "-vf",
            "scale=1:1:flags=area",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(raw.status.success());
    assert_eq!(raw.stdout.len(), 120 * 3);
    assert!(
        raw.stdout
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .len()
            > 100,
        "Export duplicated 30 fps frames"
    );
    // Awkward cut positions and fractional rates must not accumulate rounding drift.
    p.split(17);
    p.split(28);
    let ids = p.clips[..2].iter().map(|c| c.id).collect();
    minicut::transitions::apply(&mut p, &ids, minicut::transitions::Kind::Crossfade, 8);
    let first = HashSet::from([p.clips[0].id]);
    let last = HashSet::from([p.clips[2].id]);
    minicut::transitions::apply(&mut p, &first, minicut::transitions::Kind::FadeIn, 6);
    minicut::transitions::apply(&mut p, &last, minicut::transitions::Kind::FadeOut, 10);
    for rate in [
        FrameRate { num: 25, den: 1 },
        FrameRate {
            num: 24000,
            den: 1001,
        },
        FrameRate {
            num: 30000,
            den: 1001,
        },
        FrameRate {
            num: 60000,
            den: 1001,
        },
    ] {
        let settings = Settings {
            frame_rate: Some(rate),
            ..settings.clone()
        };
        let file = root.join(format!("rate-{}.mp4", rate.num));
        export::run(&p, &settings, &file, &control).unwrap();
        let v = probe(&file);
        assert_eq!(v["streams"][0]["avg_frame_rate"], rate.ffmpeg());
        assert_eq!(
            v["streams"][0]["nb_read_frames"],
            rate.frame_at(p.duration()).to_string()
        );
    }
    // Cached lossless audio remains exportable with the SSD disconnected.
    let offline = root.join("offline.mov");
    fs::rename(&original, &offline).unwrap();
    assert!(export::offline_for(&p, Format::Wav).is_empty());
    export::run(&p, &audio_settings, &root.join("offline.wav"), &control).unwrap();
    fs::rename(offline, &original).unwrap();
    let cancelled = JobControl::default();
    cancelled.cancel();
    let destination = root.join("keep.mp4");
    fs::write(&destination, b"previous export").unwrap();
    assert_eq!(
        export::run(&p, &settings, &destination, &cancelled).unwrap_err(),
        "Cancelled"
    );
    assert_eq!(fs::read(destination).unwrap(), b"previous export");
}
