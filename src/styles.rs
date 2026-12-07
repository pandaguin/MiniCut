//! Small, cancellable previews from one representative proxy frame per selection.
use eframe::egui::{self, TextureHandle};
use minicut::{
    grading::{self, Grading},
    lut::Cube,
    media::{self, JobControl},
    model::{seconds, Clip, Media},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Read,
    process::{Command, Stdio},
    sync::{mpsc, Arc},
    thread,
};

pub fn preset_key(index: usize) -> String {
    format!("preset-{index}")
}
pub fn lut_key(lut: &Cube) -> String {
    format!("lut-{}", lut.id())
}

type PreviewImages = Result<Vec<(String, Vec<u8>)>, String>;

#[derive(Default)]
pub struct Previews {
    pub textures: HashMap<String, TextureHandle>,
    key: String,
    job: Option<(JobControl, mpsc::Receiver<PreviewImages>)>,
    pub error: Option<String>,
}
impl Drop for Previews {
    fn drop(&mut self) {
        if let Some((job, _)) = &self.job {
            job.cancel();
        }
    }
}
impl Previews {
    pub fn update(&mut self, ctx: &egui::Context, media: &Media, clip: &Clip, looks: &[Arc<Cube>]) {
        let mut effects = clip.effects.clone();
        effects.grading.preset = 0;
        effects.grading.lut_id = None;
        effects.grading.lut = None;
        effects.grading.mix = 1.0;
        let key = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&(
                    &media.proxy,
                    clip.source_in,
                    clip.duration,
                    &effects,
                    looks.iter().map(|l| l.id()).collect::<Vec<_>>()
                ))
                .unwrap_or_default()
            )
        );
        if key != self.key {
            if let Some((job, _)) = self.job.take() {
                job.cancel();
            }
            self.key = key;
            self.textures.clear();
            self.error = None;
            let (tx, rx) = mpsc::channel();
            let control = JobControl::default();
            let worker = control.clone();
            let repaint = ctx.clone();
            let media = media.clone();
            let source = if clip.still {
                clip.source_in
            } else {
                clip.source_in + clip.source_ticks(clip.duration) / 2
            };
            let looks = looks.to_vec();
            thread::spawn(move || {
                let result = (|| -> Result<Vec<(String, Vec<u8>)>, String> {
                    let mut child=Command::new(media::tool("ffmpeg")).args(["-v","error","-nostdin","-threads","1","-ss",&format!("{:.9}",seconds(source))]).arg("-i").arg(&media.proxy)
                        .args(["-an","-sn","-dn","-filter_threads","1","-vf",&format!("{},scale=160:90:force_original_aspect_ratio=decrease:flags=fast_bilinear,pad=160:90:(ow-iw)/2:(oh-ih)/2",effects.video_filter()),"-frames:v","1","-pix_fmt","rgb24","-f","rawvideo","pipe:1"])
                        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e|e.to_string())?;
                    let mut out = child
                        .stdout
                        .take()
                        .ok_or("Cannot open style preview output.")?;
                    *worker.process.0.lock().unwrap() = Some(child);
                    if worker.is_cancelled() {
                        worker.process.kill();
                        return Err("Cancelled".into());
                    }
                    let mut base = vec![0; 160 * 90 * 3];
                    out.read_exact(&mut base)
                        .map_err(|_| "Cannot read style preview.")?;
                    let mut choices: Vec<_> = (0..grading::PRESETS.len())
                        .map(|i| {
                            (
                                preset_key(i),
                                Grading {
                                    preset: i as u8,
                                    wheels: effects.grading.wheels,
                                    ..Default::default()
                                },
                            )
                        })
                        .collect();
                    choices.extend(looks.into_iter().map(|lut| {
                        (
                            lut_key(&lut),
                            Grading {
                                lut_id: Some(lut.id().into()),
                                lut: Some(lut),
                                wheels: effects.grading.wheels,
                                ..Default::default()
                            },
                        )
                    }));
                    let mut images = Vec::new();
                    for (key, grade) in choices {
                        if worker.is_cancelled() {
                            return Err("Cancelled".into());
                        }
                        let mut rgb = base.clone();
                        for pixel in rgb.as_chunks_mut::<3>().0 {
                            let out = grade.transform([
                                pixel[0] as f32 / 255.0,
                                pixel[1] as f32 / 255.0,
                                pixel[2] as f32 / 255.0,
                            ]);
                            for i in 0..3 {
                                pixel[i] = (out[i] * 255.0).round() as u8;
                            }
                        }
                        images.push((key, rgb));
                    }
                    Ok(images)
                })();
                worker.process.kill();
                worker.process.reap();
                if !worker.is_cancelled() {
                    let _ = tx.send(result);
                    repaint.request_repaint();
                }
            });
            self.job = Some((control, rx));
        }
        if let Some(result) = self.job.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
            match result {
                Ok(images) => {
                    for (key, rgb) in images {
                        self.textures.insert(
                            key.clone(),
                            ctx.load_texture(
                                format!("style-{key}"),
                                egui::ColorImage::from_rgb([160, 90], &rgb),
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                    }
                }
                Err(e) => self.error = Some(e),
            }
            self.job = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previews_include_imported_looks_and_do_not_restart_on_style_selection() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".build/test-media/style-previews");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("source.mp4");
        assert!(Command::new(media::tool("ffmpeg"))
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=160x90:r=30:d=1",
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-pix_fmt",
                "yuv420p"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let mut p = minicut::model::Project::default();
        let id = p.alloc_id();
        p.media.push(Media {
            id,
            original: path.clone(),
            proxy: path,
            thumbnail: Default::default(),
            hdr: None,
            audio_track: None,
            name: "Test".into(),
            duration: 30,
            width: 160,
            height: 90,
            has_audio: false,
            source_rate: None,
        });
        p.append(id);
        let lut_path =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/luts/daedal");
        let lut_path = std::fs::read_dir(lut_path)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "cube"))
            .unwrap();
        let lut = Cube::read(&lut_path).unwrap();
        p.add_look(lut.clone()).unwrap();
        let ctx = egui::Context::default();
        let mut previews = Previews::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            previews.update(&ctx, &p.media[0], &p.clips[0], &p.looks);
            if previews.job.is_none() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Style previews timed out"
            );
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(previews.error.is_none(), "{:?}", previews.error);
        assert_eq!(previews.textures.len(), grading::PRESETS.len() + 1);
        assert!(previews.textures.contains_key(&lut_key(&lut)));
        assert!(previews.textures.values().all(|t| t.size() == [160, 90]));
        let key = previews.key.clone();
        let texture = previews.textures[&preset_key(0)].id();
        p.clips[0].effects.grading.preset = 4;
        p.clips[0].effects.grading.mix = 0.4;
        previews.update(&ctx, &p.media[0], &p.clips[0], &p.looks);
        assert_eq!(previews.key, key);
        assert!(previews.job.is_none());
        assert_eq!(previews.textures[&preset_key(0)].id(), texture);
        p.clips[0].source_in = 1;
        p.clips[0].duration = 29;
        previews.update(&ctx, &p.media[0], &p.clips[0], &p.looks);
        assert_ne!(previews.key, key);
        assert!(previews.job.is_some());
    }
}
