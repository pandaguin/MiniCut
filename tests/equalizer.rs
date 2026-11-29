use minicut::{
    equalizer::PRESETS,
    media::{self, JobControl},
    model::Project,
    render::Plan,
};
use std::{fs, path::PathBuf, process::Command};

/// Level in dB of one frequency in the left channel (Goertzel over whole cycles).
fn tone(samples: &[f32], hz: f32) -> f32 {
    let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
    let n = left.len();
    let w = 2.0 * std::f64::consts::PI * hz as f64 / 48000.0;
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for x in &left {
        let s = *x as f64 + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    let power = s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2;
    (20.0 * (2.0 * power.sqrt() / n as f64).log10()) as f32
}

/// The presets really filter the sound: hum is notched, rumble is cut, speech range is kept.
#[test]
fn presets_shape_the_rendered_sound_as_drawn() {
    media::check_tools().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/equalizer");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let input = root.join("tones.mov");
    let status = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("color=c=gray:s=320x180:r=30:d=4")
        .args(["-f", "lavfi", "-i"])
        .arg("aevalsrc='0.1*sin(2*PI*40*t)+0.1*sin(2*PI*50*t)+0.1*sin(2*PI*1000*t)':s=48000:d=4")
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "pcm_s24le",
            "-shortest",
        ])
        .arg(&input)
        .status()
        .unwrap();
    assert!(status.success());
    let mut media = media::import(&input, &JobControl::default()).unwrap();
    let mut project = Project::default();
    media.id = project.alloc_id();
    let id = media.id;
    project.media.push(media);
    project.append(id);
    let render = |project: &Project, preset: &str| {
        let mut p = project.clone();
        p.clips[0].effects.limiter = false;
        p.clips[0].effects.equalizer = (PRESETS.iter().find(|x| x.name == preset).unwrap().build)();
        // The middle two seconds, away from the clip's edges.
        let all = Plan::at(&p, 0).unwrap().render_audio().unwrap();
        all[48000 * 2..48000 * 2 * 3].to_vec()
    };
    let flat = render(&project, "Flat");
    let hum = render(&project, "Hum 50 Hz");
    let wind = render(&project, "Wind and rumble");
    let levels = |s: &[f32]| (tone(s, 40.0), tone(s, 50.0), tone(s, 1000.0));
    let (f40, f50, f1k) = levels(&flat);
    let (h40, h50, h1k) = levels(&hum);
    let (w40, _, w1k) = levels(&wind);
    println!(
        "flat {f40:.1} {f50:.1} {f1k:.1} · hum {h40:.1} {h50:.1} {h1k:.1} · wind {w40:.1} {w1k:.1}"
    );
    // Three −20 dBFS tones in a mono source, heard at −3 dB in each stereo channel.
    assert!((f50 + 23.0).abs() < 0.5 && (f1k + 23.0).abs() < 0.5);
    // Hum 50 Hz: a deep notch at 50 Hz, while 40 Hz (a third of an octave away) and 1 kHz stay.
    assert!(f50 - h50 > 12.0, "hum notch {f50} -> {h50}");
    assert!((f40 - h40).abs() < 2.0 && (f1k - h1k).abs() < 0.5);
    // Wind and rumble: 24 dB/oct below 120 Hz takes about 38 dB off 40 Hz.
    assert!(f40 - w40 > 30.0, "rumble cut {f40} -> {w40}");
    assert!((f1k - w1k).abs() < 0.5);
}
