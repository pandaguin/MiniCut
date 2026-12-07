use minicut::{
    media,
    model::{Media, Project},
    render::Plan,
    transform::{Aspect, Transform},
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

/// First frame of the clip as rendered by preview (proxy) or export (original, full size).
fn frame(project: &Project, export: bool) -> (Vec<u8>, usize, usize) {
    let mut plan = Plan::at(project, 0).unwrap();
    if export {
        plan.export = true;
        (plan.width, plan.height) = (640, 360);
    }
    let mut command = plan.video_commands(1).unwrap().remove(0);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut rgb = vec![0; plan.width * plan.height * 3];
    child.stdout.take().unwrap().read_exact(&mut rgb).unwrap();
    let _ = child.wait();
    (rgb, plan.width, plan.height)
}

#[derive(Debug, PartialEq)]
enum Color {
    Black,
    Red,
    Blue,
}
fn at(frame: &(Vec<u8>, usize, usize), x: f32, y: f32) -> Color {
    let (rgb, w, h) = frame;
    let i = ((y * *h as f32) as usize * w + (x * *w as f32) as usize) * 3;
    match (rgb[i], rgb[i + 2]) {
        (r, b) if r > 150 && b < 80 => Color::Red,
        (r, b) if b > 150 && r < 80 => Color::Blue,
        (r, b) if r < 40 && b < 40 => Color::Black,
        other => panic!("unexpected color {other:?} at {x},{y}"),
    }
}

/// Preview and export place, crop, scale and rotate the picture identically.
#[test]
fn transforms_render_the_same_in_preview_and_export() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/transform");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    // A 640x360 original: red left half, blue right half; and its 320x180 proxy.
    let original = root.join("original.mov");
    let proxy = root.join("proxy.mp4");
    ffmpeg(&[
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=red:s=640x360:r=30:d=1",
        "-vf",
        "drawbox=x=320:y=0:w=320:h=360:color=blue:t=fill",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "1",
        "-pix_fmt",
        "yuv420p",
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
        proxy.to_str().unwrap(),
    ]);
    let mut project = Project::default();
    let id = project.alloc_id();
    project.media.push(Media {
        id,
        original,
        proxy,
        name: "halves".into(),
        duration: 30,
        width: 320,
        height: 180,
        has_audio: false,
        thumbnail: Default::default(),
        hdr: None,
        audio_track: None,
        source_rate: None,
    });
    project.append(id);
    let check = |transform: Transform, points: &[(f32, f32, Color)]| {
        let mut p = project.clone();
        p.clips[0].effects.transform = transform;
        for export in [false, true] {
            let f = frame(&p, export);
            for (x, y, color) in points {
                assert_eq!(
                    &at(&f, *x, *y),
                    color,
                    "{transform:?} export={export} at {x},{y}"
                );
            }
        }
    };
    use Color::*;
    // Identity: halves as recorded.
    check(Transform::default(), &[(0.25, 0.5, Red), (0.75, 0.5, Blue)]);
    // Half size: black around the picture.
    let half = Transform {
        scale: 0.5,
        ..Default::default()
    };
    check(
        half,
        &[
            (0.1, 0.1, Black),
            (0.9, 0.9, Black),
            (0.4, 0.5, Red),
            (0.6, 0.5, Blue),
        ],
    );
    // Crop the left 30%: that part turns black, the rest stays in place.
    let crop = Transform {
        crop: [0.3, 0.0, 0.0, 0.0],
        ..Default::default()
    };
    check(
        crop,
        &[(0.1, 0.5, Black), (0.4, 0.5, Red), (0.75, 0.5, Blue)],
    );
    // Quarter turn clockwise: the left (red) half goes up; sides beyond the turned picture are black.
    let turn = Transform {
        rotation: 90.0,
        ..Default::default()
    };
    check(
        turn,
        &[
            (0.5, 0.3, Red),
            (0.5, 0.7, Blue),
            (0.1, 0.5, Black),
            (0.9, 0.5, Black),
        ],
    );
    // Moved right by a quarter at half size: centered at 75%.
    let moved = Transform {
        scale: 0.5,
        x: 0.25,
        ..Default::default()
    };
    check(
        moved,
        &[(0.3, 0.5, Black), (0.65, 0.5, Red), (0.85, 0.5, Blue)],
    );
    // Flipped left to right, the halves swap; upside down, they stay.
    let mirrored = Transform {
        flip_h: true,
        ..Default::default()
    };
    check(mirrored, &[(0.25, 0.5, Blue), (0.75, 0.5, Red)]);
    let upside = Transform {
        flip_v: true,
        ..Default::default()
    };
    check(upside, &[(0.25, 0.5, Red), (0.75, 0.5, Blue)]);
    // Flip, then crop: the crop removes the side you see (now blue on the left).
    let flipped_crop = Transform {
        flip_h: true,
        crop: [0.3, 0.0, 0.0, 0.0],
        ..Default::default()
    };
    check(
        flipped_crop,
        &[(0.1, 0.5, Black), (0.4, 0.5, Blue), (0.75, 0.5, Red)],
    );
    // A square crop keeps the middle; the sides are removed.
    let mut square = Transform::default();
    square.set_aspect(Aspect::Square, 16.0 / 9.0);
    check(
        square,
        &[
            (0.15, 0.5, Black),
            (0.85, 0.5, Black),
            (0.45, 0.5, Red),
            (0.55, 0.5, Blue),
        ],
    );
}
