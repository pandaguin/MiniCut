use minicut::{
    export::{self, Encoder, Settings},
    media::{self, JobControl},
    model::{Media, Project},
    rate::FrameRate,
    render::Plan,
    stabilize::{self, Level},
};
use std::{fs, io::Read, path::Path, path::PathBuf, process::Command, process::Stdio};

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

fn media_for(path: &Path, duration: i64) -> Media {
    Media {
        id: 1,
        original: path.into(),
        proxy: path.into(),
        name: "shaky".into(),
        duration,
        width: 1280,
        height: 720,
        has_audio: false,
        thumbnail: Default::default(),
        hdr: None,
        audio_track: None,
        source_rate: None,
    }
}

/// Shake of a video, measured with the same analysis: RMS motion per second, in pixels at the
/// analysis width (so 30 and 60 fps compare fairly).
fn shake(path: &Path, frames: i64, fps: f32) -> f32 {
    let m = media_for(path, frames);
    let _ = fs::remove_file(stabilize::path(&m));
    stabilize::analyze(&m, &JobControl::default()).unwrap();
    let (_, motion) = stabilize::load(&m).unwrap();
    let n = (motion.len() - 1) as f32;
    (motion[1..]
        .iter()
        .map(|m| m.x * m.x + m.y * m.y)
        .sum::<f32>()
        / n)
        .sqrt()
        * fps
}

/// A shaky handheld-like clip: a textured still moved and tilted by a random walk each frame.
#[test]
fn stabilization_steadies_preview_and_export_at_any_rate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/stabilize");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let texture = root.join("texture.png");
    ffmpeg(&[
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=gray:s=1480x840:d=1,noise=alls=90:allf=u,gblur=sigma=3,eq=contrast=2.5",
        "-frames:v",
        "1",
        texture.to_str().unwrap(),
    ]);
    let mut commands = String::new();
    let (mut x, mut y, mut a, mut seed) = (0.0f32, 0.0f32, 0.0f32, 7u32);
    let mut random = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ((seed >> 8) % 1000) as f32 / 500.0 - 1.0
    };
    for n in 0..150 {
        x = 0.8 * x + 6.0 * random();
        y = 0.8 * y + 6.0 * random();
        a = 0.8 * a + 0.01 * random();
        let (from, to) = (((n as f32 - 0.5) / 30.0).max(0.0), (n as f32 + 0.5) / 30.0);
        commands.push_str(&format!(
            "{from:.6}-{to:.6} [enter] crop x {:.2}, [enter] crop y {:.2}, [enter] rotate a {a:.5};\n",
            100.0 + x,
            60.0 + y
        ));
    }
    let script = root.join("shake.txt");
    fs::write(&script, commands).unwrap();
    let shaky = root.join("shaky.mp4");
    ffmpeg(&[
        "-y",
        "-loop",
        "1",
        "-framerate",
        "30",
        "-t",
        "5",
        "-i",
        texture.to_str().unwrap(),
        "-vf",
        &format!(
            "sendcmd=f='{}',rotate=a=0:c=black,crop=w=1280:h=720:x=100:y=60",
            script.display()
        ),
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "14",
        "-pix_fmt",
        "yuv420p",
        shaky.to_str().unwrap(),
    ]);
    let before = shake(&shaky, 150, 30.0);

    let mut project = Project::default();
    let id = project.alloc_id();
    project.media.push(Media {
        id,
        ..media_for(&shaky, 150)
    });
    project.append(id);
    project.clips[0].effects.stabilize = Level::Standard;
    project.clips[0].effects.limiter = false;
    stabilize::analyze(&project.media[0], &JobControl::default()).unwrap();

    // Preview: the playback render path at the proxy size.
    let plan = Plan::at(&project, 0).unwrap();
    let mut command = plan.video_commands(150).unwrap().remove(0);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut rgb = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut rgb).unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(rgb.len(), 150 * plan.width * plan.height * 3);
    // As in playback, each frame goes through compose, which applies the correction.
    let frame = plan.width * plan.height * 3;
    for (index, chunk) in rgb.chunks_mut(frame).enumerate() {
        plan.compose(index as i64, chunk, None);
    }
    let raw = root.join("preview.rgb");
    fs::write(&raw, &rgb).unwrap();
    let preview = root.join("preview.mp4");
    ffmpeg(&[
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-s",
        &format!("{}x{}", plan.width, plan.height),
        "-framerate",
        "30",
        "-i",
        raw.to_str().unwrap(),
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "14",
        "-pix_fmt",
        "yuv420p",
        preview.to_str().unwrap(),
    ]);
    let steadied = shake(&preview, 150, 30.0);
    println!("shake before {before:.1} px/s, preview {steadied:.1}");
    assert!(
        steadied < before / 3.0,
        "preview: {before:.1} -> {steadied:.1}"
    );

    // Export at 30 and at 60 fps: same steadiness, right frame counts.
    for (rate, frames) in [(FrameRate::FPS30, 150), (FrameRate::COMMON[7], 300)] {
        let out = root.join(format!("export-{}.mp4", frames));
        let settings = Settings {
            encoder: Encoder::X264,
            frame_rate: Some(rate),
            ..Settings::default()
        };
        export::run(
            &export::timeline(&project, None),
            &settings,
            &out,
            &JobControl::default(),
        )
        .unwrap();
        let fps = frames as f32 / 5.0;
        let exported = shake(&out, frames, fps);
        println!("export {fps} fps: {exported:.1} px/s");
        assert!(
            exported < before / 3.0,
            "export {fps} fps: {before:.1} -> {exported:.1}"
        );
    }
}
