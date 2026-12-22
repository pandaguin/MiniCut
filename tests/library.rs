use minicut::{
    media::{self, JobControl},
    model::{Project, IMAGE},
    render::Plan,
    tracks::{Item, Kind},
};
use std::{fs, io::Read, path::PathBuf, process::Command, process::Stdio};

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
fn first_frame(plan: &Plan) -> Vec<u8> {
    let mut command = plan.video_commands(1).unwrap().remove(0);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut rgb = vec![0; plan.width * plan.height * 3];
    child.stdout.take().unwrap().read_exact(&mut rgb).unwrap();
    let _ = child.wait();
    // As playback and export do: fades, the image layer and titles go on top.
    plan.compose(0, &mut rgb, None);
    rgb
}
/// The pixel at the frame's center.
fn center(plan: &Plan, rgb: &[u8]) -> [f32; 3] {
    let i = (plan.height / 2 * plan.width + plan.width / 2) * 3;
    [rgb[i] as f32, rgb[i + 1] as f32, rgb[i + 2] as f32]
}
fn mean(rgb: &[u8]) -> [f32; 3] {
    let n = (rgb.len() / 3) as f32;
    let mut m = [0.0; 3];
    for px in rgb.chunks(3) {
        for c in 0..3 {
            m[c] += px[c] as f32 / n;
        }
    }
    m
}

/// Images and sound files import into the library and play from the main and optional tracks.
#[test]
fn images_and_audio_import_and_play_on_any_track() {
    media::check_tools().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/library");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let video = root.join("blue.mov");
    let image = root.join("red.png");
    let sound = root.join("tone.wav");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=blue:s=640x360:r=30:d=2",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=300:sample_rate=48000:duration=2",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-shortest",
        video.to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=red:s=1600x1200",
        "-frames:v",
        "1",
        image.to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=3",
        sound.to_str().unwrap(),
    ]);
    let control = JobControl::default();
    assert_eq!(media::kind_of(&image), media::Kind::Image);
    assert_eq!(media::kind_of(&sound), media::Kind::Audio);
    let mut project = Project::default();
    let mut ids = Vec::new();
    for path in [&video, &image, &sound] {
        let mut m = media::import_any(path, &control).unwrap();
        m.id = project.alloc_id();
        ids.push(m.id);
        project.media.push(m);
    }
    let (v, i, a) = (ids[0], ids[1], ids[2]);
    let picture = project.media(i).unwrap();
    assert!(picture.is_image() && !picture.has_audio);
    // The 4:3 picture's proxy fits 1280×720.
    assert_eq!((picture.width, picture.height), (960, 720));
    assert!(project.media(a).unwrap().audio_only());
    // Main track: the video, then the image (a 5 s still), then the sound file.
    project.insert_clip(v, i64::MAX).unwrap();
    project.insert_clip(i, i64::MAX).unwrap();
    project.insert_clip(a, i64::MAX).unwrap();
    assert!(project.clips[1].still && project.clips[1].duration == IMAGE);
    assert!(project.validate().is_ok());
    // The frame size follows the first picture (the 640×360 video).
    let blue = first_frame(&Plan::at(&project, 10).unwrap());
    assert!(mean(&blue)[2] > 200.0);
    // The image holds red for its whole length (pillarboxed: it is 4:3), without sound.
    let start = project.clips[0].duration;
    for t in [start, start + IMAGE - 1] {
        let plan = Plan::at(&project, t).unwrap();
        let red = center(&plan, &first_frame(&plan));
        assert!(red[0] > 200.0 && red[2] < 40.0, "{red:?} at {t}");
    }
    assert!(Plan::at(&project, start)
        .unwrap()
        .render_audio()
        .unwrap()
        .iter()
        .all(|s| s.abs() < 1e-6));
    // The sound file shows black, with its sound.
    let tail = start + IMAGE + 5;
    let plan = Plan::at(&project, tail).unwrap();
    assert!(mean(&first_frame(&plan)).iter().all(|c| *c < 5.0));
    assert!(plan.render_audio().unwrap().iter().any(|s| s.abs() > 0.05));
    // The image on the top track covers the video.
    let item_id = project.alloc_id();
    project.tracks.items.push(Item {
        id: item_id,
        kind: Kind::Broll,
        start: 0,
        duration: 30,
        source_in: 0,
        media: Some(i),
        text: String::new(),
        typography: Default::default(),
        overlay: Default::default(),
        effects: Default::default(),
    });
    let item = project.tracks.items[0].clone();
    project.tracks.validate_item(&project, &item).unwrap();
    let plan = Plan::at(&project, 10).unwrap();
    let covered = center(&plan, &first_frame(&plan));
    assert!(covered[0] > 200.0 && covered[2] < 40.0, "{covered:?}");
    // The top-track item's own settings apply to it: darker with exposure −2.
    project.tracks.items[0].effects.exposure = -2.0;
    let plan = Plan::at(&project, 10).unwrap();
    let darker = center(&plan, &first_frame(&plan));
    assert!(darker[0] < covered[0] - 80.0, "{darker:?}");
    // A music item's own volume applies to its sound.
    let music = project.alloc_id();
    project.tracks.items.push(Item {
        id: music,
        kind: Kind::Audio,
        start: 40,
        duration: 30,
        source_in: 0,
        media: Some(a),
        text: String::new(),
        typography: Default::default(),
        overlay: Default::default(),
        effects: Default::default(),
    });
    let level = |p: &Project| {
        let s = Plan::at(p, 45).unwrap().render_audio().unwrap();
        (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt()
    };
    // Only the music item is measured: the video's own sound is muted.
    project.clips[0].effects.volume_db = -60.0;
    let loud = level(&project);
    project.tracks.items[1].effects.volume_db = -30.0;
    project.tracks.items[1].effects.limiter = false;
    let quiet = level(&project);
    assert!(quiet < loud / 5.0, "{loud} -> {quiet}");
}

