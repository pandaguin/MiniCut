mod glyph;
mod help;
mod image;
mod layers;
mod projects;
mod settings;
mod text;
use crate::theme::{self, accent, bg, muted, panel, rule};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Key, Layout, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, Vec2,
};
use minicut::{
    adjustments::{self, Field},
    media::{self, JobControl},
    model::{self, ClipSelection, Effects, History, Media, Project, Tick},
    playback::Playback,
    transform::{Aspect, Side, Transform},
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum VideoTab {
    #[default]
    Adjust,
    Styles,
    Color,
    Transform,
    Stabilize,
    Transitions,
}
impl VideoTab {
    fn contains(self, field: Field) -> bool {
        match self {
            Self::Adjust => matches!(
                field,
                Field::Brightness
                    | Field::Contrast
                    | Field::Saturation
                    | Field::Vibrance
                    | Field::Temperature
                    | Field::Tint
                    | Field::Shadows
                    | Field::Highlights
                    | Field::Exposure
                    | Field::Vignette
                    | Field::Sharpen
                    | Field::Denoise
            ),
            Self::Transform => matches!(
                field,
                Field::Scale
                    | Field::Rotation
                    | Field::PositionX
                    | Field::PositionY
                    | Field::Crop
                    | Field::CropAspect
                    | Field::FlipH
                    | Field::FlipV
                    | Field::Speed
            ),
            Self::Stabilize => field == Field::Stabilize,
            Self::Styles => matches!(field, Field::Look | Field::LookMix),
            Self::Color => matches!(
                field,
                Field::WheelHue(_) | Field::WheelSaturation(_) | Field::WheelRange(_)
            ),
            Self::Transitions => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum AudioTab {
    #[default]
    Adjust,
    Dynamics,
    Fades,
    Equalizer,
}
impl AudioTab {
    fn contains(self, field: Field) -> bool {
        match self {
            Self::Adjust => matches!(field, Field::Volume | Field::Noise),
            Self::Dynamics => {
                field.audio()
                    && !matches!(
                        field,
                        Field::Volume | Field::Noise | Field::Equalizer | Field::EqOn
                    )
            }
            Self::Fades => false,
            Self::Equalizer => matches!(field, Field::Equalizer | Field::EqOn),
        }
    }
}

enum Event {
    Imported(Media, Option<u64>),
    LayerMedia(Media),
    Error(String),
    Exported(PathBuf),
    Done,
}

/// What a drag on the preview's transform frame changes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Move,
    /// A corner dot: top-left, top-right, bottom-right, bottom-left.
    Scale(usize),
    Rotate,
    Crop(Side),
}
struct TransformDrag {
    handle: Handle,
    from: Pos2,
    start: Transform,
}

/// The export window's state while it is open.
struct ExportWindow {
    settings: minicut::export::Settings,
    /// Size of the first clip's source, in display orientation.
    source: (u32, u32),
    selection_source: (u32, u32),
    source_rate: minicut::rate::FrameRate,
    selection_rate: minicut::rate::FrameRate,
    offline: Vec<String>,
}
/// How long the trackpad must be still before a scrub that paused playback resumes it.
/// How far back Play goes when the playhead is at the end: the last 3 seconds.
const END_REPLAY: Tick = 90;
const SCRUB_QUIET_MS: u64 = 250;

#[derive(Clone, Copy)]
struct Gesture {
    origin: Pos2,
    anchor: f64,
    command: bool,
    option: bool,
    shift: bool,
    edge: Option<(u64, bool)>,
    dragged: bool,
    trim_delta: Tick,
    /// Started on a selected clip: dragging moves the selected clips, and this is the cut
    /// they would go to.
    moving: Option<Tick>,
}

/// A clip's look and sound settings, held for pasting.
#[derive(Clone)]
struct StyleClip {
    effects: Effects,
    transitions: minicut::transitions::Transitions,
    /// It was the last clip, so it had no crossfade of its own to give.
    last: bool,
}

/// What the transform frame on the preview acts on: a main-track clip or a top-track image.
#[derive(Clone, Copy)]
enum FrameTarget {
    Clip(usize),
    Item(usize),
}

struct Slide {
    from: f64,
    to: f64,
    started: Instant,
}
impl Slide {
    fn sample(&self, elapsed: Duration) -> (f64, bool) {
        let t = (elapsed.as_secs_f64() / 0.28).clamp(0.0, 1.0);
        (
            self.from + (self.to - self.from) * t * t * (3.0 - 2.0 * t),
            t >= 1.0,
        )
    }
}
type WaveResult = Result<minicut::waveform::Waveform, String>;
type VoiceResult = Result<PathBuf, String>;
type LoudnessJob = (
    String,
    JobControl,
    Receiver<Result<minicut::dynamics::Measurement, String>>,
);

pub struct MiniCut {
    project: Project,
    history: History,
    project_path: Option<PathBuf>,
    /// The floating control pad opened from the app icon.
    pad: bool,
    /// The frame shape menu under the preview is open.
    aspect_menu: bool,
    /// The library: selected item, kind filter (0 all), the item being dragged, and the ↘
    /// menu's track choice.
    /// Selected library items: click, ⌘-click, ⇧-click or drag a box around them.
    library: ClipSelection,
    /// Where a ⇧-click range starts.
    library_anchor: Option<u64>,
    /// The box being dragged across the library, from where it started.
    library_marquee: Option<(Pos2, HashSet<u64>)>,
    /// The last click was in the library, so Delete and Return act on its items.
    library_focus: bool,
    /// The next imported item replaces the library selection; later ones in the same import
    /// join it.
    library_fresh: bool,
    /// A library item being renamed, and the name so far.
    media_rename: Option<(u64, String)>,
    /// The library is widened into a grid.
    media_expanded: bool,
    /// The media library folded to a strip with only its icon, like the inspector's.
    media_collapsed: bool,
    library_filter: usize,
    /// Words typed in the media panel's search field.
    library_search: String,
    media_drag: Option<u64>,
    add_top: bool,
    drop_zone: Option<DropZone>,
    /// The Home screen, with its project cards while shown.
    home: Option<Vec<ProjectCard>>,
    home_ui: HomeUi,
    /// Appearance and accent color, and whether the Settings window is open.
    settings: theme::Settings,
    settings_open: bool,
    app_icon: Option<egui::TextureHandle>,
    /// The title bar's name field while renaming.
    renaming: Option<String>,
    /// The window title last sent to macOS.
    window_title: String,
    selection: ClipSelection,
    trim_before: Option<Project>,
    gesture_selection: ClipSelection,
    playhead: Tick,
    playing: bool,
    /// Clips or track items copied with ⌘C or ⌘X.
    clipboard: Option<minicut::clipboard::Clipboard>,
    /// Last trackpad scrub that interrupted playback: playing resumes once scrolling stops.
    scrub_resume: Option<Instant>,
    playback: Playback,
    preview: Option<TextureHandle>,
    thumbnails: HashMap<u64, TextureHandle>,
    preview_due: Option<Instant>,
    active_end: Tick,
    zoom: f32,
    gesture: Option<Gesture>,
    slider_before: Option<Project>,
    dirty_at: Option<Instant>,
    job: Option<(JobControl, Receiver<Event>)>,
    message: Option<String>,
    help: bool,
    inspector_tab: Option<bool>,
    video_tab: VideoTab,
    audio_tab: AudioTab,
    /// Footer confirmation after Apply to all: when, and what it says.
    applied: Option<(Instant, String)>,
    /// A clip's style copied with the footer's Copy button; Paste puts a tab's part of it on
    /// the selected clips.
    style_clip: Option<StyleClip>,
    export: Option<ExportWindow>,
    /// Settings chosen in the export window, waiting for the save panel.
    export_pending: Option<minicut::export::Settings>,
    export_settings: minicut::export::Settings,
    /// Show the transform frame and handles on the preview.
    transform_edit: bool,
    transform_drag: Option<TransformDrag>,
    style_previews: crate::styles::Previews,
    layers: layers::LayerUi,
    audio_focus: bool,
    view_tick: f64,
    slide: Option<Slide>,
    waveforms: HashMap<PathBuf, minicut::waveform::Waveform>,
    wave_failed: HashSet<PathBuf>,
    wave_job: Option<(PathBuf, JobControl, Receiver<WaveResult>)>,
    /// Background DeepFilterNet pass for one video's proxy audio.
    voice_job: Option<(PathBuf, JobControl, Receiver<VoiceResult>)>,
    voice_failed: HashSet<PathBuf>,
    /// Background motion analysis for one video.
    stab_job: Option<(PathBuf, JobControl, Receiver<VoiceResult>)>,
    stab_failed: HashSet<PathBuf>,
    loud_job: Option<LoudnessJob>,
    /// Rewind or fast forward held down: direction and when it steps again.
    hold: Option<(Tick, Instant)>,
    loud_failed: HashSet<String>,
    dialog: Option<crate::dialogs::Pending>,
}
impl MiniCut {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::display::use_srgb(cc);
        install_symbol_font(&cc.egui_ctx);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(10.0, 9.0);
        style.spacing.slider_width = 150.0;
        style.spacing.slider_rail_height = 3.0;
        cc.egui_ctx.set_style(style);
        let settings = theme::Settings::load();
        let system = cc.egui_ctx.input(|i| i.raw.system_theme);
        theme::set(settings.is_light(system), settings.accent_color());
        theme::apply(&cc.egui_ctx);
        let mut message = media::check_tools().err();
        let autosave = media::support_dir().join("Autosave.minicut");
        let project = if autosave.exists() {
            match media::load_project(&autosave) {
                Ok(p) => p,
                Err(e) => {
                    message = Some(e);
                    Project::default()
                }
            }
        } else {
            Project::default()
        };
        let mut project = project;
        if project.name.trim().is_empty() {
            // Older sessions: the date the autosave was first written, else today.
            let created = fs::metadata(&autosave)
                .and_then(|m| m.created())
                .unwrap_or_else(|_| SystemTime::now());
            project.name = date_name(created);
        }
        // Every project has a file, so Home can list them all. The session's file is in
        // Current.json; an older session without one gets a file in the Projects folder now,
        // and so does the project the last New or Open replaced (kept as Previous.minicut).
        let project_path = match projects::current() {
            Some(path) => Some(path),
            None => {
                let previous = media::support_dir().join("Previous.minicut");
                if !projects::dir().exists() {
                    if let Ok(old) = media::load_project(&previous) {
                        let name = if old.name.trim().is_empty() {
                            "Recovered".to_string()
                        } else {
                            old.name.clone()
                        };
                        let file = projects::new_file(&name);
                        if media::save_project(&old, &file).is_ok() {
                            remember(&file);
                        }
                    }
                }
                let file = projects::new_file(&project.name);
                match media::save_project(&project, &file) {
                    Ok(()) => {
                        remember(&file);
                        projects::set_current(Some(&file));
                        Some(file)
                    }
                    Err(_) => None,
                }
            }
        };
        let selection = ClipSelection::single(project.clips.first().map(|c| c.id));
        // The playhead opens where it was when the session was last saved.
        let playhead = project.playhead.clamp(0, project.duration());
        let playback = Playback::new();
        if message.is_none() {
            message = playback.audio_error.clone();
        }
        let mut app = Self {
            project,
            history: History::default(),
            project_path,
            pad: false,
            aspect_menu: false,
            library: ClipSelection::default(),
            library_anchor: None,
            library_marquee: None,
            library_focus: false,
            library_fresh: false,
            media_rename: None,
            media_expanded: false,
            media_collapsed: false,
            library_filter: 0,
            library_search: String::new(),
            media_drag: None,
            add_top: false,
            drop_zone: None,
            home: None,
            home_ui: HomeUi::default(),
            settings,
            settings_open: false,
            app_icon: None,
            renaming: None,
            window_title: String::new(),
            selection,
            trim_before: None,
            gesture_selection: ClipSelection::default(),
            playhead,
            playing: false,
            scrub_resume: None,
            clipboard: None,
            playback,
            preview: None,
            thumbnails: HashMap::new(),
            preview_due: Some(Instant::now()),
            active_end: 0,
            zoom: 70.0,
            gesture: None,
            slider_before: None,
            dirty_at: None,
            job: None,
            message,
            help: false,
            inspector_tab: None,
            video_tab: VideoTab::Adjust,
            audio_tab: AudioTab::Adjust,
            applied: None,
            style_clip: None,
            export: None,
            export_pending: None,
            export_settings: Default::default(),
            transform_edit: false,
            transform_drag: None,
            style_previews: Default::default(),
            layers: Default::default(),
            audio_focus: false,
            view_tick: 0.0,
            slide: None,
            waveforms: HashMap::new(),
            wave_failed: HashSet::new(),
            wave_job: None,
            voice_job: None,
            voice_failed: HashSet::new(),
            stab_job: None,
            stab_failed: HashSet::new(),
            loud_job: None,
            hold: None,
            loud_failed: HashSet::new(),
            dialog: None,
        };
        app.load_thumbnails(&cc.egui_ctx);
        app
    }
    fn changed(&mut self, before: Project) {
        if before != self.project {
            self.history.record(before, &self.project);
            self.dirty_at = Some(Instant::now());
            self.playhead = self.playhead.min(self.project.duration());
            self.selection.retain(&self.project);
            // An optional-track item stays the selection while it exists.
            if self
                .layers
                .selected
                .is_some_and(|id| !self.project.tracks.items.iter().any(|i| i.id == id))
            {
                self.layers.selected = None;
            }
            if self.selection.primary.is_none() && self.layers.selected.is_none() {
                self.selection.set(
                    self.project
                        .at(self.playhead)
                        .map(|(i, _)| self.project.clips[i].id),
                );
            }
            self.request_preview(Duration::ZERO);
        }
    }
    fn request_preview(&mut self, delay: Duration) {
        // Throttle ongoing drags instead of postponing every frame until release.
        if self.preview_due.is_none() {
            self.playback.stop();
            self.preview_due = Some(Instant::now() + delay);
        } else if delay.is_zero() {
            self.preview_due = Some(Instant::now());
        }
        if self.project.clips.is_empty() {
            self.preview = None;
        }
    }
    /// Moves to a point and keeps playing if it was, unless that is the end.
    fn jump(&mut self, time: Tick) {
        let playing = self.playing;
        self.seek(time, Duration::ZERO);
        self.playing = playing && self.playhead < self.project.duration();
    }
    /// Start of the segment under the playhead, or of the one before when already there.
    /// While playing, half a second of slack lets repeated presses keep going back.
    fn previous_segment(&self) -> Tick {
        let slack = if self.playing { 15 } else { 0 };
        let mut start = 0;
        let mut found = 0;
        for clip in &self.project.clips {
            if start < self.playhead - slack {
                found = start;
            }
            start += clip.duration;
        }
        found
    }
    /// Start of the next segment, or the end of the timeline after the last one.
    fn next_segment(&self) -> Tick {
        let mut start = 0;
        for clip in &self.project.clips {
            if start > self.playhead {
                return start;
            }
            start += clip.duration;
        }
        self.project.duration()
    }
    fn seek(&mut self, time: Tick, delay: Duration) {
        self.slide = None;
        self.playing = false;
        self.scrub_resume = None;
        self.playhead = time.clamp(0, self.project.duration());
        self.request_preview(delay);
    }
    /// Starts playing again a moment after a scrub that paused it.
    fn resume_after_scrub(&mut self, ctx: &egui::Context) {
        let Some(at) = self.scrub_resume else { return };
        let quiet = Duration::from_millis(SCRUB_QUIET_MS);
        let elapsed = at.elapsed();
        if self.gesture.is_some() || self.project.clips.is_empty() {
            self.scrub_resume = None;
        } else if elapsed >= quiet {
            self.scrub_resume = None;
            if self.playhead < self.project.duration() {
                self.playing = true;
                self.request_preview(Duration::ZERO);
            }
        } else {
            ctx.request_repaint_after(quiet - elapsed);
        }
    }
    fn toggle_play(&mut self) {
        if self.project.clips.is_empty() {
            return;
        }
        self.playing = !self.playing || self.scrub_resume.is_some();
        self.scrub_resume = None;
        // At the end, play goes back a little and plays the last few seconds, instead of
        // starting over from the beginning.
        if self.playing && self.playhead >= self.project.duration() {
            self.playhead = (self.project.duration() - END_REPLAY).max(0);
        }
        self.request_preview(Duration::ZERO);
    }
    fn preview_start(&mut self) {
        self.preview_due = None;
        let time = self.playhead.min((self.project.duration() - 1).max(0));
        if self.project.at(time).is_none() {
            self.preview = None;
            return;
        }
        match self.playback.start(&self.project, time, self.playing) {
            Ok(end) => self.active_end = end,
            Err(e) => {
                self.message = Some(e);
                self.playing = false;
            }
        }
    }
    /// Measures one normalized clip's loudness at a time, for its current settings.
    fn update_loudness(&mut self, ctx: &egui::Context) {
        if let Some((key, _, rx)) = &self.loud_job {
            if let Ok(result) = rx.try_recv() {
                let key = key.clone();
                self.loud_job = None;
                match result {
                    Ok(_) => self.request_preview(Duration::ZERO),
                    Err(e) => {
                        self.loud_failed.insert(key);
                        if e != "Cancelled" {
                            self.message = Some(e);
                        }
                    }
                }
            }
        }
        // Not while a slider is held: each position would be a different measurement.
        if self.loud_job.is_some() || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let all = self.project.all_clips();
        let Some((media, clip)) = all
            .iter()
            .filter_map(|c| self.project.media(c.media_id).map(|m| (m, c)))
            .find(|(m, c)| {
                m.proxy.is_file()
                    && minicut::loudness::wanted(m, c)
                    && !self.loud_failed.contains(&minicut::loudness::key(m, c))
            })
            .map(|(m, c)| (m.clone(), c.clone()))
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let control = JobControl::default();
        let worker = control.clone();
        let repaint = ctx.clone();
        let key = minicut::loudness::key(&media, &clip);
        thread::spawn(move || {
            let _ = tx.send(minicut::loudness::measure(&media, &clip, &worker));
            repaint.request_repaint();
        });
        self.loud_job = Some((key, control, rx));
    }
    /// Analyzes one video's motion at a time, only for videos whose clips are stabilized.
    fn update_stabilize(&mut self, ctx: &egui::Context) {
        if let Some((proxy, _, rx)) = &self.stab_job {
            if let Ok(result) = rx.try_recv() {
                let proxy = proxy.clone();
                self.stab_job = None;
                match result {
                    Ok(_) => self.request_preview(Duration::ZERO),
                    Err(e) => {
                        self.stab_failed.insert(proxy);
                        if e != "Cancelled" {
                            self.message = Some(e);
                        }
                    }
                }
            }
        }
        if self.stab_job.is_some() {
            return;
        }
        let Some(media) = self
            .project
            .media
            .iter()
            .find(|m| {
                m.proxy.is_file()
                    && !minicut::stabilize::ready(m)
                    && !self.stab_failed.contains(&m.proxy)
                    && self.project.all_clips().iter().any(|c| {
                        c.media_id == m.id && c.effects.stabilize != minicut::stabilize::Level::Off
                    })
            })
            .cloned()
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let control = JobControl::default();
        let worker = control.clone();
        let repaint = ctx.clone();
        let proxy = media.proxy.clone();
        thread::spawn(move || {
            let _ = tx.send(minicut::stabilize::analyze(&media, &worker));
            repaint.request_repaint();
        });
        self.stab_job = Some((proxy, control, rx));
    }
    /// Cleans one video at a time, only for videos whose clips use noise reduction.
    fn update_voice(&mut self, ctx: &egui::Context) {
        if let Some((proxy, _, rx)) = &self.voice_job {
            if let Ok(result) = rx.try_recv() {
                let proxy = proxy.clone();
                self.voice_job = None;
                match result {
                    // Restart the preview so playing clips pick up the cleaned audio.
                    Ok(_) => self.request_preview(Duration::ZERO),
                    Err(e) => {
                        self.voice_failed.insert(proxy);
                        if e != "Cancelled" {
                            self.message = Some(e);
                        }
                    }
                }
            }
        }
        if self.voice_job.is_some() {
            return;
        }
        let Some(media) = self
            .project
            .media
            .iter()
            .find(|m| {
                m.has_audio
                    && (m.original.is_file()
                        || minicut::voice::source_ready(m)
                        || m.proxy.is_file())
                    && !minicut::voice::ready(m)
                    && !self.voice_failed.contains(&m.proxy)
                    && self
                        .project
                        .all_clips()
                        .iter()
                        .any(|c| c.media_id == m.id && minicut::voice::wanted(&c.effects))
            })
            .cloned()
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let control = JobControl::default();
        let worker = control.clone();
        let repaint = ctx.clone();
        let proxy = media.proxy.clone();
        thread::spawn(move || {
            let _ = tx.send(minicut::voice::build(&media, &worker));
            repaint.request_repaint();
        });
        self.voice_job = Some((proxy, control, rx));
    }
    fn update_workers(&mut self, ctx: &egui::Context) {
        if let Some((path, _, rx)) = &self.wave_job {
            if let Ok(result) = rx.try_recv() {
                let path = path.clone();
                match result {
                    Ok(wave) => {
                        self.waveforms.insert(path, wave);
                    }
                    Err(e) => {
                        self.wave_failed.insert(path);
                        if e != "Cancelled" {
                            self.message = Some(e);
                        }
                    }
                }
                self.wave_job = None;
            }
        }
        self.waveforms
            .retain(|path, _| self.project.media.iter().any(|m| &m.proxy == path));
        if self.wave_job.is_none() && self.job.is_none() {
            if let Some(media) = self
                .project
                .media
                .iter()
                .find(|m| {
                    m.has_audio
                        && m.proxy.is_file()
                        && !self.waveforms.contains_key(&m.proxy)
                        && !self.wave_failed.contains(&m.proxy)
                })
                .cloned()
            {
                let (tx, rx) = mpsc::channel();
                let control = JobControl::default();
                let worker = control.clone();
                let path = media.proxy.clone();
                let repaint = ctx.clone();
                thread::spawn(move || {
                    let _ = tx.send(minicut::waveform::load_or_build(&media, &worker));
                    repaint.request_repaint();
                });
                self.wave_job = Some((path, control, rx));
            }
        }
        self.update_voice(ctx);
        self.update_stabilize(ctx);
        self.update_loudness(ctx);
        let events: Vec<Event> = self
            .job
            .as_ref()
            .map(|(_, rx)| rx.try_iter().collect())
            .unwrap_or_default();
        if self.trim_before.is_some() && !events.is_empty() {
            self.cancel_gesture();
        }
        for event in events {
            match event {
                Event::LayerMedia(media) => self.layer_imported(media),
                Event::Imported(mut media, replacement) => {
                    let before = self.project.clone();
                    if let Some(id) = replacement {
                        if let Some(old) = self.project.media.iter_mut().find(|m| m.id == id) {
                            if media.duration < old.duration {
                                self.message = Some("The replacement is shorter than the original. Choose the same source video.".into());
                                continue;
                            }
                            media.id = id;
                            *old = media;
                            self.thumbnails.remove(&id);
                        }
                    } else if let Some(existing) = self
                        .project
                        .media
                        .iter()
                        .find(|m| m.original == media.original && m.proxy == media.proxy)
                        .map(|m| m.id)
                    {
                        self.select_imported(existing);
                    } else {
                        // Everything waits in the library until it is placed on the timeline.
                        media.id = self.project.alloc_id();
                        let id = media.id;
                        self.project.media.push(media);
                        self.select_imported(id);
                    }
                    self.changed(before);
                    self.load_thumbnails(ctx);
                }
                Event::Error(e) => self.message = Some(e),
                Event::Exported(path) => {
                    self.message = Some(format!("Exported {}", path.display()));
                }
                Event::Done => {
                    self.job = None;
                    let mut project = self.project.clone();
                    if let Some(m) = &self.layers.pending_media {
                        project.media.push(m.clone());
                    }
                    thread::spawn(move || media::prune_cache(&project));
                }
            }
        }
        if self.preview_due.is_some_and(|due| Instant::now() >= due) {
            self.preview_start();
        }
        if let Some(update) = self.playback.update() {
            if let Some((rgb, dimensions)) = update.frame {
                let image = egui::ColorImage::from_rgb(dimensions, &rgb);
                if let Some(texture) = &mut self.preview {
                    texture.set(image, egui::TextureOptions::LINEAR);
                } else {
                    self.preview =
                        Some(ctx.load_texture("preview", image, egui::TextureOptions::LINEAR));
                }
            }
            if let Some(error) = update.error {
                self.message = Some(error);
                self.playing = false;
                self.playback.stop();
            } else if self.playing {
                self.playhead = update.time.min(self.project.duration());
                if update.finished {
                    self.playhead = self.active_end;
                    if self.playhead >= self.project.duration() {
                        self.playing = false;
                        self.playback.stop();
                    } else {
                        self.preview_start();
                    }
                }
            }
        }
        if self.playing {
            self.playback.preload(&self.project);
        }
        if self
            .dirty_at
            .is_some_and(|at| at.elapsed() > Duration::from_millis(600))
            && self.trim_before.is_none()
        {
            let result = self.write_session();
            if let Err(e) = result {
                self.message = Some(format!("Could not autosave: {e}"));
            }
            self.dirty_at = None;
        }
        if self.playing
            || self.job.is_some()
            || self.preview_due.is_some()
            || self.playback.needs_poll()
        {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.dirty_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    fn load_thumbnails(&mut self, ctx: &egui::Context) {
        for media in &self.project.media {
            if media.audio_only() || self.thumbnails.contains_key(&media.id) {
                continue;
            }
            if let Ok(rgb) = std::fs::read(&media.thumbnail) {
                if rgb.len() == 160 * 90 * 3 {
                    self.thumbnails.insert(
                        media.id,
                        ctx.load_texture(
                            format!("media-{}", media.id),
                            egui::ColorImage::from_rgb([160, 90], &rgb),
                            egui::TextureOptions::LINEAR,
                        ),
                    );
                }
            }
        }
    }
    /// Selects what an import brought in: the first item replaces the selection, the rest
    /// of the same import join it.
    fn select_imported(&mut self, id: u64) {
        if std::mem::take(&mut self.library_fresh) {
            self.library.set(Some(id));
        } else {
            self.library.ids.insert(id);
            self.library.primary = Some(id);
        }
        self.library_anchor = Some(id);
    }
    fn pick_import(&mut self) {
        if self.job.is_some() {
            return;
        }
        self.open_dialog(crate::dialogs::Purpose::Import);
    }
    fn pick_import_folder(&mut self) {
        if self.job.is_some() {
            return;
        }
        self.open_dialog(crate::dialogs::Purpose::ImportFolders);
    }
    fn open_dialog(&mut self, purpose: crate::dialogs::Purpose) {
        if self.dialog.is_none() {
            self.dialog = Some(crate::dialogs::Pending::open(purpose));
        }
    }
    fn poll_dialog(&mut self, ctx: &egui::Context) {
        use crate::dialogs::Purpose;
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let std::task::Poll::Ready((purpose, paths)) = dialog.poll(ctx) else {
            return;
        };
        self.dialog = None;
        let Some(mut paths) = paths else {
            if matches!(purpose, Purpose::Export(_)) {
                self.export_pending = None;
            }
            return;
        };
        match purpose {
            Purpose::Import | Purpose::ImportFolders => self.import_paths(paths, None),
            Purpose::Layer(audio) => self.import_layer(paths.swap_remove(0), audio),
            Purpose::Relink(id) => {
                paths.truncate(1);
                self.import_paths(paths, Some(id));
            }
            Purpose::Looks => self.import_looks_from(paths),
            Purpose::Open => self.open_path(paths.swap_remove(0)),
            Purpose::Save => self.save_to(paths.swap_remove(0)),
            Purpose::Export(_) => {
                if let Some(settings) = self.export_pending.take() {
                    self.start_export(settings, paths.swap_remove(0));
                }
            }
        }
    }
    /// Imports files, and the media inside any folders among them, in the background.
    fn import_paths(&mut self, paths: Vec<PathBuf>, replacement: Option<u64>) {
        if self.job.is_some() {
            self.message = Some("Wait for the current import, or cancel it first.".into());
            return;
        }
        let audio_only = replacement
            .and_then(|id| self.project.media(id))
            .is_some_and(Media::audio_only);
        if paths.is_empty() {
            return;
        }
        self.playing = false;
        self.playback.stop();
        self.library_fresh = true;
        let control = JobControl::default();
        let worker = control.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            // Folders become the media inside them; a relink keeps the one file it was given.
            let paths = if replacement.is_some() {
                paths
            } else {
                let (files, empty) = media::expand_folders(paths);
                for folder in empty {
                    let name = folder.file_name().unwrap_or(folder.as_os_str());
                    let _ = tx.send(Event::Error(format!(
                        "No video, images or audio in “{}”.",
                        name.to_string_lossy()
                    )));
                }
                if files.len() > IMPORT_LIMIT {
                    let _ = tx.send(Event::Error(format!(
                        "Importing the first {IMPORT_LIMIT} of {} files; add the rest in another import.",
                        files.len()
                    )));
                }
                files
            };
            for path in paths.into_iter().take(IMPORT_LIMIT) {
                if worker.is_cancelled() {
                    break;
                }
                match if audio_only {
                    media::import_audio(&path, &worker)
                } else {
                    media::import_any(&path, &worker)
                } {
                    Ok(media) => {
                        let _ = tx.send(Event::Imported(media, replacement));
                    }
                    Err(e) => {
                        if !worker.is_cancelled() {
                            let _ = tx.send(Event::Error(e));
                        }
                    }
                }
            }
            let _ = tx.send(Event::Done);
        });
        self.job = Some((control, rx));
    }
    /// What the transform frame on the preview moves: with the Image panel open, its image
    /// while it is under the paused playhead; otherwise the primary selected clip, when it is
    /// under the paused playhead and Video → Transform is open with Edit on preview.
    fn transform_target(&self) -> Option<(FrameTarget, f32)> {
        if self.layers.image_panel {
            let i = self.image_item().filter(|_| !self.playing)?;
            let item = &self.project.tracks.items[i];
            if self.playhead < item.start || self.playhead >= item.end() {
                return None;
            }
            let media = self.project.media(item.media?)?;
            return Some((
                FrameTarget::Item(i),
                media.width as f32 / media.height.max(1) as f32,
            ));
        }
        if !self.transform_edit
            || self.playing
            || self.inspector_tab != Some(false)
            || self.video_tab != VideoTab::Transform
        {
            return None;
        }
        let (i, _) = self.project.at(self.playhead)?;
        let clip = &self.project.clips[i];
        if self.selection.primary != Some(clip.id) {
            return None;
        }
        let media = self.project.media(clip.media_id)?;
        Some((
            FrameTarget::Clip(i),
            media.width as f32 / media.height.max(1) as f32,
        ))
    }
    fn target_effects(&self, target: FrameTarget) -> &Effects {
        match target {
            FrameTarget::Clip(i) => &self.project.clips[i].effects,
            FrameTarget::Item(i) => &self.project.tracks.items[i].effects,
        }
    }
    /// Draws the transform frame over the preview and handles its drags. Returns whether the
    /// pointer is on a handle, and whether a click missed every handle (to toggle playback).
    fn transform_frame(&mut self, ui: &egui::Ui, dest: Rect, image: Vec2) -> (bool, bool) {
        let Some((target, aspect)) = self.transform_target() else {
            self.transform_drag = None;
            return (false, false);
        };
        // Its own area, reaching past the picture so handles on the preview's edge are whole.
        let response = &ui.interact(
            dest.expand(32.0),
            ui.id().with("transform-frame"),
            Sense::click_and_drag(),
        );
        let canvas = (image.x, image.y);
        let k = dest.width() / image.x;
        let screen = |p: (f32, f32)| dest.min + Vec2::new(p.0 * k, p.1 * k);
        let geometry = |t: &Transform| {
            let c = t.corners(canvas, aspect).map(screen);
            let center = screen(t.center(canvas));
            // Left, top, right, bottom side middles (corners run TL, TR, BR, BL).
            let mids = [
                c[0].lerp(c[3], 0.5),
                c[0].lerp(c[1], 0.5),
                c[1].lerp(c[2], 0.5),
                c[3].lerp(c[2], 0.5),
            ];
            let (sin, cos) = t.rotation.to_radians().sin_cos();
            let up = Vec2::new(sin, -cos);
            (c, center, mids, mids[1] + up * 26.0)
        };
        let current = self.target_effects(target).transform;
        let (corners, _, mids, rotate) = geometry(&current);
        let hit = |p: Pos2| -> Option<Handle> {
            if p.distance(rotate) < 10.0 {
                return Some(Handle::Rotate);
            }
            if let Some(j) = corners.iter().position(|c| p.distance(*c) < 10.0) {
                return Some(Handle::Scale(j));
            }
            for (side, m) in [Side::Left, Side::Top, Side::Right, Side::Bottom]
                .into_iter()
                .zip(mids)
            {
                if p.distance(m) < 11.0 {
                    return Some(Handle::Crop(side));
                }
            }
            let inside = (0..4).all(|j| {
                let (a, b) = (corners[j], corners[(j + 1) % 4]);
                (b - a).x * (p - a).y - (b - a).y * (p - a).x >= 0.0
            });
            inside.then_some(Handle::Move)
        };
        let pointer = response.interact_pointer_pos().or(response.hover_pos());
        let hovered = pointer.and_then(hit);
        if response.drag_started() {
            // egui reports a drag after a small threshold; measure from where the press began.
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            if let (Some(handle), Some(from)) = (from.and_then(hit), from) {
                self.finish_effect_edit();
                self.slider_before = Some(self.project.clone());
                self.transform_drag = Some(TransformDrag {
                    handle,
                    from,
                    start: current,
                });
            }
        }
        let mut used = hovered.is_some();
        if let (Some(drag), Some(m)) = (&self.transform_drag, response.interact_pointer_pos()) {
            used = true;
            let start = drag.start;
            let mut t = start;
            let anchor = screen(start.center(canvas));
            let (fields, d) = (
                match drag.handle {
                    Handle::Move => vec![Field::PositionX, Field::PositionY],
                    Handle::Scale(_) => vec![Field::Scale],
                    Handle::Rotate => vec![Field::Rotation],
                    Handle::Crop(_) => vec![Field::Crop],
                },
                (m - drag.from) / k,
            );
            match drag.handle {
                Handle::Move => {
                    t.x = start.x + d.x / canvas.0;
                    t.y = start.y + d.y / canvas.1;
                }
                Handle::Scale(_) => {
                    t.scale =
                        start.scale * m.distance(anchor) / drag.from.distance(anchor).max(1.0);
                }
                Handle::Rotate => {
                    let angle = |p: Pos2| (p - anchor).y.atan2((p - anchor).x).to_degrees();
                    let mut r = start.rotation + angle(m) - angle(drag.from);
                    r = (r + 540.0).rem_euclid(360.0) - 180.0;
                    for snap in [-180.0, -90.0, 0.0, 90.0, 180.0] {
                        if (r - snap).abs() < 2.0 {
                            r = snap;
                        }
                    }
                    t.rotation = r;
                }
                Handle::Crop(side) => {
                    let (sin, cos) = start.rotation.to_radians().sin_cos();
                    let local =
                        Vec2::new(cos * d.x + sin * d.y, -sin * d.x + cos * d.y) / start.scale;
                    let [_, _, w, h] = Transform::picture(canvas, aspect);
                    let delta = match side {
                        Side::Left => local.x / w,
                        Side::Right => -local.x / w,
                        Side::Top => local.y / h,
                        Side::Bottom => -local.y / h,
                    };
                    t.set_crop(side, start.crop[side as usize] + delta, aspect);
                }
            }
            t.sanitize();
            if t != self.target_effects(target).transform {
                let mut values = self.target_effects(target).clone();
                values.transform = t;
                let fields: HashSet<Field> = fields.into_iter().collect();
                // The selected clips move together; an image moves on its own.
                let ids = match target {
                    FrameTarget::Clip(_) => self.selection.ids.clone(),
                    FrameTarget::Item(i) => HashSet::from([self.project.tracks.items[i].id]),
                };
                if adjustments::apply(&mut self.project, &ids, &values, &fields) {
                    self.dirty_at = Some(Instant::now());
                    self.request_preview(Duration::from_millis(130));
                }
            }
        }
        if response.drag_stopped() && self.transform_drag.take().is_some() {
            self.finish_effect_edit();
        }
        // Cursor feedback.
        let handle = self.transform_drag.as_ref().map(|d| d.handle).or(hovered);
        if let Some(handle) = handle {
            // Resize cursors point the way the handle moves, following rotation.
            let (corners, center, mids, _) = geometry(&self.target_effects(target).transform);
            ui.ctx().set_cursor_icon(match handle {
                Handle::Move if self.transform_drag.is_some() => egui::CursorIcon::Grabbing,
                Handle::Move => egui::CursorIcon::Grab,
                Handle::Scale(j) => resize_cursor(corners[j] - center),
                Handle::Rotate => egui::CursorIcon::Alias,
                Handle::Crop(side) => resize_cursor(mids[side as usize] - center),
            });
        }
        // Draw from the latest values so the frame follows the pointer immediately.
        let (corners, _, mids, rotate) = geometry(&self.target_effects(target).transform);
        let painter = ui.painter().with_clip_rect(dest.expand(40.0));
        let shadow = Stroke::new(3.0_f32, Color32::from_black_alpha(120));
        painter.add(egui::Shape::closed_line(corners.to_vec(), shadow));
        painter.add(egui::Shape::closed_line(
            corners.to_vec(),
            Stroke::new(1.5_f32, accent()),
        ));
        painter.line_segment([mids[1], rotate], Stroke::new(1.2_f32, accent()));
        painter.circle(rotate, 5.5, bg(), Stroke::new(1.5_f32, accent()));
        for c in corners {
            painter.circle(
                c,
                5.0,
                accent(),
                Stroke::new(1.0_f32, Color32::from_black_alpha(160)),
            );
        }
        for (j, m) in mids.iter().enumerate() {
            let edge = match j {
                0 => corners[3] - corners[0],
                1 => corners[1] - corners[0],
                2 => corners[2] - corners[1],
                _ => corners[2] - corners[3],
            }
            .normalized();
            painter.line_segment(
                [*m - edge * 9.0, *m + edge * 9.0],
                Stroke::new(5.0_f32, accent()),
            );
        }
        let missed = response.clicked() && hovered.is_none() && self.transform_drag.is_none();
        (used, missed)
    }
    fn open_export(&mut self) {
        if self.project.clips.is_empty() {
            return;
        }
        self.finish_effect_edit();
        let mut settings = self.export_settings.clone();
        settings.selection_only &= !self.selection.ids.is_empty();
        let part = minicut::export::timeline(&self.project, Some(&self.selection.ids));
        self.export = Some(ExportWindow {
            source: minicut::export::source_size(&self.project).unwrap_or((1280, 720)),
            selection_source: minicut::export::source_size(&part).unwrap_or((1280, 720)),
            source_rate: minicut::export::source_rate(&self.project),
            selection_rate: minicut::export::source_rate(&part),
            offline: minicut::export::offline(&self.project),
            settings,
        });
    }
    fn export_window(&mut self, ctx: &egui::Context) {
        use minicut::export::{self, Encoder, Format, Quality};
        let Some(window) = &mut self.export else {
            return;
        };
        let selected = self.selection.ids.clone();
        let whole = self.project.duration();
        let part_project = export::timeline(&self.project, Some(&selected));
        let part = part_project.duration();
        let busy = self.job.is_some();
        let (mut close, mut go) = (false, false);
        let modal = egui::Modal::new(egui::Id::new("export")).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            let s = &mut window.settings;
            ui.label(egui::RichText::new("Export").size(16.0).color(theme::c(Color32::from_gray(225))));
            let row = |ui: &mut egui::Ui, name: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_sized([86.0, 27.0], egui::Label::new(egui::RichText::new(name).size(12.0).color(muted())));
                    add(ui);
                });
            };
            let pick = |ui: &mut egui::Ui, label: &str, on: bool, width: f32| crate::controls::quiet_button(ui, label, on, width).clicked();
            row(ui, "Format", &mut |ui| {
                for (format, label, width) in [(Format::Video, "Video · MP4", 96.0), (Format::Mp3, "MP3", 56.0), (Format::Wav, "WAV", 56.0)] {
                    if pick(ui, label, s.format == format, width) {
                        s.format = format;
                    }
                }
            });
            row(ui, "Range", &mut |ui| {
                if pick(ui, &format!("Whole timeline · {}", timecode(whole)), !s.selection_only, 160.0) {
                    s.selection_only = false;
                }
                ui.add_enabled_ui(!selected.is_empty(), |ui| {
                    let label = if selected.is_empty() { "Selected clips".to_string() } else { format!("{} selected · {}", selected.len(), timecode(part)) };
                    if pick(ui, &label, s.selection_only, 150.0) {
                        s.selection_only = true;
                    }
                }).response.on_disabled_hover_text("Select clips on the timeline to export only those.");
            });
            let source=if s.selection_only {window.selection_source}else{window.source};
            let source_rate=if s.selection_only {window.selection_rate}else{window.source_rate};
            let range=if s.selection_only {&part_project}else{&self.project};
            window.offline=export::offline_for(range,s.format);
            match s.format {
                Format::Video => {
                    row(ui, "Resolution", &mut |ui| {
                        let short = source.0.min(source.1);
                        let label = |r: Option<u32>| {
                            let (w, h) = export::output_size(source, r);
                            match r {
                                None => format!("Source · {w}×{h}"),
                                Some(n) => format!("{}{n}p · {w}×{h}{}", if n == 2160 { "4K " } else { "" }, if n > short { " · upscaled" } else { "" }),
                            }
                        };
                        egui::ComboBox::from_id_salt("export-resolution")
                            .width(220.0)
                            .selected_text(label(s.resolution))
                            .show_ui(ui, |ui| {
                                for r in [None, Some(2160), Some(1440), Some(1080), Some(720)] {
                                    ui.selectable_value(&mut s.resolution, r, label(r));
                                }
                            });
                    });
                    row(ui,"Frame rate",&mut |ui| {
                        let label=|rate:Option<minicut::rate::FrameRate>| rate.map(|r|format!("{r} fps")).unwrap_or_else(||format!("Source · {source_rate} fps"));
                        egui::ComboBox::from_id_salt("export-frame-rate").width(220.0).selected_text(label(s.frame_rate)).show_ui(ui,|ui|{
                            ui.selectable_value(&mut s.frame_rate,None,label(None));
                            for rate in minicut::rate::FrameRate::COMMON{ui.selectable_value(&mut s.frame_rate,Some(rate),label(Some(rate)));}
                        }).response.on_hover_text("Source follows the first exported clip. Original frames are decoded at this rate; edit positions stay on the 30 fps timeline.");
                    });
                    row(ui, "Quality", &mut |ui| {
                        for (quality, label) in [(Quality::High, "High"), (Quality::Standard, "Standard"), (Quality::Smaller, "Smaller")] {
                            if pick(ui, label, s.quality == quality, 72.0) {
                                s.quality = quality;
                            }
                        }
                    });
                    row(ui, "Encoder", &mut |ui| {
                        if pick(ui, "Apple hardware · fast", s.encoder == Encoder::Hardware, 150.0) {
                            s.encoder = Encoder::Hardware;
                        }
                        if pick(ui, "x264 · best, slower", s.encoder == Encoder::X264, 140.0) {
                            s.encoder = Encoder::X264;
                        }
                    });
                }
                Format::Mp3 => row(ui, "Bitrate", &mut |ui| {
                    for kbps in [320, 192] {
                        if pick(ui, &format!("{kbps} kbps"), s.mp3_kbps == kbps, 80.0) {
                            s.mp3_kbps = kbps;
                        }
                    }
                }),
                Format::Wav => row(ui, "Bit depth", &mut |ui| {
                    for bits in [24, 16] {
                        if pick(ui, &format!("{bits}-bit"), s.wav_bits == bits, 64.0) {
                            s.wav_bits = bits;
                        }
                    }
                }),
            }
            if !window.offline.is_empty() {
                ui.label(egui::RichText::new(format!("Original offline: {}. Connect its drive to export at full quality.", window.offline.join(", "))).size(11.0).color(theme::c(Color32::from_rgb(222, 170, 120))));
                if s.format==Format::Video {ui.checkbox(&mut s.proxies_for_offline, egui::RichText::new("Use video proxies · lossless audio must be cached").size(12.0));}
            }
            let size = export::output_size(source, s.resolution);
            let rate=s.frame_rate.unwrap_or(source_rate);
            let mut resolved=s.clone();resolved.frame_rate=Some(rate);
            let bytes = export::estimate_bytes(range, &resolved, size);
            let kbps=export::target_kbps(size,s.quality,rate);
            let summary = match s.format {
                Format::Video => {
                    let quality=if s.encoder==Encoder::X264 {
                        let crf=match s.quality{Quality::High=>17,Quality::Standard=>20,Quality::Smaller=>23};
                        format!("CRF {crf} · up to {:.1} Mbps · size varies with content",kbps as f64*2.0/1000.0)
                    } else {format!("target {:.1} Mbps · about {}",kbps as f64/1000.0,file_size(bytes))};
                    format!("H.264 High · {}×{} · {rate} fps · {quality}\nAAC {} kbps · 48 kHz stereo · Rec.709 · fast start",size.0,size.1,export::AUDIO_KBPS)
                },
                Format::Mp3 => format!("MP3 · {} kbps · 48 kHz stereo · about {}", s.mp3_kbps, file_size(bytes)),
                Format::Wav => format!("WAV · {}-bit · 48 kHz stereo · about {}", s.wav_bits, file_size(bytes)),
            };
            ui.label(egui::RichText::new(summary).size(11.0).color(muted()));
            ui.separator();
            ui.horizontal(|ui| {
                if pick(ui, "Cancel", false, 72.0) {
                    close = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ready = !busy && (window.offline.is_empty() || (s.format==Format::Video && s.proxies_for_offline));
                    if ui.add_enabled_ui(ready, |ui| pick(ui, "Export…", true, 88.0)).inner {
                        go = true;
                    }
                    if busy {
                        ui.label(egui::RichText::new("Wait for the current task").size(11.0).color(muted()));
                    }
                });
            });
        });
        if modal.should_close() {
            close = true;
        }
        if go {
            let settings = window.settings.clone();
            self.export_settings = settings.clone();
            // Named after the project file, or the project's name when it is not saved yet.
            let name = match &self.project_path {
                Some(path) => minicut::export::file_name(Some(path), settings.format),
                None => PathBuf::from(format!(
                    "{}.{}",
                    self.project.name,
                    settings.format.extension()
                )),
            };
            self.export = None;
            self.export_pending = Some(settings.clone());
            if self.dialog.is_none() {
                self.dialog = Some(crate::dialogs::Pending::named(
                    crate::dialogs::Purpose::Export(settings.format),
                    Some(&name.to_string_lossy()),
                ));
            }
        } else if close {
            self.export_settings = window.settings.clone();
            self.export = None;
        }
    }
    fn start_export(&mut self, settings: minicut::export::Settings, path: PathBuf) {
        if self.job.is_some() {
            self.message = Some("Wait for the current task, or cancel it first.".into());
            return;
        }
        let project = minicut::export::timeline(
            &self.project,
            settings.selection_only.then_some(&self.selection.ids),
        );
        let control = JobControl::default();
        *control.progress.lock().unwrap() = ("Exporting".into(), 0.0);
        let worker = control.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            match minicut::export::run(&project, &settings, &path, &worker) {
                Ok(()) => {
                    let _ = tx.send(Event::Exported(path));
                }
                Err(e) if e != "Cancelled" && !worker.is_cancelled() => {
                    let _ = tx.send(Event::Error(e));
                }
                Err(_) => {}
            }
            let _ = tx.send(Event::Done);
        });
        self.job = Some((control, rx));
    }
    fn finish_effect_edit(&mut self) {
        if let Some(before) = self.slider_before.take() {
            self.history.record(before, &self.project);
        }
    }
    fn import_looks(&mut self) {
        self.open_dialog(crate::dialogs::Purpose::Looks);
    }
    fn import_looks_from(&mut self, paths: Vec<PathBuf>) {
        self.finish_effect_edit();
        let before = self.project.clone();
        let mut imported = Vec::new();
        // Validate the entire selection before committing, so a bad file leaves no partial import.
        let mut candidate = self.project.clone();
        for path in paths {
            match minicut::lut::Cube::read(&path).and_then(|lut| {
                candidate.add_look(lut.clone())?;
                Ok(lut)
            }) {
                Ok(lut) => imported.push(lut),
                Err(error) => {
                    self.message = Some(format!(
                        "{}: {error}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ));
                    return;
                }
            }
        }
        // One file is applied immediately; packs are added as choices without choosing for the user.
        if imported.len() == 1 {
            let lut = imported.pop().unwrap();
            let mut values = Effects::default();
            values.grading.lut_id = Some(lut.id().to_owned());
            values.grading.lut = Some(lut);
            adjustments::apply(
                &mut candidate,
                &self.selection.ids,
                &values,
                &[Field::Look].into_iter().collect(),
            );
        }
        self.project = candidate;
        self.changed(before);
    }
    /// The project as it is saved: with the playhead where it is now.
    fn to_save(&self) -> Project {
        Project {
            playhead: self.playhead,
            ..self.project.clone()
        }
    }
    /// Writes the session to its project file and to the autosave.
    fn write_session(&self) -> Result<(), String> {
        let project = self.to_save();
        if let Some(path) = &self.project_path {
            media::save_project(&project, path)?;
        }
        media::save_project(&project, &media::support_dir().join("Autosave.minicut"))
    }
    /// The project's file, remembered for the next launch.
    fn set_path(&mut self, path: Option<PathBuf>) {
        projects::set_current(path.as_deref());
        self.project_path = path;
    }
    fn save(&mut self, save_as: bool) {
        match self.project_path.clone() {
            Some(path) if !save_as => self.save_to(path),
            _ => {
                if self.dialog.is_none() {
                    let file = format!("{}.minicut", self.project.name.replace(['/', ':'], "-"));
                    self.dialog = Some(crate::dialogs::Pending::named(
                        crate::dialogs::Purpose::Save,
                        Some(&file),
                    ));
                }
            }
        }
    }
    fn save_to(&mut self, path: PathBuf) {
        match media::save_project(&self.to_save(), &path) {
            Ok(()) => {
                remember(&path);
                // Saved somewhere of the user's choosing: MiniCut's own copy is no longer needed.
                if let Some(old) = self.project_path.clone() {
                    if projects::is_managed(&old) && !projects::is_managed(&path) {
                        let _ = fs::remove_file(&old);
                        forget(&old);
                    }
                }
                self.set_path(Some(path));
            }
            Err(e) => self.message = Some(e),
        }
    }
    fn open(&mut self) {
        if self.job.is_some() {
            return;
        }
        self.open_dialog(crate::dialogs::Purpose::Open);
    }
    fn open_path(&mut self, path: PathBuf) {
        if self.job.is_some() {
            return;
        }
        match media::load_project(&path) {
            Ok(project) => {
                if let Err(e) = self.write_session() {
                    self.message = Some(e);
                    return;
                }
                // Preserve the previous session as a recovery file before replacing it.
                if let Err(e) = media::save_project(
                    &self.to_save(),
                    &media::support_dir().join("Previous.minicut"),
                ) {
                    self.message = Some(e);
                    return;
                }
                self.layers = Default::default();
                self.project = project;
                if self.project.name.trim().is_empty() {
                    self.project.name = path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                }
                remember(&path);
                self.set_path(Some(path));
                self.history = History::default();
                self.selection.set(self.project.clips.first().map(|c| c.id));
                self.thumbnails.clear();
                self.dirty_at = Some(Instant::now());
                // Back where the playhead was when it was last saved.
                self.seek(self.project.playhead, Duration::ZERO);
            }
            Err(e) => self.message = Some(e),
        }
    }
    fn new_project(&mut self) {
        if self.job.is_some() {
            return;
        }
        if let Err(e) = self.write_session() {
            self.message = Some(e);
            return;
        }
        if let Err(e) = media::save_project(
            &self.to_save(),
            &media::support_dir().join("Previous.minicut"),
        ) {
            self.message = Some(e);
            return;
        }
        self.layers = Default::default();
        self.project = Project {
            name: date_name(SystemTime::now()),
            ..Project::default()
        };
        // Its own file from the start, so it stays on Home beside the others.
        let file = projects::new_file(&self.project.name);
        match media::save_project(&self.project, &file) {
            Ok(()) => {
                remember(&file);
                self.set_path(Some(file));
            }
            Err(e) => {
                self.message = Some(e);
                self.set_path(None);
            }
        }
        self.history = History::default();
        self.selection.set(None);
        self.thumbnails.clear();
        self.dirty_at = Some(Instant::now());
        self.seek(0, Duration::ZERO);
    }
    fn history(&mut self, redo: bool) {
        if let Some(before) = self.layers.text_before.take() {
            self.changed(before);
        }
        self.playing = false;
        let changed = if redo {
            self.history.redo(&mut self.project)
        } else {
            self.history.undo(&mut self.project)
        };
        if changed {
            // Keep what was selected; if those clips no longer exist (an undone split, say),
            // select the clip under the playhead instead of nothing.
            let had = !self.selection.ids.is_empty();
            self.selection.retain(&self.project);
            let time = self.playhead.min(self.project.duration());
            if had && self.selection.ids.is_empty() {
                let at = self.project.at(time.min(self.project.duration() - 1));
                self.selection
                    .set(at.map(|(i, _)| self.project.clips[i].id));
            }
            self.dirty_at = Some(Instant::now());
            self.seek(time, Duration::ZERO);
        }
    }
    fn split(&mut self, at: Tick) {
        let before = self.project.clone();
        if self.project.split(at) {
            self.selection
                .set(self.project.at(at).map(|(i, _)| self.project.clips[i].id));
        }
        self.changed(before);
    }
    /// ⌘C: the selected main-track clips, or else the selected track items.
    fn copy_selection(&mut self, ctx: &egui::Context) -> bool {
        use minicut::clipboard::Clipboard;
        let copied = if self.selection.ids.is_empty() {
            Clipboard::items(&self.project, &self.selected_items())
        } else {
            Clipboard::clips(&self.project, &self.selection.ids)
        };
        let Some(copied) = copied else {
            return false;
        };
        ctx.copy_text(copied.describe());
        self.clipboard = Some(copied);
        true
    }
    /// ⌘V: what was copied, at the playhead.
    fn paste(&mut self) {
        let Some(copied) = self.clipboard.clone() else {
            return;
        };
        // A text edit still open is its own undo step, before the paste.
        if let Some(before) = self.layers.text_before.take() {
            self.changed(before);
        }
        let before = self.project.clone();
        let ids = copied.paste(&mut self.project, self.playhead);
        if ids.is_empty() {
            if let minicut::clipboard::Clipboard::Items(_) = copied {
                self.message =
                    Some("There is no free space on the track after the playhead.".into());
            }
            return;
        }
        match copied {
            minicut::clipboard::Clipboard::Clips(_) => {
                self.layers.selected = None;
                self.selection.replace(ids.iter().copied());
            }
            minicut::clipboard::Clipboard::Items(_) => {
                self.selection.set(None);
                self.layers.selected = ids.first().copied();
                // Pasted titles stay selected together, like the ones that were copied.
                self.layers.group = ids
                    .iter()
                    .copied()
                    .filter(|id| {
                        self.project
                            .tracks
                            .items
                            .iter()
                            .any(|i| i.id == *id && i.kind == minicut::tracks::Kind::Text)
                    })
                    .collect();
                // A pasted title is the one the Text panel edits, not the one it was copied from.
                if let Some(title) = ids.iter().find(|id| {
                    self.project
                        .tracks
                        .items
                        .iter()
                        .any(|i| i.id == **id && i.kind == minicut::tracks::Kind::Text)
                }) {
                    self.layers.text_selected = Some(*title);
                }
            }
        }
        self.changed(before);
        self.request_preview(Duration::ZERO);
    }
    fn remove_selected(&mut self) {
        let before = self.project.clone();
        // Selected optional-track items are deleted on their own.
        let items = self.selected_items();
        if !items.is_empty() && self.selection.ids.is_empty() {
            self.project.tracks.items.retain(|i| !items.contains(&i.id));
            self.layers.selected = None;
            self.layers.group.clear();
            self.changed(before);
            return;
        }
        if let Some(start) = self.project.delete_clips(&self.selection.ids) {
            self.selection.set(None);
            self.seek(start, Duration::ZERO);
            self.changed(before);
        }
    }
    fn cut_before(&mut self) {
        let before = self.project.clone();
        if let Some(start) = self.project.cut_before(self.playhead) {
            self.selection.set(None);
            self.seek(start, Duration::ZERO);
            self.changed(before);
        }
    }
    fn cut_after(&mut self) {
        let before = self.project.clone();
        if let Some(time) = self.project.cut_after(self.playhead) {
            self.selection.set(None);
            self.seek(time, Duration::ZERO);
            self.changed(before);
        }
    }
    /// F: holds the frame under the playhead for 1.5 s; the clip continues after it.
    fn add_still(&mut self) {
        let before = self.project.clone();
        if let Some(id) = self.project.insert_still(self.playhead) {
            self.selection.set(Some(id));
            self.changed(before);
            self.request_preview(Duration::ZERO);
        }
    }
    fn cancel_gesture(&mut self) {
        if let Some(before) = self.trim_before.take() {
            self.project = before;
            self.request_preview(Duration::ZERO);
        }
        self.gesture = None;
    }
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.home.is_some() {
            return;
        }
        if self.layers.draft.is_some() || self.layers.drag.is_some() || ctx.wants_keyboard_input() {
            return;
        }
        let keys = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        repeat,
                        modifiers,
                        ..
                    } = e
                    {
                        // Holding Left or Right keeps stepping; other keys act once per press.
                        (!*repeat || matches!(key, Key::ArrowLeft | Key::ArrowRight))
                            .then_some((*key, *modifiers))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        });
        // ⌘C, ⌘X and ⌘V arrive as their own events. Paste only comes while the system
        // clipboard holds text, so copying puts a note there too.
        let edits = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Copy => Some((0, String::new())),
                    egui::Event::Cut => Some((1, String::new())),
                    egui::Event::Paste(text) => Some((2, text.clone())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        if self.gesture.is_none() {
            for (edit, text) in edits {
                match edit {
                    0 => {
                        self.copy_selection(ctx);
                    }
                    1 => {
                        if self.copy_selection(ctx) {
                            self.remove_selected();
                        }
                    }
                    _ => {
                        // Text copied elsewhere since replaces what MiniCut copied.
                        if self
                            .clipboard
                            .as_ref()
                            .is_some_and(|c| c.describe() == text.trim())
                        {
                            self.paste();
                        }
                    }
                }
            }
        }
        for (key, mods) in keys {
            if self.gesture.is_some() && key != Key::Escape {
                continue;
            }
            match key {
                Key::I if mods.command && mods.shift => self.pick_import_folder(),
                Key::I if mods.command => self.pick_import(),
                Key::Comma if mods.command => self.settings_open = !self.settings_open,
                Key::E if mods.command => self.open_export(),
                Key::O if mods.command => self.open(),
                Key::N if mods.command => self.new_project(),
                Key::S if mods.command => self.save(mods.shift),
                Key::Z if mods.command => self.history(mods.shift),
                Key::S if !mods.any() => self.split(self.playhead),
                Key::C if !mods.any() => self.cut_before(),
                Key::X if !mods.any() => self.cut_after(),
                Key::F if !mods.any() => self.add_still(),
                Key::D if !mods.any() => self.split_item(),
                Key::A if !mods.any() => self.layers.automation = !self.layers.automation,
                Key::H if !mods.any() => {
                    self.layers.automation = true;
                    self.layers.add_point = true;
                }
                Key::A if mods.command => self
                    .selection
                    .replace(self.project.clips.iter().map(|c| c.id)),
                Key::Space if !mods.command => self.toggle_play(),
                // An empty library selection leaves Delete to the timeline.
                Key::Backspace | Key::Delete
                    if !mods.command && self.library_focus && !self.library.ids.is_empty() =>
                {
                    self.delete_library_selection()
                }
                Key::Enter if !mods.any() && self.library_focus && !self.library.ids.is_empty() => {
                    self.start_media_rename()
                }
                Key::Backspace | Key::Delete if !mods.command => self.remove_selected(),
                Key::ArrowLeft | Key::ArrowRight => {
                    let frames = if mods.shift {
                        30
                    } else if mods.command {
                        STEP
                    } else {
                        1
                    };
                    let direction = if key == Key::ArrowLeft { -1 } else { 1 };
                    self.seek(
                        self.playhead + direction * frames,
                        Duration::from_millis(30),
                    );
                }
                Key::ArrowUp if mods.command => self.jump(0),
                Key::ArrowDown if mods.command => self.jump(self.project.duration()),
                Key::ArrowUp => self.jump(self.previous_segment()),
                Key::ArrowDown => self.jump(self.next_segment()),
                Key::Home => self.seek(0, Duration::ZERO),
                Key::End => self.seek(self.project.duration(), Duration::ZERO),
                Key::Escape => {
                    self.cancel_gesture();
                    self.help = false;
                    self.settings_open = false;
                    self.playing = false;
                    self.playback.stop();
                }
                _ => {}
            }
        }
    }
}

