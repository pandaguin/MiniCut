//! Non-blocking file panels.
//!
//! A blocking panel runs a nested AppKit modal loop inside winit's event handler. When
//! MiniCut is not the active app, that loop delivers activation events back into winit,
//! which aborts the process. Async panels open as a sheet and return at once; their
//! result is polled from `update`.
use eframe::egui;
use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};

use minicut::media::VIDEO_EXTENSIONS as VIDEO;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Import,
    /// Folders whose video, images and audio are all imported.
    ImportFolders,
    Layer(bool),
    Relink(u64),
    Looks,
    Open,
    Save,
    Export(minicut::export::Format),
}

type Paths = Pin<Box<dyn Future<Output = Option<Vec<PathBuf>>>>>;

pub struct Pending {
    purpose: Purpose,
    future: Paths,
}

struct Repaint(egui::Context);
impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

fn paths(handles: Option<Vec<rfd::FileHandle>>) -> Option<Vec<PathBuf>> {
    let paths: Vec<_> = handles?.iter().map(|h| h.path().to_path_buf()).collect();
    (!paths.is_empty()).then_some(paths)
}

impl Pending {
    /// Opens the panel immediately; it must be called on the main thread.
    pub fn open(purpose: Purpose) -> Self {
        Self::named(purpose, None)
    }
    /// Like [`Pending::open`], suggesting `name` in save panels.
    pub fn named(purpose: Purpose, name: Option<&str>) -> Self {
        let dialog = rfd::AsyncFileDialog::new();
        let future: Paths = match purpose {
            Purpose::Import => {
                let all: Vec<&str> = VIDEO
                    .iter()
                    .chain(minicut::media::IMAGE_EXTENSIONS)
                    .chain(minicut::media::AUDIO_EXTENSIONS)
                    .copied()
                    .collect();
                let f = dialog
                    .set_title("Import video, images or audio")
                    .add_filter("Video, images and audio", &all)
                    .add_filter("Video", VIDEO)
                    .add_filter("Images", minicut::media::IMAGE_EXTENSIONS)
                    .add_filter("Audio", minicut::media::AUDIO_EXTENSIONS)
                    .pick_files();
                Box::pin(async move { paths(f.await) })
            }
            Purpose::ImportFolders => {
                let f = dialog
                    .set_title("Import every video, image and sound file in a folder")
                    .pick_folders();
                Box::pin(async move { paths(f.await) })
            }
            Purpose::Layer(audio) => {
                let dialog = if audio {
                    dialog.set_title("Add audio").add_filter(
                        "Sound or video",
                        &[
                            "wav", "mp3", "m4a", "flac", "aac", "aiff", "aif", "ogg", "opus", "wv",
                            "mp4", "mov", "mkv", "webm",
                        ],
                    )
                } else {
                    dialog.set_title("Add B-roll").add_filter("Video", VIDEO)
                };
                let f = dialog.pick_file();
                Box::pin(async move { paths(f.await.map(|h| vec![h])) })
            }
            Purpose::Relink(_) => {
                let f = dialog.set_title("Locate the original video").pick_file();
                Box::pin(async move { paths(f.await.map(|h| vec![h])) })
            }
            Purpose::Looks => {
                let f = dialog
                    .set_title("Import Rec.709 3D LUTs")
                    .add_filter("3D CUBE LUT", &["cube"])
                    .pick_files();
                Box::pin(async move { paths(f.await) })
            }
            Purpose::Open => {
                let f = dialog
                    .add_filter("MiniCut project", &["minicut"])
                    .pick_file();
                Box::pin(async move { paths(f.await.map(|h| vec![h])) })
            }
            Purpose::Export(format) => {
                let f = dialog
                    .set_title("Export")
                    .add_filter(format.extension(), &[format.extension()])
                    .set_file_name(name.unwrap_or("MiniCut export"))
                    .save_file();
                Box::pin(async move { paths(f.await.map(|h| vec![h])) })
            }
            Purpose::Save => {
                let f = dialog
                    .add_filter("MiniCut project", &["minicut"])
                    .set_file_name(name.unwrap_or("Untitled.minicut"))
                    .save_file();
                Box::pin(async move { paths(f.await.map(|h| vec![h])) })
            }
        };
        Self { purpose, future }
    }
    /// `Ready(None)` means the panel was cancelled.
    pub fn poll(&mut self, ctx: &egui::Context) -> Poll<(Purpose, Option<Vec<PathBuf>>)> {
        let waker = Waker::from(Arc::new(Repaint(ctx.clone())));
        self.future
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .map(|paths| (self.purpose, paths))
    }
}
