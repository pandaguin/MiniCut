use minicut::{
    media,
    model::{Media, Project},
    render::Plan,
    transitions::{self, Kind},
};
use std::{collections::HashSet, fs, path::PathBuf, process::Command};

fn video(plan: &Plan) -> Vec<Vec<u8>> {
    let frames = plan.remaining();
    let size = plan.width * plan.height * 3;
    let decoded: Vec<_> = plan
        .video_commands(frames)
        .unwrap()
        .into_iter()
        .map(|mut command| {
            let output = command.output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout.len(), size * frames as usize);
            output.stdout
        })
        .collect();
    (0..frames as usize)
        .map(|i| {
            let mut rgb = decoded[0][i * size..(i + 1) * size].to_vec();
            plan.compose(
                i as i64,
                &mut rgb,
                decoded.get(1).map(|data| &data[i * size..(i + 1) * size]),
            );
            rgb
        })
        .collect()
}
fn audio(plan: &Plan) -> Vec<f32> {
    let samples = plan.render_audio().unwrap();
    assert_eq!(samples.len(), plan.remaining() as usize * 1600 * 2);
    samples
}
fn center(plan: &Plan, rgb: &[u8]) -> [u8; 3] {
    let offset = (plan.height / 2 * plan.width + plan.width / 2) * 3;
    rgb[offset..offset + 3].try_into().unwrap()
}