/// The most files one import takes, so a huge folder cannot queue hours of proxies.
const IMPORT_LIMIT: usize = 256;
fn icon(ui: &mut egui::Ui, text: &str, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip)
    });
    let color = if !ui.is_enabled() {
        rule()
    } else if response.hovered() {
        accent()
    } else {
        muted()
    };
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, 5, theme::c(Color32::from_rgb(43, 47, 44)));
    }
    draw_icon(painter, rect.center(), 1.0, text, color);
    response.on_hover_text(tooltip)
}
/// Draws one of MiniCut's line icons around `center`, `scale` times its 28-point size.
/// The floating panel behind the control pad and the frame shape menu: raised on a soft shadow.
fn floating_panel(p: &egui::Painter, frame: Rect) {
    p.add(
        egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(110),
        }
        .as_shape(frame, 12),
    );
    p.rect_filled(frame, 12, theme::c(Color32::from_rgb(33, 36, 37)));
    p.rect_stroke(
        frame,
        12,
        Stroke::new(1.0_f32, theme::c(Color32::from_rgb(55, 59, 60))),
        StrokeKind::Inside,
    );
}
/// A square button of a floating panel with its label at the bottom; `on` marks the current
/// choice. Returns the click response and the color for the icon the caller draws above.
fn pad_tile(
    ui: &mut egui::Ui,
    rect: Rect,
    label: &str,
    enabled: bool,
    on: bool,
) -> (egui::Response, Color32) {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.id().with(label), sense);
    let hot = enabled && response.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        9,
        if hot || on {
            theme::c(Color32::from_rgb(47, 56, 46))
        } else {
            theme::c(Color32::from_rgb(40, 43, 44))
        },
    );
    p.rect_stroke(
        rect,
        9,
        Stroke::new(
            1.0_f32,
            if on {
                accent()
            } else if hot {
                theme::c(Color32::from_rgb(104, 127, 96))
            } else {
                theme::c(Color32::from_rgb(52, 56, 57))
            },
        ),
        StrokeKind::Inside,
    );
    p.text(
        rect.center_bottom() - Vec2::new(0.0, 11.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.0),
        if !enabled {
            theme::c(Color32::from_gray(80))
        } else if on {
            accent()
        } else {
            muted()
        },
    );
    let color = if !enabled {
        theme::c(Color32::from_gray(80))
    } else if hot || on {
        accent()
    } else {
        theme::c(Color32::from_gray(200))
    };
    (response, color)
}
/// A frame shape: its outline at the shape's proportions within `bounds`. Original, the
/// first clip's own shape, is drawn as corner marks.
fn aspect_icon(
    p: &egui::Painter,
    center: Pos2,
    bounds: Vec2,
    aspect: Aspect,
    source: f32,
    color: Color32,
) {
    let ratio = aspect.ratio(source).unwrap_or(source);
    let size = if ratio >= bounds.x / bounds.y {
        Vec2::new(bounds.x, bounds.x / ratio)
    } else {
        Vec2::new(bounds.y * ratio, bounds.y)
    };
    let r = Rect::from_center_size(center, size);
    let stroke = Stroke::new(1.5_f32, color);
    if matches!(aspect, Aspect::Original | Aspect::Free) {
        let k = (size.min_elem() * 0.34).max(3.0);
        for (corner, dx, dy) in [
            (r.left_top(), 1.0, 1.0),
            (r.right_top(), -1.0, 1.0),
            (r.left_bottom(), 1.0, -1.0),
            (r.right_bottom(), -1.0, -1.0),
        ] {
            p.add(egui::Shape::line(
                vec![
                    corner + Vec2::new(dx * k, 0.0),
                    corner,
                    corner + Vec2::new(0.0, dy * k),
                ],
                stroke,
            ));
        }
    } else {
        p.rect_stroke(r, 2.5, stroke, StrokeKind::Inside);
    }
}
/// Frame shapes in the preview's menu, with what each is for.
const FRAME_SHAPES: [(Aspect, &str); 6] = [
    (Aspect::Original, "The first clip's own shape"),
    (Aspect::Wide, "Widescreen, for most screens and video sites"),
    (Aspect::Standard, "Classic TV and older cameras"),
    (Aspect::Square, "Square posts"),
    (
        Aspect::Vertical,
        "Vertical video for phones: stories and shorts",
    ),
    (Aspect::Portrait, "Tall posts for photo feeds"),
];
fn draw_icon(painter: &egui::Painter, center: Pos2, scale: f32, text: &str, color: Color32) {
    let point = |x: f32, y: f32| center + Vec2::new(x, y) * scale;
    let stroke = Stroke::new(1.5_f32 * scale.sqrt(), color);
    let line = |a: (f32, f32), b: (f32, f32)| {
        painter.line_segment([point(a.0, a.1), point(b.0, b.1)], stroke);
    };
    match text {
        "⚙" => {
            // A gear: hub, ring and eight teeth.
            painter.circle_stroke(center, 2.4 * scale, stroke);
            painter.circle_stroke(center, 5.6 * scale, stroke);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (x, y) = (a.cos(), a.sin());
                line((x * 5.6, y * 5.6), (x * 8.0, y * 8.0));
            }
        }
        "folder" => {
            // A folder: a tab on the back edge, then the body.
            let outline = [
                (-7.0, 5.5),
                (-7.0, -5.0),
                (-2.5, -5.0),
                (-1.0, -3.0),
                (7.0, -3.0),
                (7.0, 5.5),
            ];
            let points: Vec<Pos2> = outline.iter().map(|&(x, y)| point(x, y)).collect();
            painter.add(egui::Shape::closed_line(points, stroke));
            line((-7.0, -0.5), (7.0, -0.5));
        }
        "media" => {
            // The media library: a picture in front of another, with a play triangle.
            let front = Rect::from_min_max(point(-7.5, -2.5), point(4.5, 6.5));
            painter.rect_stroke(front, 2.0 * scale, stroke, StrokeKind::Middle);
            let back = [
                (-4.5, -2.5),
                (-4.5, -5.5),
                (7.5, -5.5),
                (7.5, 3.5),
                (4.5, 3.5),
            ];
            let points: Vec<Pos2> = back.iter().map(|&(x, y)| point(x, y)).collect();
            painter.add(egui::Shape::line(points, stroke));
            painter.add(egui::Shape::convex_polygon(
                vec![point(-2.8, -0.3), point(-2.8, 4.3), point(1.2, 2.0)],
                color,
                Stroke::NONE,
            ));
        }
        "+" => {
            line((-6.0, 0.0), (6.0, 0.0));
            line((0.0, -6.0), (0.0, 6.0));
        }
        "−" => line((-6.0, 0.0), (6.0, 0.0)),
        "×" => {
            line((-4.5, -4.5), (4.5, 4.5));
            line((-4.5, 4.5), (4.5, -4.5));
        }
        "▶" => {
            painter.add(egui::Shape::convex_polygon(
                vec![point(-4.0, -7.0), point(7.0, 0.0), point(-4.0, 7.0)],
                color,
                Stroke::NONE,
            ));
        }
        "⏪" | "⏩" | "⇤" | "⇥" | "⏮" | "⏭" => {
            // Drawn for "back" and mirrored for "forward".
            let d = if matches!(text, "⏩" | "⇥" | "⏭") {
                1.0
            } else {
                -1.0
            };
            let triangle = |base: f32, tip: f32| {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        point(base * d, -5.0),
                        point(tip * d, 0.0),
                        point(base * d, 5.0),
                    ],
                    color,
                    Stroke::NONE,
                ));
            };
            match text {
                "⏪" | "⏩" => {
                    triangle(-7.0, 0.0);
                    triangle(0.0, 7.0);
                }
                "⇤" | "⇥" => {
                    triangle(-4.0, 4.0);
                    line((5.5 * d, -5.0), (5.5 * d, 5.0));
                }
                _ => {
                    triangle(-8.0, -1.0);
                    triangle(-1.0, 6.0);
                    line((7.5 * d, -5.0), (7.5 * d, 5.0));
                }
            }
        }
        "Ⅱ" => {
            line((-3.0, -7.0), (-3.0, 7.0));
            line((3.0, -7.0), (3.0, 7.0));
        }
        "▱" => {
            painter.add(egui::Shape::closed_line(
                vec![
                    point(-8.0, -6.0),
                    point(-2.0, -6.0),
                    point(0.0, -3.0),
                    point(8.0, -3.0),
                    point(8.0, 6.0),
                    point(-8.0, 6.0),
                ],
                stroke,
            ));
        }
        "🗋" => {
            // A page with a folded corner.
            painter.add(egui::Shape::closed_line(
                vec![
                    point(-5.5, -7.5),
                    point(2.0, -7.5),
                    point(5.5, -4.0),
                    point(5.5, 7.5),
                    point(-5.5, 7.5),
                ],
                stroke,
            ));
            line((2.0, -7.5), (2.0, -4.0));
            line((2.0, -4.0), (5.5, -4.0));
            line((-2.5, 0.0), (2.5, 0.0));
            line((-2.5, 3.5), (2.5, 3.5));
        }
        "⇪" => {
            // Share / export: an arrow rising out of an open tray.
            line((0.0, -8.0), (0.0, 3.0));
            line((-3.5, -4.5), (0.0, -8.0));
            line((3.5, -4.5), (0.0, -8.0));
            painter.add(egui::Shape::line(
                vec![
                    point(-3.0, -1.5),
                    point(-6.5, -1.5),
                    point(-6.5, 7.5),
                    point(6.5, 7.5),
                    point(6.5, -1.5),
                    point(3.0, -1.5),
                ],
                stroke,
            ));
        }
        "↘" => {
            // Add to the timeline: a diagonal arrow down to the right.
            line((-5.5, -5.5), (5.5, 5.5));
            line((5.5, 5.5), (5.5, -1.0));
            line((5.5, 5.5), (-1.0, 5.5));
        }
        "⌂" => {
            // A house.
            painter.add(egui::Shape::closed_line(
                vec![
                    point(-7.0, -1.0),
                    point(0.0, -7.5),
                    point(7.0, -1.0),
                    point(5.0, -1.0),
                    point(5.0, 7.0),
                    point(-5.0, 7.0),
                    point(-5.0, -1.0),
                ],
                stroke,
            ));
            line((-1.8, 7.0), (-1.8, 2.5));
            line((-1.8, 2.5), (1.8, 2.5));
            line((1.8, 2.5), (1.8, 7.0));
        }
        "⇩+" => {
            // Save as: the save arrow with a small plus.
            line((-1.5, -7.0), (-1.5, 4.0));
            line((-5.5, 0.0), (-1.5, 4.0));
            line((2.5, 0.0), (-1.5, 4.0));
            line((-8.5, 7.0), (5.5, 7.0));
            line((4.0, -6.0), (9.0, -6.0));
            line((6.5, -8.5), (6.5, -3.5));
        }
        "↓" => {
            line((0.0, -7.0), (0.0, 4.0));
            line((-4.0, 0.0), (0.0, 4.0));
            line((4.0, 0.0), (0.0, 4.0));
            line((-7.0, 7.0), (7.0, 7.0));
        }
        "↶" | "↷" | "↺" | "↻" => {
            let direction = if text == "↷" { -1.0 } else { 1.0 };
            painter.add(egui::Shape::line(
                vec![
                    point(5.0 * direction, 6.0),
                    point(8.0 * direction, 2.0),
                    point(7.0 * direction, -3.0),
                    point(3.0 * direction, -6.0),
                    point(-6.0 * direction, -6.0),
                ],
                stroke,
            ));
            line((-6.0 * direction, -6.0), (-2.0 * direction, -10.0));
            line((-6.0 * direction, -6.0), (-2.0 * direction, -2.0));
        }
        "⋮" => {
            line((-7.0, -7.0), (7.0, 7.0));
            line((7.0, -7.0), (-3.0, 3.0));
            painter.circle_stroke(point(-5.0, 5.0), 2.5, stroke);
            painter.circle_stroke(point(5.0, 5.0), 2.5, stroke);
        }
        "↔" => {
            line((-8.0, 0.0), (8.0, 0.0));
            line((-8.0, -6.0), (-8.0, 6.0));
            line((8.0, -6.0), (8.0, 6.0));
        }
        "⚠" => {
            painter.circle_stroke(center, 7.0, stroke);
            painter.text(
                center,
                Align2::CENTER_CENTER,
                "!",
                FontId::proportional(12.0),
                color,
            );
        }
        _ => {
            painter.text(
                center,
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(16.0 * scale),
                color,
            );
        }
    }
}
/// The resize cursor whose arrows best match `direction` (screen coordinates, y down).
fn resize_cursor(direction: Vec2) -> egui::CursorIcon {
    let angle = direction
        .y
        .atan2(direction.x)
        .to_degrees()
        .rem_euclid(180.0);
    match ((angle + 22.5) / 45.0) as u32 % 4 {
        0 => egui::CursorIcon::ResizeHorizontal,
        1 => egui::CursorIcon::ResizeNwSe,
        2 => egui::CursorIcon::ResizeVertical,
        _ => egui::CursorIcon::ResizeNeSw,
    }
}
fn file_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else {
        format!("{:.0} MB", mb.max(1.0))
    }
}
fn timecode(tick: Tick) -> String {
    let t = tick.max(0);
    format!("{:02}:{:02}:{:02}", t / 1800, t / 30 % 60, t % 30)
}

