use minicut::{
    media::{self, JobControl},
    model::{Project, STILL},
    render::Plan,
};
use std::{fs, io::Read, path::PathBuf, process::Command, process::Stdio};

fn frames(plan: &Plan, count: i64) -> Vec<Vec<u8>> {
    let mut command = plan.video_commands(count).unwrap().remove(0);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let size = plan.width * plan.height * 3;
    let mut all = vec![0; size * count as usize];
    child.stdout.take().unwrap().read_exact(&mut all).unwrap();
    let _ = child.wait();
    all.chunks(size).map(|f| f.to_vec()).collect()
}
fn difference(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (*x as f64 - *y as f64).abs())
        .sum::<f64>()
        / a.len() as f64
}

/// F holds one frame for 1.5 s, silently, and the clip then continues from that frame.
#[test]
fn a_still_holds_its_frame_silently_and_the_clip_resumes_there() {
    media::check_tools().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".build/test-media/still");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("MINICUT_CACHE_DIR", root.join("cache"));
    let input = root.join("moving.mov");
    let status = Command::new(media::tool("ffmpeg"))
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=320x180:rate=30:duration=4")
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=4",
        ])
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "10",
            "-c:a",
            "pcm_s16le",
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
    let original = project.clone();
    project.insert_still(45).unwrap();
    assert!(project.clips[1].still);

    // The frame the playhead was on.
    let expected = frames(&Plan::at(&original, 45).unwrap(), 1).remove(0);
    let next = frames(&Plan::at(&original, 50).unwrap(), 1).remove(0);
    assert!(
        difference(&expected, &next) > 5.0,
        "the source should be moving"
    );
    // The still's span: every frame is that frame.
    let plan = Plan::at(&project, 45).unwrap();
    assert_eq!(plan.remaining(), STILL);
    for (i, frame) in frames(&plan, STILL).iter().enumerate() {
        assert!(difference(frame, &expected) < 1.0, "frame {i} moved");
    }
    // Silent.
    let sound = plan.render_audio().unwrap();
    assert!(sound.iter().all(|v| v.abs() < 1e-6));
    // Then the clip resumes from the same frame, with its sound.
    let after = Plan::at(&project, 45 + STILL).unwrap();
    assert!(difference(&frames(&after, 1)[0], &expected) < 1.0);
    assert!(after.render_audio().unwrap().iter().any(|v| v.abs() > 0.05));
}