#[test]
fn real_decoding_blends_video_and_audio_and_holds_source_edges() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/transitions");
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let mut project = Project::default();
    for (color, size, tone) in [("red", "160x90", 0.2), ("blue", "90x160", -0.2)] {
        let path = root.join(format!("{color}.mov"));
        let output = Command::new(media::tool("ffmpeg"))
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s={size}:r=30:d=3"),
                "-f",
                "lavfi",
                "-i",
                &format!("aevalsrc={tone}|{tone}:s=48000:d=3"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "0",
                "-threads",
                "1",
                "-c:a",
                "pcm_f32le",
                "-shortest",
            ])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let id = project.alloc_id();
        project.media.push(Media {
            id,
            original: path.clone(),
            proxy: path,
            thumbnail: Default::default(),
            hdr: None,
            audio_track: None,
            name: color.into(),
            duration: 90,
            width: if color == "red" { 160 } else { 90 },
            height: if color == "red" { 90 } else { 160 },
            has_audio: true,
            source_rate: None,
        });
        project.append(id);
        project.clips.last_mut().unwrap().effects.limiter = false;
    }
    // With source handles available, a midpoint seek must match continuous rendering.
    for c in &mut project.clips {
        c.source_in = 15;
        c.duration = 60;
    }
    let selected = HashSet::from([project.clips[0].id]);
    transitions::apply(&mut project, &selected, Kind::Crossfade, 30);
    let plan = Plan::at(&project, 45).unwrap();
    plan.validate().unwrap();
    assert_eq!((plan.end, plan.inputs.len()), (75, 2));
    let frames = video(&plan);
    let samples = audio(&plan);
    let first = center(&plan, &frames[0]);
    let middle = center(&plan, &frames[15]);
    let last = center(&plan, &frames[29]);
    assert!(first[0] > 245 && first[2] < 5, "{first:?}");
    assert!(
        (115..140).contains(&middle[0]) && (115..140).contains(&middle[2]),
        "{middle:?}"
    );
    assert!(last[0] < 5 && last[2] > 245, "{last:?}");
    // Portrait destination is letterboxed consistently with the timeline canvas.
    assert_eq!(&frames[29][..3], &[0, 0, 0]);
    for frame in [0, 5, 15, 29] {
        let expected = 0.2 - 0.4 * frame as f32 / 29.0;
        assert!((samples[frame * 1600 * 2] - expected).abs() < 0.0001);
    }
    let seek = Plan::at(&project, 60).unwrap();
    assert_eq!(video(&seek), frames[15..]);
    let seek_audio = audio(&seek);
    for (actual, expected) in seek_audio.iter().zip(&samples[15 * 1600 * 2..]) {
        assert!((actual - expected).abs() < 0.00001);
    }

    // At true file edges, missing pictures are held; missing audio is silent.
    for c in &mut project.clips {
        c.source_in = 0;
        c.duration = 90;
    }
    let edge = Plan::at(&project, 75).unwrap();
    let edge_frames = video(&edge);
    let edge_audio = audio(&edge);
    assert_eq!(center(&edge, &edge_frames[0]), first);
    assert_eq!(center(&edge, &edge_frames[29]), last);
    assert!((edge_audio[5 * 1600 * 2] - 0.2 * (1.0 - 5.0 / 29.0)).abs() < 0.0001);
    assert!((edge_audio[25 * 1600 * 2] - (-0.2 * 25.0 / 29.0)).abs() < 0.0001);
    assert_eq!(video(&Plan::at(&project, 90).unwrap()), edge_frames[15..]);

    // Black fades affect picture only; the last clip cannot crossfade past the end.
    transitions::apply(&mut project, &selected, Kind::FadeOut, 30);
    transitions::apply(&mut project, &selected, Kind::FadeIn, 30);
    let black = Plan::at(&project, 0).unwrap();
    let black_frames = video(&black);
    assert!(black_frames[0].iter().all(|v| *v == 0));
    assert!(black_frames[89].iter().all(|v| *v == 0));
    assert_eq!(center(&black, &black_frames[29]), first);
    assert!((audio(&black)[0] - 0.2).abs() < 0.0001);
    let mut silent = project.clone();
    silent.media[1].has_audio = false;
    transitions::apply(&mut silent, &selected, Kind::Crossfade, 30);
    let silent_audio = audio(&Plan::at(&silent, 75).unwrap());
    assert!(silent_audio[29 * 1600 * 2..]
        .iter()
        .all(|v| v.abs() < 0.00001));

    // Sound fades ramp from and to silence, independent of picture fades and crossfades.
    let mut sound = project.clone();
    transitions::apply(&mut sound, &selected, Kind::AudioFadeIn, 30);
    transitions::apply(&mut sound, &selected, Kind::AudioFadeOut, 15);
    transitions::apply(&mut sound, &selected, Kind::Crossfade, 30);
    let t = sound.clips[0].transitions;
    assert_eq!((t.audio_fade_in, t.audio_fade_out, t.fade_in), (30, 15, 30));
    let start = Plan::at(&sound, 0).unwrap();
    assert!(video(&start)[0].iter().all(|v| *v == 0));
    let ramp = audio(&start);
    let at = |samples: &[f32], frame: usize| samples[frame * 1600 * 2];
    assert!(at(&ramp, 0).abs() < 0.0001);
    assert!((at(&ramp, 15) - 0.1).abs() < 0.0001);
    assert!((at(&ramp, 30) - 0.2).abs() < 0.0001);
    assert!((at(&ramp, 60) - 0.2).abs() < 0.0001);
    let resumed = audio(&Plan::at(&sound, 15).unwrap());
    assert!((at(&resumed, 0) - 0.1).abs() < 0.0001);
    // Inside the crossfade the outgoing sound carries both its fade-out and the blend.
    let join = audio(&Plan::at(&sound, 75).unwrap());
    // The incoming clip has no source audio before its first frame, so only the outgoing sound plays here.
    let expected = 0.2 * (5.0 / 15.0) * (1.0 - 10.0 / 29.0);
    assert!((at(&join, 10) - expected).abs() < 0.0001);
    assert!((at(&join, 0) - 0.2).abs() < 0.0001);

    // Session for isolated native UI verification, never the user's active project.
    transitions::apply(&mut project, &selected, Kind::Crossfade, 30);
    let last_id = project.clips[1].id;
    transitions::apply(&mut project, &HashSet::from([last_id]), Kind::FadeOut, 30);
    media::save_project(&project, &root.join("session/Autosave.minicut")).unwrap();
}