impl MiniCut {
    /// The black window bar: the project name in the middle (click to rename) and running
    /// jobs on the right. It sits under the window buttons and drags the window.
    fn title_bar(&mut self, ctx: &egui::Context) {
        if self.window_title != self.project.name {
            self.window_title = self.project.name.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.window_title.clone()));
        }
        egui::TopBottomPanel::top("titlebar")
            .exact_height(30.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::backdrop())
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ctx, |ui| {
                let bar = ui.max_rect();
                // Behind everything else in the bar: drag to move the window, double-click to zoom.
                let back = ui.interact(bar, ui.id().with("drag"), Sense::click_and_drag());
                if back.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if back.double_clicked() {
                    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
                let center = bar.center();
                if let Some(text) = &mut self.renaming {
                    let field = egui::Rect::from_center_size(center, Vec2::new(300.0, 22.0));
                    let edit = ui.put(
                        field,
                        egui::TextEdit::singleline(text)
                            .horizontal_align(Align::Center)
                            .font(FontId::proportional(13.0))
                            .id_salt("project-name"),
                    );
                    let fresh = ui.id().with("rename-started");
                    if !ui.data(|d| d.get_temp::<bool>(fresh).unwrap_or(false)) {
                        // Starting to rename: focus the field with the whole name selected, once.
                        ui.data_mut(|d| d.insert_temp(fresh, true));
                        edit.request_focus();
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit.id) {
                            let all = egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(text.chars().count()),
                            );
                            state.cursor.set_char_range(Some(all));
                            state.store(ui.ctx(), edit.id);
                        }
                    }
                    let escape = ui.input(|i| i.key_pressed(Key::Escape));
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new("test-rename-field"), field));
                    if edit.lost_focus() || escape {
                        let name = text.trim().to_string();
                        self.renaming = None;
                        ui.data_mut(|d| d.remove::<bool>(fresh));
                        if !escape && !name.is_empty() && name != self.project.name {
                            let before = self.project.clone();
                            self.project.name = name;
                            self.changed(before);
                        }
                    }
                } else {
                    let galley = ui.painter().layout_no_wrap(
                        self.project.name.clone(),
                        FontId::proportional(13.0),
                        theme::c(Color32::from_gray(215)),
                    );
                    let size = galley.size();
                    let text = egui::Rect::from_center_size(center, size);
                    let pencil = egui::Rect::from_center_size(
                        Pos2::new(text.right() + 14.0, center.y),
                        Vec2::splat(14.0),
                    );
                    let hit = ui.interact(
                        text.union(pencil).expand(4.0),
                        ui.id().with("name"),
                        Sense::click(),
                    );
                    ui.painter()
                        .galley(text.min, galley, theme::c(Color32::from_gray(215)));
                    crate::controls::pencil(
                        ui.painter(),
                        pencil,
                        if hit.hovered() {
                            accent()
                        } else {
                            theme::c(Color32::from_gray(110))
                        },
                    );
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new("test-project-name"), hit.rect));
                    if hit.on_hover_text("Rename the project").clicked() {
                        self.renaming = Some(self.project.name.clone());
                    }
                }
                // Running jobs at the right.
                if let Some((control, _)) = &self.job {
                    let right =
                        egui::Rect::from_min_max(Pos2::new(center.x + 180.0, bar.top()), bar.max);
                    ui.allocate_new_ui(
                        egui::UiBuilder::new()
                            .max_rect(right)
                            .layout(Layout::right_to_left(Align::Center)),
                        |ui| {
                            if icon(ui, "×", "Cancel current task").clicked() {
                                control.cancel();
                            }
                            let (name, progress) = control.progress.lock().unwrap().clone();
                            let detail = control.detail.lock().unwrap().clone();
                            if progress >= 0.0 {
                                ui.add(
                                    egui::ProgressBar::new(progress)
                                        .desired_width(100.0)
                                        .desired_height(3.0),
                                );
                            } else {
                                ui.spinner();
                            }
                            if !detail.is_empty() {
                                ui.label(egui::RichText::new(detail).size(11.0).color(muted()));
                            }
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(name).size(11.0).color(muted()),
                                )
                                .truncate(),
                            );
                        },
                    );
                }
            });
    }
    /// The app icon at the bottom of the right icon bar. It opens a small floating pad of
    /// project and history buttons beside it.
    fn app_button(&mut self, ui: &mut egui::Ui) {
        let texture = self
            .app_icon
            .get_or_insert_with(|| {
                let icon = eframe::icon_data::from_png_bytes(include_bytes!(
                    "../resources/MiniCut-runtime.png"
                ))
                .expect("bundled icon");
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                );
                let options = egui::TextureOptions::LINEAR
                    .with_mipmap_mode(Some(egui::TextureFilter::Linear));
                ui.ctx().load_texture("app-icon", image, options)
            })
            .clone();
        let button = ui
            .with_layout(Layout::bottom_up(Align::Center), |ui| {
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
                if response.hovered() || self.pad {
                    ui.painter()
                        .rect_filled(rect, 7, theme::c(Color32::from_rgb(43, 51, 43)));
                }
                ui.painter().image(
                    texture.id(),
                    rect.shrink(3.0),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                response.on_hover_text("Projects, undo, shortcuts and settings")
            })
            .inner;
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::new("test-app-button"), button.rect));
        if button.clicked() {
            self.pad = !self.pad;
        }
        if !self.pad {
            return;
        }
        // Three rows of three square buttons, floating to the left of the icon.
        let (cell, gap, margin) = (Vec2::new(64.0, 62.0), 8.0, 12.0);
        let size = Vec2::new(3.0 * cell.x + 2.0 * gap, 3.0 * cell.y + 2.0 * gap)
            + Vec2::splat(2.0 * margin);
        let at = Pos2::new(
            button.rect.left() - 10.0 - size.x,
            button.rect.bottom() - size.y,
        );
        let (can_undo, can_redo) = (self.history.can_undo(), self.history.can_redo());
        let buttons: [(&str, &str, &str, bool); 9] = [
            ("⌂", "Home", "All projects", true),
            ("+", "New", "New project · ⌘N", true),
            ("▱", "Open", "Open a project · ⌘O", true),
            ("↓", "Save", "Save · ⌘S (⇧⌘S: save as)", true),
            ("⇪", "Export", "Export video or audio · ⌘E", true),
            ("?", "Shortcuts", "Keyboard and mouse shortcuts", true),
            ("↶", "Undo", "Undo · ⌘Z", can_undo),
            ("↷", "Redo", "Redo · ⇧⌘Z", can_redo),
            ("⚙", "Settings", "Appearance and accent color · ⌘,", true),
        ];
        let mut pressed = None;
        let area = egui::Area::new(ui.id().with("control-pad"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            // Exactly where it is drawn: a moved area would let clicks fall through to the preview.
            .constrain(false)
            .show(ui.ctx(), |ui| {
                let at = ui.max_rect().min;
                let frame = Rect::from_min_size(at, size);
                floating_panel(ui.painter(), frame);
                for (i, (glyph, label, hint, enabled)) in buttons.into_iter().enumerate() {
                    let (row, col) = (i / 3, i % 3);
                    let min = at
                        + Vec2::splat(margin)
                        + Vec2::new(col as f32 * (cell.x + gap), row as f32 * (cell.y + gap));
                    let rect = Rect::from_min_size(min, cell);
                    let (response, color) = pad_tile(ui, rect, label, enabled, false);
                    draw_icon(
                        ui.painter(),
                        rect.center() - Vec2::new(0.0, 8.0),
                        1.15,
                        glyph,
                        color,
                    );
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(egui::Id::new(format!("test-pad-{label}")), rect)
                    });
                    if response.on_hover_text(hint).clicked() {
                        pressed = Some(i);
                    }
                }
                ui.allocate_rect(frame, Sense::hover());
            });
        // A click outside, or Escape, closes the pad.
        let outside = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .press_origin()
                    .is_some_and(|p| !area.response.rect.contains(p) && !button.rect.contains(p))
        });
        if outside || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.pad = false;
        }
        match pressed {
            Some(0) => self.go_home(ui.ctx()),
            Some(1) => self.new_project(),
            Some(2) => self.open(),
            Some(3) => self.save(false),
            Some(4) => self.open_export(),
            Some(5) => self.help = !self.help,
            Some(6) => self.history(false),
            Some(7) => self.history(true),
            Some(8) => self.settings_open = !self.settings_open,
            _ => {}
        }
        // Undo and redo keep the pad open for stepping through history.
        if pressed.is_some_and(|i| i != 6 && i != 7) {
            self.pad = false;
        }
    }
    #[cfg(test)]
    fn update_for_test(&mut self, ctx: &egui::Context) {
        self.shortcuts(ctx);
        if self.home.is_some() {
            self.home_screen(ctx);
        }
    }
    /// Shows the Home screen: the session open now first, then recent projects.
    fn go_home(&mut self, ctx: &egui::Context) {
        self.playing = false;
        self.playback.stop();
        self.pad = false;
        let thumbnail = |project: &Project, key: String| {
            let media = project
                .clips
                .first()
                .and_then(|c| project.media(c.media_id))?;
            let bytes = fs::read(&media.thumbnail)
                .ok()
                .filter(|b| b.len() == 160 * 90 * 3)?;
            let image = egui::ColorImage::from_rgb([160, 90], &bytes);
            Some(ctx.load_texture(key, image, egui::TextureOptions::LINEAR))
        };
        let clips = |p: &Project| format!("{} · {} clips", timecode(p.duration()), p.clips.len());
        let current = self
            .project_path
            .as_ref()
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()));
        let mut cards = vec![ProjectCard {
            path: self.project_path.clone(),
            current: true,
            name: self.project.name.clone(),
            detail: format!("Open now · {}", clips(&self.project)),
            thumbnail: thumbnail(&self.project, "home-current".into()),
        }];
        for (i, path) in recent().into_iter().enumerate() {
            if Some(&path) == current.as_ref() {
                continue;
            }
            let Ok(project) = media::load_project(&path) else {
                continue;
            };
            let saved = fs::metadata(&path)
                .and_then(|m| m.modified())
                .map(date_name)
                .unwrap_or_default();
            cards.push(ProjectCard {
                name: if project.name.is_empty() {
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    project.name.clone()
                },
                detail: format!("{saved} · {}", clips(&project)),
                thumbnail: thumbnail(&project, format!("home-{i}")),
                path: Some(path),
                current: false,
            });
        }
        self.home = Some(cards);
    }
    /// Logo, New project, Open, and a card for each project.
    fn home_screen(&mut self, ctx: &egui::Context) {
        let mut open = None;
        // Escape leaves Home, unless it is cancelling a rename or a deletion.
        let busy = self.home_ui.rename.is_some() || self.home_ui.delete.is_some();
        let mut leave = !busy && ctx.input(|i| i.key_pressed(Key::Escape));
        let mut action: Option<(usize, CardAction)> = None;
        let mut rename_done: Option<bool> = None;
        let mut new = false;
        let mut browse = false;
        let logo = self.app_icon.clone();
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(bg())
                    .inner_margin(egui::Margin::symmetric(48, 36)),
            )
            .show(ctx, |ui| {
                // The app's mark and name.
                ui.horizontal(|ui| {
                    if let Some(logo) = &logo {
                        ui.add(egui::Image::new((logo.id(), Vec2::splat(56.0))));
                    }
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new("MiniCut")
                                .size(30.0)
                                .strong()
                                .color(theme::c(Color32::from_gray(235))),
                        );
                        ui.label(
                            egui::RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                                .size(12.0)
                                .color(muted()),
                        );
                    });
                });
                ui.add_space(28.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Projects")
                            .size(15.0)
                            .color(theme::c(Color32::from_gray(222))),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if crate::controls::quiet_button(ui, "Open…", false, 76.0)
                            .on_hover_text("Open a project file · ⌘O")
                            .clicked()
                        {
                            browse = true;
                        }
                    });
                });
                ui.add_space(12.0);
                let size = Vec2::new(214.0, 168.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(18.0, 18.0);
                            // New project.
                            let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                            let hot = r.hovered();
                            let p = ui.painter();
                            p.rect_filled(
                                rect,
                                12,
                                if hot {
                                    theme::c(Color32::from_rgb(40, 47, 40))
                                } else {
                                    panel()
                                },
                            );
                            p.rect_stroke(
                                rect,
                                12,
                                Stroke::new(
                                    1.0_f32,
                                    if hot {
                                        theme::c(Color32::from_rgb(104, 127, 96))
                                    } else {
                                        rule()
                                    },
                                ),
                                StrokeKind::Inside,
                            );
                            draw_icon(
                                p,
                                rect.center() - Vec2::new(0.0, 14.0),
                                2.0,
                                "+",
                                if hot {
                                    accent()
                                } else {
                                    theme::c(Color32::from_gray(200))
                                },
                            );
                            p.text(
                                rect.center() + Vec2::new(0.0, 26.0),
                                Align2::CENTER_CENTER,
                                "New project",
                                FontId::proportional(14.0),
                                theme::c(Color32::from_gray(215)),
                            );
                            #[cfg(test)]
                            ui.ctx()
                                .data_mut(|d| d.insert_temp(egui::Id::new("test-home-new"), rect));
                            if r.on_hover_text("Start an empty project · ⌘N").clicked() {
                                new = true;
                            }
                            // Projects.
                            for (i, card) in self.home.iter().flatten().enumerate() {
                                let _ = i;
                                let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                                let hot = r.hovered();
                                let p = ui.painter();
                                p.rect_filled(
                                    rect,
                                    12,
                                    if hot {
                                        theme::c(Color32::from_rgb(36, 41, 37))
                                    } else {
                                        panel()
                                    },
                                );
                                let picture = Rect::from_min_size(
                                    rect.min + Vec2::splat(8.0),
                                    Vec2::new(size.x - 16.0, (size.x - 16.0) * 9.0 / 16.0),
                                );
                                p.rect_filled(picture, 8, bg());
                                if let Some(t) = &card.thumbnail {
                                    egui::Image::new((t.id(), picture.size()))
                                        .corner_radius(8)
                                        .paint_at(ui, picture);
                                }
                                if card.current {
                                    p.rect_filled(
                                        Rect::from_min_size(
                                            picture.min + Vec2::splat(6.0),
                                            Vec2::new(64.0, 18.0),
                                        ),
                                        9,
                                        theme::c(Color32::from_rgb(67, 83, 61)),
                                    );
                                    p.text(
                                        picture.min + Vec2::new(38.0, 15.0),
                                        Align2::CENTER_CENTER,
                                        "Current",
                                        FontId::proportional(10.5),
                                        accent(),
                                    );
                                }
                                let text = Rect::from_min_max(
                                    Pos2::new(rect.left() + 10.0, picture.bottom() + 6.0),
                                    rect.max - Vec2::new(36.0, 6.0),
                                );
                                let renaming = self
                                    .home_ui
                                    .rename
                                    .as_ref()
                                    .is_some_and(|(path, ..)| *path == card.path);
                                let p = p.with_clip_rect(text);
                                if !renaming {
                                    p.text(
                                        text.left_top(),
                                        Align2::LEFT_TOP,
                                        &card.name,
                                        FontId::proportional(13.0),
                                        theme::c(Color32::from_gray(225)),
                                    );
                                }
                                // Only the name shares its line with ⋯; the detail line uses the
                                // card's full width.
                                let detail =
                                    Rect::from_min_max(text.min, rect.max - Vec2::new(10.0, 6.0));
                                ui.painter().with_clip_rect(detail).text(
                                    text.left_top() + Vec2::new(0.0, 19.0),
                                    Align2::LEFT_TOP,
                                    &card.detail,
                                    FontId::proportional(10.5),
                                    muted(),
                                );
                                ui.painter().rect_stroke(
                                    rect,
                                    12,
                                    Stroke::new(
                                        1.0_f32,
                                        if hot {
                                            theme::c(Color32::from_rgb(104, 127, 96))
                                        } else {
                                            rule()
                                        },
                                    ),
                                    StrokeKind::Inside,
                                );
                                // Rename in place.
                                if renaming {
                                    let field = Rect::from_min_size(
                                        text.left_top() - Vec2::new(5.0, 4.0),
                                        Vec2::new(text.width() + 2.0, 22.0),
                                    );
                                    let (_, typed, focused) = self.home_ui.rename.as_mut().unwrap();
                                    let r = ui.put(
                                        field,
                                        egui::TextEdit::singleline(typed)
                                            .font(FontId::proportional(13.0))
                                            .margin(egui::Margin::symmetric(4, 2)),
                                    );
                                    if !*focused {
                                        // Start with the whole name selected.
                                        r.request_focus();
                                        *focused = true;
                                        if let Some(mut state) =
                                            egui::TextEdit::load_state(ui.ctx(), r.id)
                                        {
                                            let all = egui::text::CCursorRange::two(
                                                egui::text::CCursor::new(0),
                                                egui::text::CCursor::new(typed.chars().count()),
                                            );
                                            state.cursor.set_char_range(Some(all));
                                            state.store(ui.ctx(), r.id);
                                        }
                                    } else if r.lost_focus() {
                                        rename_done =
                                            Some(!ui.input(|i| i.key_pressed(Key::Escape)));
                                    }
                                }
                                // ⋯: rename, duplicate, delete.
                                let dots = Rect::from_center_size(
                                    Pos2::new(rect.right() - 20.0, text.top() + 8.0),
                                    Vec2::new(26.0, 20.0),
                                );
                                let menu = egui::Id::new(("home-menu", i));
                                let d = ui.interact(dots, menu.with("dots"), Sense::click());
                                let shown = ui.memory(|m| m.is_popup_open(menu));
                                if d.hovered() || shown {
                                    ui.painter().rect_filled(
                                        dots,
                                        6,
                                        theme::c(Color32::from_rgb(48, 54, 49)),
                                    );
                                }
                                let color = if d.hovered() || shown {
                                    accent()
                                } else if hot {
                                    theme::c(Color32::from_gray(200))
                                } else {
                                    muted()
                                };
                                for k in [-1.0, 0.0, 1.0] {
                                    ui.painter().circle_filled(
                                        dots.center() + Vec2::new(k * 5.0, 0.0),
                                        1.7,
                                        color,
                                    );
                                }
                                if d.clicked() {
                                    ui.memory_mut(|m| m.toggle_popup(menu));
                                }
                                egui::popup::popup_below_widget(
                                    ui,
                                    menu,
                                    &d,
                                    egui::PopupCloseBehavior::CloseOnClick,
                                    |ui| {
                                        ui.set_min_width(140.0);
                                        if menu_item(ui, "✎", "Rename", false).clicked() {
                                            action = Some((i, CardAction::Rename));
                                        }
                                        if menu_item(ui, "⧉", "Duplicate", false).clicked() {
                                            action = Some((i, CardAction::Duplicate));
                                        }
                                        if card.path.is_some()
                                            && menu_item(ui, "×", "Delete…", true).clicked()
                                        {
                                            action = Some((i, CardAction::Delete));
                                        }
                                    },
                                );
                                #[cfg(test)]
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(egui::Id::new(format!("test-home-{i}")), rect);
                                    d.insert_temp(
                                        egui::Id::new(format!("test-home-dots-{i}")),
                                        dots,
                                    );
                                });
                                let tip = match &card.path {
                                    _ if card.current => "Back to editing".to_string(),
                                    Some(p) => p.display().to_string(),
                                    None => String::new(),
                                };
                                if r.on_hover_text(tip).clicked() && !renaming {
                                    if card.current {
                                        leave = true;
                                    } else if let Some(path) = &card.path {
                                        open = Some(path.clone());
                                    }
                                }
                            }
                        });
                    });
            });
        self.home_dialog(ctx);
        if let Some(keep) = rename_done {
            if let Some((path, name, _)) = self.home_ui.rename.take() {
                if keep {
                    self.rename_project(path, name);
                }
                self.go_home(ctx);
            }
            return;
        }
        if let Some((i, action)) = action {
            let Some(card) = self.home.as_ref().and_then(|c| c.get(i)) else {
                return;
            };
            let (path, name, current) = (card.path.clone(), card.name.clone(), card.current);
            match action {
                CardAction::Rename => self.home_ui.rename = Some((path, name, false)),
                CardAction::Duplicate => {
                    self.duplicate_project(path.filter(|_| !current), &name);
                    self.go_home(ctx);
                }
                CardAction::Delete => {
                    if let Some(path) = path {
                        self.home_ui.delete = Some((path, name, current));
                    }
                }
            }
            return;
        }
        if new {
            self.home = None;
            self.new_project();
        } else if browse {
            self.home = None;
            self.open();
        } else if let Some(path) = open {
            self.home = None;
            self.open_path(path);
        } else if leave {
            self.home = None;
        }
    }
    /// Asks before a project moves to the Trash.
    fn home_dialog(&mut self, ctx: &egui::Context) {
        let Some((path, name, current)) = self.home_ui.delete.clone() else {
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::new("home-delete"))
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(panel())
                    .stroke(Stroke::new(1.0_f32, rule()))
                    .corner_radius(12)
                    .inner_margin(egui::Margin {
                        left: 26,
                        right: 26,
                        top: 24,
                        bottom: 22,
                    }),
            )
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(
                    egui::RichText::new(format!("Delete “{name}”?"))
                        .size(15.0)
                        .strong(),
                );
                ui.add_space(10.0);
                ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "The project file moves to the Trash. Your media files are not touched.",
                    )
                    .color(muted()),
                )
                .wrap(),
            );
                ui.add_space(22.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let r = ui.add(
                        egui::Button::new(
                            egui::RichText::new("Move to Trash")
                                .color(theme::c(Color32::from_rgb(255, 190, 180))),
                        )
                        .fill(theme::c(Color32::from_rgb(92, 45, 40)))
                        .min_size(Vec2::new(112.0, 28.0)),
                    );
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new("test-home-trash"), r.rect));
                    if r.clicked() {
                        confirm = true;
                    }
                    if crate::controls::quiet_button(ui, "Cancel", false, 76.0).clicked() {
                        cancel = true;
                    }
                });
            });
        if modal.should_close() {
            cancel = true;
        }
        if confirm {
            self.home_ui.delete = None;
            self.delete_project(&path, current);
            self.go_home(ctx);
        } else if cancel {
            self.home_ui.delete = None;
        }
    }
    /// Renames a project; a file MiniCut keeps is renamed to match.
    fn rename_project(&mut self, path: Option<PathBuf>, name: String) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let current = path == self.project_path;
        if current {
            let before = self.project.clone();
            self.project.name = name.clone();
            self.changed(before);
        }
        let Some(path) = path else {
            return;
        };
        if !current {
            match media::load_project(&path) {
                Ok(mut project) => {
                    project.name = name.clone();
                    if let Err(e) = media::save_project(&project, &path) {
                        self.message = Some(e);
                        return;
                    }
                }
                Err(e) => {
                    self.message = Some(e);
                    return;
                }
            }
        }
        if projects::is_managed(&path) {
            let file = projects::new_file(&name);
            if fs::rename(&path, &file).is_ok() {
                replace_recent(&path, &file);
                if current {
                    self.set_path(Some(file));
                }
            }
        }
        if current {
            if let Err(e) = self.write_session() {
                self.message = Some(e);
            }
        }
    }
    /// A copy named "… copy" in MiniCut's Projects folder. `path` None copies the open project.
    fn duplicate_project(&mut self, path: Option<PathBuf>, name: &str) {
        let project = match &path {
            None => Ok(self.project.clone()),
            Some(path) => media::load_project(path),
        };
        match project {
            Ok(mut project) => {
                project.name = format!("{name} copy");
                let file = projects::new_file(&project.name);
                match media::save_project(&project, &file) {
                    Ok(()) => remember(&file),
                    Err(e) => self.message = Some(e),
                }
            }
            Err(e) => self.message = Some(e),
        }
    }
    /// Moves a project file to the Trash. Deleting the open project opens the next one, or a
    /// new empty project when none is left.
    fn delete_project(&mut self, path: &std::path::Path, current: bool) {
        if let Err(e) = projects::trash(path) {
            self.message = Some(e);
            return;
        }
        forget(path);
        if current {
            self.set_path(None);
            match recent().into_iter().find(|p| p.exists()) {
                Some(next) => self.open_path(next),
                None => self.new_project(),
            }
        }
    }
    fn media_panel(&mut self, ctx: &egui::Context) {
        if self.media_collapsed {
            // Folded: a strip like the inspector's, whose icon opens the library again.
            egui::SidePanel::left("media-strip")
                .exact_width(48.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    theme::workspace(ui, 4, |ui| {
                        let r = media_button(ui, 30.0, false, "Show the media library");
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("test-media-toggle"), r.rect)
                        });
                        if r.clicked() {
                            self.media_collapsed = false;
                        }
                    })
                });
            return;
        }
        // Expanded, the library takes over part of the preview's width and shows a grid.
        let wide = (ctx.screen_rect().width() * 0.5).clamp(420.0, 760.0);
        let target = if self.media_expanded { wide } else { 202.0 };
        let panel_width = ctx.animate_value_with_time(egui::Id::new("media-width"), target, 0.16);
        let panel = egui::SidePanel::left("media")
            .exact_width(panel_width)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                theme::workspace(ui, 10, |ui| {
                    // One row of fixed height, so the icon, the title and the buttons share a
                    // center line.
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_height(28.0);
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let r = media_button(ui, 28.0, true, "Hide the media library");
                            #[cfg(test)]
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(egui::Id::new("test-media-toggle"), r.rect)
                            });
                            if r.clicked() {
                                self.media_collapsed = true;
                            }
                            theme::panel_title(ui, "Media");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon(ui, "+", "Import video, images or audio · ⌘I").clicked()
                                {
                                    self.pick_import();
                                }
                                if icon(ui, "folder", "Import a whole folder · ⇧⌘I").clicked()
                                {
                                    self.pick_import_folder();
                                }
                            });
                        },
                    );
                    ui.add_space(4.0);
                    // Search by name: every word typed must appear.
                    ui.horizontal(|ui| {
                        let clear = !self.library_search.is_empty();
                        // Leave exactly the clear button's room (28 plus the gap before it): any
                        // more would push the panel's frame wider than the panel and clip it.
                        let button = 28.0 + ui.spacing().item_spacing.x;
                        let field = ui.add_sized(
                            [
                                ui.available_width() - if clear { button } else { 0.0 },
                                24.0,
                            ],
                            egui::TextEdit::singleline(&mut self.library_search)
                                .hint_text("Search media")
                                .margin(Vec2::new(8.0, 4.0)),
                        );
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("test-media-search"), field.rect)
                        });
                        if field.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                            self.library_search.clear();
                        }
                        if clear && icon(ui, "×", "Clear the search").clicked() {
                            self.library_search.clear();
                        }
                    });
                    ui.add_space(2.0);
                    // Filter by kind.
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (i, name) in ["All", "Video", "Image", "Audio"].into_iter().enumerate()
                        {
                            let on = self.library_filter == i;
                            let r = ui.add(
                                egui::Button::new(
                                    egui::RichText::new(name).size(10.5).color(if on {
                                        accent()
                                    } else {
                                        muted()
                                    }),
                                )
                                .fill(if on {
                                    theme::c(Color32::from_rgb(43, 51, 43))
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if on {
                                        theme::c(Color32::from_rgb(104, 127, 96))
                                    } else {
                                        rule()
                                    },
                                ))
                                .corner_radius(9.0)
                                .min_size(Vec2::new(0.0, 20.0)),
                            );
                            if r.clicked() {
                                self.library_filter = i;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    let words: Vec<String> = self
                        .library_search
                        .to_lowercase()
                        .split_whitespace()
                        .map(str::to_string)
                        .collect();
                    let visible: Vec<Media> = self
                        .project
                        .media
                        .iter()
                        .filter(|m| {
                            self.library_filter == 0
                                || self.library_filter == media_kind(m) as usize + 1
                        })
                        .filter(|m| {
                            let name = m.name.to_lowercase();
                            words.iter().all(|w| name.contains(w.as_str()))
                        })
                        .cloned()
                        .collect();
                    // Hidden items leave the selection, so Delete only acts on what is shown.
                    self.library
                        .ids
                        .retain(|id| visible.iter().any(|m| m.id == *id));
                    if self
                        .library
                        .primary
                        .is_some_and(|id| !self.library.ids.contains(&id))
                    {
                        self.library.primary = None;
                    }
                    let order: Vec<u64> = visible.iter().map(|m| m.id).collect();
                    let mut actions = LibraryActions::default();
                    // Room at the bottom for the expand button.
                    let list_height = (ui.available_height() - 30.0).max(60.0);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(list_height)
                        .show(ui, |ui| {
                            // Behind the cards: dragging here draws a selection box, clicking clears.
                            let viewport = ui.clip_rect();
                            let back = ui.interact(
                                viewport,
                                ui.id().with("library-back"),
                                Sense::click_and_drag(),
                            );
                            // Cards fill the width in columns, leaving room for the scroll bar.
                            let width = ui.available_width() - 10.0;
                            let gap = 10.0;
                            let columns = (((width + gap) / (150.0 + gap)).floor() as usize).max(1);
                            let card_width = (width - gap * (columns - 1) as f32) / columns as f32;
                            // Thumbnails are 16:9; the bottom strip with the length overlaps them.
                            let card_height = ((card_width - 4.0) * 9.0 / 16.0 + 4.0).round();
                            let mut cards = Vec::new();
                            for row in visible.chunks(columns) {
                                let (row_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(width, card_height + 24.0),
                                    Sense::hover(),
                                );
                                for (k, media) in row.iter().enumerate() {
                                    let left = row_rect.left() + k as f32 * (card_width + gap);
                                    let card = Rect::from_min_size(
                                        Pos2::new(left, row_rect.top()),
                                        Vec2::new(card_width, card_height),
                                    );
                                    let name = Rect::from_min_size(
                                        Pos2::new(left, card.bottom()),
                                        Vec2::new(card_width, 24.0),
                                    );
                                    self.library_card(ui, media, card, name, &order, &mut actions);
                                    cards.push((media.id, card));
                                }
                                ui.add_space(12.0);
                            }
                            if visible.is_empty() {
                                ui.add_space(20.0);
                                let note = if self.project.media.is_empty() {
                                    "Import with + or drop files and folders here".to_string()
                                } else if words.is_empty() {
                                    "Nothing of this kind".to_string()
                                } else {
                                    format!("No media matches “{}”", self.library_search.trim())
                                };
                                ui.vertical_centered(|ui| {
                                    ui.label(egui::RichText::new(note).size(11.0).color(muted()))
                                });
                            }
                            #[cfg(test)]
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(egui::Id::new("test-library-back"), viewport)
                            });
                            // The selection box.
                            let mods = ui.input(|i| i.modifiers);
                            if back.drag_started() {
                                let start = ui
                                    .input(|i| i.pointer.press_origin())
                                    .or(back.interact_pointer_pos())
                                    .unwrap_or(viewport.min);
                                let base = if mods.shift || mods.command {
                                    self.library.ids.clone()
                                } else {
                                    HashSet::new()
                                };
                                self.library_marquee = Some((start, base));
                                self.media_rename = None;
                            }
                            if let Some((start, base)) = &self.library_marquee {
                                if let Some(now) = ui.input(|i| i.pointer.interact_pos()) {
                                    let area = Rect::from_two_pos(*start, now);
                                    let mut ids = base.clone();
                                    ids.extend(
                                        cards
                                            .iter()
                                            .filter(|(_, r)| r.intersects(area))
                                            .map(|(id, _)| *id),
                                    );
                                    let primary =
                                        order.iter().rev().find(|id| ids.contains(id)).copied();
                                    self.library.ids = ids;
                                    self.library.primary = primary;
                                    ui.painter().rect_filled(
                                        area,
                                        3,
                                        accent().gamma_multiply(0.12),
                                    );
                                    ui.painter().rect_stroke(
                                        area,
                                        3,
                                        Stroke::new(1.0_f32, accent()),
                                        StrokeKind::Inside,
                                    );
                                }
                                if back.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                                    self.library_marquee = None;
                                }
                            } else if back.clicked() {
                                self.library.set(None);
                                self.media_rename = None;
                            }
                        });
                    // Bottom right: widen the library to the right, or bring it back.
                    ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                        let tip = if self.media_expanded {
                            "Narrow the media library"
                        } else {
                            "Widen the media library"
                        };
                        let r = expand_button(ui, self.media_expanded, tip);
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("test-media-expand"), r.rect)
                        });
                        if r.clicked() {
                            self.media_expanded = !self.media_expanded;
                        }
                        if self.library.ids.len() > 1 {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} selected",
                                        self.library.ids.len()
                                    ))
                                    .size(10.5)
                                    .color(muted()),
                                );
                            });
                        }
                    });
                    if let Some((id, top, place)) = actions.add {
                        self.add_media(id, top, place);
                        self.leave_library();
                    }
                    if let Some(id) = actions.append {
                        self.leave_library();
                        if self.project.media(id).is_some_and(Media::audio_only) {
                            self.new_layer(minicut::tracks::Kind::Audio, self.playhead, Some(id));
                            return;
                        }
                        let before = self.project.clone();
                        let end = self.project.duration();
                        self.selection.set(self.project.append(id));
                        self.playhead = end;
                        self.changed(before);
                    }
                    if let Some(id) = actions.rebuild {
                        if let Some(m) = self.project.media(id) {
                            self.import_paths(vec![m.original.clone()], Some(id));
                        }
                    }
                    if let Some(id) = actions.relink {
                        self.open_dialog(crate::dialogs::Purpose::Relink(id));
                    }
                    if actions.delete {
                        self.delete_library_selection();
                    }
                })
            });
        // Delete and Return act on the library after a click in it, on the timeline otherwise.
        if ctx.input(|i| i.pointer.any_pressed()) {
            if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                self.library_focus = panel.response.rect.contains(pos);
            }
        }
        self.media_dragging(ctx);
    }
    /// One library item: its card and, under it, its name and buttons.
    fn library_card(
        &mut self,
        ui: &mut egui::Ui,
        media: &Media,
        rect: Rect,
        name_rect: Rect,
        order: &[u64],
        actions: &mut LibraryActions,
    ) {
        let kind = media_kind(media);
        let selected = self.library.ids.contains(&media.id);
        let response = ui.interact(
            rect,
            ui.id().with(("media-card", media.id)),
            Sense::click_and_drag(),
        );
        ui.painter().rect_filled(rect, 6, bg());
        if let Some(texture) = self.thumbnails.get(&media.id) {
            // The thumbnail is 16:9; a wider card shows it whole, centred.
            let inner = rect.shrink(2.0);
            let fit = Rect::from_center_size(
                inner.center(),
                Vec2::new(
                    inner.width().min(inner.height() * 16.0 / 9.0),
                    inner.height(),
                ),
            );
            ui.painter().image(
                texture.id(),
                fit,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.bottom() - 20.0),
                rect.right_bottom(),
            ),
            0,
            Color32::from_black_alpha(160),
        );
        let length = match kind {
            MediaKind::Image => "Image".to_string(),
            _ => timecode(media.duration),
        };
        ui.painter().text(
            rect.right_bottom() - Vec2::new(7.0, 10.0),
            Align2::RIGHT_CENTER,
            length,
            FontId::monospace(10.0),
            Color32::WHITE,
        );
        if media.hdr.is_some() {
            ui.painter().text(
                rect.left_bottom() + Vec2::new(7.0, -10.0),
                Align2::LEFT_CENTER,
                "HDR",
                FontId::proportional(9.5),
                Color32::from_white_alpha(200),
            );
        }
        if media.audio_only() {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "♫",
                FontId::proportional(25.),
                muted(),
            );
        }
        // Selected: the accent outline.
        if selected {
            ui.painter()
                .rect_stroke(rect, 6, Stroke::new(2.0_f32, accent()), StrokeKind::Inside);
        } else if response.hovered() {
            ui.painter().rect_stroke(
                rect,
                6,
                Stroke::new(1.0_f32, theme::c(Color32::from_rgb(70, 76, 72))),
                StrokeKind::Inside,
            );
        }
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::new(format!("test-media-{}", media.id)), rect));
        let mods = ui.input(|i| i.modifiers);
        if response.clicked() {
            self.media_rename = None;
            if mods.command {
                self.library.toggle(media.id);
                self.library_anchor = Some(media.id);
            } else if mods.shift {
                let anchor = self
                    .library_anchor
                    .and_then(|a| order.iter().position(|&id| id == a));
                let here = order.iter().position(|&id| id == media.id);
                if let (Some(a), Some(b)) = (anchor, here) {
                    let (a, b) = (a.min(b), a.max(b));
                    self.library.ids.extend(&order[a..=b]);
                    self.library.primary = Some(media.id);
                } else {
                    self.library.set(Some(media.id));
                }
            } else {
                self.library.set(Some(media.id));
                self.library_anchor = Some(media.id);
            }
        }
        if response.drag_started() {
            // Dragging an unselected item drags it alone; a selected one brings the others.
            if !selected {
                self.library.set(Some(media.id));
                self.library_anchor = Some(media.id);
            }
            self.media_drag = Some(media.id);
        }
        // Only a double-click on one item adds it: quick clicks on two items do not.
        if response.double_clicked() && selected && !mods.any() {
            actions.append = Some(media.id);
        }
        response.context_menu(|ui| {
            if !self.library.ids.contains(&media.id) {
                self.library.set(Some(media.id));
                self.library_anchor = Some(media.id);
            }
            let count = self.library.ids.len();
            if count == 1 && ui.button("Rename").clicked() {
                self.media_rename = Some((media.id, media.name.clone()));
                ui.close_menu();
            }
            let label = if count == 1 {
                "Delete".to_string()
            } else {
                format!("Delete {count} items")
            };
            if ui.button(label).clicked() {
                actions.delete = true;
                ui.close_menu();
            }
        });
        let _ = response.on_hover_text("Click to select, ⌘ or ⇧ to add · drag onto the timeline · double-click to add at the end · right-click to rename or delete");
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(name_rect)
                .layout(Layout::right_to_left(Align::Center)),
        );
        let ui = &mut row;
        let place = add_button(ui);
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            d.insert_temp(egui::Id::new(format!("test-add-{}", media.id)), place.rect)
        });
        let popup = ui.id().with(("add", media.id));
        if place.clicked() {
            self.library.set(Some(media.id));
            self.library_anchor = Some(media.id);
            self.add_top = false;
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        egui::popup::popup_below_widget(
            ui,
            popup,
            &place,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(196.0);
                ui.label(egui::RichText::new("Track").size(11.0).color(muted()));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // The same icons as the timeline's lanes.
                    let tracks = match kind {
                        MediaKind::Audio => [(false, "Main", "♪"), (true, "Music", "♫")],
                        _ => [(false, "Main", "V"), (true, "Top", "B")],
                    };
                    for (top, name, glyph) in tracks {
                        let r = choice(
                            ui,
                            Vec2::new(95.0, 30.0),
                            22.0,
                            self.add_top == top,
                            |p, r, c| glyph::draw(p, r, glyph, c),
                            name,
                        );
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new(format!("test-track-{name}")), r.rect)
                        });
                        if r.clicked() {
                            self.add_top = top;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Add").size(11.0).color(muted()));
                for (place, name) in [
                    (Place::Start, "At the beginning"),
                    (
                        Place::Current,
                        if self.add_top {
                            "At the playhead"
                        } else {
                            "After the current clip"
                        },
                    ),
                    (Place::End, "At the end"),
                ] {
                    let top = self.add_top;
                    let r = choice(
                        ui,
                        Vec2::new(196.0, 28.0),
                        44.0,
                        false,
                        |p, r, c| position_diagram(p, r, place, top, c),
                        name,
                    );
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(egui::Id::new(format!("test-place-{place:?}")), r.rect)
                    });
                    if r.clicked() {
                        actions.add = Some((media.id, self.add_top, place));
                        ui.memory_mut(|m| m.close_popup());
                    }
                }
            },
        );
        if !media.audio_only()
            && !media.is_image()
            && !media.proxy.is_file()
            && icon(ui, "↻", "Rebuild missing proxy").clicked()
        {
            actions.rebuild = Some(media.id);
        }
        if !media.original.is_file()
            && icon(
                ui,
                "⚠",
                "Original is offline. Click to locate it; the cached proxy remains editable.",
            )
            .clicked()
        {
            actions.relink = Some(media.id);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let renaming = self
                .media_rename
                .as_ref()
                .is_some_and(|(id, _)| *id == media.id);
            if renaming {
                let mut commit = false;
                let mut cancel = false;
                if let Some((_, text)) = &mut self.media_rename {
                    let edit = ui.add(
                        egui::TextEdit::singleline(text)
                            .desired_width(ui.available_width())
                            .font(FontId::proportional(11.0))
                            .margin(Vec2::new(4.0, 2.0)),
                    );
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new("test-media-rename"), edit.rect));
                    if !edit.has_focus() && !edit.lost_focus() {
                        edit.request_focus();
                    }
                    // Opening: the whole name starts selected, so typing replaces it.
                    let opened = egui::Id::new(("media-rename-opened", media.id));
                    if !ui
                        .ctx()
                        .data(|d| d.get_temp::<bool>(opened).unwrap_or(false))
                    {
                        ui.ctx().data_mut(|d| d.insert_temp(opened, true));
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit.id) {
                            let all = egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(text.chars().count()),
                            );
                            state.cursor.set_char_range(Some(all));
                            state.store(ui.ctx(), edit.id);
                        }
                    }
                    if edit.lost_focus() {
                        if ui.input(|i| i.key_pressed(Key::Escape)) {
                            cancel = true;
                        } else {
                            commit = true;
                        }
                    }
                }
                if commit {
                    self.finish_media_rename();
                }
                if cancel {
                    self.media_rename = None;
                }
            } else {
                ui.ctx().data_mut(|d| {
                    d.remove::<bool>(egui::Id::new(("media-rename-opened", media.id)))
                });
                let label = ui.add(
                    egui::Label::new(egui::RichText::new(&media.name).size(11.0).color(
                        if selected {
                            accent()
                        } else {
                            theme::c(Color32::from_gray(222))
                        },
                    ))
                    .truncate()
                    .sense(Sense::click()),
                );
                if label.double_clicked() {
                    self.library.set(Some(media.id));
                    self.media_rename = Some((media.id, media.name.clone()));
                }
                label.on_hover_text(format!(
                    "{}\nDouble-click to rename",
                    media.original.display()
                ));
            }
        });
    }
    /// Return in the library, or a double-click on a name: rename the selected item.
    fn start_media_rename(&mut self) {
        if self.library.ids.len() == 1 {
            if let Some(m) = self.library.primary.and_then(|id| self.project.media(id)) {
                self.media_rename = Some((m.id, m.name.clone()));
            }
        }
    }
    fn finish_media_rename(&mut self) {
        let Some((id, name)) = self.media_rename.take() else {
            return;
        };
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let before = self.project.clone();
        if let Some(m) = self.project.media.iter_mut().find(|m| m.id == id) {
            m.name = name;
        }
        self.changed(before);
    }
    /// Removes the selected library items, and the clips made from them, in one undoable step.
    /// After items go from the library onto the timeline: what was added stays selected there,
    /// and the library lets go of them, so Delete cannot remove them from the library.
    fn leave_library(&mut self) {
        self.library.set(None);
        self.library_anchor = None;
        self.library_focus = false;
        self.media_rename = None;
    }
    fn delete_library_selection(&mut self) {
        let ids = std::mem::take(&mut self.library.ids);
        self.library.primary = None;
        self.media_rename = None;
        if ids.is_empty() {
            return;
        }
        let before = self.project.clone();
        let clips = self.project.remove_media(&ids);
        for id in &ids {
            self.thumbnails.remove(id);
        }
        if clips > 0 {
            self.playing = false;
            self.playback.stop();
            let items = if ids.len() == 1 {
                "1 item".to_string()
            } else {
                format!("{} items", ids.len())
            };
            let uses = if clips == 1 {
                "the clip".to_string()
            } else {
                format!("the {clips} clips")
            };
            self.message = Some(format!(
                "Deleted {items} and {uses} made from them. ⌘Z brings them back."
            ));
        }
        self.changed(before);
    }
    /// A library item being dragged: a small card follows the pointer, the lane it would land
    /// on lights up, and releasing over the timeline places it there.
    fn media_dragging(&mut self, ctx: &egui::Context) {
        let Some(id) = self.media_drag else { return };
        let Some(media) = self.project.media(id).cloned() else {
            self.media_drag = None;
            return;
        };
        let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) else {
            return;
        };
        let target = self.drop_target(&media, pos);
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("media-drag"),
        ));
        if let (Some((lane, x)), Some(zone)) = (target, &self.drop_zone) {
            let lane_rect = match lane {
                DropLane::Main => zone.main,
                DropLane::Top => zone.top,
                DropLane::Music => zone.music,
            };
            painter.rect_stroke(
                lane_rect,
                4,
                Stroke::new(2.0_f32, accent()),
                StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    Pos2::new(x, lane_rect.top() - 4.0),
                    Pos2::new(x, lane_rect.bottom() + 4.0),
                ],
                Stroke::new(2.5_f32, accent()),
            );
        }
        let card = Rect::from_min_size(pos + Vec2::new(10.0, 8.0), Vec2::new(112.0, 63.0));
        painter.rect_filled(card, 6, Color32::from_black_alpha(200));
        if let Some(texture) = self.thumbnails.get(&id) {
            painter.image(
                texture.id(),
                card.shrink(2.0),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::from_white_alpha(220),
            );
        } else {
            painter.text(
                card.center(),
                Align2::CENTER_CENTER,
                "♫",
                FontId::proportional(22.0),
                muted(),
            );
        }
        painter.rect_stroke(card, 6, Stroke::new(1.5_f32, accent()), StrokeKind::Inside);
        // Several selected items travel together onto the main track.
        let count = self.library.ids.len();
        if count > 1 && self.library.ids.contains(&id) {
            let badge = Pos2::new(card.right() - 2.0, card.top() + 2.0);
            painter.circle_filled(badge, 10.0, accent());
            painter.text(
                badge,
                Align2::CENTER_CENTER,
                count.to_string(),
                FontId::proportional(11.0),
                theme::c(Color32::from_rgb(20, 22, 21)),
            );
        }
        ctx.set_cursor_icon(if target.is_some() {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NoDrop
        });
        if ctx.input(|i| i.pointer.primary_released() || !i.pointer.primary_down()) {
            self.media_drag = None;
            if let Some((lane, _)) = target {
                let Some(zone) = &self.drop_zone else { return };
                let tick = zone.tick(pos.x);
                // Dropped items are deselected below, once the selection has been read.
                let leave = |app: &mut Self| app.leave_library();
                match lane {
                    DropLane::Main => {
                        // A selected item brings the rest of the selection, in library order.
                        let ids: Vec<u64> = if self.library.ids.contains(&id) {
                            self.project
                                .media
                                .iter()
                                .map(|m| m.id)
                                .filter(|m| self.library.ids.contains(m))
                                .collect()
                        } else {
                            vec![id]
                        };
                        let before = self.project.clone();
                        let clips = self.project.insert_clips(&ids, tick);
                        if !clips.is_empty() {
                            self.selection.replace(clips);
                            self.changed(before);
                        }
                    }
                    DropLane::Top => self.place_layer(minicut::tracks::Kind::Broll, id, tick),
                    DropLane::Music => self.place_layer(minicut::tracks::Kind::Audio, id, tick),
                }
                leave(self);
            }
        }
    }
    /// The lane under `pos` that accepts `media`, and where the insertion line goes.
    fn drop_target(&self, media: &Media, pos: Pos2) -> Option<(DropLane, f32)> {
        let zone = self.drop_zone.as_ref()?;
        if zone.main.contains(pos) {
            // The main track takes anything, at the nearest cut.
            let tick = zone.tick(pos.x);
            let mut cut = 0;
            let mut best = 0;
            for c in std::iter::once(0).chain(self.project.clips.iter().map(|c| c.duration)) {
                cut += c;
                if (cut - tick).abs() < (best - tick).abs() {
                    best = cut;
                }
            }
            return Some((DropLane::Main, zone.x(best)));
        }
        if zone.top.height() > 6.0 && zone.top.contains(pos) && !media.audio_only() {
            return Some((DropLane::Top, pos.x));
        }
        if zone.music.height() > 6.0 && zone.music.contains(pos) && media.has_audio {
            return Some((DropLane::Music, pos.x));
        }
        None
    }
    /// The ↘ menu: `top` picks the top (picture) or music (sound) track instead of the main one.
    fn add_media(&mut self, id: u64, top: bool, place: Place) {
        let Some(media) = self.project.media(id).cloned() else {
            return;
        };
        if !top {
            let at = match place {
                Place::Start => 0,
                Place::End => Tick::MAX,
                // Between the clip under the playhead and the next one.
                Place::Current => self
                    .project
                    .at(self.playhead)
                    .map_or(Tick::MAX, |(i, start)| {
                        start + self.project.clips[i].duration
                    }),
            };
            let before = self.project.clone();
            if let Some(clip) = self.project.insert_clip(id, at) {
                self.selection.set(Some(clip));
                self.changed(before);
            }
            return;
        }
        let kind = if media.audio_only() {
            minicut::tracks::Kind::Audio
        } else {
            minicut::tracks::Kind::Broll
        };
        let length = if media.is_image() {
            model::IMAGE
        } else {
            media.duration
        };
        let total = self.project.duration();
        let start = match place {
            Place::Start => 0,
            Place::Current => self.playhead,
            Place::End => (total - length).max(0),
        };
        self.place_layer(kind, id, start);
    }
    /// Puts `media` on an optional track at `start`, as long as it fits before the next item
    /// and the end of the main track.
    fn place_layer(&mut self, kind: minicut::tracks::Kind, id: u64, start: Tick) {
        let Some(media) = self.project.media(id).cloned() else {
            return;
        };
        let total = self.project.duration();
        if total == 0 {
            self.message = Some(
                "Add something to the main track first: the optional tracks follow its length."
                    .into(),
            );
            return;
        }
        // A taken spot moves the item to just after whatever is there (and after any items
        // that follow back to back).
        let items = &self.project.tracks.items;
        let mut start = start.clamp(0, total - 1);
        while let Some(end) = items
            .iter()
            .find(|i| i.kind == kind && i.start <= start && start < i.end())
            .map(|i| i.end())
        {
            start = end;
        }
        if start >= total {
            self.message = Some(format!(
                "There is no free space on the {} track after that point.",
                if kind == minicut::tracks::Kind::Audio {
                    "music"
                } else {
                    "top"
                }
            ));
            return;
        }
        let next = items
            .iter()
            .filter(|i| i.kind == kind && i.start > start)
            .map(|i| i.start)
            .min()
            .unwrap_or(total)
            .min(total);
        let length = if media.is_image() {
            model::IMAGE
        } else {
            media.duration
        };
        let item = minicut::tracks::Item {
            id: self.project.next_id,
            kind,
            start,
            duration: length.min(next - start).max(1),
            source_in: 0,
            media: Some(id),
            text: String::new(),
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
        };
        let mut updated = self.project.clone();
        let mut item = item;
        item.id = updated.alloc_id();
        match updated.tracks.validate_item(&updated, &item) {
            Ok(()) => {
                updated.tracks.items.push(item);
                updated.version = updated.version.max(11);
                let before = std::mem::replace(&mut self.project, updated);
                self.changed(before);
            }
            Err(e) => self.message = Some(e),
        }
    }
    fn inspector(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("panel-icons")
            .exact_width(48.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                theme::workspace(ui, 4, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    for audio in [false, true] {
                        if crate::controls::panel_button(
                            ui,
                            audio,
                            self.inspector_tab == Some(audio),
                        )
                        .clicked()
                        {
                            self.layers.text_panel = false;
                            self.layers.image_panel = false;
                            self.inspector_tab = if self.inspector_tab == Some(audio) {
                                None
                            } else {
                                Some(audio)
                            };
                        }
                    }
                    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
                    if response.hovered() || self.layers.text_panel {
                        ui.painter()
                            .rect_filled(rect, 6, theme::c(Color32::from_rgb(43, 51, 43)));
                    }
                    glyph::draw(
                        ui.painter(),
                        rect,
                        "T",
                        if self.layers.text_panel {
                            accent()
                        } else {
                            muted()
                        },
                    );
                    if response.on_hover_text("Text").clicked() {
                        self.layers.text_panel = !self.layers.text_panel;
                        self.layers.image_panel = false;
                        self.inspector_tab = None;
                    }
                    // Images on the B-roll track: size, place, transparency and fades.
                    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
                    let on = self.layers.image_panel;
                    if response.hovered() || on {
                        ui.painter()
                            .rect_filled(rect, 6, theme::c(Color32::from_rgb(43, 51, 43)));
                    }
                    crate::controls::image_glyph(
                        ui.painter(),
                        rect.center(),
                        if on { accent() } else { muted() },
                    );
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new("test-image-panel"), rect));
                    if response.on_hover_text("Image").clicked() {
                        self.layers.image_panel = !on;
                        self.layers.text_panel = false;
                        self.inspector_tab = None;
                    }
                    self.app_button(ui);
                })
            });
        if !self.layers.text_panel {
            if let Some(before) = self.layers.text_before.take() {
                self.changed(before);
            }
        }
        if !self.layers.image_panel {
            if let Some(before) = self.layers.image_before.take() {
                self.changed(before);
            }
        }
        if self.layers.image_panel {
            self.image_inspector(ctx);
            return;
        }
        if self.layers.text_panel {
            self.text_inspector(ctx);
            return;
        }
        let Some(audio) = self.inspector_tab else {
            self.finish_effect_edit();
            return;
        };
        egui::SidePanel::right("inspector")
            .exact_width(theme::INSPECTOR_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| theme::workspace(ui, 10, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                // What the panel edits: the selected main-track clips, or else a selected item on
                // the top or music track, shown to the controls as a single clip. Edits go to the
                // real project by id; `view` is only read.
                let item=self.selection.ids.is_empty().then_some(()).and(self.layers.selected)
                    .and_then(|id|self.project.tracks.items.iter().find(|i|i.id==id && i.kind!=minicut::tracks::Kind::Text)).cloned();
                // A top-track item has no sound here, and a music item no picture.
                let item_fits=item.as_ref().is_some_and(|i|if audio {i.kind==minicut::tracks::Kind::Audio} else {i.kind==minicut::tracks::Kind::Broll});
                let view=match item.as_ref().filter(|_|item_fits).and_then(|i|i.as_clip(&self.project)) {
                    Some(clip)=>Project {clips:vec![clip],..self.project.clone()},
                    None if item.is_some()=>Project {clips:vec![],..self.project.clone()},
                    None=>self.project.clone(),
                };
                let ids:HashSet<u64>=match &item {Some(i)=>HashSet::from([i.id]),None=>self.selection.ids.clone()};
                let primary=item.as_ref().map(|i|i.id).or(self.selection.primary);
                let selected:Vec<_>=view.clips.iter().enumerate()
                    .filter(|(_,c)|ids.contains(&c.id))
                    .filter(|(_,c)|!audio || view.media(c.media_id).is_some_and(|m|m.has_audio)).map(|(i,_)|i).collect();
                let index=selected.iter().copied().find(|i|Some(view.clips[*i].id)==primary).or_else(||selected.first().copied());
                let before=self.project.clone();
                let baseline=index.map(|i|view.clips[i].effects.clone()).unwrap_or_default();
                let mut effects=baseline.clone();let mut touched=HashSet::new();let mut fill=false;let mut import_looks=false;let mut transition_edit=None;let mut reset_transitions=false;
                let mixed=|field:Field|selected.iter().any(|i|!field.same(&baseline,&view.clips[*i].effects));
                macro_rules! transition_sliders {
                    ($ui:expr,$list:expr)=>{
                        use minicut::transitions::{Kind,MAX_DURATION};
                        for (kind,label,tip) in $list {
                            let eligible:Vec<_>=selected.iter().copied().filter(|i|kind!=Kind::Crossfade || i+1<view.clips.len()).collect();
                            let reference=eligible.iter().copied().find(|i|Some(*i)==index).or_else(||eligible.first().copied());
                            let ticks=reference.map(|i|view.clips[i].transitions.get(kind)).unwrap_or(0);
                            let mixed=eligible.iter().any(|i|view.clips[*i].transitions.get(kind)!=ticks);
                            let max=eligible.iter().map(|i|if kind==Kind::Crossfade {view.clips[*i].duration.min(view.clips[i+1].duration)}else{view.clips[*i].duration}).min().unwrap_or(MAX_DURATION).min(MAX_DURATION);
                            let enabled=!eligible.is_empty() && (kind!=Kind::Crossfade || max>=2);
                            let mut value=ticks as f32/30.0;
                            $ui.add_enabled_ui(enabled,|ui| {
                                if control(ui,label,&mut value,0.0..=max.max(1) as f32/30.0,0.0,mixed) {transition_edit=Some((kind,(value*30.0).round() as Tick));}
                            }).response.on_hover_text(if enabled {tip}else{"Crossfade needs a following clip with at least two frames."});
                            $ui.add_space(8.0);
                        }
                    };
                }
                macro_rules! adjust {
                    ($ui:expr,$kind:ident,$field:ident,$label:expr,$range:expr,$default:expr)=>{
                        if control($ui,$label,&mut effects.$field,$range,$default,mixed(Field::$kind)) {touched.insert(Field::$kind);}
                    };
                }
                let (video_tab,audio_tab)=(self.video_tab,self.audio_tab);
                let in_tab=move |f:Field| if audio {audio_tab.contains(f)} else {video_tab.contains(f)};
                let tab_name=if audio {match audio_tab {AudioTab::Adjust=>"Adjust",AudioTab::Dynamics=>"Dynamics",AudioTab::Fades=>"Fades",AudioTab::Equalizer=>"EQ"}} else {match video_tab {VideoTab::Adjust=>"Adjust",VideoTab::Styles=>"Styles",VideoTab::Color=>"Color",VideoTab::Transform=>"Transform",VideoTab::Stabilize=>"Stabilize",VideoTab::Transitions=>"Transitions"}};
                let fades_tab=if audio {audio_tab==AudioTab::Fades} else {video_tab==VideoTab::Transitions};
                let (mut reset,mut apply_all,mut copy_style,mut paste_style)=(false,false,false,false);
                // Title, then tabs, then the controls; Reset and Apply to all stay at the bottom.
                ui.horizontal(|ui| {
                    theme::panel_title(ui, if audio {"Audio"} else {"Video"});
                    if selected.len()>1 {ui.label(egui::RichText::new(format!("{} clips selected",selected.len())).size(11.0).color(muted()));}
                }).response.on_hover_text("Changes apply to all selected clips. A dash marks mixed values; the controls start from the last selected clip. Silent clips are skipped for audio edits.");
                ui.add_space(2.0);
                if audio {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x=8.0;
                        for (tab,name,width) in [(AudioTab::Adjust,"Adjust",54.0),(AudioTab::Dynamics,"Dynamics",72.0),(AudioTab::Fades,"Fades",50.0),(AudioTab::Equalizer,"EQ",40.0)] {
                            if crate::controls::quiet_button(ui,name,self.audio_tab==tab,width).clicked() {self.finish_effect_edit();self.audio_tab=tab;}
                        }
                    });
                }
                if !audio {
                    // Six tabs: two rows of three, equal widths.
                    let width=(ui.available_width()-16.0)/3.0;
                    for row in [[(VideoTab::Adjust,"Adjust"),(VideoTab::Styles,"Styles"),(VideoTab::Color,"Color")],[(VideoTab::Transform,"Transform"),(VideoTab::Stabilize,"Stabilize"),(VideoTab::Transitions,"Transitions")]] {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x=8.0;
                            for (tab,name) in row {
                                if crate::controls::quiet_button(ui,name,self.video_tab==tab,width).clicked() {self.finish_effect_edit();self.video_tab=tab;}
                            }
                        });
                    }
                }
                ui.add_space(10.0);
                if !audio && self.video_tab==VideoTab::Styles {
                    if let Some(i)=index {if let Some(media)=view.media(view.clips[i].media_id) {
                        self.style_previews.update(ctx,media,&view.clips[i],&self.project.looks);
                    }}
                }
                // Reserve a fixed footer inside the panel padding. A bottom-up layout here
                // can expand its parent past the rounded frame when nesting horizontal rows.
                let footer_rect=Rect::from_min_size(
                    Pos2::new(ui.max_rect().left(),ui.max_rect().bottom()-27.0),
                    Vec2::new(ui.available_width(),27.0),
                );
                #[cfg(test)]
                ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-inspector-content"),ui.max_rect()));
                let scroll_height=(footer_rect.top()-12.0-ui.cursor().top()).max(0.0);
                egui::ScrollArea::vertical().auto_shrink([false,false]).id_salt((audio,self.video_tab,self.audio_tab)).max_height(scroll_height).show(ui,|ui| {
                    ui.add_enabled_ui(index.is_some(),|ui| {
                        if audio && self.audio_tab==AudioTab::Adjust {
                            crate::controls::card(ui, |ui| {
                            adjust!(ui,Volume,volume_db,"Volume · dB",-60.0..=24.0,0.0);
                            adjust!(ui,Noise,noise_reduction,"Voice cleanup",0.0..=1.0,0.0);
                            {
                                // The cleaned copy is made once per video, in the background.
                                let waiting:Vec<_>=selected.iter().filter_map(|i|view.media(view.clips[*i].media_id)).filter(|m|!minicut::voice::ready(m)).collect();
                                if effects.noise_reduction>0.001 && !waiting.is_empty() {
                                    let failed=waiting.iter().any(|m|self.voice_failed.contains(&m.proxy));
                                    let progress=self.voice_job.as_ref().filter(|(proxy,_,_)|waiting.iter().any(|m|&m.proxy==proxy)).map(|(_,control,_)|control.progress.lock().unwrap().1.max(0.0)).unwrap_or(0.0);
                                    let text=if failed {"Noise reduction failed for this video".to_string()} else {format!("Preparing noise reduction… {:.0}% · plays unprocessed until ready",progress*100.0)};
                                    ui.horizontal(|ui| {
                                        ui.add_space(4.0);
                                        if !failed {ui.add(egui::Spinner::new().size(10.0));}
                                        ui.label(egui::RichText::new(text).size(11.0).color(muted()));
                                    }).response.on_hover_text("Speech-focused cleanup prepared from lossless source audio. Strong settings can remove music and ambience. The amount blends cleaned and original sound; preparation speed depends on this Mac.");
                                    if failed && crate::controls::quiet_button(ui,"Retry",false,52.0).clicked(){for m in &waiting{self.voice_failed.remove(&m.proxy);}}
                                    ui.add_space(4.0);
                                }
                            }
                            });
                        } else if audio && self.audio_tab==AudioTab::Dynamics {
                            use minicut::dynamics::{Profile,Target};
                            let meter=self.playback.meter();
                            let bypass=self.playback.bypass.load(std::sync::atomic::Ordering::Relaxed);
                            crate::controls::card(ui, |ui| {
                            // Compressor
                            let r=crate::controls::section_switch(ui,"Compressor",&mut effects.compressor,mixed(Field::Compressor))
                                .on_hover_text("Evens out loud and quiet moments. Make-up gain is automatic.");
                            ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-light-compressor"),r.rect));
                            if r.changed() {touched.insert(Field::Compressor);}
                            ui.add_enabled_ui(effects.compressor || mixed(Field::Compressor),|ui| {
                                let width=(ui.available_width()-18.0)/4.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x=6.0;
                                    for profile in Profile::ALL {
                                        let on=!mixed(Field::Profile) && effects.compressor_profile==profile;
                                        if crate::controls::quiet_button(ui,profile.label(),on,width).on_hover_text(profile.describe()).clicked() {
                                            effects.compressor_profile=profile;touched.insert(Field::Profile);
                                        }
                                    }
                                });
                                let mut amount=effects.compressor_amount*100.0;
                                if control(ui,"Amount · %",&mut amount,0.0..=100.0,50.0,mixed(Field::Compression)) {
                                    effects.compressor_amount=amount/100.0;touched.insert(Field::Compression);
                                }
                                let (ratio,attack,release,_)=effects.compressor_profile.params();
                                ui.label(egui::RichText::new(format!("Starts at {:.0} dBFS · {ratio:.0}:1 · attack {attack:.0} ms · release {release:.0} ms",minicut::dynamics::threshold(effects.compressor_amount))).size(11.0).color(muted()));
                                let r=if bypass {0.0} else {meter.compressor};
                                crate::controls::meter(ui,"Reduction",-r,20.0,format!("{:>5.1} dB",r),false);
                            });
                            });
                            ui.add_space(4.0);
                            crate::controls::card(ui, |ui| {
                            // Normalize
                            let r=crate::controls::section_switch(ui,"Normalize",&mut effects.normalize,mixed(Field::Normalize))
                                .on_hover_text("Brings each clip to the same loudness. Each clip is measured in the background after compression, and again when its sound settings change.");
                            ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-light-normalize"),r.rect));
                            if r.changed() {touched.insert(Field::Normalize);}
                            ui.add_enabled_ui(effects.normalize || mixed(Field::Normalize),|ui| {
                                let width=(ui.available_width()-8.0)/2.0;
                                for row in Target::ALL.chunks(2) {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x=8.0;
                                        for target in row {
                                            let on=!mixed(Field::Target) && effects.loudness_target==*target;
                                            if crate::controls::quiet_button(ui,target.label(),on,width).on_hover_text(target.describe()).clicked() {
                                                effects.loudness_target = *target;touched.insert(Field::Target);
                                            }
                                        }
                                    });
                                }
                                if let Some(i)=index {
                                    let clip=&view.clips[i];
                                    if let Some(media)=view.media(clip.media_id) {
                                        let mut probe=clip.clone();probe.effects=effects.clone();
                                        let text=match minicut::loudness::measured(media,&probe) {
                                            Some(m)=>{
                                                let gain=effects.loudness_target.gain(&m);
                                                let mut text=match (m.loudness,m.peak) {
                                                    (Some(l),Some(p))=>format!("Measured {l:.1} LUFS, peak {p:.1} dBTP"),
                                                    _=>"No measurable sound".into(),
                                                };
                                                if let Some(g)=gain {
                                                    text.push_str(&format!(". Gain {g:+.1} dB{}",if effects.normalize {""} else {" when on"}));
                                                    let peak=m.peak.unwrap_or(-90.0)+g+effects.volume_db;
                                                    if !effects.limiter && peak>-0.1 {text.push_str(&format!(". Peaks would reach {peak:+.1} dBTP: turn on the limiter"));}
                                                }
                                                text
                                            }
                                            None if effects.normalize && self.loud_failed.contains(&minicut::loudness::key(media,&probe))=>"Measuring failed for this clip".into(),
                                            None if effects.normalize=>{
                                                let progress=self.loud_job.as_ref().filter(|(key,_,_)|*key==minicut::loudness::key(media,&probe)).map(|(_,c,_)|c.progress.lock().unwrap().1).unwrap_or(0.0);
                                                format!("Measuring loudness… {:.0}%",progress*100.0)
                                            }
                                            None=>"Measured when Normalize is on".into(),
                                        };
                                        ui.label(egui::RichText::new(text).size(11.0).color(muted()));
                                        if self.loud_failed.contains(&minicut::loudness::key(media,&probe)) && crate::controls::quiet_button(ui,"Retry",false,52.0).clicked() {self.loud_failed.clear();}
                                    }
                                }
                            });
                            });
                            ui.add_space(4.0);
                            crate::controls::card(ui, |ui| {
                            // Limiter
                            let r=crate::controls::section_switch(ui,"Limiter",&mut effects.limiter,mixed(Field::Limiter))
                                .on_hover_text("Keeps true peaks (including those between samples) under the ceiling, with a 5 ms lookahead.");
                            ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-light-limiter"),r.rect));
                            if r.changed() {touched.insert(Field::Limiter);}
                            ui.add_enabled_ui(effects.limiter || mixed(Field::Limiter),|ui| {
                                adjust!(ui,LimiterGain,limiter_gain_db,"Gain · dB",0.0..=18.0,0.0);
                                adjust!(ui,Ceiling,ceiling_db,"Ceiling · dBTP",-12.0..=0.0,-1.0);
                                let r=if bypass {0.0} else {meter.limiter};
                                crate::controls::meter(ui,"Reduction",-r,12.0,format!("{:>5.1} dB",r),r < -6.0);
                            });
                            });
                            ui.add_space(4.0);
                            crate::controls::card(ui, |ui| {
                            crate::controls::section_heading(ui,if bypass {"Output · bypassed"} else {"Output"});
                            let (peak,loudness)=if bypass {(meter.bypass_peak,meter.bypass_loudness)} else {(meter.peak,meter.loudness)};
                            let show=|v:f32,unit:&str| if v.is_finite() && v>-70.0 {format!("{v:>5.1} {unit}")} else {format!("   — {unit}")};
                            crate::controls::meter(ui,"Loudness",loudness+40.0,40.0,show(loudness,"LUFS"),false);
                            crate::controls::meter(ui,"Peak",peak+40.0,40.0,show(peak,"dB"),peak>-0.5);
                            if self.playing {ctx.request_repaint_after(Duration::from_millis(40));}
                            });
                        } else if audio && self.audio_tab==AudioTab::Fades {
                            crate::controls::card(ui, |ui| {
                            if item.is_some() {ui.label(egui::RichText::new("Fades and crossfades are for the main track. Trim or move this item on its track instead.").size(11.0).color(muted()));} else {transition_sliders!(ui,[
                                (Kind::AudioFadeIn,"Fade in · s","Fade the sound in from silence. Independent of the picture fades."),
                                (Kind::AudioFadeOut,"Fade out · s","Fade the sound out to silence. Independent of the picture fades."),
                            ]);}
                            });
                        } else if audio {
                            crate::controls::card(ui, |ui| {
                            use minicut::equalizer::{preset_name,PRESETS};
                            // One row: presets on the left, the on/off light at the graph's right edge.
                            ui.horizontal(|ui| {
                                let current=if mixed(Field::Equalizer) {"Mixed"} else {preset_name(&effects.equalizer).unwrap_or("Custom")};
                                egui::ComboBox::from_id_salt("eq-preset").width(150.0).height(520.0).selected_text(current).show_ui(ui,|ui| {
                                    let mut group="";
                                    for preset in PRESETS {
                                        if preset.group!=group {
                                            group=preset.group;
                                            ui.separator();
                                            ui.label(egui::RichText::new(group).size(11.0).color(muted()));
                                        }
                                        if ui.selectable_label(current==preset.name,preset.name).on_hover_text(preset.describe).clicked() {
                                            effects.equalizer=(preset.build)();
                                            touched.insert(Field::Equalizer);
                                        }
                                    }
                                }).response.on_hover_text("EQ presets");
                                ui.with_layout(Layout::right_to_left(Align::Center),|ui| {
                                    let r=crate::controls::light(ui,&mut effects.eq_on,mixed(Field::EqOn))
                                        .on_hover_text("EQ on or off: off hears the clip flat, keeping its points");
                                    ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-light-eq"),r.rect));
                                    if r.changed() {touched.insert(Field::EqOn);}
                                });
                            });
                            if mixed(Field::Equalizer) {ui.label(egui::RichText::new("Selected clips have different EQs; editing sets all of them.").size(11.0).color(muted()));}
                            if crate::controls::equalizer(ui,&mut effects) {touched.insert(Field::Equalizer);}
                            });
                        } else if self.video_tab==VideoTab::Adjust {
                            // More room between rows, each with an icon of what it does.
                            ui.spacing_mut().item_spacing.y=13.0;
                            macro_rules! picture {
                                ($ui:expr,$kind:ident,$field:ident,$label:expr,$range:expr,$default:expr)=>{
                                    if control_row($ui,Some(stringify!($kind)),$label,&mut effects.$field,$range,$default,mixed(Field::$kind)) {touched.insert(Field::$kind);}
                                };
                            }
                            crate::controls::card(ui, |ui| {
                            crate::controls::section_heading(ui,"Light");
                            picture!(ui,Exposure,exposure,"Exposure",-2.0..=2.0,0.0);
                            picture!(ui,Brightness,brightness,"Brightness",-0.5..=0.5,0.0);
                            picture!(ui,Contrast,contrast,"Contrast",0.5..=1.5,1.0);
                            picture!(ui,Highlights,highlights,"Highlights",-1.0..=1.0,0.0);
                            picture!(ui,Shadows,shadows,"Shadows",-1.0..=1.0,0.0);
                            });
                            crate::controls::card(ui, |ui| {
                            crate::controls::section_heading(ui,"Color");
                            picture!(ui,Saturation,saturation,"Saturation",0.0..=2.0,1.0);
                            picture!(ui,Vibrance,vibrance,"Vibrance",-1.0..=1.0,0.0);
                            picture!(ui,Temperature,temperature,"Warmth",-1.0..=1.0,0.0);
                            picture!(ui,Tint,tint,"Tint",-1.0..=1.0,0.0);
                            });
                            crate::controls::card(ui, |ui| {
                            crate::controls::section_heading(ui,"Detail");
                            picture!(ui,Sharpen,sharpen,"Sharpen",0.0..=1.0,0.0);
                            picture!(ui,Denoise,denoise,"Denoise",0.0..=1.0,0.0);
                            picture!(ui,Vignette,vignette,"Vignette",0.0..=1.0,0.0);
                            });
                        } else if self.video_tab==VideoTab::Transform {
                            // Laid out like Adjust: an icon on each row (double-click it to reset),
                            // more room between rows, and crop in a card of its own.
                            ui.spacing_mut().item_spacing.y=13.0;
                            let picture=index.and_then(|i|view.media(view.clips[i].media_id)).map(|m|m.width as f32/m.height.max(1) as f32).unwrap_or(16.0/9.0);
                            let before_transform=effects.transform;
                            crate::controls::card(ui, |ui| {
                            let t=&mut effects.transform;
                            ui.horizontal(|ui| {
                                crate::controls::section_heading(ui,"Transform");
                                ui.with_layout(Layout::right_to_left(Align::Center),|ui| {
                                    if crate::controls::quiet_button(ui,"Edit on preview",self.transform_edit,110.0)
                                        .on_hover_text("Show the frame on the preview: drag inside to move, corners to resize, the round handle to rotate, side bars to crop").clicked() {
                                        self.transform_edit = !self.transform_edit;
                                    }
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x=8.0;
                                let width=(ui.available_width()-16.0)/3.0;
                                if crate::controls::icon_button(ui,"FlipH","Flip",!mixed(Field::FlipH) && t.flip_h,width).on_hover_text("Mirror left to right").clicked() {
                                    t.flip_h = !t.flip_h;touched.insert(Field::FlipH);
                                }
                                if crate::controls::icon_button(ui,"FlipV","Flip",!mixed(Field::FlipV) && t.flip_v,width).on_hover_text("Turn upside down").clicked() {
                                    t.flip_v = !t.flip_v;touched.insert(Field::FlipV);
                                }
                                if crate::controls::icon_button(ui,"Fill","Fill",false,width).on_hover_text("Enlarge the picture, keeping its shape, until it covers the whole frame (also straightens it)").clicked() {
                                    fill=true;
                                }
                            });
                            for (field,icon,label,range,default,scale) in [
                                (Field::Scale,"Size","Size",10.0..=400.0,100.0,100.0),
                                (Field::Rotation,"Rotation","Rotation",-180.0..=180.0,0.0,1.0),
                                (Field::PositionX,"PositionX","Position X",-100.0..=100.0,0.0,100.0),
                                (Field::PositionY,"PositionY","Position Y",-100.0..=100.0,0.0,100.0),
                            ] {
                                let slot=match field {Field::Scale=>&mut t.scale,Field::Rotation=>&mut t.rotation,Field::PositionX=>&mut t.x,_=>&mut t.y};
                                let mut value=*slot*scale;
                                let changed=ui.scope(|ui| control_row(ui,Some(icon),label,&mut value,range,default,mixed(field))).inner;
                                if changed {*slot=value/scale;touched.insert(field);}
                            }
                            });
                            // Speed: main-track clips only, and stills have none.
                            let moving=item.is_none() && selected.iter().any(|i|!view.clips[*i].still);
                            if moving {
                            crate::controls::card(ui, |ui| {
                            crate::controls::section_heading(ui,if mixed(Field::Speed) {"Speed —"} else {"Speed"});
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x=6.0;
                                let presets=[0.25_f32,0.5,1.0,1.5,2.0,4.0];
                                let width=(ui.available_width()-5.0*6.0)/presets.len() as f32;
                                for speed in presets {
                                    let on=!mixed(Field::Speed) && (effects.speed-speed).abs()<0.001;
                                    let label=format!("{}×",speed);
                                    if crate::controls::quiet_button(ui,&label,on,width)
                                        .on_hover_text(if speed<1.0 {"Slow motion: the clip gets longer"} else if speed>1.0 {"Faster: the clip gets shorter"} else {"Normal speed"}).clicked() {
                                        effects.speed=speed;touched.insert(Field::Speed);
                                    }
                                }
                            });
                            let mut value=effects.speed;
                            if control(ui,"Speed ×",&mut value,minicut::model::MIN_SPEED..=minicut::model::MAX_SPEED,1.0,mixed(Field::Speed)) {
                                effects.speed=(value*100.0).round()/100.0;touched.insert(Field::Speed);
                            }
                            ui.label(egui::RichText::new("Keeps the same footage and changes how long it plays; later clips move to follow. Sound keeps its pitch.").size(11.0).color(muted()));
                            });
                            }
                            crate::controls::card(ui, |ui| {
                            let t=&mut effects.transform;
                            // Heading with the crop icon: double-click it to remove the crop.
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x=6.0;
                                let icon=crate::controls::adjust_icon(ui,"Crop").on_hover_text("Double-click to reset the crop");
                                if icon.double_clicked() {
                                    t.set_aspect(Aspect::Free,picture);
                                    for side in [Side::Left,Side::Top,Side::Right,Side::Bottom] {t.set_crop(side,0.0,picture);}
                                    touched.insert(Field::Crop);touched.insert(Field::CropAspect);
                                }
                                ui.label(egui::RichText::new(if mixed(Field::Crop) {"Crop —"} else {"Crop"}).size(12.0).strong().color(theme::subheading()));
                            });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x=8.0;
                                let width=(ui.available_width()-24.0)/4.0;
                                for (side,name,tip) in [(Side::Left,"L ","Left"),(Side::Top,"T ","Top"),(Side::Right,"R ","Right"),(Side::Bottom,"B ","Bottom")] {
                                    let mut value=t.crop[side as usize]*100.0;
                                    let r=ui.add_sized([width,26.0],egui::DragValue::new(&mut value).range(0.0..=90.0).speed(0.2).max_decimals(1).prefix(name).suffix("%"))
                                        .on_hover_text(format!("{tip}: drag or type the share of the picture to remove from this side"));
                                    if r.changed() {t.set_crop(side,value/100.0,picture);touched.insert(Field::Crop);}
                                }
                            });
                            ui.add_space(2.0);
                            ui.label(egui::RichText::new(if mixed(Field::CropAspect) {"Aspect ratio —"} else {"Aspect ratio"}).size(11.0).color(muted()));
                            ui.add_space(-6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing=Vec2::new(6.0,6.0);
                                for aspect in Aspect::ALL {
                                    let on=!mixed(Field::CropAspect) && t.aspect==aspect;
                                    if crate::controls::quiet_button(ui,aspect.label(),on,if aspect==Aspect::Original {64.0} else {40.0})
                                        .on_hover_text(if aspect==Aspect::Free {"Crop each side freely"} else {"Lock the crop to this shape, keeping the largest centered area"}).clicked() {
                                        t.set_aspect(aspect,picture);touched.insert(Field::CropAspect);touched.insert(Field::Crop);
                                    }
                                }
                            });
                            });
                            if effects.transform!=before_transform {self.transform_edit=true;}
                        } else if self.video_tab==VideoTab::Stabilize {
                            crate::controls::card(ui, |ui| {
                            use minicut::stabilize::Level;
                            crate::controls::section_heading(ui,if mixed(Field::Stabilize) {"Stabilization —"} else {"Stabilization"});
                            ui.label(egui::RichText::new("Smooths camera shake. Stronger levels follow a steadier path and zoom in more to make room.").size(11.0).color(muted()));
                            ui.add_space(6.0);
                            for row in Level::ALL.chunks(2) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x=8.0;
                                let width=(ui.available_width()-8.0)/2.0;
                                for &level in row {
                                    let on=!mixed(Field::Stabilize) && effects.stabilize==level;
                                    let tip=match level {
                                        Level::Off=>"No stabilization".to_string(),
                                        _=>format!("Crops {:.0}% of the picture", level.margin()*100.0),
                                    };
                                    if crate::controls::quiet_button(ui,level.label(),on,width).on_hover_text(tip).clicked() {
                                        effects.stabilize=level;touched.insert(Field::Stabilize);
                                    }
                                }
                            });
                            }
                            if effects.stabilize!=Level::Off && !mixed(Field::Stabilize) {
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(format!("Zoom {:.0}% · crops {:.0}% of the picture",100.0/(1.0-effects.stabilize.margin()),effects.stabilize.margin()*100.0)).size(11.0).color(muted()));
                                let waiting:Vec<_>=selected.iter().filter_map(|i|view.media(view.clips[*i].media_id)).filter(|m|!minicut::stabilize::ready(m)).collect();
                                if !waiting.is_empty() {
                                    let failed=waiting.iter().any(|m|self.stab_failed.contains(&m.proxy));
                                    let progress=self.stab_job.as_ref().filter(|(proxy,_,_)|waiting.iter().any(|m|&m.proxy==proxy)).map(|(_,control,_)|control.progress.lock().unwrap().1).unwrap_or(0.0);
                                    let text=if failed {"Motion analysis failed for this video".to_string()} else {format!("Analyzing motion… {:.0}% · plays unstabilized until ready",progress*100.0)};
                                    ui.horizontal(|ui| {
                                        if !failed {ui.add(egui::Spinner::new().size(10.0));}
                                        ui.label(egui::RichText::new(text).size(11.0).color(muted()));
                                    }).response.on_hover_text("Each video's motion is measured once from its proxy, about 40 times faster than real time, and reused for every clip and level.");
                                }
                            }
                            });
                        } else if self.video_tab==VideoTab::Styles {
                            crate::controls::card(ui, |ui| {
                            ui.horizontal(|ui| {
                                crate::controls::section_heading(ui,"Styles");
                                ui.with_layout(Layout::right_to_left(Align::Center),|ui| {
                                    import_looks=crate::controls::quiet_button(ui,"+ LUT",false,62.0)
                                        .on_hover_text("Import one or more 3D .cube LUTs for Rec.709 footage. Stored inside the project.").clicked();
                                });
                            });
                            let width=(ui.available_width()-8.0)*0.5;
                            for row in minicut::grading::PRESETS.chunks(2).enumerate() {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x=8.0;
                                    for (column,name) in row.1.iter().enumerate() {
                                        let i=row.0*2+column;
                                        if crate::controls::style_tile(ui,name,self.style_previews.textures.get(&crate::styles::preset_key(i)),!mixed(Field::Look) && effects.grading.lut_id.is_none() && effects.grading.preset as usize==i,width)
                                            .on_hover_text(format!("{}\nPreview: middle of the selected clip, full style strength",minicut::grading::PRESET_DESCRIPTIONS[i])).clicked() {
                                            effects.grading.preset=i as u8;effects.grading.lut_id=None;effects.grading.lut=None;touched.insert(Field::Look);
                                        }
                                    }
                                });
                            }
                            for row in before.looks.chunks(2) {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x=8.0;
                                    for lut in row {
                                        if crate::controls::style_tile(ui,lut.name(),self.style_previews.textures.get(&crate::styles::lut_key(lut)),!mixed(Field::Look) && effects.grading.lut_id.as_deref()==Some(lut.id()),width)
                                            .on_hover_text(format!("{} · Imported 3D LUT",lut.name())).clicked() {
                                            effects.grading.preset=0;effects.grading.lut_id=Some(lut.id().to_owned());effects.grading.lut=Some(lut.clone());touched.insert(Field::Look);
                                        }
                                    }
                                });
                            }
                            if (effects.grading.preset!=0 || effects.grading.lut_id.is_some() || mixed(Field::Look)) && control(ui,"Look strength",&mut effects.grading.mix,0.0..=1.0,1.0,mixed(Field::LookMix)) {touched.insert(Field::LookMix);}
                            if let Some(error)=&self.style_previews.error {ui.label(egui::RichText::new("Preview unavailable").size(11.0).color(muted())).on_hover_text(error);}
                            });
                        } else if self.video_tab==VideoTab::Color {
                            crate::controls::section_heading(ui,"Color balance");
                            for (i,name) in ["Global","Shadows","Midtones","Highlights"].iter().enumerate() {
                                crate::controls::card(ui, |ui| {
                                let fields=[Field::WheelHue(i),Field::WheelSaturation(i),Field::WheelRange(i)];
                                let edits=crate::controls::wheel(ui,name,&mut effects.grading.wheels[i],fields.map(mixed));
                                for (field,edited) in fields.into_iter().zip(edits) {if edited {touched.insert(field);}}
                                });
                                ui.add_space(2.0);
                            }
                        } else {
                            crate::controls::card(ui, |ui| {
                            if item.is_some() {ui.label(egui::RichText::new("Fades and crossfades are for the main track. Trim or move this item on its track instead.").size(11.0).color(muted()));} else {transition_sliders!(ui,[
                                (Kind::FadeIn,"Fade in · s","Fade the image in from black. Clears an incoming crossfade at this cut."),
                                (Kind::FadeOut,"Fade out · s","Fade the image out to black. Clears this clip’s crossfade to the next clip."),
                                (Kind::Crossfade,"Crossfade · s","Blend picture and sound into the next clip, centered on the cut. Clears this fade-out and the next fade-in. Timeline length stays unchanged."),
                            ]);}
                            });
                        }
                    });
                });
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(footer_rect).layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x=4.0;
                        let notice=self.applied.as_ref().filter(|(at,_)|at.elapsed()<Duration::from_millis(2500)).map(|(_,text)|text.clone());
                        if notice.is_some() {ui.ctx().request_repaint_after(Duration::from_millis(200));}
                        ui.add_enabled_ui(index.is_some(),|ui| {
                            use crate::controls::symbol_button;
                            let r=symbol_button(ui,"reset",false);
                            #[cfg(test)]
                            ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-reset"),r.rect));
                            reset=r.on_hover_text(format!("Reset {tab_name} on the selected clips")).clicked();
                            let r=symbol_button(ui,"copy",false);
                            #[cfg(test)]
                            ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-copy-style"),r.rect));
                            copy_style=r.on_hover_text("Copy this clip’s style: all of its video and audio settings. Paste then puts one tab’s part on other clips.").clicked();
                            let can_paste=self.style_clip.is_some();
                            let r=ui.add_enabled_ui(can_paste,|ui|symbol_button(ui,"paste",false)).inner;
                            #[cfg(test)]
                            ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-paste-style"),r.rect));
                            paste_style=r.on_hover_text(format!("Paste the copied clip’s {tab_name} settings onto the selected clips. One undo step.")).on_disabled_hover_text("Copy a clip’s style first").clicked();
                            if audio && self.audio_tab==AudioTab::Dynamics {
                                let bypass=self.playback.bypass.load(std::sync::atomic::Ordering::Relaxed);
                                let r=symbol_button(ui,"bypass",bypass);
                                #[cfg(test)]
                                ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-bypass"),r.rect));
                                if r.on_hover_text(if bypass {
                                    "Bypassed: hearing the sound without compressor, normalize and limiter. Click to hear processing again. Preview only."
                                } else {
                                    "Bypass: hear the sound without compressor, normalize and limiter, to compare. Switches instantly while playing. Preview only: export is not affected."
                                }).clicked() {
                                    self.playback.bypass.store(!bypass,std::sync::atomic::Ordering::Relaxed);
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center),|ui| {
                                let others=view.clips.len()>1;
                                let applied=notice.as_ref().is_some_and(|t|t.starts_with("Applied"));
                                let r=ui.add_enabled_ui(others,|ui|symbol_button(ui,"all",applied)).inner;
                                #[cfg(test)]
                                ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-apply-all"),r.rect));
                                apply_all=r.on_hover_text(format!("Apply to all: copy this clip’s {tab_name} settings to every clip{}. One undo step.",if audio {" with sound"} else {""})).clicked();
                                // What the last click did, in the room between the buttons.
                                if let Some(text)=notice {
                                    ui.add(egui::Label::new(egui::RichText::new(&text).size(10.0).color(accent())).truncate()).on_hover_text(&text);
                                }
                            });
                        });
                    },
                );
                #[cfg(test)]
                ui.ctx().data_mut(|d|d.insert_temp(egui::Id::new("test-inspector-used"),ui.min_rect()));
                if reset {
                    for field in Field::all().into_iter().filter(|f|in_tab(*f)) {touched.insert(field);}
                    // Only this tab's fields are patched, so other values stay as they are.
                    effects=Effects::default();
                    reset_transitions=fades_tab;
                }
                let mut changed=adjustments::apply(&mut self.project,&ids,&effects,&touched);
                if apply_all {
                    if let Some(i)=index {
                        let reference=view.clips[i].clone();
                        let everyone:HashSet<u64>=view.clips.iter().filter(|c|!audio || view.media(c.media_id).is_some_and(|m|m.has_audio)).map(|c|c.id).collect();
                        let fields:HashSet<Field>=Field::all().into_iter().filter(|f|in_tab(*f)).collect();
                        changed|=adjustments::apply(&mut self.project,&everyone,&reference.effects,&fields);
                        use minicut::transitions::Kind;
                        let kinds:&[Kind]=if !fades_tab {&[]} else if audio {&[Kind::AudioFadeIn,Kind::AudioFadeOut]} else {&[Kind::FadeIn,Kind::FadeOut,Kind::Crossfade]};
                        for kind in kinds {
                            // The last clip has no crossfade to copy; keep the others' crossfades.
                            if *kind==Kind::Crossfade && i+1==view.clips.len() {continue;}
                            changed|=minicut::transitions::apply(&mut self.project,&everyone,*kind,reference.transitions.get(*kind));
                        }
                        self.applied=Some((Instant::now(),format!("Applied to {} clips",everyone.len())));
                    }
                }
                if copy_style {
                    if let Some(i)=index {
                        let clip=&view.clips[i];
                        self.style_clip=Some(StyleClip {effects:clip.effects.clone(),transitions:clip.transitions,last:i+1==view.clips.len()});
                        self.applied=Some((Instant::now(),"Copied".into()));
                    }
                }
                if paste_style {
                    if let Some(style)=self.style_clip.clone() {
                        // The selected clips (silent ones are skipped for sound), or the item.
                        let targets:HashSet<u64>=ids.iter().copied().filter(|id|!audio || view.clips.iter().find(|c|c.id==*id).is_none_or(|c|view.media(c.media_id).is_some_and(|m|m.has_audio))).collect();
                        let fields:HashSet<Field>=Field::all().into_iter().filter(|f|in_tab(*f)).collect();
                        changed|=adjustments::apply(&mut self.project,&targets,&style.effects,&fields);
                        use minicut::transitions::Kind;
                        let kinds:&[Kind]=if !fades_tab {&[]} else if audio {&[Kind::AudioFadeIn,Kind::AudioFadeOut]} else {&[Kind::FadeIn,Kind::FadeOut,Kind::Crossfade]};
                        for kind in kinds {
                            if *kind==Kind::Crossfade && style.last {continue;}
                            changed|=minicut::transitions::apply(&mut self.project,&targets,*kind,style.transitions.get(*kind));
                        }
                        self.applied=Some((Instant::now(),format!("Pasted to {} clip{}",targets.len(),if targets.len()==1 {""} else {"s"})));
                    }
                }
                if reset_transitions {changed|=minicut::transitions::reset(&mut self.project,&ids,audio);}
                if fill {
                    // Each selected clip fills by its own shape.
                    let canvas=self.project.frame_ratio(self.project.clips.first().and_then(|c|self.project.media(c.media_id)).map(|m|m.width as f32/m.height.max(1) as f32).unwrap_or(16.0/9.0));
                    let aspects:std::collections::HashMap<u64,f32>=self.project.media.iter().map(|m|(m.id,m.width as f32/m.height.max(1) as f32)).collect();
                    for clip in self.project.clips.iter_mut().filter(|c|ids.contains(&c.id)) {
                        let old=clip.effects.transform;
                        clip.effects.transform.fill(canvas,aspects.get(&clip.media_id).copied().unwrap_or(canvas));
                        changed|=clip.effects.transform!=old;
                    }
                    // A selected top-track item fills by its own shape too.
                    for item in self.project.tracks.items.iter_mut().filter(|i|ids.contains(&i.id)) {
                        let old=item.effects.transform;
                        let aspect=item.media.and_then(|m|aspects.get(&m).copied()).unwrap_or(canvas);
                        item.effects.transform.fill(canvas,aspect);
                        changed|=item.effects.transform!=old;
                    }
                    self.project.version=self.project.version.max(5);
                    self.transform_edit=true;
                }
                if let Some((kind,duration))=transition_edit {
                    // Audio edits skip the silent clips the panel already leaves out.
                    let ids:HashSet<u64>=if kind.audio() {selected.iter().map(|i|view.clips[*i].id).collect()} else {ids.clone()};
                    changed|=minicut::transitions::apply(&mut self.project,&ids,kind,duration);
                }
                if changed {
                    if self.slider_before.is_none() {self.slider_before=Some(before);}
                    self.dirty_at=Some(Instant::now());self.request_preview(Duration::from_millis(130));
                }
                if !ctx.input(|i|i.pointer.any_down()) {self.finish_effect_edit();}
                if import_looks {self.import_looks();}
            }));
    }
    fn monitor(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(theme::workspace_frame(18))
            .show(ctx, |ui| {
                let space = ui.available_size();
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(space.x, (space.y - 48.0).max(20.0)),
                    Sense::click_and_drag(),
                );
                let (mut frame_used, mut frame_click) = (false, false);
                if let Some(texture) = &self.preview {
                    let image_size = texture.size_vec2();
                    let factor = (rect.width() / image_size.x).min(rect.height() / image_size.y);
                    let dest = Rect::from_center_size(rect.center(), image_size * factor);
                    ui.painter().image(
                        texture.id(),
                        dest,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    if self.layers.text_panel {
                        frame_used = self.title_frame(ui, dest);
                    } else {
                        (frame_used, frame_click) = self.transform_frame(ui, dest, image_size);
                    }
                } else if self.job.is_none() {
                    let preview_rect = Rect::from_center_size(
                        rect.center(),
                        Vec2::new(
                            rect.width().min(480.0),
                            rect.width().min(480.0) * 9.0 / 16.0,
                        ),
                    );
                    ui.painter().rect_stroke(
                        preview_rect,
                        4,
                        Stroke::new(1.0_f32, rule()),
                        StrokeKind::Inside,
                    );
                }
                if ((response.clicked() && !frame_used) || frame_click)
                    && !self.project.clips.is_empty()
                {
                    self.toggle_play();
                }
                ui.add_space(9.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(timecode(self.playhead))
                            .monospace()
                            .size(12.0)
                            .color(accent()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.aspect_button(ui);
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(timecode(self.project.duration()))
                                .monospace()
                                .size(12.0)
                                .color(muted()),
                        );
                        // Seven buttons centered on Play; laid out right to left.
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let available = ui.available_width();
                        ui.add_space((available * 0.5 - (7.0 * 28.0 + 6.0 * 4.0) / 2.0).max(0.0));
                        let enabled = !self.project.clips.is_empty();
                        ui.add_enabled_ui(enabled, |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if icon(ui, "⏭", "End of the timeline · ⌘↓").clicked() {
                                self.jump(self.project.duration());
                            }
                            if icon(ui, "⇥", "Start of the next segment · ↓").clicked() {
                                self.jump(self.next_segment());
                            }
                            let forward =
                                icon(ui, "⏩", "Forward 10 frames; hold to keep going · ⌘→");
                            if icon(
                                ui,
                                if self.playing { "Ⅱ" } else { "▶" },
                                "Play / pause · Space",
                            )
                            .clicked()
                            {
                                self.toggle_play();
                            }
                            let back = icon(ui, "⏪", "Back 10 frames; hold to keep going · ⌘←");
                            if icon(ui, "⇤", "Start of this or the previous segment · ↑").clicked()
                            {
                                self.jump(self.previous_segment());
                            }
                            if icon(ui, "⏮", "Start of the timeline · ⌘↑").clicked() {
                                self.jump(0);
                            }
                            // Rewind and fast forward step once on press, then repeat while held.
                            let held = [(back, -1), (forward, 1)]
                                .into_iter()
                                .find(|(r, _)| r.is_pointer_button_down_on());
                            match (held, self.hold) {
                                (Some((_, direction)), None) => {
                                    self.seek(
                                        self.playhead + direction * STEP,
                                        Duration::from_millis(30),
                                    );
                                    self.hold = Some((
                                        direction,
                                        Instant::now() + Duration::from_millis(350),
                                    ));
                                }
                                (Some((_, direction)), Some((_, next))) => {
                                    if Instant::now() >= next {
                                        self.seek(
                                            self.playhead + direction * STEP,
                                            Duration::from_millis(30),
                                        );
                                        self.hold =
                                            Some((direction, next + Duration::from_millis(60)));
                                    }
                                    ui.ctx().request_repaint_after(Duration::from_millis(15));
                                }
                                (None, _) => self.hold = None,
                            }
                        });
                    });
                });
            });
    }
    /// The frame shape button at the bottom right of the preview, and its menu of shapes.
    fn aspect_button(&mut self, ui: &mut egui::Ui) {
        let source = self
            .project
            .clips
            .iter()
            .filter_map(|c| self.project.media(c.media_id))
            .find(|m| !m.audio_only())
            .map_or(16.0 / 9.0, |m| m.width as f32 / m.height.max(1) as f32);
        let current = match self.project.aspect {
            Aspect::Free => Aspect::Original,
            aspect => aspect,
        };
        let font = FontId::proportional(11.5);
        let label = current.label();
        let text = ui
            .painter()
            .layout_no_wrap(label.into(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let (button, response) =
            ui.allocate_exact_size(Vec2::new(text + 36.0, 24.0), Sense::click());
        let hot = response.hovered() || self.aspect_menu;
        let p = ui.painter();
        if hot {
            p.rect_filled(button, 7, theme::c(Color32::from_rgb(43, 51, 43)));
        }
        let color = if hot { accent() } else { muted() };
        let icon = Pos2::new(button.left() + 15.0, button.center().y);
        aspect_icon(p, icon, Vec2::new(15.0, 12.0), current, source, color);
        p.text(
            Pos2::new(button.left() + 27.0, button.center().y),
            Align2::LEFT_CENTER,
            label,
            font,
            color,
        );
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::new("test-aspect-button"), button));
        if response
            .on_hover_text("Frame shape for the preview and export")
            .clicked()
        {
            self.aspect_menu = !self.aspect_menu;
        }
        if !self.aspect_menu {
            return;
        }
        // Two rows of three, floating above the button, right edges aligned.
        let (cell, gap, margin) = (Vec2::new(64.0, 62.0), 8.0, 12.0);
        let size =
            Vec2::new(3.0 * cell.x + 2.0 * gap, 2.0 * cell.y + gap) + Vec2::splat(2.0 * margin);
        let at = Pos2::new(button.right() - size.x, button.top() - 10.0 - size.y);
        let mut chosen = None;
        let area = egui::Area::new(ui.id().with("frame-shapes"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .constrain(false)
            .show(ui.ctx(), |ui| {
                let at = ui.max_rect().min;
                let frame = Rect::from_min_size(at, size);
                floating_panel(ui.painter(), frame);
                for (i, (aspect, hint)) in FRAME_SHAPES.into_iter().enumerate() {
                    let (row, col) = (i / 3, i % 3);
                    let min = at
                        + Vec2::splat(margin)
                        + Vec2::new(col as f32 * (cell.x + gap), row as f32 * (cell.y + gap));
                    let rect = Rect::from_min_size(min, cell);
                    let (response, color) =
                        pad_tile(ui, rect, aspect.label(), true, aspect == current);
                    aspect_icon(
                        ui.painter(),
                        rect.center() - Vec2::new(0.0, 8.0),
                        Vec2::new(26.0, 22.0),
                        aspect,
                        source,
                        color,
                    );
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(
                            egui::Id::new(format!("test-aspect-{}", aspect.label())),
                            rect,
                        )
                    });
                    if response.on_hover_text(hint).clicked() {
                        chosen = Some(aspect);
                    }
                }
                ui.allocate_rect(frame, Sense::hover());
            });
        // A click outside, or Escape, closes the menu.
        let outside = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .press_origin()
                    .is_some_and(|p| !area.response.rect.contains(p) && !button.contains(p))
        });
        if outside || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.aspect_menu = false;
        }
        if let Some(aspect) = chosen {
            self.aspect_menu = false;
            let before = self.project.clone();
            // Original is stored as the default, so new and reset projects compare equal.
            self.project.aspect = match aspect {
                Aspect::Original => Aspect::Free,
                aspect => aspect,
            };
            self.changed(before);
        }
    }
    fn timeline(&mut self, ctx: &egui::Context) {
        if let Some(slide) = &mut self.slide {
            // While playing, the view slides to the moving playhead, not where it was clicked.
            if self.playing {
                slide.to = self.playhead as f64;
            }
            let (position, done) = slide.sample(slide.started.elapsed());
            self.view_tick = position;
            if done {
                self.slide = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        } else {
            self.view_tick = self.playhead as f64;
        }
        egui::TopBottomPanel::bottom("timeline")
            .show_separator_line(false)
            .default_height(268.0)
            .min_height(230.0)
            .max_height(380.0)
            .resizable(true)
            .frame(theme::workspace_frame(10).inner_margin(egui::Margin::symmetric(16, 10)))
            .show(ctx, |ui| {
                let (whole, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
                let rect = Rect::from_min_max(whole.min + Vec2::new(104., 0.), whole.max);
                let _canvas = ui.interact(
                    rect,
                    ui.id().with("timeline canvas"),
                    Sense::click_and_drag(),
                );
                let center = rect.center().x;
                self.timeline_tools(ui, whole, rect);
                let (track, rows) = self.track_rows(ctx, rect);
                let video_height = track.height()
                    * ctx.animate_value_with_time(
                        egui::Id::new("primary-track-ratio"),
                        if self.audio_focus { 0.27 } else { 0.7 },
                        0.22,
                    );
                let video_track = Rect::from_min_max(
                    track.min,
                    Pos2::new(track.right(), track.top() + video_height),
                );
                let audio_track = Rect::from_min_max(
                    Pos2::new(track.left(), video_track.bottom() + 3.0),
                    track.max,
                );
                #[cfg(test)]
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("test-track"), (track, video_track)));
                self.drop_zone = Some(DropZone {
                    main: track,
                    top: rows[1],
                    music: rows[2],
                    center,
                    anchor: self.view_tick,
                    zoom: self.zoom,
                });
                let anchor = self
                    .gesture
                    .map(|g| {
                        g.anchor
                            - if g.edge.is_some_and(|(_, left)| left) {
                                g.trim_delta as f64
                            } else {
                                0.0
                            }
                    })
                    .unwrap_or(self.view_tick);
                let x_at = |t: Tick| center + (t as f64 - anchor) as f32 / 30.0 * self.zoom;
                let painter = ui.painter().with_clip_rect(rect);
                let ruler_step: Tick = if self.zoom >= 160.0 {
                    15
                } else if self.zoom >= 60.0 {
                    30
                } else if self.zoom >= 20.0 {
                    150
                } else {
                    300
                };
                let visible_start = (anchor
                    - (center - rect.left()) as f64 / self.zoom as f64 * 30.0)
                    .floor() as Tick;
                let visible_end = (anchor
                    + (rect.right() - center) as f64 / self.zoom as f64 * 30.0)
                    .ceil() as Tick;
                let first = (visible_start.max(0) / ruler_step) * ruler_step;
                for t in (first..=visible_end.max(first)).step_by(ruler_step as usize) {
                    let x = x_at(t);
                    painter.line_segment(
                        [
                            Pos2::new(x, rect.top() + 26.0),
                            Pos2::new(x, rect.top() + 31.0),
                        ],
                        Stroke::new(1.0_f32, rule()),
                    );
                    painter.text(
                        Pos2::new(x, rect.top() + 12.0),
                        Align2::CENTER_CENTER,
                        timecode(t),
                        FontId::monospace(10.0),
                        muted(),
                    );
                }
                painter.rect_filled(video_track, 4, theme::c(Color32::from_rgb(35, 38, 41)));
                painter.rect_filled(audio_track, 4, theme::c(Color32::from_rgb(17, 19, 21)));
                let pointer = ctx.input(|i| i.pointer.hover_pos());
                let hover_edge = pointer.and_then(|pos| {
                    corner_at(
                        &self.project,
                        pos,
                        track,
                        video_track,
                        center,
                        anchor,
                        self.zoom,
                    )
                });
                let shown_edge = self.gesture.and_then(|g| g.edge).or(hover_edge);
                let handle_y = self
                    .gesture
                    .map(|g| g.origin.y)
                    .or(pointer.map(|p| p.y))
                    .map(|y| {
                        if (y - video_track.bottom()).abs() < (y - track.bottom()).abs() {
                            video_track.bottom()
                        } else {
                            track.bottom()
                        }
                    })
                    .unwrap_or(video_track.bottom());
                let mut start = 0;
                for clip in &self.project.clips {
                    let clip_rect = Rect::from_min_max(
                        Pos2::new(x_at(start), track.top()),
                        Pos2::new(x_at(start + clip.duration), track.bottom()),
                    );
                    let clip_start = start;
                    start += clip.duration;
                    if !clip_rect.intersects(rect) {
                        continue;
                    }
                    let selected = self.selection.ids.contains(&clip.id);
                    let visible = clip_rect.intersect(track);
                    painter.rect_filled(
                        clip_rect.shrink(1.0),
                        4,
                        theme::c(Color32::from_rgb(55, 68, 62)),
                    );
                    if let Some(texture) = self.thumbnails.get(&clip.media_id) {
                        let tile_width = video_track.height() * 16.0 / 9.0;
                        let first_tile = ((visible.left() - clip_rect.left()) / tile_width)
                            .floor()
                            .max(0.0) as i32;
                        let last_tile =
                            ((visible.right() - clip_rect.left()) / tile_width).ceil() as i32;
                        let tile_painter =
                            painter.with_clip_rect(visible.intersect(video_track).shrink(2.0));
                        for n in first_tile..last_tile {
                            let tile = Rect::from_min_size(
                                Pos2::new(clip_rect.left() + n as f32 * tile_width, track.top()),
                                Vec2::new(tile_width, video_track.height()),
                            );
                            tile_painter.image(
                                texture.id(),
                                tile,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::from_white_alpha(if selected { 210 } else { 140 }),
                            );
                        }
                    }
                    let wave_rect = visible.intersect(audio_track).shrink(2.0);
                    painter.rect_filled(wave_rect, 2, theme::c(Color32::from_rgb(35, 48, 42)));
                    if let Some(media) = self.project.media(clip.media_id) {
                        if clip.still {
                            // A still is silent: no waveform, just its name.
                            painter.text(
                                wave_rect.left_center() + Vec2::new(6.0, 0.0),
                                Align2::LEFT_CENTER,
                                "Still",
                                FontId::proportional(10.0),
                                muted(),
                            );
                        } else if let Some(wave) = self.waveforms.get(&media.proxy) {
                            let gain = 10.0_f32.powf(clip.effects.volume_db / 20.0);
                            for px in
                                wave_rect.left().ceil() as i32..wave_rect.right().floor() as i32
                            {
                                let speed = clip.speed();
                                let source_time = |x: f32| {
                                    model::seconds(clip.source_in)
                                        + (anchor / 30.0 - model::seconds(clip_start)
                                            + (x - center) as f64 / self.zoom as f64)
                                            * speed
                                };
                                let peak =
                                    wave.span(source_time(px as f32), source_time(px as f32 + 1.0));
                                let y = wave_rect.center().y;
                                let h = (wave_rect.height() * 0.46).max(1.0);
                                painter.line_segment(
                                    [
                                        Pos2::new(px as f32, y - (peak[1] * gain).min(1.0) * h),
                                        Pos2::new(px as f32, y - (peak[0] * gain).max(-1.0) * h),
                                    ],
                                    Stroke::new(1.0_f32, if selected { accent() } else { muted() }),
                                );
                            }
                        } else if media.has_audio
                            && self
                                .wave_job
                                .as_ref()
                                .is_some_and(|(path, _, _)| path == &media.proxy)
                        {
                            painter.text(
                                wave_rect.center(),
                                Align2::CENTER_CENTER,
                                "···",
                                FontId::proportional(14.0),
                                muted(),
                            );
                        }
                    }
                    if visible.width() > 35.0 && video_track.height() > 25.0 {
                        let label_bar = Rect::from_min_max(
                            Pos2::new(visible.left(), video_track.bottom() - 21.0),
                            Pos2::new(visible.right(), video_track.bottom()),
                        );
                        painter.rect_filled(label_bar, 0, Color32::from_black_alpha(160));
                        if let Some(media) = self.project.media(clip.media_id) {
                            painter.with_clip_rect(label_bar.shrink(4.0)).text(
                                label_bar.left_center() + Vec2::new(7.0, 0.0),
                                Align2::LEFT_CENTER,
                                &media.name,
                                FontId::proportional(10.0),
                                Color32::WHITE,
                            );
                        }
                    }
                    painter.rect_stroke(
                        clip_rect.shrink(1.0),
                        4,
                        Stroke::new(
                            if selected { 2.0_f32 } else { 1.0_f32 },
                            if selected { accent() } else { rule() },
                        ),
                        StrokeKind::Inside,
                    );
                    if let Some((id, left)) = shown_edge.filter(|(id, _)| *id == clip.id) {
                        let _ = id;
                        let x = if left {
                            clip_rect.left() + 2.0
                        } else {
                            clip_rect.right() - 2.0
                        };
                        let dx = if left { 11.0 } else { -11.0 };
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                Pos2::new(x, handle_y - 2.0),
                                Pos2::new(x + dx, handle_y - 2.0),
                                Pos2::new(x, handle_y - 13.0),
                            ],
                            accent(),
                            Stroke::new(1.0_f32, bg()),
                        ));
                    }
                }
                let automation_gesture =
                    self.layer_timeline(ui, rect, rows, video_track, audio_track, anchor);
                // Capture at pointer-down, including a complete quick gesture
                // delivered by macOS in a single frame. Modifiers are fixed at down.
                let press = ctx.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers,
                            ..
                        } if !automation_gesture
                            && self.layers.draft.is_none()
                            && (track.contains(*pos)
                                || (rect.contains(*pos) && pos.y < rows[0].top())) =>
                        {
                            Some((*pos, *modifiers))
                        }
                        _ => None,
                    })
                });
                if let Some((origin, mods)) =
                    press.filter(|(pos, _)| ctx.layer_id_at(*pos) == Some(ui.layer_id()))
                {
                    let edge = if mods.command || mods.alt || mods.shift {
                        None
                    } else {
                        corner_at(
                            &self.project,
                            origin,
                            track,
                            video_track,
                            center,
                            anchor,
                            self.zoom,
                        )
                    };
                    ctx.request_repaint();
                    self.gesture_selection = self.selection.clone();
                    // A plain press on a clip that is already selected picks the selection up.
                    let pressed_clip = track
                        .contains(origin)
                        .then(|| {
                            let tick = (anchor + ((origin.x - center) / self.zoom * 30.0) as f64)
                                .floor() as Tick;
                            self.project.at(tick).map(|(i, _)| self.project.clips[i].id)
                        })
                        .flatten();
                    let moving = (edge.is_none()
                        && !mods.any()
                        && pressed_clip.is_some_and(|id| self.selection.ids.contains(&id)))
                    .then_some(-1);
                    self.gesture = Some(Gesture {
                        origin,
                        anchor,
                        command: mods.command,
                        option: mods.alt,
                        shift: mods.shift,
                        edge,
                        dragged: false,
                        trim_delta: 0,
                        moving,
                    });
                    self.slide = None;
                    if let Some((id, _)) = edge {
                        self.trim_before = Some(self.project.clone());
                        self.selection.set(Some(id));
                    }
                }
                let pointer = ctx.input(|i| i.pointer.interact_pos());
                let released = ctx.input(|i| i.pointer.primary_released());
                if let (Some(mut gesture), Some(pos)) = (self.gesture, pointer) {
                    let was_dragged = gesture.dragged;
                    gesture.dragged |= pos.distance(gesture.origin) > 3.0;
                    if gesture.dragged {
                        if !was_dragged {
                            self.playing = false;
                            self.playback.stop();
                        }
                        if let Some((id, left)) = gesture.edge {
                            if let Some(before) = &self.trim_before {
                                if let (Some(original), Some(index)) = (
                                    before.clips.iter().find(|c| c.id == id),
                                    self.project.clips.iter().position(|c| c.id == id),
                                ) {
                                    let delta = ((pos.x - gesture.origin.x) / self.zoom * 30.0)
                                        .round()
                                        as Tick;
                                    let previous = self.project.clips[index].clone();
                                    for (current, saved) in
                                        self.project.clips.iter_mut().zip(&before.clips)
                                    {
                                        current.transitions = saved.transitions;
                                    }
                                    self.project.clips[index] = original.clone();
                                    // The other tracks move with each trim: start from where
                                    // they were when the drag began.
                                    self.project.tracks = before.tracks.clone();
                                    gesture.trim_delta =
                                        self.project.trim_edge(id, left, delta).unwrap_or(0);
                                    if self.project.clips[index] != previous {
                                        self.request_preview(Duration::from_millis(70));
                                    }
                                }
                            }
                        } else if gesture.moving.is_some() {
                            // The nearest cut, marked with a line, and the clips following the
                            // pointer as a faint block.
                            let tick =
                                gesture.anchor + ((pos.x - center) / self.zoom * 30.0) as f64;
                            let mut best = 0;
                            let mut cut = 0;
                            for c in std::iter::once(0)
                                .chain(self.project.clips.iter().map(|c| c.duration))
                            {
                                cut += c;
                                if (cut as f64 - tick).abs() < (best as f64 - tick).abs() {
                                    best = cut;
                                }
                            }
                            gesture.moving = Some(best);
                            let x =
                                center + (best as f64 - gesture.anchor) as f32 / 30.0 * self.zoom;
                            painter.line_segment(
                                [
                                    Pos2::new(x, track.top() - 2.0),
                                    Pos2::new(x, track.bottom() + 2.0),
                                ],
                                Stroke::new(2.5_f32, accent()),
                            );
                            let length: Tick = self
                                .project
                                .clips
                                .iter()
                                .filter(|c| self.selection.ids.contains(&c.id))
                                .map(|c| c.duration)
                                .sum();
                            let width = (length as f32 / 30.0 * self.zoom).clamp(24.0, 320.0);
                            let block = Rect::from_min_size(
                                Pos2::new(pos.x - width / 2.0, video_track.top() + 4.0),
                                Vec2::new(width, video_track.height() - 8.0),
                            );
                            painter.rect_filled(
                                block,
                                4,
                                theme::c(Color32::from_rgba_unmultiplied(190, 215, 179, 60)),
                            );
                            painter.rect_stroke(
                                block,
                                4,
                                Stroke::new(1.0_f32, accent()),
                                StrokeKind::Inside,
                            );
                            ctx.request_repaint();
                        } else {
                            let selection = Rect::from_two_pos(gesture.origin, pos).expand(0.5);
                            painter.rect_filled(
                                selection,
                                0,
                                if gesture.option {
                                    Color32::from_rgba_unmultiplied(220, 115, 100, 40)
                                } else {
                                    theme::c(Color32::from_rgba_unmultiplied(190, 215, 179, 35))
                                },
                            );
                            painter.rect_stroke(
                                selection,
                                0,
                                Stroke::new(
                                    1.0_f32,
                                    if gesture.option {
                                        theme::c(Color32::from_rgb(220, 140, 120))
                                    } else {
                                        accent()
                                    },
                                ),
                                StrokeKind::Inside,
                            );
                            if !gesture.command && !gesture.option {
                                let mut selected = if gesture.shift {
                                    self.gesture_selection.ids.clone()
                                } else {
                                    HashSet::new()
                                };
                                let mut start = 0;
                                for clip in &self.project.clips {
                                    let bounds = Rect::from_min_max(
                                        Pos2::new(
                                            center
                                                + (start as f64 - gesture.anchor) as f32 / 30.0
                                                    * self.zoom,
                                            track.top(),
                                        ),
                                        Pos2::new(
                                            center
                                                + ((start + clip.duration) as f64 - gesture.anchor)
                                                    as f32
                                                    / 30.0
                                                    * self.zoom,
                                            track.bottom(),
                                        ),
                                    );
                                    if selection.intersects(bounds) {
                                        selected.insert(clip.id);
                                    }
                                    start += clip.duration;
                                }
                                ctx.request_repaint();
                                self.selection.replace(
                                    self.project
                                        .clips
                                        .iter()
                                        .filter(|c| selected.contains(&c.id))
                                        .map(|c| c.id),
                                );
                            }
                        }
                    }
                    self.gesture = Some(gesture);
                    if released {
                        ctx.request_repaint();
                        self.gesture = None;
                        if gesture.edge.is_some() {
                            if let Some(before) = self.trim_before.take() {
                                self.changed(before);
                                self.slide = Some(Slide {
                                    from: gesture.anchor
                                        - if gesture.edge.is_some_and(|(_, left)| left) {
                                            gesture.trim_delta as f64
                                        } else {
                                            0.0
                                        },
                                    to: self.playhead as f64,
                                    started: Instant::now(),
                                });
                            }
                        } else if let Some(to) =
                            gesture.moving.filter(|t| gesture.dragged && *t >= 0)
                        {
                            let before = self.project.clone();
                            if self.project.move_clips(&self.selection.ids, to) {
                                // The playhead follows the first moved clip.
                                let mut start = 0;
                                for c in &self.project.clips {
                                    if self.selection.ids.contains(&c.id) {
                                        break;
                                    }
                                    start += c.duration;
                                }
                                self.playhead = start;
                                self.changed(before);
                            }
                        } else if gesture.dragged {
                            if (gesture.command || gesture.option)
                                && Rect::from_two_pos(gesture.origin, pos)
                                    .expand(0.5)
                                    .intersects(track)
                            {
                                let to_tick = |x: f32| {
                                    (gesture.anchor + ((x - center) / self.zoom * 30.0) as f64)
                                        .round() as Tick
                                };
                                let a = to_tick(gesture.origin.x);
                                let b = to_tick(pos.x);
                                let before = self.project.clone();
                                if gesture.option {
                                    self.project.delete_range(a, b);
                                    self.playhead = a.min(b).max(0).min(self.project.duration());
                                } else {
                                    self.project.split_range(a, b);
                                }
                                self.changed(before);
                            }
                        } else {
                            let time = ((gesture.anchor
                                + ((pos.x - center) / self.zoom * 30.0) as f64)
                                .round() as Tick)
                                .clamp(0, self.project.duration());
                            let clicked =
                                self.project.at(time).map(|(i, _)| self.project.clips[i].id);
                            let mut from = gesture.anchor;
                            if gesture.shift
                                && !gesture.command
                                && !gesture.option
                                && track.contains(pos)
                            {
                                if let Some(id) = clicked {
                                    self.selection.toggle(id);
                                }
                            } else {
                                self.selection.set(clicked);
                            }
                            // A click while playing jumps there and keeps playing.
                            let resume = self.playing;
                            self.seek(time, Duration::ZERO);
                            if track.contains(pos) {
                                if gesture.option {
                                    let before = self.project.clone();
                                    if let Some(start) = self.project.trim_before(time) {
                                        from -= (time - start) as f64;
                                        self.playhead = start;
                                    }
                                    self.changed(before);
                                } else if gesture.command {
                                    self.split(time);
                                }
                            }
                            self.slide = Some(Slide {
                                from,
                                to: self.playhead as f64,
                                started: Instant::now(),
                            });
                            if resume && self.playhead < self.project.duration() {
                                self.playing = true;
                                self.request_preview(Duration::ZERO);
                            }
                        }
                    }
                }
                // Anywhere over the timeline scrolls and zooms it: the main track, the text, top
                // and music lanes, and the space between, unless something there is being dragged.
                let over = ctx
                    .pointer_hover_pos()
                    .is_some_and(|p| rect.contains(p) && ctx.layer_id_at(p) == Some(ui.layer_id()));
                if over
                    && self.gesture.is_none()
                    && self.layers.item_drag.is_none()
                    && self.layers.drag.is_none()
                {
                    let (scroll, zoom_delta) =
                        ctx.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
                    if (zoom_delta - 1.0).abs() > 0.001 {
                        self.zoom = (self.zoom * zoom_delta).clamp(5.0, 600.0);
                    } else if scroll != Vec2::ZERO {
                        let delta = if scroll.x.abs() > scroll.y.abs() {
                            scroll.x
                        } else {
                            scroll.y
                        };
                        // Scrubbing pauses playback; it carries on from the new spot once the
                        // fingers (and the scroll's momentum) stop.
                        let resume = self.playing || self.scrub_resume.is_some();
                        self.seek(
                            self.playhead - (delta / self.zoom * 30.0).round() as Tick,
                            Duration::from_millis(55),
                        );
                        if resume {
                            self.scrub_resume = Some(Instant::now());
                        }
                    }
                }
                painter.line_segment(
                    [
                        Pos2::new(center, rect.top() + 25.0),
                        Pos2::new(center, rect.bottom()),
                    ],
                    Stroke::new(1.5_f32, accent()),
                );
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(center - 4.0, rect.top() + 22.0),
                        Pos2::new(center + 4.0, rect.top() + 22.0),
                        Pos2::new(center, rect.top() + 28.0),
                    ],
                    accent(),
                    Stroke::NONE,
                ));
            });
    }
}