/// MP3s import, with or without cover art and at any rate: the lossless 48 kHz copy keeps
/// all their sound. (WavPack used to refuse the short first block a resampled MP3 starts with.)
#[test]
fn mp3_files_import_with_their_whole_sound() {
    media::check_tools().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/mp3");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let art = root.join("art.jpg");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=red:s=300x300",
        "-frames:v",
        "1",
        art.to_str().unwrap(),
    ]);
    let covered = root.join("covered.mp3");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100:duration=3",
        "-i",
        art.to_str().unwrap(),
        "-map",
        "0",
        "-map",
        "1",
        "-c:a",
        "libmp3lame",
        "-c:v",
        "copy",
        "-disposition:v",
        "attached_pic",
        "-id3v2_version",
        "3",
        covered.to_str().unwrap(),
    ]);
    let mono = root.join("mono.mp3");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=22050:duration=3",
        "-ac",
        "1",
        mono.to_str().unwrap(),
    ]);
    let control = JobControl::default();
    for path in [&covered, &mono] {
        assert_eq!(media::kind_of(path), media::Kind::Audio);
        let m = media::import_any(path, &control).unwrap();
        assert!(m.audio_only());
        let out = Command::new(media::tool("ffmpeg"))
            .args(["-v", "error", "-i"])
            .arg(minicut::voice::source_path(&m))
            .args(["-f", "f32le", "-"])
            .output()
            .unwrap();
        let seconds = out.stdout.len() as f64 / (2.0 * 4.0 * 48000.0);
        assert!(
            (seconds - 3.0).abs() < 0.1,
            "{} lasts {seconds} s",
            path.display()
        );
    }
}

