use minicut::{
    export::{self, Encoder, Format, Settings},
    media::{self, JobControl},
    model::Project,
    render::Plan,
    tracks::{Item, Kind},
};
use std::{fs, path::Path, process::Command};

fn ffmpeg(args: &[&str]) -> Vec<u8> {
    let out = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-nostdin", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn frame(file: &Path, t: f64) -> Vec<u8> {
    ffmpeg(&[
        "-ss",
        &t.to_string(),
        "-i",
        file.to_str().unwrap(),
        "-frames:v",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-",
    ])
}
#[test]
fn layers_share_time_picture_and_audio_in_preview_and_export() {
    let root = std::env::temp_dir().join(format!("minicut-layers-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let original = root.join("base.mov");
    let broll = root.join("cover.mov");
    let sound = root.join("music.wav");
    for (file, color, value) in [(&original, "red", "0.12"), (&broll, "blue", "0.6")] {
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color={color}:s=320x180:r=30:d=2"),
            "-f",
            "lavfi",
            "-i",
            &format!("aevalsrc={value}|{value}:s=48000:d=2"),
            "-c:v",
            "libx264",
            "-c:a",
            "pcm_f32le",
            file.to_str().unwrap(),
        ]);
    }
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=0.20|0.08:s=48000:d=2",
        "-c:a",
        "pcm_f32le",
        sound.to_str().unwrap(),
    ]);
    let control = JobControl::default();
    let mut project = Project::default();
    for mut m in [
        media::import(&original, &control).unwrap(),
        media::import(&broll, &control).unwrap(),
        media::import_audio(&sound, &control).unwrap(),
    ] {
        m.id = project.alloc_id();
        project.media.push(m);
    }
    project.append(1);
    for (kind, start, duration, media, text) in [
        (Kind::Broll, 12, 30, Some(2), ""),
        (Kind::Audio, 10, 35, Some(3), ""),
        (Kind::Text, 16, 14, None, "MiniCut"),
    ] {
        let id = project.alloc_id();
        project.tracks.items.push(Item {
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
            id,
            kind,
            start,
            duration,
            media,
            source_in: 0,
            text: text.into(),
        });
    }
    let title = project
        .tracks
        .items
        .iter_mut()
        .find(|i| i.kind == Kind::Text)
        .unwrap();
    title.text = "MiniCut\nA second line".into();
    title.typography.font = 1;
    title.typography.alignment = minicut::tracks::TextAlignment::Left;
    title.typography.position = [0.3, 0.3];
    title.typography.size = 0.09;
    title.typography.subtitle_enabled = true;
    title.typography.subtitle = "A smaller subtitle".into();
    title.typography.subtitle_size = 0.035;
    title.typography.background = minicut::tracks::Backdrop::Black;
    title.typography.decoration = minicut::tracks::Decoration::Accent;
    project.tracks.curves[0].put(0, -6.0206);
    project.tracks.curves[1].put(10, 0.);
    project.tracks.curves[1].put(30, -12.0412);
    project.version = 11;
    let saved = root.join("layers.minicut");
    media::save_project(&project, &saved).unwrap();
    assert_eq!(project, media::load_project(&saved).unwrap());
    assert_eq!(Plan::at(&project, 0).unwrap().end, 10);
    let plan = Plan::at(&project, 20).unwrap();
    assert_eq!(plan.end, 30);
    let mut rgb = plan
        .video_commands(1)
        .unwrap()
        .remove(0)
        .output()
        .unwrap()
        .stdout;
    plan.compose(0, &mut rgb, None);
    assert!(rgb[2] > 180 && rgb[0] < 40);
    assert!(rgb
        .as_chunks::<3>()
        .0
        .iter()
        .any(|c| c.iter().all(|&v| v > 185)));
    // A seek in the middle of the ramp uses timeline time on both stereo channels.
    // Prepare the base audio as in export so the reference signal is sample-exact.
    minicut::voice::prepare_source(&project.media[0], &control).unwrap();
    let preview = plan.render_audio().unwrap();
    assert!(
        (preview[0] - 0.16).abs() < 0.001 && (preview[1] - 0.10).abs() < 0.001,
        "{:?}",
        &preview[..2]
    );
    let wav = root.join("export.wav");
    let mp4 = root.join("export.mp4");
    for (format, file) in [(Format::Wav, &wav), (Format::Video, &mp4)] {
        export::run(
            &project,
            &Settings {
                format,
                encoder: Encoder::X264,
                ..Default::default()
            },
            file,
            &control,
        )
        .unwrap();
    }
    let raw = ffmpeg(&["-i", wav.to_str().unwrap(), "-f", "f32le", "-"]);
    let samples: Vec<_> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(samples.len(), 60 * 1600 * 2);
    for (a, b) in samples[20 * 3200..30 * 3200].iter().zip(&preview) {
        assert!((a - b).abs() < 0.0002);
    }
    assert!((samples[50 * 3200] - 0.06).abs() < 0.0002);
    for (t, blue, title) in [
        (0.1, false, false),
        (0.45, true, false),
        (0.7, true, true),
        (1.2, true, false),
        (1.8, false, false),
    ] {
        let rgb = frame(&mp4, t);
        let c = &rgb[..3];
        assert_eq!(c[2] > c[0], blue);
        assert_eq!(
            rgb.as_chunks::<3>()
                .0
                .iter()
                .any(|c| c.iter().all(|&v| v > 185)),
            title
        );
    }
    project.split(25);
    project.clips[0].transitions.crossfade = 10;
    let overlap = Plan::at(&project, 22).unwrap();
    assert_eq!(overlap.inputs.len(), 2);
    assert_eq!(overlap.video_commands(1).unwrap().len(), 1);
    let mixed = overlap.render_audio().unwrap();
    let offset = 2 * 1600 * 2;
    for (&sample, &reference) in mixed.iter().zip(&preview[offset..]) {
        assert!((sample - reference).abs() < 0.0002);
    }
    let selected = export::timeline(&project, Some(&[project.clips[1].id].into_iter().collect()));
    let mut checked = selected.clone();
    checked.validate().unwrap();
    let selected_plan = Plan::at(&selected, 0).unwrap();
    assert!(selected_plan.title.is_some());
    assert_eq!(selected_plan.extra.unwrap().clip.source_in, 15);
    assert!((selected.tracks.curves[1].at(0.) - project.tracks.curves[1].at(25.)).abs() < 0.001);
    fs::remove_dir_all(root).unwrap();
}