fn corner_at(
    project: &Project,
    pos: Pos2,
    track: Rect,
    video: Rect,
    center: f32,
    anchor: f64,
    zoom: f32,
) -> Option<(u64, bool)> {
    if !track.expand(8.0).contains(pos)
        || ((pos.y - video.bottom()).abs() > 22.0 && (pos.y - track.bottom()).abs() > 22.0)
    {
        return None;
    }
    let mut start = 0;
    for clip in &project.clips {
        let left = center + (start as f64 - anchor) as f32 / 30.0 * zoom;
        let right = center + ((start + clip.duration) as f64 - anchor) as f32 / 30.0 * zoom;
        start += clip.duration;
        if pos.x >= left && pos.x <= right {
            let on_left = pos.x - left <= right - pos.x;
            if (pos.x - if on_left { left } else { right }).abs() <= 24.0 {
                return Some((clip.id, on_left));
            }
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaKind {
    Video,
    Image,
    Audio,
}
fn media_kind(m: &Media) -> MediaKind {
    if m.audio_only() {
        MediaKind::Audio
    } else if m.is_image() {
        MediaKind::Image
    } else {
        MediaKind::Video
    }
}
/// The small ↘ button on library items: a light square, always visible over long names.
/// What a click in the library asks for, carried out once the list is drawn.
#[derive(Default)]
struct LibraryActions {
    add: Option<(u64, bool, Place)>,
    append: Option<u64>,
    rebuild: Option<u64>,
    relink: Option<u64>,
    delete: bool,
}
/// The small button at the bottom right of the library: arrows outwards to widen it,
/// inwards to bring it back.
/// The media library's icon: beside the title it folds the library to a strip; on the strip
/// it opens it again.
fn media_button(ui: &mut egui::Ui, size: f32, open: bool, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tooltip));
    let hot = response.hovered();
    if hot {
        ui.painter()
            .rect_filled(rect, 5, theme::c(Color32::from_rgb(43, 47, 44)));
    }
    let color = if hot || open { accent() } else { muted() };
    draw_icon(ui.painter(), rect.center(), 1.0, "media", color);
    response.on_hover_text(tooltip)
}
fn expand_button(ui: &mut egui::Ui, expanded: bool, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(26.0, 22.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tooltip));
    let hot = response.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        5,
        if hot {
            theme::c(Color32::from_rgb(43, 47, 44))
        } else {
            Color32::TRANSPARENT
        },
    );
    p.rect_stroke(
        rect,
        5,
        Stroke::new(
            1.0_f32,
            if hot {
                theme::c(Color32::from_rgb(104, 127, 96))
            } else {
                rule()
            },
        ),
        StrokeKind::Inside,
    );
    let color = if hot { accent() } else { muted() };
    let stroke = Stroke::new(1.5_f32, color);
    let c = rect.center();
    // A bar on the left (the panel's edge) and a chevron pointing the way it will go.
    p.line_segment(
        [c + Vec2::new(-6.0, -5.0), c + Vec2::new(-6.0, 5.0)],
        stroke,
    );
    let d = if expanded { -1.0 } else { 1.0 };
    let tip = c + Vec2::new(3.0 * d + 1.0, 0.0);
    p.line_segment([tip + Vec2::new(-3.5 * d, -4.0), tip], stroke);
    p.line_segment([tip + Vec2::new(-3.5 * d, 4.0), tip], stroke);
    response.on_hover_text(tooltip)
}
fn add_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    let hot = response.hovered();
    ui.painter().rect_filled(
        rect,
        5,
        if hot {
            theme::c(Color32::from_rgb(67, 83, 61))
        } else {
            theme::c(Color32::from_rgb(56, 61, 58))
        },
    );
    draw_icon(
        ui.painter(),
        rect.center(),
        0.72,
        "↘",
        if hot {
            accent()
        } else {
            theme::c(Color32::from_gray(225))
        },
    );
    response.on_hover_text("Add to the timeline…")
}
/// A menu choice: an icon drawn by `draw` at the left, then `label`; outlined when `on`.
fn choice(
    ui: &mut egui::Ui,
    size: Vec2,
    icon_width: f32,
    on: bool,
    draw: impl FnOnce(&egui::Painter, Rect, Color32),
    label: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hot = response.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        5,
        if on {
            theme::c(Color32::from_rgb(43, 51, 43))
        } else if hot {
            theme::c(Color32::from_rgb(50, 54, 52))
        } else {
            theme::c(Color32::from_rgb(40, 43, 44))
        },
    );
    p.rect_stroke(
        rect,
        5,
        Stroke::new(
            1.0_f32,
            if on {
                theme::c(Color32::from_rgb(104, 127, 96))
            } else {
                theme::c(Color32::from_rgb(55, 59, 60))
            },
        ),
        StrokeKind::Inside,
    );
    let color = if on || hot {
        accent()
    } else {
        theme::c(Color32::from_gray(200))
    };
    let icon = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.center().y - 9.0),
        Vec2::new(icon_width, 18.0),
    );
    draw(p, icon, color);
    p.text(
        Pos2::new(icon.right() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        if on {
            accent()
        } else {
            theme::c(Color32::from_gray(215))
        },
    );
    response
}
/// A tiny timeline: grey clips and the new item in green where it would go. On the optional
/// tracks, "current" marks the playhead.
fn position_diagram(p: &egui::Painter, rect: Rect, place: Place, top: bool, _color: Color32) {
    let (x0, y, w) = (rect.left(), rect.center().y, rect.width());
    let block = |a: f32, b: f32, c: Color32| {
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(x0 + a * w, y - 4.0),
                Pos2::new(x0 + b * w - 1.0, y + 4.0),
            ),
            1.5,
            c,
        );
    };
    let grey = theme::c(Color32::from_gray(95));
    let (new, clips): (f32, &[(f32, f32)]) = match place {
        Place::Start => (0.0, &[(0.36, 0.68), (0.68, 1.0)]),
        Place::Current => (0.34, &[(0.0, 0.34), (0.68, 1.0)]),
        Place::End => (0.68, &[(0.0, 0.34), (0.34, 0.68)]),
    };
    for &(a, b) in clips {
        block(a, b, grey);
    }
    // The new item, always in the accent color.
    block(new, new + 0.34, accent());
    if top && place == Place::Current {
        p.line_segment(
            [
                Pos2::new(x0 + new * w, y - 7.0),
                Pos2::new(x0 + new * w, y + 7.0),
            ],
            Stroke::new(1.2_f32, theme::c(Color32::WHITE)),
        );
    }
}
/// Where the ↘ menu adds an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Start,
    Current,
    End,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropLane {
    Main,
    Top,
    Music,
}
/// The timeline's lanes and time scale, kept each frame for dropping library items.
struct DropZone {
    main: Rect,
    top: Rect,
    music: Rect,
    center: f32,
    anchor: f64,
    zoom: f32,
}
impl DropZone {
    fn tick(&self, x: f32) -> Tick {
        (self.anchor + ((x - self.center) / self.zoom * 30.0) as f64)
            .round()
            .max(0.0) as Tick
    }
    fn x(&self, tick: Tick) -> f32 {
        self.center + ((tick as f64 - self.anchor) as f32) / 30.0 * self.zoom
    }
}