/// An image on the top track is a layer over the video: its transparent parts, its opacity,
/// its fades, its size and place, and a removed white background all let the video show.
#[test]
fn top_track_images_are_layers_over_the_video() {
    use minicut::tracks::Key;
    media::check_tools().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/layers");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let video = root.join("blue.mov");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=blue:s=640x360:r=30:d=2",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        video.to_str().unwrap(),
    ]);
    // A 16:9 picture: a red block in the middle, see-through around it (a logo), or on
    // plain white.
    let picture = |path: &PathBuf, around: [u8; 4], format: &str| {
        let (w, h) = (320, 180);
        let mut raw = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let inside = (80..240).contains(&x) && (45..135).contains(&y);
                raw.extend_from_slice(if inside { &[255, 0, 0, 255] } else { &around });
            }
        }
        let rgba = root.join("raw.rgba");
        fs::write(&rgba, raw).unwrap();
        ffmpeg(&[
            "-v",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            "320x180",
            "-i",
            rgba.to_str().unwrap(),
            "-frames:v",
            "1",
            "-pix_fmt",
            format,
            path.to_str().unwrap(),
        ]);
    };
    let logo = root.join("logo.png");
    picture(&logo, [0, 255, 0, 0], "rgba");
    let card = root.join("card.png");
    picture(&card, [255, 255, 255, 255], "rgb24");
    let control = JobControl::default();
    let mut project = Project::default();
    let mut ids = Vec::new();
    for path in [&video, &logo, &card] {
        let mut m = media::import_any(path, &control).unwrap();
        m.id = project.alloc_id();
        ids.push(m.id);
        project.media.push(m);
    }
    project.insert_clip(ids[0], i64::MAX).unwrap();
    let id = project.alloc_id();
    project.tracks.items.push(Item {
        id,
        kind: Kind::Broll,
        start: 0,
        duration: 40,
        source_in: 0,
        media: Some(ids[1]),
        text: String::new(),
        typography: Default::default(),
        overlay: Default::default(),
        effects: Default::default(),
    });
    let at = |project: &Project, t: i64, export: bool| {
        let mut plan = Plan::at(project, t).unwrap();
        plan.export = export;
        let rgb = first_frame(&plan);
        let px = |x: usize, y: usize| {
            let i = (y * plan.width + x) * 3;
            [rgb[i], rgb[i + 1], rgb[i + 2]]
        };
        let (w, h) = (plan.width, plan.height);
        (px(w / 2, h / 2), px(w / 20, h / 20), px(w * 7 / 8, h / 2))
    };
    let red = |p: [u8; 3]| p[0] > 200 && p[1] < 40 && p[2] < 40;
    let blue = |p: [u8; 3]| p[2] > 200 && p[0] < 40 && p[1] < 40;
    // The block covers the middle; around it the video shows, in preview and export.
    for export in [false, true] {
        let (middle, corner, _) = at(&project, 10, export);
        assert!(red(middle), "{middle:?}");
        assert!(blue(corner), "{corner:?}");
    }
    // Half opacity: half red, half blue.
    project.tracks.items[0].overlay.opacity = 0.5;
    let (middle, ..) = at(&project, 10, false);
    assert!(
        (100..156).contains(&middle[0]) && (100..156).contains(&middle[2]),
        "{middle:?}"
    );
    // A fade in: not there at first, fully there after it.
    project.tracks.items[0].overlay = minicut::tracks::Overlay {
        fade_in: 15,
        ..Default::default()
    };
    assert!(blue(at(&project, 0, false).0));
    assert!(red(at(&project, 20, false).0));
    // Smaller and on the right: the middle shows the video, the right the block.
    project.tracks.items[0].overlay = Default::default();
    let t = &mut project.tracks.items[0].effects.transform;
    (t.scale, t.x) = (0.3, 0.375);
    let (middle, _, right) = at(&project, 10, false);
    assert!(blue(middle) && red(right), "{middle:?} {right:?}");
    // The card on white covers everything until its white is removed.
    project.tracks.items[0].effects = Default::default();
    project.tracks.items[0].media = Some(ids[2]);
    let (_, corner, _) = at(&project, 10, false);
    assert!(corner.iter().all(|c| *c > 230), "{corner:?}");
    project.tracks.items[0].overlay.key = Key::White;
    let (middle, corner, _) = at(&project, 10, false);
    assert!(red(middle) && blue(corner), "{middle:?} {corner:?}");
    let item = project.tracks.items[0].clone();
    project.tracks.validate_item(&project, &item).unwrap();
}
