use minicut::{
    export::{self, Encoder, Format, Settings},
    media::{self, JobControl},
    model::{Media, Project},
    transitions::{self, Kind},
};
use serde_json::Value;
use std::{collections::HashSet, fs, path::Path, path::PathBuf, process::Command};

fn software_settings() -> Settings {
    Settings {
        encoder: Encoder::X264,
        ..Settings::default()
    }
}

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
fn probe(path: &Path) -> Value {
    let out = Command::new(media::tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-count_frames",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}
fn stream<'a>(info: &'a Value, kind: &str) -> &'a Value {
    info["streams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["codec_type"] == kind)
        .unwrap()
}
/// Center pixel of the frame at `time` seconds, as RGB.
fn pixel(path: &Path, time: f64) -> [u8; 3] {
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-ss", &format!("{time}"), "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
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
    assert!(out.status.success());
    [out.stdout[0], out.stdout[1], out.stdout[2]]
}
fn samples(path: &Path) -> Vec<f32> {
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "f32le", "-ac", "2", "-ar", "48000", "-"])
        .output()
        .unwrap();
    out.stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}
fn close(a: [u8; 3], b: [u8; 3], tolerance: i32) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (*x as i32 - y as i32).abs() <= tolerance)
}

/// Requires FFmpeg with libx264 and libmp3lame. Synthetic media only.
#[test]
fn exports_from_originals_with_edits_in_every_format() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/export");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let mut project = Project::default();
    for (color, tone) in [("red", 0.2), ("blue", -0.2)] {
        // A 640x360 "original" with steady sound, and its 320x180 proxy.
        let original = root.join(format!("{color}-original.mov"));
        let proxy = root.join(format!("{color}-proxy.mp4"));
        ffmpeg(&[
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:s=640x360:r=30:d=3"),
            "-f",
            "lavfi",
            "-i",
            &format!("aevalsrc={tone}|{tone}:s=48000:d=3"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-c:a",
            "pcm_f32le",
            "-shortest",
            original.to_str().unwrap(),
        ]);
        ffmpeg(&[
            "-y",
            "-i",
            original.to_str().unwrap(),
            "-vf",
            "scale=320:180",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            proxy.to_str().unwrap(),
        ]);
        let id = project.alloc_id();
        project.media.push(Media {
            id,
            original,
            proxy,
            name: color.into(),
            duration: 90,
            width: 320,
            height: 180,
            has_audio: true,
            source_rate: None,
            thumbnail: Default::default(),
            hdr: None,
            audio_track: None,
        });
        project.append(id);
        project.clips.last_mut().unwrap().effects.limiter = false;
    }
    let first = HashSet::from([project.clips[0].id]);
    transitions::apply(&mut project, &first, Kind::FadeIn, 15);
    transitions::apply(&mut project, &first, Kind::Crossfade, 30);
    let control = JobControl::default();

    // Video, x264: full source size from the originals, YouTube-friendly stream.
    let settings = Settings {
        encoder: Encoder::X264,
        ..software_settings()
    };
    let mp4 = root.join("out.mp4");
    export::run(&export::timeline(&project, None), &settings, &mp4, &control).unwrap();
    let info = probe(&mp4);
    let v = stream(&info, "video");
    assert_eq!(
        (v["codec_name"].as_str(), v["profile"].as_str()),
        (Some("h264"), Some("High"))
    );
    assert_eq!(
        (v["width"].as_u64(), v["height"].as_u64()),
        (Some(640), Some(360))
    );
    assert_eq!(v["pix_fmt"], "yuv420p");
    assert_eq!(v["color_space"], "bt709");
    assert_eq!(v["avg_frame_rate"], "30/1");
    assert_eq!(v["nb_read_frames"], "180");
    let a = stream(&info, "audio");
    assert_eq!(
        (
            a["codec_name"].as_str(),
            a["sample_rate"].as_str(),
            a["channels"].as_u64()
        ),
        (Some("aac"), Some("48000"), Some(2))
    );
    let duration: f64 = info["format"]["duration"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((duration - 6.0).abs() < 0.05, "{duration}");
    let original = |name: &str| root.join(format!("{name}-original.mov"));
    assert!(
        close(pixel(&mp4, 0.0), [0, 0, 0], 4),
        "{:?}",
        pixel(&mp4, 0.0)
    );
    assert!(
        close(pixel(&mp4, 1.5), pixel(&original("red"), 1.5), 6),
        "{:?}",
        pixel(&mp4, 1.5)
    );
    assert!(
        close(pixel(&mp4, 4.5), pixel(&original("blue"), 1.5), 6),
        "{:?}",
        pixel(&mp4, 4.5)
    );
    let mid = pixel(&mp4, 3.0);
    assert!(mid[0] > 90 && mid[2] > 90, "crossfade middle {mid:?}");
    assert!(!fs::read_dir(&root).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .ends_with(".part")));

    // WAV: the exact sound, sample-aligned: red's tone, the blend, blue's tone.
    let wav = root.join("out.wav");
    let settings = Settings {
        format: Format::Wav,
        ..software_settings()
    };
    export::run(&export::timeline(&project, None), &settings, &wav, &control).unwrap();
    let s = samples(&wav);
    assert_eq!(s.len(), 180 * 1600 * 2);
    let at = |t: f64| s[(t * 48000.0) as usize * 2];
    // The fade-in is a picture fade; sound starts at full level.
    assert!((at(0.0) - 0.2).abs() < 1e-3 && (at(1.5) - 0.2).abs() < 1e-3);
    // At the cut the clips have no handles: red's sound has ended, blue's is 15/29 in.
    assert!((at(3.0) + 0.2 * 15.0 / 29.0).abs() < 1e-3, "{}", at(3.0));
    // Before the cut: red at 26/29 of the blend, blue not started yet (no handle).
    assert!((at(2.6) - 0.2 * 26.0 / 29.0).abs() < 1e-3, "{}", at(2.6));
    assert!((at(4.5) + 0.2).abs() < 1e-3);
    assert_eq!(stream(&probe(&wav), "audio")["bits_per_sample"], 24);

    // MP3 at 320 kbps.
    let mp3 = root.join("out.mp3");
    let settings = Settings {
        format: Format::Mp3,
        ..software_settings()
    };
    export::run(&export::timeline(&project, None), &settings, &mp3, &control).unwrap();
    let info = probe(&mp3);
    assert_eq!(stream(&info, "audio")["codec_name"], "mp3");
    assert_eq!(stream(&info, "audio")["bit_rate"], "320000");

    // Selected clips only: just blue, without the crossfade from red; upscaled to 720p.
    let blue = HashSet::from([project.clips[1].id]);
    let settings = Settings {
        resolution: Some(720),
        selection_only: true,
        ..software_settings()
    };
    let part = root.join("blue.mp4");
    export::run(
        &export::timeline(&project, Some(&blue)),
        &settings,
        &part,
        &control,
    )
    .unwrap();
    let info = probe(&part);
    let v = stream(&info, "video");
    assert_eq!(
        (v["width"].as_u64(), v["height"].as_u64()),
        (Some(1280), Some(720))
    );
    assert_eq!(v["nb_read_frames"], "90");
    assert!(close(pixel(&part, 0.0), pixel(&original("blue"), 0.0), 6));

    // Offline original: refused unless proxies are allowed, then rendered at proxy size.
    let mut offline = project.clone();
    offline.media[0].original = root.join("missing.mov");
    assert_eq!(export::offline(&offline), vec!["red".to_string()]);
    let err = export::run(
        &export::timeline(&offline, None),
        &software_settings(),
        &root.join("x.mp4"),
        &control,
    )
    .unwrap_err();
    assert!(err.contains("offline"), "{err}");
    let settings = Settings {
        proxies_for_offline: true,
        ..software_settings()
    };
    let fallback = root.join("fallback.mp4");
    export::run(
        &export::timeline(&offline, None),
        &settings,
        &fallback,
        &control,
    )
    .unwrap();
    let v = probe(&fallback);
    assert_eq!(stream(&v, "video")["width"], 320);
}