/// Recently saved or opened projects, newest first, kept for the Home screen.
fn recent_file() -> PathBuf {
    media::support_dir().join("Recent.json")
}
fn recent() -> Vec<PathBuf> {
    fs::read(recent_file())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn remember(path: &std::path::Path) {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut list = recent();
    list.retain(|p| p != &path);
    list.insert(0, path);
    list.truncate(30);
    if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
        let _ = fs::create_dir_all(media::support_dir());
        let _ = fs::write(recent_file(), bytes);
    }
}

fn write_recent(list: &[PathBuf]) {
    if let Ok(bytes) = serde_json::to_vec_pretty(list) {
        let _ = fs::create_dir_all(media::support_dir());
        let _ = fs::write(recent_file(), bytes);
    }
}
fn forget(path: &std::path::Path) {
    let mut list = recent();
    list.retain(|p| p != path);
    write_recent(&list);
}
/// A renamed file keeps its place in the list.
fn replace_recent(old: &std::path::Path, new: &std::path::Path) {
    let new = new.canonicalize().unwrap_or_else(|_| new.to_path_buf());
    let mut list = recent();
    match list.iter().position(|p| p == old) {
        Some(i) => list[i] = new,
        None => list.insert(0, new),
    }
    write_recent(&list);
}

#[derive(Clone, Copy)]
enum CardAction {
    Rename,
    Duplicate,
    Delete,
}

/// One row of a small dropdown menu with its icon; `danger` rows are tinted red.
fn menu_item(ui: &mut egui::Ui, icon: &str, text: &str, danger: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click());
    if r.hovered() {
        ui.painter()
            .rect_filled(rect, 5, theme::c(Color32::from_rgb(48, 56, 49)));
    }
    let color = if danger {
        theme::c(Color32::from_rgb(240, 150, 140))
    } else {
        theme::c(Color32::from_gray(225))
    };
    glyph::draw(
        ui.painter(),
        Rect::from_center_size(rect.left_center() + Vec2::new(17.0, 0.0), Vec2::splat(15.0)),
        icon,
        if danger || r.hovered() {
            color
        } else {
            muted()
        },
    );
    ui.painter().text(
        rect.left_center() + Vec2::new(34.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        color,
    );
    #[cfg(test)]
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::new(format!("test-menu-{text}")), rect));
    r
}

/// The Home screen's menus: renaming a card and confirming a deletion.
#[derive(Default)]
pub(crate) struct HomeUi {
    /// The card being renamed (by its file; None for an unsaved current project), the text
    /// typed so far, and whether the field has had focus yet.
    rename: Option<(Option<PathBuf>, String, bool)>,
    /// The project waiting for confirmation before it moves to the Trash.
    delete: Option<(PathBuf, String, bool)>,
}

/// A project as shown on the Home screen.
pub(crate) struct ProjectCard {
    /// The project's file; None only for an open project that has none.
    path: Option<PathBuf>,
    /// The project open now.
    current: bool,
    name: String,
    detail: String,
    thumbnail: Option<egui::TextureHandle>,
}

/// A project's default name: when it was created, in local time, e.g. "28 Nov 2026 10.52".
fn date_name(at: SystemTime) -> String {
    let seconds = at
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    std::process::Command::new("/bin/date")
        .args(["-r", &seconds.to_string(), "+%-d %b %Y %H.%M"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Untitled".into())
}

/// egui's bundled fonts lack arrows and the Shift and Option key symbols. macOS's Apple Symbols
/// font fills in only the characters the bundled fonts don't have.
fn install_symbol_font(ctx: &egui::Context) {
    let Ok(bytes) = std::fs::read("/System/Library/Fonts/Apple Symbols.ttf") else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "apple-symbols".into(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("apple-symbols".into());
    }
    ctx.set_fonts(fonts);
}

/// Frames per rewind or fast-forward step, and per ⌘← / ⌘→.
const STEP: Tick = 10;

fn inspector_label(ui: &mut egui::Ui, label: &str) {
    ui.allocate_ui_with_layout(
        Vec2::new(90.0, 22.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_size(Vec2::new(90.0, 22.0));
            ui.label(egui::RichText::new(label).size(12.0).color(muted()));
        },
    );
}

fn control(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    mixed: bool,
) -> bool {
    control_row(ui, None, label, value, range, default, mixed)
}

/// A slider row: optional icon, name, slider, and a number at the right edge that can be
/// clicked to type a value or dragged left and right for fine changes.
fn control_row(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    mixed: bool,
) -> bool {
    let mut touched = false;
    let (lo, hi) = (*range.start(), *range.end());
    let seconds = label.ends_with("· s");
    let decimals = if seconds || hi - lo <= 4.0 {
        2
    } else if hi - lo <= 40.0 {
        1
    } else {
        0
    };
    ui.push_id(label, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut reset = false;
            if let Some(icon) = icon {
                // Rows with an icon reset only by double-clicking it.
                let i =
                    crate::controls::adjust_icon(ui, icon).on_hover_text("Double-click to reset");
                if i.double_clicked() {
                    *value = default;
                    touched = true;
                    reset = true;
                }
                #[cfg(test)]
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::new(format!("test-icon-{label}")), i.rect)
                });
                ui.add_space(-2.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(66.0, 22.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_size(Vec2::new(66.0, 22.0));
                        ui.label(egui::RichText::new(label).size(12.0).color(muted()));
                    },
                );
            } else {
                inspector_label(ui, label);
            }
            let number = 40.0;
            // Room at the right for the panel's scroll bar.
            ui.spacing_mut().slider_width = (ui.available_width() - number - 20.0).max(32.0);
            let slider = egui::Slider::new(&mut *value, range.clone()).show_value(false);
            let response = ui.add(if seconds {
                slider.step_by(1.0 / 30.0)
            } else {
                slider
            });
            touched |= response.changed()
                || response.clicked()
                || response.dragged()
                || response.drag_stopped();
            // Rows without an icon (other tabs) still reset by double-clicking the slider.
            if icon.is_none() && response.double_clicked() {
                *value = default;
                touched = true;
            }
            if !mixed {
                crate::controls::slider_fill(ui, &response, *value, range.clone(), default);
            }
            #[cfg(test)]
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::new(format!("test-control-{label}")),
                    response.rect,
                )
            });
            response.on_hover_text(match (mixed, icon.is_some()) {
                (true, true) => "Mixed values. Adjust to set all selected clips.",
                (true, false) => {
                    "Mixed values. Adjust to set all selected clips; double-click to reset."
                }
                (false, true) => "Double-click the icon to reset",
                (false, false) => "Double-click to reset",
            });
            // About a thousandth of the range per point dragged: fine control.
            let mut drag = egui::DragValue::new(&mut *value)
                .range(range.clone())
                .speed(((hi - lo) / 1000.0) as f64)
                .fixed_decimals(decimals);
            if mixed {
                drag = drag.custom_formatter(|_, _| "—".into());
            }
            // A click selects the whole number for typing; dragging fine-tunes.
            let r = ui
                .add_sized([number, 20.0], drag)
                .on_hover_text("Click to type a value; drag left or right to fine-tune");
            touched |= r.changed() || r.drag_stopped() || r.lost_focus();
            if reset {
                // Cancel typing in progress, or losing focus would bring the typed value back.
                ui.data_mut(|d| d.remove_temp::<String>(r.id));
                ui.memory_mut(|m| m.surrender_focus(r.id));
                *value = default;
            }
            #[cfg(test)]
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::new(format!("test-number-{label}")), r.rect));
        });
    });
    touched
}

impl eframe::App for MiniCut {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        // The gaps between the panels.
        if theme::light() {
            theme::backdrop().to_normalized_gamma_f32()
        } else {
            // eframe's own default, which the dark design was made on.
            Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
        }
    }
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.follow_theme(ctx);
        if self.gesture.is_some() && !ctx.input(|i| i.focused) {
            self.cancel_gesture();
        }
        self.poll_dialog(ctx);
        self.update_workers(ctx);
        self.shortcuts(ctx);
        self.resume_after_scrub(ctx);
        self.load_thumbnails(ctx);
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.import_paths(dropped, None);
        }
        self.title_bar(ctx);
        if let Some(message) = self.message.clone() {
            egui::TopBottomPanel::top("notice").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if icon(ui, "×", "Dismiss").clicked() {
                        self.message = None;
                    }
                    ui.label(
                        egui::RichText::new(message)
                            .size(12.0)
                            .color(theme::c(Color32::from_rgb(226, 181, 141))),
                    );
                });
            });
        }
        if self.home.is_some() {
            self.home_screen(ctx);
            return;
        }
        self.timeline(ctx);
        self.media_panel(ctx);
        self.inspector(ctx);
        self.export_window(ctx);
        self.monitor(ctx);
        self.layer_editor(ctx);
        self.help_window(ctx);
        self.settings_window(ctx);
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.cancel_gesture();
        if let Some((_, control, _)) = &self.wave_job {
            control.cancel();
        }
        if let Some((_, control, _)) = &self.voice_job {
            control.cancel();
        }
        if let Some((_, control, _)) = &self.stab_job {
            control.cancel();
        }
        if let Some((_, control, _)) = &self.loud_job {
            control.cancel();
        }
        self.playback.stop();
        if let Some((job, _)) = &self.job {
            job.cancel();
        }
        let _ = self.write_session();
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;
    #[test]
    fn click_slide_is_continuous_and_ripple_preserves_screen_position() {
        for (from, to) in [(0.0, 300.0), (300.0, 30.0), (-150.0, 0.0)] {
            let slide = Slide {
                from,
                to,
                started: Instant::now(),
            };
            assert_eq!(slide.sample(Duration::ZERO), (from, false));
            let (middle, done) = slide.sample(Duration::from_millis(140));
            assert!((middle - (from + to) * 0.5).abs() < 0.00001);
            assert!(!done);
            assert_eq!(slide.sample(Duration::from_millis(280)), (to, true));
        }
        let old_view = 60.0;
        let removed = 150.0;
        let old_source_position = 210.0;
        let new_view = old_view - removed;
        let new_source_position = old_source_position - removed;
        assert_eq!(
            old_source_position - old_view,
            new_source_position - new_view
        );
    }
}

#[cfg(test)]
mod timeline_tests {
    use super::*;
    fn app() -> MiniCut {
        let mut project = Project::default();
        project.media.push(Media {
            id: 1,
            original: PathBuf::new(),
            proxy: PathBuf::new(),
            name: "Test".into(),
            duration: 90,
            width: 1280,
            height: 720,
            has_audio: false,
            source_rate: None,
            thumbnail: PathBuf::new(),
            hdr: None,
            audio_track: None,
        });
        project.next_id = 2;
        for (source_in, duration) in [(0, 60), (30, 30), (0, 60)] {
            let id = project.alloc_id();
            project.clips.push(model::Clip {
                id,
                media_id: 1,
                source_in,
                duration,
                effects: Effects::default(),
                transitions: Default::default(),
                still: false,
            });
        }
        MiniCut {
            project,
            history: History::default(),
            project_path: None,
            pad: false,
            aspect_menu: false,
            library: ClipSelection::default(),
            library_anchor: None,
            library_marquee: None,
            library_focus: false,
            library_fresh: false,
            media_rename: None,
            media_expanded: false,
            media_collapsed: false,
            library_filter: 0,
            library_search: String::new(),
            media_drag: None,
            add_top: false,
            drop_zone: None,
            home: None,
            home_ui: HomeUi::default(),
            settings: theme::Settings::default(),
            settings_open: false,
            app_icon: None,
            renaming: None,
            window_title: String::new(),
            selection: ClipSelection::default(),
            trim_before: None,
            gesture_selection: ClipSelection::default(),
            playhead: 0,
            playing: false,
            scrub_resume: None,
            clipboard: None,
            playback: Playback::new(),
            preview: None,
            thumbnails: HashMap::new(),
            preview_due: None,
            active_end: 0,
            zoom: 70.0,
            gesture: None,
            slider_before: None,
            dirty_at: None,
            job: None,
            message: None,
            help: false,
            inspector_tab: None,
            video_tab: VideoTab::Adjust,
            audio_tab: AudioTab::Adjust,
            applied: None,
            style_clip: None,
            export: None,
            export_pending: None,
            export_settings: Default::default(),
            transform_edit: false,
            transform_drag: None,
            style_previews: Default::default(),
            layers: Default::default(),
            audio_focus: false,
            view_tick: 0.0,
            slide: None,
            waveforms: HashMap::new(),
            wave_failed: HashSet::new(),
            wave_job: None,
            voice_job: None,
            voice_failed: HashSet::new(),
            stab_job: None,
            stab_failed: HashSet::new(),
            loud_job: None,
            hold: None,
            loud_failed: HashSet::new(),
            dialog: None,
        }
    }
    #[test]
    fn inspector_footer_stays_inside_panel_and_bypass_is_preview_only() {
        for height in [700.0, 850.0] {
            for (audio, video_tab, audio_tab) in [
                (false, VideoTab::Adjust, AudioTab::Adjust),
                (false, VideoTab::Styles, AudioTab::Adjust),
                (false, VideoTab::Color, AudioTab::Adjust),
                (false, VideoTab::Transform, AudioTab::Adjust),
                (false, VideoTab::Stabilize, AudioTab::Adjust),
                (false, VideoTab::Transitions, AudioTab::Adjust),
                (true, VideoTab::Adjust, AudioTab::Adjust),
                (true, VideoTab::Adjust, AudioTab::Dynamics),
                (true, VideoTab::Adjust, AudioTab::Equalizer),
                (true, VideoTab::Adjust, AudioTab::Fades),
            ] {
                let ctx = egui::Context::default();
                let mut app = app();
                app.project.media[0].has_audio = true;
                app.selection.set(Some(app.project.clips[0].id));
                app.inspector_tab = Some(audio);
                app.video_tab = video_tab;
                app.audio_tab = audio_tab;
                // A long success notice must not expand or wrap the footer.
                app.applied = Some((Instant::now(), "Applied to 10000 clips".into()));
                let draw = |app: &mut MiniCut, events| {
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                Pos2::ZERO,
                                Vec2::new(1000.0, height),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            app.timeline(ctx);
                            app.inspector(ctx);
                        },
                    );
                };
                for _ in 0..3 {
                    draw(&mut app, vec![]);
                }
                let rect =
                    |name: &str| ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(name)).unwrap());
                let bounds = rect("test-inspector-content");
                assert!(rect("test-inspector-used").bottom() <= bounds.bottom() + 0.1);
                let reset = rect("test-reset");
                let apply = rect("test-apply-all");
                for button in [reset, apply] {
                    assert!(
                        bounds.contains_rect(button),
                        "{button:?} outside {bounds:?}"
                    );
                    assert!((button.height() - 27.0).abs() < 0.1);
                }
                if audio && audio_tab == AudioTab::Dynamics {
                    let bypass = rect("test-bypass");
                    assert!(bounds.contains_rect(bypass));
                    assert!(bypass.left() > reset.right() && bypass.right() < apply.left());
                    let before = app.project.clone();
                    for on in [true, false] {
                        draw(
                            &mut app,
                            vec![
                                egui::Event::PointerMoved(bypass.center()),
                                mouse(bypass.center(), true, Default::default()),
                            ],
                        );
                        draw(
                            &mut app,
                            vec![mouse(bypass.center(), false, Default::default())],
                        );
                        assert_eq!(
                            app.playback
                                .bypass
                                .load(std::sync::atomic::Ordering::Relaxed),
                            on
                        );
                        assert_eq!(app.project, before);
                    }
                }
            }
        }
    }

    fn frame(ctx: &egui::Context, app: &mut MiniCut, events: Vec<egui::Event>) {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                events,
                ..Default::default()
            },
            |ctx| {
                app.shortcuts(ctx);
                app.timeline(ctx);
            },
        );
    }
    fn mouse(pos: Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        }
    }
    fn drag(ctx: &egui::Context, app: &mut MiniCut, from: Pos2, to: Pos2, mods: egui::Modifiers) {
        frame(
            ctx,
            app,
            vec![
                egui::Event::PointerMoved(from),
                mouse(from, true, mods),
                egui::Event::PointerMoved(to),
                mouse(to, false, mods),
            ],
        );
    }
    fn key(ctx: &egui::Context, app: &mut MiniCut, key: Key, modifiers: egui::Modifiers) {
        frame(
            ctx,
            app,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
        );
        frame(
            ctx,
            app,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            }],
        );
    }
    fn reset_view(ctx: &egui::Context, app: &mut MiniCut) {
        app.slide = None;
        app.playhead = 0;
        app.view_tick = 0.0;
        frame(ctx, app, vec![]);
    }
    #[test]
    fn clips_and_items_are_copied_cut_and_pasted_at_the_playhead() {
        let ctx = egui::Context::default();
        let mut app = app();
        reset_view(&ctx, &mut app);
        let before = app.project.clone();
        let second = app.project.clips[1].id;
        app.selection.set(Some(second));
        frame(&ctx, &mut app, vec![egui::Event::Copy]);
        // Text copied elsewhere since does not paste the clips.
        app.playhead = app.project.duration();
        frame(&ctx, &mut app, vec![egui::Event::Paste("hello".into())]);
        assert_eq!(app.project, before);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Paste("MiniCut: 1 clip".into())],
        );
        assert_eq!(app.project.clips.len(), 4);
        let pasted = &app.project.clips[3];
        assert_eq!((pasted.source_in, pasted.duration), (30, 30));
        assert_eq!(app.selection.ids, HashSet::from([pasted.id]));
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);
        // Cut the first clip and paste it mid-way through what is now the first.
        app.selection.set(Some(app.project.clips[0].id));
        frame(&ctx, &mut app, vec![egui::Event::Cut]);
        assert_eq!(app.project.clips.len(), 2);
        app.playhead = 10;
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Paste("MiniCut: 1 clip".into())],
        );
        let spans: Vec<_> = app
            .project
            .clips
            .iter()
            .map(|c| (c.source_in, c.duration))
            .collect();
        assert_eq!(spans, [(30, 10), (0, 60), (40, 20), (0, 60)]);
        // A track item, with nothing on the main track selected.
        let id = app.project.alloc_id();
        app.project.tracks.items.push(minicut::tracks::Item {
            id,
            kind: minicut::tracks::Kind::Text,
            start: 0,
            duration: 30,
            source_in: 0,
            media: None,
            text: "Title".into(),
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
        });
        app.selection.set(None);
        app.layers.selected = Some(id);
        app.layers.text_selected = Some(id);
        frame(&ctx, &mut app, vec![egui::Event::Copy]);
        app.playhead = 60;
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Paste("MiniCut: 1 item".into())],
        );
        let copy = app.project.tracks.items.last().unwrap();
        assert_ne!(copy.id, id);
        assert_eq!(
            (copy.start, copy.duration, copy.text.as_str()),
            (60, 30, "Title")
        );
        assert_eq!(app.layers.selected, Some(copy.id));
        // The Text panel edits the copy, not the original it came from.
        assert_eq!(app.layers.text_selected, Some(copy.id));
    }
    #[test]
    fn the_playhead_is_saved_and_playing_at_the_end_stays_there() {
        let mut app = app();
        app.playhead = 70;
        // Saved with the project; moving the playhead is not an edit.
        let saved = app.to_save();
        assert_eq!(saved.playhead, 70);
        assert_eq!(app.project.playhead, 0);
        let file =
            std::env::temp_dir().join(format!("minicut-playhead-{}.minicut", std::process::id()));
        media::save_project(&saved, &file).unwrap();
        let loaded = media::load_project(&file).unwrap();
        let _ = fs::remove_file(&file);
        assert_eq!(loaded.playhead, 70);
        // A project saved at the start does not write it at all.
        let text = serde_json::to_string(&app.project).unwrap();
        assert!(!text.contains("playhead"));
        // Play at the very end plays the last three seconds.
        let end = app.project.duration();
        app.playhead = end;
        app.toggle_play();
        assert!(app.playing);
        assert_eq!(app.playhead, end - END_REPLAY);
        app.playing = false;
        // Anywhere before it, play starts from there.
        app.playhead = 30;
        app.toggle_play();
        assert!(app.playing);
        assert_eq!(app.playhead, 30);
    }
    #[test]
    fn clicking_the_timeline_while_playing_keeps_playing() {
        let ctx = egui::Context::default();
        let mut app = app();
        reset_view(&ctx, &mut app);
        let (track, _) = ctx.data(|d| {
            d.get_temp::<(Rect, Rect)>(egui::Id::new("test-track"))
                .unwrap()
        });
        let click = |app: &mut MiniCut, at: Pos2| {
            let none = egui::Modifiers::default();
            frame(
                &ctx,
                app,
                vec![egui::Event::PointerMoved(at), mouse(at, true, none)],
            );
            frame(&ctx, app, vec![mouse(at, false, none)]);
        };
        app.playhead = 60;
        app.playing = true;
        click(&mut app, track.center() + Vec2::new(30.0, 0.0));
        assert!(app.playing);
        assert!(app.playhead > 60);
        // The view slides to the playhead as it moves on.
        app.playhead += 5;
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.slide.as_ref().map(|s| s.to), Some(app.playhead as f64));
        // Paused, a click only moves the playhead.
        app.slide = None;
        app.playing = false;
        let at = app.playhead;
        click(&mut app, track.center() - Vec2::new(30.0, 0.0));
        assert!(!app.playing);
        assert!(app.playhead < at);
    }
    #[test]
    fn trackpad_scrubbing_pauses_and_playing_resumes_after() {
        let ctx = egui::Context::default();
        let mut app = app();
        reset_view(&ctx, &mut app);
        let (track, _) = ctx.data(|d| {
            d.get_temp::<(Rect, Rect)>(egui::Id::new("test-track"))
                .unwrap()
        });
        app.playhead = 60;
        app.playing = true;
        let scroll = |app: &mut MiniCut| {
            frame(
                &ctx,
                app,
                vec![
                    egui::Event::PointerMoved(track.center()),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: Vec2::new(-40.0, 0.0),
                        modifiers: Default::default(),
                    },
                ],
            )
        };
        for _ in 0..3 {
            scroll(&mut app);
        }
        assert!(!app.playing && app.scrub_resume.is_some());
        assert!(app.playhead > 60);
        // Still scrolling: still paused.
        app.resume_after_scrub(&ctx);
        assert!(!app.playing);
        // Once the trackpad is still, playing carries on from the new spot.
        app.scrub_resume = Some(Instant::now() - Duration::from_millis(SCRUB_QUIET_MS + 10));
        let at = app.playhead;
        app.resume_after_scrub(&ctx);
        assert!(app.playing && app.scrub_resume.is_none());
        assert_eq!(app.playhead, at);
        // Scrubbing while paused stays paused.
        app.playing = false;
        scroll(&mut app);
        assert!(app.scrub_resume.is_none());
        // The other tracks scroll the timeline as well.
        let (rows, ..) = ctx.data(|d| {
            d.get_temp::<([Rect; 3], f32, f64)>(egui::Id::new("test-rows"))
                .unwrap()
        });
        for row in rows {
            let at = app.playhead;
            frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::PointerMoved(row.center()),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: Vec2::new(-40.0, 0.0),
                        modifiers: Default::default(),
                    },
                ],
            );
            assert!(app.playhead > at, "{row:?}");
        }
    }
    #[test]
    fn dragging_a_selected_clip_rearranges_the_timeline() {
        let ctx = egui::Context::default();
        let mut app = app();
        reset_view(&ctx, &mut app);
        let (track, video) = ctx.data(|d| {
            d.get_temp::<(Rect, Rect)>(egui::Id::new("test-track"))
                .unwrap()
        });
        let zoom = app.zoom;
        let y = video.center().y;
        let at = |t: f32| Pos2::new(track.center().x + t / 30. * zoom, y);
        let ids: Vec<u64> = app.project.clips.iter().map(|c| c.id).collect();
        let before = app.project.clone();
        let none = egui::Modifiers::default();
        // Unselected, a drag from the first clip draws a selection box as before.
        app.selection.set(None);
        drag(&ctx, &mut app, at(30.), at(100.), none);
        assert_eq!(app.project, before);
        assert!(app.selection.ids.contains(&ids[1]));
        // Selected, it picks the clip up: dropped near the end (150), it goes last.
        reset_view(&ctx, &mut app);
        app.selection.set(Some(ids[0]));
        frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(at(30.)),
                mouse(at(30.), true, none),
            ],
        );
        for step in 1..=6 {
            let x = 30. + (140. - 30.) * step as f32 / 6.;
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at(x))]);
        }
        frame(&ctx, &mut app, vec![mouse(at(140.), false, none)]);
        let order: Vec<u64> = app.project.clips.iter().map(|c| c.id).collect();
        assert_eq!(order, [ids[1], ids[2], ids[0]]);
        assert_eq!(app.project.duration(), before.duration());
        assert_eq!(app.selection.ids, HashSet::from([ids[0]]));
        assert_eq!(app.playhead, 90);
        // One undo step puts it back.
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);
        // A plain click on a selected clip still just seeks there.
        reset_view(&ctx, &mut app);
        app.selection.set(Some(ids[0]));
        frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(at(20.)),
                mouse(at(20.), true, none),
            ],
        );
        frame(&ctx, &mut app, vec![mouse(at(20.), false, none)]);
        assert_eq!(app.project, before);
    }
    #[test]
    fn arrow_keys_step_frames_and_jump_between_segments() {
        // Segments start at 0, 60 and 90; the timeline ends at 150.
        let ctx = egui::Context::default();
        let mut app = app();
        let none = egui::Modifiers::default();
        let command = egui::Modifiers::COMMAND;
        let at = |app: &mut MiniCut, tick| {
            app.playing = false;
            app.playhead = tick;
        };
        // Holding a key: presses without a release, as the system repeats it, then the release.
        let hold = |app: &mut MiniCut, key, presses| {
            let event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            };
            for _ in 0..presses {
                frame(&ctx, app, vec![event(true)]);
            }
            frame(&ctx, app, vec![event(false)]);
        };
        at(&mut app, 40);
        key(&ctx, &mut app, Key::ArrowRight, none);
        assert_eq!(app.playhead, 41);
        // Holding the key keeps stepping.
        hold(&mut app, Key::ArrowRight, 3);
        assert_eq!(app.playhead, 44);
        key(&ctx, &mut app, Key::ArrowRight, command);
        assert_eq!(app.playhead, 54);
        key(&ctx, &mut app, Key::ArrowLeft, egui::Modifiers::SHIFT);
        assert_eq!(app.playhead, 24);
        // Up: start of this segment, then the previous one; Down: next segment, then the end.
        at(&mut app, 75);
        key(&ctx, &mut app, Key::ArrowUp, none);
        assert_eq!(app.playhead, 60);
        key(&ctx, &mut app, Key::ArrowUp, none);
        assert_eq!(app.playhead, 0);
        // A held Down jumps once, not once per repeat.
        hold(&mut app, Key::ArrowDown, 3);
        assert_eq!(app.playhead, 60);
        key(&ctx, &mut app, Key::ArrowDown, none);
        assert_eq!(app.playhead, 90);
        key(&ctx, &mut app, Key::ArrowDown, none);
        assert_eq!(app.playhead, 150);
        key(&ctx, &mut app, Key::ArrowUp, command);
        assert_eq!(app.playhead, 0);
        key(&ctx, &mut app, Key::ArrowDown, command);
        assert_eq!(app.playhead, 150);
        // Jumping keeps playback going.
        at(&mut app, 10);
        app.playing = true;
        key(&ctx, &mut app, Key::ArrowDown, none);
        assert_eq!(app.playhead, 60);
        assert!(app.playing);
        // F holds the frame under the playhead for 1.5 s and selects the still; one undo removes it.
        at(&mut app, 40);
        let before = app.project.clone();
        key(&ctx, &mut app, Key::F, none);
        assert_eq!(app.project.clips.len(), before.clips.len() + 2);
        assert_eq!(app.project.duration(), before.duration() + model::STILL);
        let still = &app.project.clips[1];
        assert!(still.still && still.source_in == 40);
        assert_eq!(app.selection.primary, Some(still.id));
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);
    }
    #[test]
    fn audio_automation_gestures_leave_the_edit_and_limiter_intact() {
        let ctx = egui::Context::default();
        let mut app = app();
        reset_view(&ctx, &mut app);
        let (track, video) = ctx.data(|d| {
            d.get_temp::<(Rect, Rect)>(egui::Id::new("test-track"))
                .unwrap()
        });
        let audio = Rect::from_min_max(Pos2::new(track.left(), video.bottom() + 3.), track.max);
        let y = audio.top() + 2. + (audio.height() - 4.) / 6.;
        let zoom = app.zoom;
        let at = |t: Tick| Pos2::new(track.center().x + t as f32 / 30. * zoom, y);
        let clip_state = app.project.clips.clone();
        let range = egui::Modifiers {
            command: true,
            alt: true,
            ..Default::default()
        };
        drag(&ctx, &mut app, at(48), at(12), range);
        assert_eq!(app.project.tracks.curves[0].0, vec![(12, 0.), (48, 0.)]);
        assert!(app.layers.automation);
        drag(
            &ctx,
            &mut app,
            at(30),
            at(30) + Vec2::new(0., 6.),
            Default::default(),
        );
        // Dragging the line between two points keeps them and carves a valley: two new
        // points, a sixth of the way in, follow the pointer down.
        let points = app.project.tracks.curves[0].0.clone();
        assert_eq!(points.len(), 4, "{points:?}");
        assert_eq!((points[0], points[3]), ((12, 0.), (48, 0.)));
        assert_eq!((points[1].0, points[2].0), (18, 42));
        assert!(points[1].1 < -1. && points[1].1 == points[2].1);
        // Dragging the valley's floor moves the floor, without carving another valley.
        drag(
            &ctx,
            &mut app,
            at(30) + Vec2::new(0., 6.),
            at(30) + Vec2::new(0., 12.),
            Default::default(),
        );
        let deeper = app.project.tracks.curves[0].0.clone();
        assert_eq!(deeper.len(), 4);
        assert!(deeper[1].1 < points[1].1 && deeper[1].1 == deeper[2].1);
        assert_eq!((deeper[0], deeper[3]), ((12, 0.), (48, 0.)));
        app.history(false);
        app.history(false);
        // ⇧-drag moves both points of the line together, as before.
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        drag(&ctx, &mut app, at(30), at(30) + Vec2::new(0., 6.), shift);
        let points = &app.project.tracks.curves[0].0;
        assert_eq!(points.len(), 2);
        assert!(points[0].1 < -1.);
        assert_eq!(points[0].1, points[1].1);
        app.history(false);
        drag(
            &ctx,
            &mut app,
            at(12),
            at(15) + Vec2::new(0., 3.),
            Default::default(),
        );
        assert_eq!(app.project.tracks.curves[0].0[0].0, 15);
        assert!(app.project.tracks.curves[0].0[0].1 < 0.);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at(28))]);
        key(&ctx, &mut app, Key::H, Default::default());
        assert_eq!(app.project.tracks.curves[0].0[1].0, 28);
        key(&ctx, &mut app, Key::A, Default::default());
        assert!(!app.layers.automation);
        assert_eq!(app.project.clips, clip_state);
    }
    #[test]
    fn wider_trim_target_keeps_the_arrow_cursor() {
        let ctx = egui::Context::default();
        let mut app = app();
        frame(&ctx, &mut app, vec![]);
        let (track, video) = ctx.data(|d| {
            d.get_temp::<(Rect, Rect)>(egui::Id::new("test-track"))
                .unwrap()
        });
        let center = track.center().x;
        let pos = Pos2::new(center + 22.0, video.bottom() - 20.0);
        assert_eq!(
            corner_at(&app.project, pos, track, video, center, 0.0, app.zoom),
            Some((app.project.clips[0].id, true))
        );
        assert_eq!(
            corner_at(
                &app.project,
                Pos2::new(center + 30.0, video.bottom() - 20.0),
                track,
                video,
                center,
                0.0,
                app.zoom
            ),
            None
        );
        for events in [
            vec![egui::Event::PointerMoved(pos)],
            vec![mouse(pos, true, Default::default())],
            vec![egui::Event::PointerMoved(pos + Vec2::new(30.0, 0.0))],
        ] {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.timeline(ctx),
            );
            assert_eq!(
                output.platform_output.cursor_icon,
                egui::CursorIcon::Default
            );
        }
        assert!(app.gesture.unwrap().edge.is_some());
        app.cancel_gesture();
    }
    #[test]
    fn transition_slider_batches_changes_and_undo_restores_the_neighbor() {
        use minicut::transitions::{self, Kind};
        let ctx = egui::Context::default();
        let mut app = app();
        let ids = app.project.clips.iter().map(|c| c.id).collect();
        transitions::apply(&mut app.project, &ids, Kind::Crossfade, 12);
        app.selection
            .replace(app.project.clips[1..].iter().map(|c| c.id));
        app.inspector_tab = Some(false);
        app.video_tab = VideoTab::Transitions;
        let before = app.project.clone();
        let draw = |app: &mut MiniCut, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.inspector(ctx),
            );
        };
        draw(&mut app, vec![]);
        let rect = ctx.data(|d| {
            d.get_temp::<Rect>(egui::Id::new("test-control-Fade in · s"))
                .unwrap()
        });
        let from = rect.center();
        let to = Pos2::new(rect.right() - 6.0, from.y);
        let none = egui::Modifiers::default();
        draw(
            &mut app,
            vec![egui::Event::PointerMoved(from), mouse(from, true, none)],
        );
        draw(&mut app, vec![egui::Event::PointerMoved(to)]);
        draw(&mut app, vec![mouse(to, false, none)]);
        assert!(app.project.clips[1].transitions.fade_in > 0);
        assert_eq!(
            app.project.clips[1].transitions.fade_in,
            app.project.clips[2].transitions.fade_in
        );
        assert_eq!(app.project.clips[0].transitions.crossfade, 0);
        assert_eq!(app.project.clips[1].transitions.crossfade, 0);
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);
        assert!(!app.history.can_undo());
    }
    #[test]
    fn speed_slider_and_text_tabs_work_in_the_panels() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.selection.set(Some(app.project.clips[0].id));
        app.inspector_tab = Some(false);
        app.video_tab = VideoTab::Transform;
        let before = app.project.clone();
        let none = egui::Modifiers::default();
        let run = |app: &mut MiniCut, events, text: bool| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    if text {
                        app.text_inspector(ctx)
                    } else {
                        app.inspector(ctx)
                    }
                },
            );
        };
        let slide = |app: &mut MiniCut, label: &str, text: bool| {
            run(app, vec![], text);
            let rect = ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::new(format!("test-control-{label}"))))
                .unwrap_or_else(|| panic!("no {label}"));
            let (from, to) = (
                rect.center(),
                Pos2::new(rect.right() - 2.0, rect.center().y),
            );
            run(
                app,
                vec![egui::Event::PointerMoved(from), mouse(from, true, none)],
                text,
            );
            run(app, vec![egui::Event::PointerMoved(to)], text);
            run(app, vec![mouse(to, false, none)], text);
            run(app, vec![], text);
        };
        // All the way right: 4×, so 60 ticks of footage take 15.
        slide(&mut app, "Speed ×", false);
        assert_eq!(app.project.clips[0].effects.speed, 4.0);
        assert_eq!(app.project.clips[0].duration, 15);
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);

        // A title: the Timing tab holds the fades, the Style tab the opacity.
        let id = app.project.alloc_id();
        app.project.tracks.items.push(minicut::tracks::Item {
            id,
            kind: minicut::tracks::Kind::Text,
            start: 0,
            duration: 90,
            source_in: 0,
            media: None,
            text: "Title".into(),
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
        });
        app.selection.set(None);
        app.layers.text_selected = Some(id);
        app.layers.text_panel = true;
        let tab = |app: &mut MiniCut, name: &str| {
            run(app, vec![], true);
            let rect = ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::new(format!("test-text-tab-{name}"))))
                .unwrap();
            let c = rect.center();
            run(
                app,
                vec![egui::Event::PointerMoved(c), mouse(c, true, none)],
                true,
            );
            run(app, vec![mouse(c, false, none)], true);
        };
        tab(&mut app, "Timing");
        assert_eq!(app.layers.text_tab, text::TextTab::Timing);
        slide(&mut app, "Fade in · s", true);
        let title = |app: &MiniCut| app.project.tracks.items.last().unwrap().typography.clone();
        assert!(title(&app).fade_in > 60, "{}", title(&app).fade_in);
        assert_eq!(app.project.version, 16);
        // With a second title selected too, the look goes to both; the words stay each's own.
        let other = app.project.alloc_id();
        app.project.tracks.items.insert(
            0,
            minicut::tracks::Item {
                id: other,
                kind: minicut::tracks::Kind::Text,
                start: 100,
                duration: 30,
                source_in: 0,
                media: None,
                text: "Second".into(),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            },
        );
        app.layers.selected = Some(id);
        app.layers.group = HashSet::from([id, other]);
        tab(&mut app, "Layout");
        slide(&mut app, "Line height", true);
        assert_eq!(title(&app).line_height, 2.5);
        assert_eq!(app.project.version, 17);
        let second = &app.project.tracks.items[0];
        assert_eq!(
            (second.typography.line_height, second.text.as_str()),
            (2.5, "Second")
        );
        assert_eq!(second.typography.fade_in, 0);
        // One undo puts both back.
        assert!(app.history.undo(&mut app.project));
        assert_eq!(
            title(&app).line_height,
            minicut::tracks::DEFAULT_LINE_HEIGHT
        );
        assert_eq!(
            app.project.tracks.items[0].typography.line_height,
            minicut::tracks::DEFAULT_LINE_HEIGHT
        );
        tab(&mut app, "Style");
        assert_eq!(app.layers.text_tab, text::TextTab::Style);
        assert!(ctx
            .data(|d| d.get_temp::<Rect>(egui::Id::new("test-control-Opacity %")))
            .is_some());
    }
    #[test]
    fn inspector_changes_multiple_selected_clips_and_undoes_as_one_edit() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.project.media[0].has_audio = true;
        app.project.clips[0].effects.volume_db = -12.0;
        app.project.clips[1].effects.volume_db = -6.0;
        app.project.clips[0].effects.contrast = 0.8;
        app.project.clips[1].effects.contrast = 1.3;
        app.selection
            .replace(app.project.clips[..2].iter().map(|c| c.id));
        app.inspector_tab = Some(true);
        let before = app.project.clone();
        let draw = |app: &mut MiniCut, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.inspector(ctx),
            );
        };
        draw(&mut app, vec![]);
        let rect = ctx.data(|d| {
            d.get_temp::<Rect>(egui::Id::new("test-control-Volume · dB"))
                .unwrap()
        });
        let from = rect.center();
        let to = Pos2::new(rect.right() - 4.0, rect.center().y);
        let none = egui::Modifiers::default();
        draw(
            &mut app,
            vec![egui::Event::PointerMoved(from), mouse(from, true, none)],
        );
        draw(&mut app, vec![egui::Event::PointerMoved(to)]);
        draw(&mut app, vec![mouse(to, false, none)]);
        assert_eq!(
            app.project.clips[0].effects.volume_db,
            app.project.clips[1].effects.volume_db
        );
        assert_ne!(app.project.clips[0].effects.volume_db, -12.0);
        assert_eq!(app.project.clips[0].effects.contrast, 0.8);
        assert_eq!(app.project.clips[1].effects.contrast, 1.3);
        assert_eq!(app.project.clips[2], before.clips[2]);
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);
        assert!(!app.history.can_undo());
        app.inspector_tab = Some(false);
        draw(&mut app, vec![]);
        let rect = ctx.data(|d| {
            d.get_temp::<Rect>(egui::Id::new("test-control-Brightness"))
                .unwrap()
        });
        let pos = Pos2::new(rect.right() - 6.0, rect.center().y);
        draw(
            &mut app,
            vec![egui::Event::PointerMoved(pos), mouse(pos, true, none)],
        );
        draw(&mut app, vec![mouse(pos, false, none)]);
        assert!(app.project.clips[0].effects.brightness > 0.0);
        assert_eq!(
            app.project.clips[0].effects.brightness,
            app.project.clips[1].effects.brightness
        );
        assert_eq!(app.project.clips[1].effects.volume_db, -6.0);
        assert_eq!(app.project.clips[2], before.clips[2]);
        // Only a double-click on the icon resets; the number does not.
        let double = |app: &mut MiniCut, at: Pos2| {
            // Half a second apart from earlier clicks, so these two count as a double-click.
            for _ in 0..30 {
                draw(app, vec![]);
            }
            for _ in 0..2 {
                draw(
                    app,
                    vec![egui::Event::PointerMoved(at), mouse(at, true, none)],
                );
                draw(app, vec![mouse(at, false, none)]);
            }
            for _ in 0..3 {
                draw(app, vec![]);
            }
        };
        let set = |app: &mut MiniCut| {
            app.project.clips[0].effects.brightness = 0.25;
            app.project.clips[1].effects.brightness = 0.25;
        };
        set(&mut app);
        draw(&mut app, vec![]);
        let number = ctx
            .data(|d| {
                d.get_temp::<Rect>(egui::Id::new("test-number-Brightness"))
                    .unwrap()
            })
            .center();
        double(&mut app, number);
        assert_eq!(app.project.clips[1].effects.brightness, 0.25, "number");
        // While the number is still being typed in, double-click the icon: it wins.
        set(&mut app);
        draw(&mut app, vec![]);
        let icon = ctx
            .data(|d| {
                d.get_temp::<Rect>(egui::Id::new("test-icon-Brightness"))
                    .unwrap()
            })
            .center();
        double(&mut app, icon);
        assert_eq!(app.project.clips[1].effects.brightness, 0.0, "icon");
    }
    #[test]
    fn image_panel_places_keys_and_removes_a_top_track_image() {
        use minicut::tracks::{Item, Key, Kind};
        let ctx = egui::Context::default();
        let mut app = app();
        // A 1:1 picture: an image (its proxy is image.png).
        let mut picture = app.project.media[0].clone();
        picture.id = 50;
        picture.proxy = "cache/x/image.png".into();
        (picture.width, picture.height) = (400, 400);
        picture.duration = model::MAX_STILL;
        app.project.media.push(picture);
        app.project.tracks.items.push(Item {
            id: 60,
            kind: Kind::Broll,
            start: 10,
            duration: 40,
            source_in: 0,
            media: Some(50),
            text: String::new(),
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
        });
        app.project.next_id = 70;
        app.playhead = 20;
        let draw = |app: &mut MiniCut, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.inspector(ctx),
            );
        };
        let none = egui::Modifiers::default();
        let click = |app: &mut MiniCut, id: &str| {
            draw(app, vec![]);
            let pos = ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::new(id)).unwrap())
                .center();
            draw(
                app,
                vec![egui::Event::PointerMoved(pos), mouse(pos, true, none)],
            );
            draw(app, vec![mouse(pos, false, none)]);
            draw(app, vec![egui::Event::PointerMoved(Pos2::ZERO)]);
        };
        // The strip's picture icon opens the panel on the image at the playhead.
        click(&mut app, "test-image-panel");
        assert!(app.layers.image_panel && app.inspector_tab.is_none());
        assert_eq!(app.image_item(), Some(0));
        let before = app.project.clone();
        // Top right: against the right and top edges, with a margin.
        click(&mut app, "test-image-place-2-0");
        let t = app.project.tracks.items[0].effects.transform;
        // In a 1280×720 frame the 720-high square's right edge is 36 (5%) from the frame's.
        assert!(
            (t.x - (1280.0 - 36.0 - 360.0 - 640.0) / 1280.0).abs() < 1e-4,
            "{t:?}"
        );
        // It fills the frame's height, so it cannot go against the top edge.
        assert_eq!(t.y, 0.0);
        click(&mut app, "test-image-key-White");
        assert_eq!(app.project.tracks.items[0].overlay.key, Key::White);
        // A removed background is format 18.
        assert_eq!(app.project.version, 18);
        // Each click is one undo step.
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project.tracks.items[0].overlay.key, Key::None);
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project.tracks.items, before.tracks.items);
        // Remove image takes it off the track.
        click(&mut app, "test-image-remove");
        assert!(app.project.tracks.items.is_empty());
        // Clicking the icon again closes the panel.
        click(&mut app, "test-image-panel");
        assert!(!app.layers.image_panel);
    }
    #[test]
    fn copied_style_pastes_one_tab_at_a_time_onto_the_selection() {
        use minicut::transitions::Kind;
        let ctx = egui::Context::default();
        let mut app = app();
        app.project.media[0].has_audio = true;
        let reference = app.project.clips[1].id;
        {
            let clip = &mut app.project.clips[1];
            clip.effects.brightness = 0.3;
            clip.effects.volume_db = -5.0;
            clip.effects.grading.wheels[0].saturation = 0.4;
        }
        minicut::transitions::apply(
            &mut app.project,
            &HashSet::from([reference]),
            Kind::Crossfade,
            10,
        );
        let draw = |app: &mut MiniCut, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.inspector(ctx),
            );
        };
        let none = egui::Modifiers::default();
        let click = |app: &mut MiniCut, id: &str| {
            draw(app, vec![]);
            let pos = ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::new(id)).unwrap())
                .center();
            draw(
                app,
                vec![egui::Event::PointerMoved(pos), mouse(pos, true, none)],
            );
            draw(app, vec![mouse(pos, false, none)]);
        };
        app.inspector_tab = Some(false);
        // Nothing copied yet: Paste does nothing.
        let (first, last) = (app.project.clips[0].id, app.project.clips[2].id);
        app.selection.set(Some(first));
        let before = app.project.clone();
        click(&mut app, "test-paste-style");
        assert_eq!(app.project, before);
        app.selection.set(Some(reference));
        click(&mut app, "test-copy-style");
        assert_eq!(app.project, before);
        // Video → Adjust onto two other clips: picture adjustments only, one undo step.
        app.selection.set(Some(first));
        app.selection.toggle(last);
        click(&mut app, "test-paste-style");
        for i in [0, 2] {
            let c = &app.project.clips[i];
            assert_eq!(c.effects.brightness, 0.3);
            assert_eq!(c.effects.grading.wheels[0].saturation, 0.0);
            assert_eq!(c.effects.volume_db, before.clips[i].effects.volume_db);
        }
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);
        assert!(!app.history.can_undo());
        // The same copy pastes another tab: Color, then the sound in Audio → Adjust.
        app.video_tab = VideoTab::Color;
        click(&mut app, "test-paste-style");
        assert_eq!(
            app.project.clips[0].effects.grading.wheels[0].saturation,
            0.4
        );
        assert_eq!(
            app.project.clips[0].effects.brightness,
            before.clips[0].effects.brightness
        );
        app.inspector_tab = Some(true);
        click(&mut app, "test-paste-style");
        assert_eq!(app.project.clips[2].effects.volume_db, -5.0);
        // Transitions: the crossfade, on clips that have a next clip.
        app.inspector_tab = Some(false);
        app.video_tab = VideoTab::Transitions;
        click(&mut app, "test-paste-style");
        assert_eq!(app.project.clips[0].transitions.crossfade, 10);
        assert_eq!(app.project.clips[2].transitions.crossfade, 0);
    }
    #[test]
    fn apply_to_all_copies_only_the_current_tab_and_undoes_as_one_step() {
        use minicut::transitions::Kind;
        let ctx = egui::Context::default();
        let mut app = app();
        app.project.media[0].has_audio = true;
        let reference = app.project.clips[1].id;
        {
            let clip = &mut app.project.clips[1];
            clip.effects.brightness = 0.3;
            clip.effects.contrast = 1.2;
            clip.effects.volume_db = -5.0;
            clip.effects.grading.wheels[0].saturation = 0.4;
        }
        app.project.clips[2].effects.grading.preset = 3;
        minicut::transitions::apply(
            &mut app.project,
            &HashSet::from([reference]),
            Kind::Crossfade,
            10,
        );
        minicut::transitions::apply(
            &mut app.project,
            &HashSet::from([reference]),
            Kind::AudioFadeIn,
            12,
        );
        app.selection.set(Some(reference));
        let draw = |app: &mut MiniCut, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.inspector(ctx),
            );
        };
        let none = egui::Modifiers::default();
        let click = |app: &mut MiniCut, id: &str| {
            draw(app, vec![]);
            let pos = ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::new(id)).unwrap())
                .center();
            draw(
                app,
                vec![egui::Event::PointerMoved(pos), mouse(pos, true, none)],
            );
            draw(app, vec![mouse(pos, false, none)]);
        };
        // Video → Adjust: picture adjustments only.
        app.inspector_tab = Some(false);
        let before = app.project.clone();
        click(&mut app, "test-apply-all");
        for c in &app.project.clips {
            assert_eq!((c.effects.brightness, c.effects.contrast), (0.3, 1.2));
        }
        assert_eq!(
            app.project.clips[0].effects.volume_db,
            before.clips[0].effects.volume_db
        );
        assert_eq!(app.project.clips[2].effects.grading.preset, 3);
        assert_eq!(
            app.project.clips[0].effects.grading.wheels[0].saturation,
            0.0
        );
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);
        assert!(!app.history.can_undo());
        // Video → Transitions: the crossfade goes to every join that has a next clip.
        app.video_tab = VideoTab::Transitions;
        click(&mut app, "test-apply-all");
        let n = app.project.clips.len();
        for (i, c) in app.project.clips.iter().enumerate() {
            assert_eq!(c.transitions.crossfade, if i + 1 < n { 10 } else { 0 });
            assert_eq!(
                c.transitions.audio_fade_in,
                before.clips[i].transitions.audio_fade_in
            );
        }
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project, before);
        // Audio → Fades: sound fades only; then Reset clears them on the selection only.
        app.inspector_tab = Some(true);
        app.audio_tab = AudioTab::Fades;
        click(&mut app, "test-apply-all");
        assert!(app
            .project
            .clips
            .iter()
            .all(|c| c.transitions.audio_fade_in == 12));
        assert_eq!(
            app.project.clips[0].transitions.crossfade,
            before.clips[0].transitions.crossfade
        );
        app.selection.set(Some(reference));
        click(&mut app, "test-reset");
        assert_eq!(app.project.clips[1].transitions.audio_fade_in, 0);
        assert_eq!(app.project.clips[0].transitions.audio_fade_in, 12);
        assert_eq!(app.project.clips[1].transitions.crossfade, 10);
        // Audio → Dynamics: each light turns its section on or off with one click, and stays.
        app.audio_tab = AudioTab::Dynamics;
        for (id, get) in [
            (
                "test-light-compressor",
                (|e: &Effects| e.compressor) as fn(&Effects) -> bool,
            ),
            ("test-light-normalize", |e: &Effects| e.normalize),
            ("test-light-limiter", |e: &Effects| e.limiter),
        ] {
            let was = get(&app.project.clips[1].effects);
            click(&mut app, id);
            for _ in 0..3 {
                draw(&mut app, vec![]);
            }
            assert_eq!(get(&app.project.clips[1].effects), !was, "{id}");
            click(&mut app, id);
            draw(&mut app, vec![]);
            assert_eq!(get(&app.project.clips[1].effects), was, "{id}");
        }
        // Audio → EQ: the light turns the EQ off and on, keeping its points.
        app.audio_tab = AudioTab::Equalizer;
        app.project.clips[1].effects.equalizer = (minicut::equalizer::PRESETS[1].build)();
        let points = app.project.clips[1].effects.equalizer.clone();
        click(&mut app, "test-light-eq");
        draw(&mut app, vec![]);
        assert!(!app.project.clips[1].effects.eq_on);
        assert_eq!(app.project.clips[1].effects.audio_filter(), "anull");
        click(&mut app, "test-light-eq");
        assert!(app.project.clips[1].effects.eq_on);
        assert_eq!(app.project.clips[1].effects.equalizer, points);
        assert!(app.project.clips[1]
            .effects
            .audio_filter()
            .starts_with("firequalizer"));
        // Audio → Adjust Reset leaves the equalizer and the picture alone.
        app.audio_tab = AudioTab::Adjust;
        click(&mut app, "test-reset");
        assert_eq!(app.project.clips[1].effects.volume_db, 0.0);
        assert_eq!(app.project.clips[1].effects.equalizer, points);
        assert_eq!(app.project.clips[1].effects.brightness, 0.3);
    }
    #[test]
    fn undo_and_redo_keep_the_selection() {
        let ctx = egui::Context::default();
        let mut app = app();
        let command = egui::Modifiers::COMMAND;
        let shift_command = egui::Modifiers {
            shift: true,
            ..command
        };
        // An effect edit on the second clip: undo and redo keep it selected.
        let id = app.project.clips[1].id;
        app.selection.set(Some(id));
        let before = app.project.clone();
        app.project.clips[1].effects.brightness = 0.3;
        app.changed(before);
        key(&ctx, &mut app, Key::Z, command);
        assert_eq!(app.project.clips[1].effects.brightness, 0.0);
        assert_eq!(app.selection.primary, Some(id));
        key(&ctx, &mut app, Key::Z, shift_command);
        assert_eq!(app.project.clips[1].effects.brightness, 0.3);
        assert_eq!(app.selection.primary, Some(id));
        // Several selected clips stay selected.
        let ids: HashSet<u64> = app.project.clips.iter().map(|c| c.id).collect();
        app.selection.replace(ids.iter().copied());
        key(&ctx, &mut app, Key::Z, command);
        assert_eq!(app.selection.ids, ids);
        // Undoing a split removes the selected right half: the clip under the playhead is selected.
        app.playhead = 20;
        key(&ctx, &mut app, Key::S, egui::Modifiers::default());
        let right = app.selection.primary.unwrap();
        assert_ne!(right, app.project.clips[0].id);
        key(&ctx, &mut app, Key::Z, command);
        assert_eq!(app.selection.primary, Some(app.project.clips[0].id));
    }
    #[test]
    fn the_title_bar_renames_the_project_as_one_undo_step() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.project.name = "28 Nov 2026 10.00".into();
        let draw = |app: &mut MiniCut, events: Vec<egui::Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.title_bar(ctx);
                    app.shortcuts(ctx);
                },
            );
        };
        let none = egui::Modifiers::default();
        draw(&mut app, vec![]);
        let name = ctx
            .data(|d| {
                d.get_temp::<Rect>(egui::Id::new("test-project-name"))
                    .unwrap()
            })
            .center();
        draw(
            &mut app,
            vec![egui::Event::PointerMoved(name), mouse(name, true, none)],
        );
        draw(&mut app, vec![mouse(name, false, none)]);
        draw(&mut app, vec![]);
        assert!(app.renaming.is_some());
        // Typing replaces the whole (selected) name; a space or S does not trigger shortcuts.
        let clips = app.project.clips.len();
        draw(&mut app, vec![egui::Event::Text("Wind test".into())]);
        draw(
            &mut app,
            vec![
                egui::Event::Key {
                    key: Key::S,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: none,
                },
                egui::Event::Text("s".into()),
            ],
        );
        draw(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: none,
            }],
        );
        draw(&mut app, vec![]);
        assert_eq!(app.project.name, "Wind tests");
        assert!(app.renaming.is_none());
        assert_eq!(app.project.clips.len(), clips);
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project.name, "28 Nov 2026 10.00");
        // Escape keeps the old name.
        draw(&mut app, vec![]);
        for _ in 0..30 {
            draw(&mut app, vec![]);
        }
        draw(
            &mut app,
            vec![egui::Event::PointerMoved(name), mouse(name, true, none)],
        );
        draw(&mut app, vec![mouse(name, false, none)]);
        draw(&mut app, vec![egui::Event::Text("x".into())]);
        draw(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: none,
            }],
        );
        draw(&mut app, vec![]);
        assert_eq!(app.project.name, "28 Nov 2026 10.00");
    }
    #[test]
    fn the_app_icon_opens_a_control_pad() {
        let ctx = egui::Context::default();
        let mut app = app();
        let draw = |app: &mut MiniCut, events: Vec<egui::Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    // The preview sits under the pad: clicks on the pad must not reach it.
                    app.inspector(ctx);
                    app.monitor(ctx);
                },
            );
        };
        let none = egui::Modifiers::default();
        let click = |app: &mut MiniCut, id: &str| {
            draw(app, vec![]);
            let at = ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::new(id)).unwrap())
                .center();
            draw(
                app,
                vec![egui::Event::PointerMoved(at), mouse(at, true, none)],
            );
            draw(app, vec![mouse(at, false, none)]);
        };
        // The frame shape button opens its menu; a shape applies, closes it and undoes.
        click(&mut app, "test-aspect-button");
        assert!(app.aspect_menu);
        click(&mut app, "test-aspect-9:16");
        assert!(!app.aspect_menu);
        assert_eq!(app.project.aspect, Aspect::Vertical);
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project.aspect, Aspect::Free);
        click(&mut app, "test-aspect-button");
        click(&mut app, "test-aspect-Original");
        assert!(!app.aspect_menu);
        assert_eq!(app.project.aspect, Aspect::Free);
        assert!(
            !app.history.can_undo(),
            "Original on an Original project changes nothing"
        );
        let before = app.project.clone();
        app.project.clips[0].effects.brightness = 0.3;
        app.changed(before.clone());
        click(&mut app, "test-app-button");
        assert!(app.pad);
        // Undo keeps the pad open; Shortcuts closes it.
        click(&mut app, "test-pad-Undo");
        assert_eq!(app.project, before);
        assert!(app.pad);
        click(&mut app, "test-pad-Shortcuts");
        assert!(app.help && !app.pad);
        assert!(!app.playing, "a pad click reached the preview");
        // Press and release delivered together (as some input sources do) work too.
        app.help = false;
        click(&mut app, "test-app-button");
        assert!(app.pad);
        draw(&mut app, vec![]);
        let at = ctx
            .data(|d| {
                d.get_temp::<Rect>(egui::Id::new("test-pad-Shortcuts"))
                    .unwrap()
            })
            .center();
        draw(
            &mut app,
            vec![
                egui::Event::PointerMoved(at),
                mouse(at, true, none),
                mouse(at, false, none),
            ],
        );
        draw(&mut app, vec![]);
        assert!(app.help && !app.pad && !app.playing, "one-frame click");
        // A click elsewhere closes it too.
        click(&mut app, "test-app-button");
        assert!(app.pad);
        let away = Pos2::new(20.0, 400.0);
        draw(
            &mut app,
            vec![egui::Event::PointerMoved(away), mouse(away, true, none)],
        );
        draw(&mut app, vec![mouse(away, false, none)]);
        assert!(!app.pad);
    }
    #[test]
    fn home_lists_recent_projects_and_opens_or_starts_one() {
        let scratch =
            minicut::jobs::Scratch::new(&std::env::temp_dir(), "minicut-home-test").unwrap();
        std::env::set_var("MINICUT_DATA_DIR", scratch.0.join("support"));
        let ctx = egui::Context::default();
        let mut app = app();
        app.project.name = "Open one".into();
        // A saved project appears on Home after it was saved.
        let mut other = app.project.clone();
        other.name = "Saved one".into();
        let file = scratch.0.join("saved.minicut");
        media::save_project(&other, &file).unwrap();
        remember(&file);
        let draw = |app: &mut MiniCut, events: Vec<egui::Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.update_for_test(ctx),
            );
        };
        let none = egui::Modifiers::default();
        let click = |app: &mut MiniCut, id: &str| {
            draw(app, vec![]);
            let at = ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::new(id)).unwrap())
                .center();
            draw(
                app,
                vec![egui::Event::PointerMoved(at), mouse(at, true, none)],
            );
            draw(app, vec![mouse(at, false, none)]);
        };
        app.go_home(&ctx);
        let names: Vec<_> = app.home.iter().flatten().map(|c| c.name.clone()).collect();
        assert_eq!(names, ["Open one", "Saved one"]);
        // The current card returns to editing; Escape does too.
        click(&mut app, "test-home-0");
        assert!(app.home.is_none() && app.project.name == "Open one");
        app.go_home(&ctx);
        draw(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: none,
            }],
        );
        assert!(app.home.is_none());
        // A project card opens that project.
        app.go_home(&ctx);
        click(&mut app, "test-home-1");
        assert!(app.home.is_none());
        assert_eq!(app.project.name, "Saved one");
        assert_eq!(
            app.project_path.as_deref(),
            Some(file.canonicalize().unwrap().as_path())
        );
        // New project starts an empty one named after today.
        app.go_home(&ctx);
        click(&mut app, "test-home-new");
        assert!(app.home.is_none() && app.project.clips.is_empty());
        assert!(app.project.name.contains("20"));
        // The new project has its own file, and the one it replaced stays on Home.
        let fresh = app.project_path.clone().expect("new project has a file");
        assert!(projects::is_managed(&fresh) && fresh.exists());
        app.go_home(&ctx);
        let names: Vec<_> = app.home.iter().flatten().map(|c| c.name.clone()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&"Saved one".to_string()));
        // ⋯ → Duplicate copies the current project.
        let menu = |app: &mut MiniCut, card: usize, item: &str| {
            click(app, &format!("test-home-dots-{card}"));
            click(app, &format!("test-menu-{item}"));
        };
        let current_name = app.project.name.clone();
        menu(&mut app, 0, "Duplicate");
        let names: Vec<_> = app.home.iter().flatten().map(|c| c.name.clone()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.contains(&format!("{current_name} copy")), "{names:?}");
        // ⋯ → Rename the current project in place; its file follows the name.
        menu(&mut app, 0, "Rename");
        draw(&mut app, vec![]);
        draw(
            &mut app,
            vec![egui::Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
        );
        draw(&mut app, vec![egui::Event::Text("Trip".into())]);
        draw(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: none,
            }],
        );
        draw(&mut app, vec![]);
        assert_eq!(app.project.name, "Trip");
        assert!(app.home.is_some(), "renaming stays on Home");
        let renamed = app.project_path.clone().unwrap();
        assert_eq!(renamed.file_name().unwrap(), "Trip.minicut");
        assert!(renamed.exists() && !fresh.exists());
        assert_eq!(media::load_project(&renamed).unwrap().name, "Trip");
        // ⋯ → Delete… asks, then moves the open project to the Trash and opens the next.
        std::env::set_var("MINICUT_TRASH_DIR", scratch.0.join("trash"));
        menu(&mut app, 0, "Delete…");
        assert!(app.home_ui.delete.is_some());
        // The dialog takes a frame to size itself before it takes clicks.
        draw(&mut app, vec![]);
        click(&mut app, "test-home-trash");
        assert!(
            !renamed.exists() && scratch.0.join("trash/Trip.minicut").exists(),
            "{:?} {:?}",
            app.message,
            app.home_ui.delete
        );
        let names: Vec<_> = app.home.iter().flatten().map(|c| c.name.clone()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!names.contains(&"Trip".to_string()));
        assert_ne!(app.project.name, "Trip");
        std::env::remove_var("MINICUT_TRASH_DIR");
        std::env::remove_var("MINICUT_DATA_DIR");
    }
    #[test]
    fn library_items_are_added_from_the_menu_or_dragged_to_the_timeline() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.playhead = 0;
        let draw = |app: &mut MiniCut, events: Vec<egui::Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.timeline(ctx);
                    app.media_panel(ctx);
                },
            );
        };
        let none = egui::Modifiers::default();
        let rect = |id: &str| ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(id)).unwrap());
        let click = |app: &mut MiniCut, id: &str| {
            draw(app, vec![]);
            let at = rect(id).center();
            draw(
                app,
                vec![egui::Event::PointerMoved(at), mouse(at, true, none)],
            );
            draw(app, vec![mouse(at, false, none)]);
        };
        // Clicking an item selects it.
        click(&mut app, "test-media-1");
        assert_eq!(app.library.primary, Some(1));
        // ↘ → Main → At the beginning.
        let count = app.project.clips.len();
        click(&mut app, "test-add-1");
        click(&mut app, "test-place-Start");
        assert_eq!(app.project.clips.len(), count + 1);
        assert_eq!(
            (
                app.project.clips[0].duration,
                app.project.clips[0].source_in
            ),
            (90, 0)
        );
        // The new clip is selected on the timeline and the library lets go of the item.
        assert_eq!(app.selection.primary, Some(app.project.clips[0].id));
        assert!(app.library.ids.is_empty() && !app.library_focus);
        assert!(app.history.undo(&mut app.project));
        // Dragging the item onto the main track inserts it at the nearest cut (60).
        draw(&mut app, vec![]);
        let (track, video) = ctx.data(|d| {
            d.get_temp::<(Rect, Rect)>(egui::Id::new("test-track"))
                .unwrap()
        });
        let drop = Pos2::new(track.center().x + 64.0 / 30.0 * app.zoom, video.center().y);
        let card = rect("test-media-1").center();
        draw(
            &mut app,
            vec![egui::Event::PointerMoved(card), mouse(card, true, none)],
        );
        for step in 1..=6 {
            let p = card + (drop - card) * (step as f32 / 6.0);
            draw(&mut app, vec![egui::Event::PointerMoved(p)]);
        }
        assert_eq!(app.media_drag, Some(1));
        draw(&mut app, vec![mouse(drop, false, none)]);
        draw(&mut app, vec![]);
        assert!(app.media_drag.is_none());
        let shape: Vec<_> = app.project.clips.iter().map(|c| c.duration).collect();
        assert_eq!(shape, [60, 90, 30, 60]);
        // Delete now removes the dropped clip from the timeline, not the item from the library.
        assert!(app.library.ids.is_empty());
        assert_eq!(app.selection.primary, Some(app.project.clips[1].id));
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::Delete,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: none,
                }],
                ..Default::default()
            },
            |ctx| app.shortcuts(ctx),
        );
        assert_eq!(app.project.media.len(), 1);
        let shape: Vec<_> = app.project.clips.iter().map(|c| c.duration).collect();
        assert_eq!(shape, [60, 30, 60]);
        assert!(app.history.undo(&mut app.project));
        // On the top track, a taken spot puts the next item right after the one there.
        app.project.media[0].duration = 40;
        app.place_layer(minicut::tracks::Kind::Broll, 1, 10);
        app.place_layer(minicut::tracks::Kind::Broll, 1, 20);
        let spans: Vec<_> = app
            .project
            .tracks
            .items
            .iter()
            .map(|i| (i.start, i.duration))
            .collect();
        assert_eq!(spans, [(10, 40), (50, 40)]);
    }
    #[test]
    fn media_search_narrows_the_library_and_its_selection() {
        let ctx = egui::Context::default();
        let mut app = app();
        for (id, name) in [
            (2, "Beach sunset.mov"),
            (3, "beach drone.mp4"),
            (4, "Interview.mov"),
        ] {
            let mut m = app.project.media[0].clone();
            m.id = id;
            m.name = name.into();
            app.project.media.push(m);
        }
        app.project.next_id = 10;
        let draw = |app: &mut MiniCut, events: Vec<egui::Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.media_panel(ctx);
                    // What the panel leaves for the preview.
                    let left = ctx.available_rect().left();
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("test-media-left"), left));
                },
            );
        };
        let left = || ctx.data(|d| d.get_temp::<f32>(egui::Id::new("test-media-left")).unwrap());
        let shown = |app: &mut MiniCut| {
            ctx.data_mut(|d| {
                for id in 1..=4 {
                    d.remove::<Rect>(egui::Id::new(format!("test-media-{id}")));
                }
            });
            draw(app, vec![]);
            (1..=4)
                .filter(|id| {
                    ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(format!("test-media-{id}"))))
                        .is_some()
                })
                .collect::<Vec<u64>>()
        };
        assert_eq!(shown(&mut app), [1, 2, 3, 4]);
        let width = left();
        app.library.replace([2, 4]);
        // Typed into the field: words match anywhere in the name, in any case and order.
        let field = ctx.data(|d| {
            d.get_temp::<Rect>(egui::Id::new("test-media-search"))
                .unwrap()
        });
        let none = egui::Modifiers::default();
        draw(
            &mut app,
            vec![
                egui::Event::PointerMoved(field.center()),
                mouse(field.center(), true, none),
            ],
        );
        draw(&mut app, vec![mouse(field.center(), false, none)]);
        draw(&mut app, vec![egui::Event::Text("SUNSET bea".into())]);
        assert_eq!(app.library_search, "SUNSET bea");
        assert_eq!(shown(&mut app), [2]);
        // With the clear button beside the field, the panel keeps its width.
        assert_eq!(left(), width);
        // The hidden interview left the selection; the shown beach clip stays selected.
        assert_eq!(app.library.ids, HashSet::from([2]));
        app.library_search = "beach".into();
        assert_eq!(shown(&mut app), [2, 3]);
        app.library_search = "nothing like it".into();
        assert!(shown(&mut app).is_empty());
        app.library_search.clear();
        assert_eq!(shown(&mut app), [1, 2, 3, 4]);
    }
    #[test]
    fn library_items_are_box_selected_renamed_deleted_and_widened() {
        let ctx = egui::Context::default();
        let mut app = app();
        let mut second = app.project.media[0].clone();
        second.id = 50;
        second.name = "second.mov".into();
        app.project.media.push(second);
        let clips_before = app.project.clips.len();
        let time = std::cell::Cell::new(0.0);
        let held = std::cell::Cell::new(egui::Modifiers::default());
        let draw = |app: &mut MiniCut, events: Vec<egui::Event>| {
            time.set(time.get() + 0.05);
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    time: Some(time.get()),
                    modifiers: held.get(),
                    ..Default::default()
                },
                |ctx| {
                    app.shortcuts(ctx);
                    app.timeline(ctx);
                    app.media_panel(ctx);
                },
            );
        };
        let none = egui::Modifiers::default();
        let rect = |id: &str| ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(id)).unwrap());
        let click = |app: &mut MiniCut, at: Pos2, mods: egui::Modifiers| {
            held.set(mods);
            draw(
                app,
                vec![egui::Event::PointerMoved(at), mouse(at, true, mods)],
            );
            draw(app, vec![mouse(at, false, mods)]);
            held.set(egui::Modifiers::default());
            draw(app, vec![]);
        };
        let press = |app: &mut MiniCut, key: Key| {
            for pressed in [true, false] {
                draw(
                    app,
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::default(),
                    }],
                );
            }
        };
        draw(&mut app, vec![]);
        // Click, then ⌘-click adds the second item.
        click(&mut app, rect("test-media-1").center(), none);
        click(
            &mut app,
            rect("test-media-50").center(),
            egui::Modifiers::COMMAND,
        );
        assert_eq!(app.library.ids, HashSet::from([1, 50]));
        // A click on the empty space below clears; a box dragged from there takes both.
        let back = rect("test-library-back");
        let empty = Pos2::new(back.center().x, back.bottom() - 20.0);
        click(&mut app, empty, none);
        assert!(app.library.ids.is_empty());
        let corner = rect("test-media-1").left_top() + Vec2::new(4.0, 4.0);
        draw(
            &mut app,
            vec![egui::Event::PointerMoved(empty), mouse(empty, true, none)],
        );
        for step in 1..=6 {
            let p = empty + (corner - empty) * (step as f32 / 6.0);
            draw(&mut app, vec![egui::Event::PointerMoved(p)]);
        }
        assert_eq!(app.library.ids, HashSet::from([1, 50]));
        draw(&mut app, vec![mouse(corner, false, none)]);
        draw(&mut app, vec![]);
        assert!(app.library_marquee.is_none());
        assert_eq!(app.library.ids.len(), 2);
        // Delete removes both, with the clips made from them, in one undoable step.
        assert!(app.library_focus);
        press(&mut app, Key::Delete);
        assert!(app.project.media.is_empty());
        assert!(app.project.clips.is_empty());
        assert!(app
            .message
            .as_deref()
            .is_some_and(|m| m.contains("2 items")));
        assert!(app.history.undo(&mut app.project));
        assert_eq!(
            (app.project.media.len(), app.project.clips.len()),
            (2, clips_before)
        );
        // Return renames the one selected item; typing and Return commit the new name.
        draw(&mut app, vec![]);
        click(&mut app, rect("test-media-50").center(), none);
        press(&mut app, Key::Enter);
        assert_eq!(app.media_rename.as_ref().map(|r| r.0), Some(50));
        draw(&mut app, vec![]);
        // The name opens selected, so typing replaces it.
        draw(&mut app, vec![egui::Event::Text("Sunset".into())]);
        press(&mut app, Key::Enter);
        assert!(app.media_rename.is_none());
        assert_eq!(app.project.media(50).unwrap().name, "Sunset");
        assert!(app.history.undo(&mut app.project));
        assert_eq!(app.project.media(50).unwrap().name, "second.mov");
        // The button at the bottom right widens the library into a grid, side by side.
        let narrow = rect("test-media-1");
        assert!(rect("test-media-50").top() > narrow.bottom());
        click(&mut app, rect("test-media-expand").center(), none);
        assert!(app.media_expanded);
        for _ in 0..12 {
            draw(&mut app, vec![]);
        }
        let (a, b) = (rect("test-media-1"), rect("test-media-50"));
        assert_eq!(a.top(), b.top());
        assert!(b.left() > a.right());
        assert!(rect("test-media-expand").right() > narrow.right() + 200.0);
        click(&mut app, rect("test-media-expand").center(), none);
        assert!(!app.media_expanded);
        // The icon beside the title folds the library to a strip; the strip's icon opens it.
        click(&mut app, rect("test-media-toggle").center(), none);
        assert!(app.media_collapsed);
        let strip = rect("test-media-toggle");
        assert!(strip.right() < 48.0);
        click(&mut app, strip.center(), none);
        assert!(!app.media_collapsed);
        for _ in 0..12 {
            draw(&mut app, vec![]);
        }
        assert_eq!(rect("test-media-1"), narrow);
    }
    #[test]
    fn text_panel_stays_still_while_a_title_edge_crosses_the_playhead() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.project.tracks.items.push(minicut::tracks::Item {
            id: 80,
            kind: minicut::tracks::Kind::Text,
            start: 0,
            duration: 30,
            source_in: 0,
            media: None,
            text: "Title".into(),
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
        });
        app.project.next_id = 90;
        reset_view(&ctx, &mut app);
        app.layers.text_selected = Some(80);
        app.layers.selected = Some(80);
        app.layers.text_panel = true;
        let none = egui::Modifiers::default();
        // The text panel beside the timeline, as in the app.
        let draw = |app: &mut MiniCut, events: Vec<egui::Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.shortcuts(ctx);
                    app.text_inspector(ctx);
                    app.timeline(ctx);
                },
            );
            ctx.data(|d| d.get_temp::<bool>(egui::Id::new("test-reveal")).unwrap())
        };
        draw(&mut app, vec![]);
        let (rows, center, anchor) = ctx.data(|d| {
            d.get_temp::<([Rect; 3], f32, f64)>(egui::Id::new("test-rows"))
                .unwrap()
        });
        let zoom = app.zoom;
        let at = |t: f32| {
            Pos2::new(
                center + (t - anchor as f32) / 30.0 * zoom,
                rows[0].center().y,
            )
        };
        // The playhead (0) is on the title, so "Show in preview" is hidden.
        assert!(!draw(&mut app, vec![]));
        // Trim the start past the playhead: the panel keeps its layout during the drag.
        let (from, to) = (at(1.0), at(12.0));
        draw(&mut app, vec![egui::Event::PointerMoved(from)]);
        draw(&mut app, vec![mouse(from, true, none)]);
        for step in 1..=6 {
            let shown = draw(
                &mut app,
                vec![egui::Event::PointerMoved(
                    from + (to - from) * (step as f32 / 6.0),
                )],
            );
            assert!(!shown, "button appeared mid-drag at step {step}");
        }
        let start = app.project.tracks.items[0].start;
        assert!(start > 0, "the drag trimmed the start ({start})");
        draw(&mut app, vec![mouse(to, false, none)]);
        // Once released, the title no longer covers the playhead and the button returns.
        assert!(draw(&mut app, vec![]));
    }
    #[test]
    fn optional_track_items_select_move_trim_and_delete() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.project.media[0].has_audio = false;
        for (id, start) in [(70, 30), (71, 90)] {
            app.project.tracks.items.push(minicut::tracks::Item {
                id,
                kind: minicut::tracks::Kind::Broll,
                start,
                duration: 30,
                source_in: 10,
                media: Some(1),
                text: String::new(),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
        }
        app.project.next_id = 80;
        reset_view(&ctx, &mut app);
        let none = egui::Modifiers::default();
        let (rows, center, anchor) = ctx.data(|d| {
            d.get_temp::<([Rect; 3], f32, f64)>(egui::Id::new("test-rows"))
                .unwrap()
        });
        let zoom = app.zoom;
        // A real drag: press, move over a few frames, release.
        let slide = |app: &mut MiniCut, from: Pos2, to: Pos2| {
            frame(&ctx, app, vec![egui::Event::PointerMoved(from)]);
            frame(&ctx, app, vec![mouse(from, true, none)]);
            for step in 1..=5 {
                frame(
                    &ctx,
                    app,
                    vec![egui::Event::PointerMoved(
                        from + (to - from) * (step as f32 / 5.0),
                    )],
                );
            }
            frame(&ctx, app, vec![mouse(to, false, none)]);
            frame(&ctx, app, vec![]);
        };
        let at = |t: f32| {
            Pos2::new(
                center + (t - anchor as f32) / 30.0 * zoom,
                rows[1].center().y,
            )
        };
        let item = |app: &MiniCut| {
            app.project
                .tracks
                .items
                .iter()
                .find(|i| i.id == 70)
                .cloned()
                .unwrap()
        };
        // A click selects it and deselects the main track.
        let p = at(45.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        frame(&ctx, &mut app, vec![mouse(p, true, none)]);
        frame(&ctx, &mut app, vec![mouse(p, false, none)]);
        assert_eq!(app.layers.selected, Some(70));
        assert!(app.selection.ids.is_empty());
        // Dragging the body moves it; it stops at its neighbour (which starts at 90).
        slide(&mut app, at(45.0), at(55.0));
        assert_eq!(item(&app).start, 40);
        slide(&mut app, at(55.0), at(120.0));
        assert_eq!((item(&app).start, item(&app).duration), (60, 30));
        let neighbour = |app: &MiniCut| {
            app.project
                .tracks
                .items
                .iter()
                .find(|i| i.id == 71)
                .cloned()
                .unwrap()
        };
        // The item is at 60..90 (source from 10); its neighbour at 90..120; empty before it.
        // Dragging the left edge left fills the empty space first: only 10 earlier source
        // frames exist, so the edge stops at 50.
        slide(&mut app, at(60.0), at(30.0));
        assert_eq!(
            (item(&app).start, item(&app).duration, item(&app).source_in),
            (50, 40, 0)
        );
        assert_eq!(neighbour(&app).start, 90);
        // The right edge trims back.
        slide(&mut app, at(90.0), at(80.0));
        assert_eq!((item(&app).end(), neighbour(&app).start), (80, 90));
        // Extending the right edge into the neighbour pushes it forward.
        slide(&mut app, at(80.0), at(110.0));
        assert_eq!(
            (
                item(&app).end(),
                neighbour(&app).start,
                neighbour(&app).duration
            ),
            (110, 110, 30)
        );
        // Pushing stops when the last item reaches the main track's end (150).
        slide(&mut app, at(110.0), at(149.0));
        assert_eq!((item(&app).end(), neighbour(&app).end()), (120, 150));
        // Shortening leaves the pushed item where it is; undo goes back step by step.
        slide(&mut app, at(120.0), at(90.0));
        assert_eq!((item(&app).end(), neighbour(&app).start), (90, 120));
        assert!(app.history.undo(&mut app.project));
        assert!(app.history.undo(&mut app.project));
        assert_eq!((item(&app).end(), neighbour(&app).start), (110, 110));
        assert!(app.history.undo(&mut app.project));
        assert_eq!((item(&app).end(), neighbour(&app).start), (80, 90));
        // Dragging the left edge right trims from the start; the edge follows the pointer.
        slide(&mut app, at(50.0), at(60.0));
        assert_eq!(
            (item(&app).start, item(&app).duration, item(&app).source_in),
            (60, 20, 10)
        );
        // Titles: the left edge fills the 5-tick gap before it, then grows to the right and
        // pushes the next title.
        for (id, start, duration) in [(80, 0, 20), (81, 25, 20), (82, 50, 10)] {
            app.project.tracks.items.push(minicut::tracks::Item {
                id,
                kind: minicut::tracks::Kind::Text,
                start,
                duration,
                source_in: 0,
                media: None,
                text: "Title".into(),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
        }
        app.project.next_id = 90;
        frame(&ctx, &mut app, vec![]);
        let title = |app: &MiniCut, id: u64| {
            let i = app
                .project
                .tracks
                .items
                .iter()
                .find(|i| i.id == id)
                .unwrap();
            (i.start, i.end())
        };
        let text_at = |t: f32| {
            Pos2::new(
                center + (t - anchor as f32) / 30.0 * zoom,
                rows[0].center().y,
            )
        };
        slide(&mut app, text_at(25.0), text_at(5.0));
        assert_eq!(title(&app, 81), (20, 60));
        assert_eq!(title(&app, 82), (60, 70));
        // Delete removes only the selected item; undo brings it back.
        app.layers.selected = Some(70);
        key(&ctx, &mut app, Key::Delete, none);
        assert!(app.project.tracks.items.iter().all(|i| i.id != 70));
        assert_eq!(app.project.clips.len(), 3);
        assert!(app.history.undo(&mut app.project));
        assert!(app.project.tracks.items.iter().any(|i| i.id == 70));
        // D splits the selected item at the playhead; the main track stays as it is.
        let clips = app.project.clips.clone();
        app.layers.selected = Some(70);
        app.selection.set(None);
        let whole = item(&app);
        let half = whole.duration / 2;
        app.playhead = whole.start + half;
        key(&ctx, &mut app, Key::D, none);
        let mut parts: Vec<_> = app
            .project
            .tracks
            .items
            .iter()
            .filter(|i| i.kind == minicut::tracks::Kind::Broll && i.start < 90)
            .map(|i| (i.start, i.duration, i.source_in))
            .collect();
        parts.sort();
        assert_eq!(
            parts,
            [
                (whole.start, half, whole.source_in),
                (
                    whole.start + half,
                    whole.duration - half,
                    whole.source_in + half
                )
            ]
        );
        assert_eq!(app.project.clips, clips);
        assert!(app.history.undo(&mut app.project));
        assert_eq!(item(&app), whole);
    }
    #[test]
    fn every_shortcut_key_symbol_has_a_glyph() {
        let ctx = egui::Context::default();
        install_symbol_font(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut texts = Vec::new();
        for section in help::SECTIONS {
            texts.extend([section.name, section.intro]);
            texts.extend(section.tips.iter().copied());
            for (keys, action) in section.keys {
                texts.extend([*keys, *action]);
            }
        }
        for text in texts {
            let ok = ctx.fonts(|f| f.has_glyphs(&egui::FontId::proportional(14.0), text));
            assert!(ok, "{text} has characters the fonts cannot draw");
        }
    }
    #[test]
    fn selected_export_uses_its_own_size_rate_and_offline_state() {
        let ctx = egui::Context::default();
        let mut app = app();
        let scratch =
            minicut::jobs::Scratch::new(&std::env::temp_dir(), "minicut-selection-test").unwrap();
        let file = scratch.0.join("available.mov");
        std::fs::write(&file, b"probe falls back to cached metadata").unwrap();
        let mut media = app.project.media[0].clone();
        media.id = 10;
        media.original = file;
        media.width = 360;
        media.height = 640;
        media.source_rate = Some(minicut::rate::FrameRate { num: 25, den: 1 });
        app.project.media.push(media);
        app.project.clips[1].media_id = 10;
        app.selection.set(Some(app.project.clips[1].id));
        app.open_export();
        let window = app.export.as_mut().unwrap();
        window.settings.selection_only = true;
        assert_eq!(window.selection_source, (360, 640));
        assert_eq!(window.selection_rate.num, 25);
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.export_window(ctx));
        assert!(app.export.as_ref().unwrap().offline.is_empty());
        app.export.as_mut().unwrap().settings.selection_only = false;
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.export_window(ctx));
        assert!(!app.export.as_ref().unwrap().offline.is_empty());
    }
    #[test]
    fn export_window_renders_every_format_and_reports_offline_originals() {
        use minicut::export::Format;
        let ctx = egui::Context::default();
        let mut app = app();
        app.selection.set(None);
        app.open_export();
        let window = app.export.as_ref().unwrap();
        assert!(!window.settings.selection_only);
        assert!(!window.offline.is_empty());
        for format in [Format::Video, Format::Mp3, Format::Wav] {
            app.export.as_mut().unwrap().settings.format = format;
            let _ = ctx.run(egui::RawInput::default(), |ctx| app.export_window(ctx));
            assert!(app.export.is_some());
        }
        // Through the job system, missing originals are reported, not crashed on.
        app.export = None;
        app.start_export(
            minicut::export::Settings::default(),
            std::env::temp_dir().join("minicut-export-test.mp4"),
        );
        let (_, rx) = app.job.as_ref().unwrap();
        let events: Vec<Event> = (0..2)
            .map(|_| rx.recv_timeout(Duration::from_secs(10)).unwrap())
            .collect();
        assert!(matches!(&events[0], Event::Error(e) if e.contains("offline")));
        assert!(matches!(events[1], Event::Done));
    }
    #[test]
    fn titles_are_selected_together_moved_together_and_deleted_together() {
        let ctx = egui::Context::default();
        let mut app = app();
        for (id, start) in [(70, 20), (71, 50), (72, 100)] {
            app.project.tracks.items.push(minicut::tracks::Item {
                id,
                kind: minicut::tracks::Kind::Text,
                start,
                duration: 20,
                source_in: 0,
                media: None,
                text: format!("Title {id}"),
                typography: Default::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
        }
        app.project.next_id = 80;
        // Wide enough that each title has a middle to grab between its trim ends.
        app.zoom = 120.0;
        reset_view(&ctx, &mut app);
        let none = egui::Modifiers::default();
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let (rows, center, anchor) = ctx.data(|d| {
            d.get_temp::<([Rect; 3], f32, f64)>(egui::Id::new("test-rows"))
                .unwrap()
        });
        let zoom = app.zoom;
        let at = |t: f32| {
            Pos2::new(
                center + (t - anchor as f32) / 30.0 * zoom,
                rows[0].center().y,
            )
        };
        let click = |app: &mut MiniCut, p: Pos2, mods: egui::Modifiers| {
            // Far enough apart in time not to count as a double-click.
            for _ in 0..30 {
                frame(&ctx, app, vec![]);
            }
            frame(&ctx, app, vec![egui::Event::PointerMoved(p)]);
            frame(&ctx, app, vec![mouse(p, true, mods)]);
            frame(&ctx, app, vec![mouse(p, false, mods)]);
            frame(&ctx, app, vec![]);
        };
        let slide = |app: &mut MiniCut, from: Pos2, to: Pos2| {
            frame(&ctx, app, vec![egui::Event::PointerMoved(from)]);
            frame(&ctx, app, vec![mouse(from, true, none)]);
            for step in 1..=5 {
                frame(
                    &ctx,
                    app,
                    vec![egui::Event::PointerMoved(
                        from + (to - from) * (step as f32 / 5.0),
                    )],
                );
            }
            frame(&ctx, app, vec![mouse(to, false, none)]);
            frame(&ctx, app, vec![]);
        };
        let starts = |app: &MiniCut| {
            app.project
                .tracks
                .items
                .iter()
                .map(|i| i.start)
                .collect::<Vec<_>>()
        };
        // A click selects one title, ⇧-click adds another.
        click(&mut app, at(30.0), none);
        assert_eq!(app.selected_items(), [70]);
        click(&mut app, at(60.0), shift);
        assert_eq!(app.selected_items(), [70, 71]);
        assert_eq!(app.layers.text_selected, Some(71));
        // Dragging one of them moves both, keeping the 10 ticks between them.
        slide(&mut app, at(60.0), at(70.0));
        assert_eq!(starts(&app), [30, 60, 100]);
        assert_eq!(app.selected_items(), [70, 71]);
        // They stop at the next title, as one block.
        slide(&mut app, at(70.0), at(140.0));
        assert_eq!(starts(&app), [50, 80, 100]);
        // Each move is one undo step.
        assert!(app.history.undo(&mut app.project));
        assert_eq!(starts(&app), [30, 60, 100]);
        // ⇧-click on a selected title takes it out.
        click(&mut app, at(65.0), shift);
        assert_eq!(app.selected_items(), [70]);
        // A plain click on empty space clears; a box across the lane selects what it touches.
        click(&mut app, at(5.0), none);
        assert!(app.selected_items().is_empty());
        slide(&mut app, at(2.0), at(105.0));
        assert_eq!(app.selected_items(), [70, 71, 72]);
        // ⌘C copies all three; Delete removes all three as one step.
        key(&ctx, &mut app, Key::Delete, none);
        assert!(app.project.tracks.items.is_empty());
        assert!(app.history.undo(&mut app.project));
        assert_eq!(starts(&app), [30, 60, 100]);
    }
    #[test]
    fn text_position_drag_undo_and_empty_text_roundtrip() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.add_title(10);
        let id = app.layers.text_selected.unwrap();
        let dest = Rect::from_min_size(Pos2::new(20., 20.), Vec2::new(640., 360.));
        let run = |app: &mut MiniCut, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900., 650.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.title_frame(ui, dest);
                    });
                },
            );
        };
        run(&mut app, vec![]);
        let origin = dest.min + Vec2::new(320., 360. * 0.82);
        run(
            &mut app,
            vec![
                egui::Event::PointerMoved(origin),
                mouse(origin, true, Default::default()),
            ],
        );
        let end = origin + Vec2::new(64., -36.);
        run(&mut app, vec![egui::Event::PointerMoved(end)]);
        run(&mut app, vec![mouse(end, false, Default::default())]);
        let pos = app
            .project
            .tracks
            .items
            .iter()
            .find(|i| i.id == id)
            .unwrap()
            .typography
            .position;
        assert!(
            (pos[0] - 0.6).abs() < 0.001 && (pos[1] - 0.72).abs() < 0.001,
            "{pos:?}"
        );
        app.history(false);
        assert_eq!(app.project.tracks.items[0].typography.position, [0.5, 0.82]);
        app.project.tracks.items[0].text.clear();
        let mut restored: Project =
            serde_json::from_slice(&serde_json::to_vec(&app.project).unwrap()).unwrap();
        restored.validate().unwrap();
    }
    #[test]
    fn preview_frame_moves_resizes_and_crops_with_one_undo_step_each() {
        let ctx = egui::Context::default();
        let mut app = app();
        let id = app.project.clips[0].id;
        app.selection.set(Some(id));
        app.playhead = 10;
        app.inspector_tab = Some(false);
        app.video_tab = VideoTab::Transform;
        app.transform_edit = true;
        app.preview = Some(ctx.load_texture(
            "preview",
            egui::ColorImage::new([1280, 720], Color32::RED),
            egui::TextureOptions::LINEAR,
        ));
        let run = |app: &mut MiniCut, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.monitor(ctx),
            );
        };
        let none = egui::Modifiers::default();
        let gesture = |app: &mut MiniCut, from: Pos2, to: Pos2| {
            run(app, vec![egui::Event::PointerMoved(from)]);
            run(app, vec![mouse(from, true, none)]);
            for step in 1..=4 {
                run(
                    app,
                    vec![egui::Event::PointerMoved(from.lerp(to, step as f32 / 4.0))],
                );
            }
            run(app, vec![mouse(to, false, none)]);
        };
        run(&mut app, vec![]);
        // The 16:9 picture fills the whole preview rectangle at identity.
        let (dest, center) = {
            let t = app.project.clips[0].effects.transform;
            assert!(t.is_identity());
            let space = Rect::from_min_max(Pos2::new(24.0, 24.0), Pos2::new(1296.0, 826.0 - 48.0));
            let factor = (space.width() / 1280.0).min(space.height() / 720.0);
            let dest = Rect::from_center_size(space.center(), Vec2::new(1280.0, 720.0) * factor);
            (dest, dest.center())
        };
        let k = dest.width() / 1280.0;
        // Each handle shows the resize cursor that points the way it moves.
        let cursor_at = |app: &mut MiniCut, p: Pos2| {
            run(app, vec![egui::Event::PointerMoved(p)]);
            // Hit testing uses the previous pass's layout; the second pass reports the cursor.
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 850.0))),
                    ..Default::default()
                },
                |ctx| app.monitor(ctx),
            )
            .platform_output
            .cursor_icon
        };
        use egui::CursorIcon::{Grab, ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
        let mid_right = Pos2::new(dest.right(), center.y);
        for (p, cursor) in [
            (dest.left_top(), ResizeNwSe),
            (dest.right_top(), ResizeNeSw),
            (dest.right_bottom(), ResizeNwSe),
            (dest.left_bottom(), ResizeNeSw),
            (mid_right, ResizeHorizontal),
            (Pos2::new(center.x, dest.bottom()), ResizeVertical),
            (center, Grab),
        ] {
            assert_eq!(cursor_at(&mut app, p), cursor, "at {p:?}");
        }
        // A quarter turn swaps them: the right side's bar now sits below the center.
        app.project.clips[0].effects.transform.rotation = 90.0;
        app.project.clips[0].effects.transform.scale = 0.5;
        let below = Pos2::new(center.x, center.y + dest.width() * 0.25);
        assert_eq!(cursor_at(&mut app, below), ResizeVertical);
        app.project.clips[0].effects.transform = Transform::default();
        // Move: drag inside by 128 preview pixels → 10% of the width.
        gesture(&mut app, center, center + Vec2::new(128.0 * k, 0.0));
        let t = app.project.clips[0].effects.transform;
        assert!((t.x - 0.1).abs() < 0.01 && t.y.abs() < 0.01, "{t:?}");
        assert!(!app.playing, "dragging the frame must not toggle playback");
        assert!(app.history.undo(&mut app.project));
        assert!(app.project.clips[0].effects.transform.is_identity());
        // Resize: drag the top-left corner halfway to the center → half size.
        gesture(&mut app, dest.min, dest.min.lerp(center, 0.5));
        let t = app.project.clips[0].effects.transform;
        assert!((t.scale - 0.5).abs() < 0.02, "{t:?}");
        assert!(app.history.undo(&mut app.project));
        // Crop: drag the right side's bar 25% of the width inward.
        let right = Pos2::new(dest.right(), center.y);
        gesture(&mut app, right, right - Vec2::new(dest.width() * 0.25, 0.0));
        let t = app.project.clips[0].effects.transform;
        assert!((t.crop[2] - 0.25).abs() < 0.01 && t.crop[0] == 0.0, "{t:?}");
        assert_eq!(app.project.version.max(5), app.project.version);
        // Off the frame, a click still toggles playback.
        app.history.undo(&mut app.project);
        app.transform_edit = false;
        run(&mut app, vec![]);
        run(
            &mut app,
            vec![egui::Event::PointerMoved(center), mouse(center, true, none)],
        );
        run(&mut app, vec![mouse(center, false, none)]);
        assert!(app.playing);
    }
    #[test]
    fn selection_shortcuts_and_corner_drags_follow_real_ui_events() {
        let ctx = egui::Context::default();
        let mut app = app();
        frame(&ctx, &mut app, vec![]);
        let (track, video) = ctx.data(|d| {
            d.get_temp::<(Rect, Rect)>(egui::Id::new("test-track"))
                .unwrap()
        });
        let center = track.center().x;
        let y = video.center().y;
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let command = egui::Modifiers {
            command: true,
            mac_cmd: true,
            ..Default::default()
        };
        let none = egui::Modifiers::default();
        drag(
            &ctx,
            &mut app,
            Pos2::new(center + 30.0, y),
            Pos2::new(center + 245.0, y),
            none,
        );
        assert_eq!(app.selection.ids.len(), 3);
        assert_eq!(app.project.clips.len(), 3);
        assert_eq!(app.playhead, 0);
        drag(
            &ctx,
            &mut app,
            Pos2::new(center + 30.0, y),
            Pos2::new(center + 30.0, y),
            shift,
        );
        assert_eq!(app.selection.ids.len(), 2);
        assert_eq!(app.project.clips.len(), 3);
        reset_view(&ctx, &mut app);
        drag(
            &ctx,
            &mut app,
            Pos2::new(center + 30.0, y),
            Pos2::new(center + 30.0, y),
            shift,
        );
        assert_eq!(app.selection.ids.len(), 3);
        reset_view(&ctx, &mut app);
        drag(
            &ctx,
            &mut app,
            Pos2::new(center + 70.0, y),
            Pos2::new(center + 70.0, y),
            command,
        );
        assert_eq!(app.project.clips.len(), 4);
        assert_eq!(app.project.clips[0].duration, 30);
        key(&ctx, &mut app, Key::A, command);
        assert_eq!(app.selection.ids.len(), 4);
        key(&ctx, &mut app, Key::Delete, none);
        assert!(app.project.clips.is_empty());
        key(&ctx, &mut app, Key::Z, command);
        assert_eq!(app.project.clips.len(), 4);
        app.playhead = 15;
        key(&ctx, &mut app, Key::C, none);
        assert_eq!(app.project.duration(), 135);
        assert_eq!(app.project.clips[0].source_in, 15);
        key(&ctx, &mut app, Key::Z, command);
        app.playhead = 15;
        key(&ctx, &mut app, Key::X, none);
        assert_eq!(app.project.duration(), 135);
        assert_eq!(app.project.clips[0].duration, 15);
        assert_eq!(app.project.clips[0].source_in, 0);
        assert_eq!(app.playhead, 15);
        key(&ctx, &mut app, Key::Z, command);
        reset_view(&ctx, &mut app);
        let before = app.project.clone();
        let y = video.bottom() - 3.0;
        drag(
            &ctx,
            &mut app,
            Pos2::new(center + 68.0, y),
            Pos2::new(center + 82.0, y),
            none,
        );
        assert_eq!(app.project.clips[0].duration, 36);
        assert_eq!(app.project.duration(), 156);
        key(&ctx, &mut app, Key::Z, command);
        assert_eq!(app.project, before);
        reset_view(&ctx, &mut app);
        // The left edge of the second clip restores earlier source frames.
        drag(
            &ctx,
            &mut app,
            Pos2::new(center + 72.0, y),
            Pos2::new(center + 58.0, y),
            none,
        );
        assert_eq!(app.project.clips[1].source_in, 24);
        assert_eq!(app.project.clips[1].duration, 36);
        key(&ctx, &mut app, Key::Z, command);
        assert_eq!(app.project, before);
        reset_view(&ctx, &mut app);
        // Escape rolls back an in-progress trim without adding an undo step.
        let origin = Pos2::new(center + 68.0, y);
        let end = Pos2::new(center + 82.0, y);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(origin), mouse(origin, true, none)],
        );
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(end)]);
        assert_ne!(app.project, before);
        key(&ctx, &mut app, Key::Escape, none);
        assert_eq!(app.project, before);
        frame(&ctx, &mut app, vec![mouse(end, false, none)]);
        // A title later on follows a trim by exactly the trimmed amount, however many frames
        // the drag takes.
        reset_view(&ctx, &mut app);
        let id = app.project.alloc_id();
        app.project.tracks.items.push(minicut::tracks::Item {
            id,
            kind: minicut::tracks::Kind::Text,
            start: 100,
            duration: 20,
            source_in: 0,
            media: None,
            text: "Later".into(),
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
        });
        let before = app.project.clone();
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(origin), mouse(origin, true, none)],
        );
        for step in 1..=5 {
            let p = origin + (end - origin) * (step as f32 / 5.0);
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        }
        frame(&ctx, &mut app, vec![mouse(end, false, none)]);
        let grown = app.project.clips[0].duration - before.clips[0].duration;
        assert!(grown > 0);
        assert_eq!(app.project.tracks.items.last().unwrap().start, 100 + grown);
        key(&ctx, &mut app, Key::Z, command);
        assert_eq!(app.project, before);
    }
}
