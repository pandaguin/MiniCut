//! Compact optional lanes and their time-based volume envelopes.
use super::*;
use minicut::tracks::{Curve, Item, Kind};

const ROWS: [Kind; 3] = [Kind::Text, Kind::Broll, Kind::Audio];
fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Broll => "B-roll",
        Kind::Audio => "Secondary audio",
        Kind::Text => "Text",
    }
}
fn accepts(kind: Kind, m: &Media) -> bool {
    match kind {
        Kind::Broll => !m.audio_only(),
        Kind::Audio => m.has_audio,
        Kind::Text => false,
    }
}

#[derive(Default)]
pub(super) struct LayerUi {
    focus: Option<Kind>,
    pub(super) text_panel: bool,
    pub(super) text_selected: Option<u64>,
    pub(super) text_tab: super::text::TextTab,
    pub(super) text_drag: Option<(Project, Pos2, [f32; 2])>,
    pub(super) text_before: Option<Project>,
    /// The Image panel is open (instead of Video, Audio or Text).
    pub(super) image_panel: bool,
    pub(super) image_before: Option<Project>,
    pub(super) automation: bool,
    pub(super) add_point: bool,
    active_audio: usize,
    pub(super) draft: Option<Item>,
    pub(super) pending_media: Option<Media>,
    error: Option<String>,
    pub(super) drag: Option<GainDrag>,
    /// The selected optional-track item (instead of main-track clips).
    pub(super) selected: Option<u64>,
    /// Items selected together with `selected` (⇧-click or a box), all on its track. Only
    /// counts while it holds `selected`; see [`MiniCut::selected_items`].
    pub(super) group: std::collections::HashSet<u64>,
    /// A box being drawn on a track: its track, where it started and what was already
    /// selected (kept when ⇧ was held).
    marquee: Option<(Kind, Pos2, std::collections::HashSet<u64>)>,
    pub(super) item_drag: Option<ItemDrag>,
}
/// A row's input this frame: its kind, response, and the item under the pointer with the
/// edge it is near (`Some(true)`: left).
type RowInput = (Kind, egui::Response, Option<(Item, Option<bool>)>);
/// Moving an item, or trimming its left (`Some(true)`) or right edge.
pub(super) struct ItemDrag {
    edge: Option<bool>,
    origin: f32,
    pub(super) original: Item,
    before: Project,
    /// Moving every selected item on the track together.
    group: bool,
}
enum GainTarget {
    Point(usize),
    /// The segment after point `i`: move both its points together.
    Line(usize),
    /// The segment after point `i`: keep its points and carve a valley or plateau between
    /// them, with two new points that follow the drag.
    Carve(usize),
    Range,
}
pub(super) struct GainDrag {
    lane: usize,
    origin: Pos2,
    tick: Tick,
    anchor: f64,
    initial: Curve,
    target: GainTarget,
}

fn button(ui: &egui::Ui, rect: Rect, symbol: &str, hint: &str, active: bool) -> bool {
    let r = ui.interact(rect, ui.id().with(hint), Sense::click());
    if r.hovered() || active {
        ui.painter()
            .rect_filled(rect.shrink(1.), 6, theme::c(Color32::from_rgb(48, 55, 50)));
    }
    super::glyph::draw(
        ui.painter(),
        rect,
        symbol,
        if active { accent() } else { muted() },
    );
    r.on_hover_text(hint).clicked()
}
fn time_control(ui: &mut egui::Ui, label: &str, t: &mut Tick, max: Tick) {
    ui.label(label);
    let mut sec = model::seconds(*t);
    if ui
        .add(
            egui::DragValue::new(&mut sec)
                .speed(1. / 30.)
                .range(0.0..=model::seconds(max.max(0)))
                .fixed_decimals(3)
                .suffix(" s"),
        )
        .changed()
    {
        *t = model::ticks(sec);
    }
    ui.end_row();
}

impl MiniCut {
    pub(super) fn timeline_tools(&mut self, ui: &egui::Ui, whole: Rect, canvas: Rect) {
        let divider = whole.left() + 51.;
        ui.painter().line_segment(
            [
                Pos2::new(divider, whole.top() + 4.),
                Pos2::new(divider, whole.bottom() - 4.),
            ],
            Stroke::new(1.0_f32, theme::c(Color32::from_rgb(43, 46, 48))),
        );
        let step = ((whole.height() - 30.) / 5.).clamp(30., 37.);
        for (i, (symbol, hint)) in [
            ("+", "Zoom in"),
            ("−", "Zoom out"),
            ("↔", "Fit timeline"),
            ("⋮", "Split at playhead · S"),
            ("×", "Ripple-delete selected clips"),
            ("A", "Audio automation · A"),
        ]
        .into_iter()
        .enumerate()
        {
            let bounds = Rect::from_min_size(
                whole.min + Vec2::new(1., i as f32 * step),
                Vec2::new(38., 30.),
            );
            ui.painter()
                .rect_filled(bounds, 6, theme::c(Color32::from_rgb(32, 35, 37)));
            ui.painter().rect_stroke(
                bounds,
                6,
                Stroke::new(1.0_f32, theme::c(Color32::from_rgb(42, 45, 47))),
                StrokeKind::Inside,
            );
            if button(ui, bounds, symbol, hint, i == 5 && self.layers.automation) {
                match i {
                    0 => self.zoom = (self.zoom * 1.3).min(600.),
                    1 => self.zoom = (self.zoom / 1.3).max(5.),
                    2 => {
                        self.zoom = (canvas.width() * 0.8
                            / model::seconds(self.project.duration()).max(1.) as f32)
                            .clamp(5., 600.)
                    }
                    3 => self.split(self.playhead),
                    4 => self.remove_selected(),
                    _ => self.layers.automation = !self.layers.automation,
                }
            }
        }
    }
    pub(super) fn track_rows(&self, ctx: &egui::Context, rect: Rect) -> (Rect, [Rect; 3]) {
        let top = rect.top() + 34.;
        let bottom = rect.bottom() - 3.;
        let heights = ROWS.map(|kind| {
            let target = if self.layers.focus == Some(kind) {
                (bottom - top) * 0.34
            } else if self.layers.focus.is_none()
                && self.project.tracks.items.iter().any(|i| i.kind == kind)
            {
                23.
            } else {
                20.
            };
            ctx.animate_value_with_time(
                egui::Id::new(format!("track-height-{kind:?}")),
                target,
                0.22,
            )
        });
        let row = |y: f32, h: f32| {
            Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), h))
        };
        let text = row(top, heights[0]);
        let broll = row(text.bottom() + 4., heights[1]);
        let aux = row(bottom - heights[2], heights[2]);
        (
            row(
                broll.bottom() + 4.,
                (aux.top() - broll.bottom() - 8.).max(4.),
            ),
            [text, broll, aux],
        )
    }
    pub(super) fn new_layer(&mut self, kind: Kind, t: Tick, media: Option<u64>) {
        if kind == Kind::Text {
            self.add_title(t);
            return;
        }
        let total = self.project.duration();
        if total == 0 {
            self.message = Some("Add a primary video first.".into());
            return;
        }
        let start = t.clamp(0, total - 1);
        let source = media.or_else(|| {
            self.project
                .media
                .iter()
                .find(|m| accepts(kind, m))
                .map(|m| m.id)
        });
        let free = self
            .project
            .tracks
            .items
            .iter()
            .filter(|i| i.kind == kind && i.start > start)
            .map(|i| i.start)
            .min()
            .unwrap_or(total)
            .min(total)
            - start;
        let duration = source
            .and_then(|id| self.project.media(id))
            .map_or(90, |m| m.duration)
            .min(free);
        self.layers.draft = Some(Item {
            typography: Default::default(),
            overlay: Default::default(),
            effects: Default::default(),
            id: self.project.next_id,
            kind,
            start,
            duration,
            source_in: 0,
            media: source,
            text: String::new(),
        });
        self.layers.pending_media = None;
        self.layers.error = None;
        self.playing = false;
        self.playback.stop();
    }
    pub(super) fn import_layer(&mut self, path: PathBuf, audio: bool) {
        if self.job.is_some() || self.layers.draft.is_none() {
            return;
        }
        let control = JobControl::default();
        let worker = control.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let result = if audio {
                media::import_audio(&path, &worker)
            } else {
                media::import(&path, &worker)
            };
            if !worker.is_cancelled() {
                let _ = tx.send(match result {
                    Ok(m) => Event::LayerMedia(m),
                    Err(e) => Event::Error(e),
                });
            }
            let _ = tx.send(Event::Done);
        });
        self.job = Some((control, rx));
    }
    pub(super) fn layer_imported(&mut self, media: Media) {
        let Some(d) = self.layers.draft.as_mut() else {
            return;
        };
        if !accepts(d.kind, &media) {
            return;
        }
        d.media = self
            .project
            .media
            .iter()
            .find(|m| m.proxy == media.proxy)
            .map(|m| m.id);
        d.source_in = 0;
        let end = self
            .project
            .tracks
            .items
            .iter()
            .filter(|i| i.id != d.id && i.kind == d.kind && i.start > d.start)
            .map(|i| i.start)
            .min()
            .unwrap_or(self.project.duration())
            .min(self.project.duration());
        d.duration = media.duration.min((end - d.start).max(1));
        self.layers.pending_media = d.media.is_none().then_some(media);
        self.layers.error = None;
    }
    pub(super) fn layer_editor(&mut self, ctx: &egui::Context) {
        let Some(mut item) = self.layers.draft.take() else {
            return;
        };
        let total = self.project.duration();
        let existing = self.project.tracks.items.iter().any(|i| i.id == item.id);
        let mut close = false;
        let mut apply = false;
        let mut remove = false;
        let busy = self.job.is_some();
        let modal = egui::Modal::new(egui::Id::new("track item")).show(ctx, |ui| {
            ui.set_width(300.);
            ui.heading(name(item.kind));
            if item.kind == Kind::Text {
                ui.add(
                    egui::TextEdit::singleline(&mut item.text)
                        .hint_text("Title")
                        .char_limit(256),
                );
            } else {
                let current = self
                    .layers
                    .pending_media
                    .as_ref()
                    .or_else(|| item.media.and_then(|id| self.project.media(id)));
                egui::ComboBox::from_id_salt("layer source")
                    .width(280.)
                    .selected_text(current.map_or("Choose media", |m| &m.name))
                    .show_ui(ui, |ui| {
                        for m in self.project.media.iter().filter(|m| accepts(item.kind, m)) {
                            if ui
                                .selectable_label(item.media == Some(m.id), &m.name)
                                .clicked()
                            {
                                self.layers.pending_media = None;
                                item.media = Some(m.id);
                                item.source_in = 0;
                                item.duration = item.duration.min(m.duration);
                            }
                        }
                    });
                if ui
                    .add_enabled(!busy, egui::Button::new("Import file…"))
                    .clicked()
                {
                    self.open_dialog(crate::dialogs::Purpose::Layer(item.kind == Kind::Audio));
                }
            }
            egui::Grid::new("layer timing").show(ui, |ui| {
                time_control(ui, "Timeline start", &mut item.start, total - 1);
                time_control(ui, "Duration", &mut item.duration, total - item.start);
                if item.kind != Kind::Text {
                    let max = self
                        .layers
                        .pending_media
                        .as_ref()
                        .or_else(|| item.media.and_then(|id| self.project.media(id)))
                        .map_or(total, |m| m.duration);
                    time_control(ui, "Source start", &mut item.source_in, max - 1);
                }
            });
            if let Some(e) = &self.layers.error {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
            ui.horizontal(|ui| {
                apply = ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(if existing { "Apply" } else { "Add" }),
                    )
                    .clicked();
                if existing {
                    remove = ui.button("Remove").clicked();
                }
                close = ui.add_enabled(!busy, egui::Button::new("Cancel")).clicked();
                if busy && ui.button("Cancel import").clicked() {
                    if let Some((job, _)) = &self.job {
                        job.cancel();
                    }
                }
            });
        });
        if apply {
            let mut updated = self.project.clone();
            if let Some(mut m) = self.layers.pending_media.clone() {
                m.id = updated.alloc_id();
                item.media = Some(m.id);
                updated.media.push(m);
            }
            if !existing {
                item.id = updated.alloc_id();
            }
            let valid = if item.end() > total {
                Err("The item extends beyond the primary timeline.".into())
            } else {
                updated.tracks.validate_item(&updated, &item)
            };
            match valid {
                Ok(()) => {
                    updated.tracks.items.retain(|i| i.id != item.id);
                    updated.tracks.items.push(item.clone());
                    updated.version = updated.version.max(11);
                    let before = std::mem::replace(&mut self.project, updated);
                    self.changed(before);
                    close = true;
                }
                Err(e) => {
                    self.layers.error = Some(e);
                    if !existing {
                        item.id = self.project.next_id;
                    }
                }
            }
        }
        if remove {
            let before = self.project.clone();
            self.project.tracks.items.retain(|i| i.id != item.id);
            self.changed(before);
            close = true;
        }
        if close || (!busy && modal.should_close()) {
            self.layers.pending_media = None;
            self.layers.error = None;
        } else {
            self.layers.draft = Some(item);
        }
    }
    pub(super) fn layer_timeline(
        &mut self,
        ui: &egui::Ui,
        canvas: Rect,
        rows: [Rect; 3],
        video: Rect,
        audio: Rect,
        anchor: f64,
    ) -> bool {
        let center = canvas.center().x;
        let zoom = self.zoom;
        let x = |t: Tick| center + ((t as f64 - anchor) / 30.) as f32 * zoom;
        let tick = |px: f32| (anchor + ((px - center) / zoom * 30.) as f64).round() as Tick;
        let rail = |r: Rect| {
            Rect::from_center_size(
                Pos2::new(canvas.left() - 24., r.center().y),
                Vec2::new(34., r.height().min(28.)),
            )
        };
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::new("test-rows"), (rows, center, anchor)));
        let mut rows_input = Vec::new();
        let chosen = self.selected_items();
        for (kind, (r, sym)) in ROWS.into_iter().zip(rows.into_iter().zip(["T", "B", "♫"])) {
            let focused = self.layers.focus == Some(kind);
            if button(
                ui,
                rail(r),
                sym,
                &format!("Expand / collapse {}", name(kind)),
                focused,
            ) {
                self.layers.focus = (!focused).then_some(kind);
                if kind == Kind::Audio {
                    self.layers.active_audio = 1;
                }
            }
            let p = ui.painter().with_clip_rect(r);
            p.rect_filled(
                r,
                4,
                match kind {
                    Kind::Text | Kind::Audio => theme::c(Color32::from_rgb(35, 38, 41)),
                    Kind::Broll => theme::c(Color32::from_rgb(17, 19, 21)),
                },
            );
            for item in self.project.tracks.items.iter().filter(|i| i.kind == kind) {
                let bounds = Rect::from_min_max(
                    Pos2::new(x(item.start), r.top() + 1.),
                    Pos2::new(x(item.end()), r.bottom() - 1.),
                )
                .intersect(r);
                if !bounds.is_positive() {
                    continue;
                }
                let color = match kind {
                    Kind::Text => theme::c(Color32::from_rgb(75, 61, 75)),
                    Kind::Broll => theme::c(Color32::from_rgb(54, 72, 84)),
                    Kind::Audio => theme::c(Color32::from_rgb(44, 68, 58)),
                };
                p.rect_filled(bounds, 2, color);
                if chosen.contains(&item.id) {
                    p.rect_stroke(
                        bounds,
                        2,
                        Stroke::new(2.0_f32, accent()),
                        StrokeKind::Inside,
                    );
                }
                let media = item.media.and_then(|id| self.project.media(id));
                if kind == Kind::Broll && r.height() > 32. {
                    if let Some(texture) = media.and_then(|m| self.thumbnails.get(&m.id)) {
                        let tile = Rect::from_min_size(
                            bounds.min,
                            Vec2::new(bounds.height() * 16. / 9., bounds.height()),
                        );
                        p.with_clip_rect(bounds).image(
                            texture.id(),
                            tile,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
                            theme::c(Color32::from_gray(175)),
                        );
                    }
                }
                if let Some(wave) = media
                    .filter(|_| kind == Kind::Audio)
                    .and_then(|m| self.waveforms.get(&m.proxy))
                {
                    for px in (bounds.left() as i32)..(bounds.right() as i32) {
                        let start = (item.source_in - item.start) as f64 / 30.
                            + anchor / 30.
                            + (px as f32 - center) as f64 / zoom as f64;
                        let peak = wave.span(start, start + 1. / zoom as f64);
                        let h = bounds.height() * 0.44;
                        p.line_segment(
                            [
                                Pos2::new(px as f32, bounds.center().y - h * peak[1]),
                                Pos2::new(px as f32, bounds.center().y - h * peak[0]),
                            ],
                            Stroke::new(1.0_f32, muted()),
                        );
                    }
                }
                if r.height() > 18. {
                    p.with_clip_rect(bounds).text(
                        bounds.left_top() + Vec2::new(5., 2.),
                        Align2::LEFT_TOP,
                        media.map_or(item.text.as_str(), |m| &m.name),
                        FontId::proportional(11.),
                        theme::c(Color32::WHITE),
                    );
                }
            }
            // An item under the pointer can be dragged (moved or trimmed); otherwise the row only
            // takes clicks and double-clicks.
            let hover = ui
                .ctx()
                .pointer_hover_pos()
                .filter(|p| r.contains(*p))
                .and_then(|p| {
                    // Inside an item, or within 7 points of its edges (the selected one first).
                    let mut near: Vec<&Item> = self
                        .project
                        .tracks
                        .items
                        .iter()
                        .filter(|i| {
                            i.kind == kind && x(i.start) - 4. <= p.x && p.x < x(i.end()) + 4.
                        })
                        .collect();
                    near.sort_by_key(|i| {
                        (
                            Some(i.id) != self.layers.selected,
                            !(x(i.start) <= p.x && p.x < x(i.end())),
                        )
                    });
                    near.first().map(|i| ((*i).clone(), p))
                });
            // A box can be drawn on empty space, except over the music lane's volume line.
            let boxes = !(kind == Kind::Audio && self.layers.automation);
            let sense = if hover.is_some() || self.layers.item_drag.is_some() || boxes {
                Sense::click_and_drag()
            } else {
                Sense::click()
            };
            let response = ui.interact(r, ui.id().with(("optional row", sym)), sense);
            if response.clicked() && !response.double_clicked() {
                let shift = adding(ui);
                match &hover {
                    // ⇧-click adds the item to the selection, or takes it out.
                    Some((item, _)) if shift => {
                        let mut ids: std::collections::HashSet<u64> = chosen
                            .iter()
                            .copied()
                            .filter(|id| {
                                self.project
                                    .tracks
                                    .items
                                    .iter()
                                    .any(|i| i.id == *id && i.kind == kind)
                            })
                            .collect();
                        let primary = if ids.remove(&item.id) {
                            None
                        } else {
                            ids.insert(item.id);
                            Some(item.id)
                        };
                        if ids.is_empty() {
                            self.layers.selected = None;
                            self.layers.group.clear();
                        } else {
                            self.select_items(ids, primary);
                        }
                    }
                    Some(_) | None if shift => {}
                    _ => {
                        // A click selects the item (or nothing); main-track clips are deselected.
                        self.layers.group.clear();
                        self.layers.selected = hover.as_ref().map(|(i, _)| i.id);
                        if let Some((item, _)) = &hover {
                            self.selection.set(None);
                            if kind == Kind::Text {
                                self.layers.text_selected = Some(item.id);
                            }
                        }
                    }
                }
            }
            // Which part was grabbed, judged where the press began (a drag only registers
            // after the pointer has moved): within 7 points of an edge trims that edge.
            // At a boundary between two items, the selected one wins.
            let selected = self.layers.selected;
            let pressed = ui
                .input(|i| i.pointer.press_origin())
                .filter(|p| r.contains(*p))
                .and_then(|p| {
                    let mut near: Vec<&Item> = self
                        .project
                        .tracks
                        .items
                        .iter()
                        .filter(|i| {
                            i.kind == kind && x(i.start) - 4. <= p.x && p.x < x(i.end()) + 4.
                        })
                        .collect();
                    near.sort_by_key(|i| {
                        (
                            Some(i.id) != selected,
                            !(x(i.start) <= p.x && p.x < x(i.end())),
                        )
                    });
                    near.first().map(|i| ((*i).clone(), p))
                });
            // A drag that starts on empty space draws a box that selects what it touches.
            if boxes
                && response.drag_started()
                && pressed.is_none()
                && self.layers.item_drag.is_none()
                && self.layers.drag.is_none()
                && self.layers.marquee.is_none()
            {
                if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                    let keep = if adding(ui) {
                        chosen.iter().copied().collect()
                    } else {
                        Default::default()
                    };
                    self.layers.marquee = Some((kind, origin, keep));
                }
            }
            if let Some((_, origin, keep)) =
                self.layers.marquee.clone().filter(|(k, ..)| *k == kind)
            {
                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                    let area = Rect::from_two_pos(
                        Pos2::new(origin.x, r.top() + 1.),
                        Pos2::new(pos.x, r.bottom() - 1.),
                    );
                    ui.painter().with_clip_rect(r).rect_filled(
                        area,
                        0,
                        theme::c(Color32::from_rgba_unmultiplied(190, 215, 179, 35)),
                    );
                    ui.painter().with_clip_rect(r).rect_stroke(
                        area,
                        0,
                        Stroke::new(1.0_f32, accent()),
                        StrokeKind::Inside,
                    );
                    let (a, b) = (tick(area.left()), tick(area.right()));
                    let mut ids = keep.clone();
                    ids.extend(
                        self.project
                            .tracks
                            .items
                            .iter()
                            .filter(|i| i.kind == kind && i.start < b.max(a + 1) && i.end() > a)
                            .map(|i| i.id),
                    );
                    if ids.is_empty() {
                        self.layers.selected = None;
                        self.layers.group.clear();
                    } else {
                        self.select_items(ids, None);
                    }
                    ui.ctx().request_repaint();
                }
                if !ui.input(|i| i.pointer.primary_down()) {
                    self.layers.marquee = None;
                }
            }
            // Like the main track's corners: up to 24 points in from either edge (half the
            // item when it is narrow) trims that edge.
            let grab = pressed
                .or(hover)
                .filter(|_| self.layers.marquee.is_none())
                .map(|(i, p)| {
                    let (left, right) = (x(i.start), x(i.end()));
                    // One of several selected items keeps a middle to grab them all by, however
                    // narrow it is.
                    let share = if chosen.len() > 1 && chosen.contains(&i.id) {
                        4.
                    } else {
                        2.
                    };
                    let zone = 24f32.min((right - left) / share);
                    let edge = if p.x - left <= zone {
                        Some(true)
                    } else if right - p.x <= zone {
                        Some(false)
                    } else {
                        None
                    };
                    (i, edge)
                });
            // The green corner triangle on the edge that would be (or is being) trimmed.
            let shown = match &self.layers.item_drag {
                Some(d) if d.original.kind == kind => d.edge.map(|e| (d.original.id, e)),
                Some(_) => None,
                None => grab.as_ref().and_then(|(i, e)| e.map(|e| (i.id, e))),
            };
            if let Some((id, left)) = shown {
                if let Some(i) = self.project.tracks.items.iter().find(|i| i.id == id) {
                    let edge_x = if left {
                        x(i.start) + 2.
                    } else {
                        x(i.end()) - 2.
                    };
                    let dx = if left { 11. } else { -11. };
                    let y = r.bottom() - 2.;
                    ui.painter()
                        .with_clip_rect(r)
                        .add(egui::Shape::convex_polygon(
                            vec![
                                Pos2::new(edge_x, y),
                                Pos2::new(edge_x + dx, y),
                                Pos2::new(edge_x, y - 11.),
                            ],
                            accent(),
                            Stroke::new(1.0_f32, bg()),
                        ));
                }
            }
            rows_input.push((kind, response.clone(), grab));
            if response.double_clicked() && self.layers.drag.is_none() {
                if let Some(pos) = response.interact_pointer_pos() {
                    let t = tick(pos.x);
                    if let Some(i) = self
                        .project
                        .tracks
                        .items
                        .iter()
                        .find(|i| i.kind == kind && i.start <= t && t < i.end())
                    {
                        let image = kind == Kind::Broll
                            && i.media
                                .and_then(|m| self.project.media(m))
                                .is_some_and(Media::is_image);
                        if kind == Kind::Text {
                            self.layers.text_selected = Some(i.id);
                            self.layers.text_panel = true;
                            self.layers.image_panel = false;
                            self.inspector_tab = None;
                            let start = i.start;
                            self.seek(start, Duration::ZERO);
                        } else if image {
                            let (id, start, end) = (i.id, i.start, i.end());
                            self.open_image_panel(id);
                            if self.playhead < start || self.playhead >= end {
                                self.seek(start, Duration::ZERO);
                            }
                        } else {
                            self.layers.draft = Some(i.clone());
                        }
                        self.layers.pending_media = None;
                        self.layers.error = None;
                        self.playing = false;
                        self.playback.stop();
                    } else {
                        self.new_layer(kind, t, None);
                    }
                }
            }
        }
        for (r, sym, hint, a) in [
            (video, "V", "Focus primary video", false),
            (audio, "♪", "Focus primary audio", true),
        ] {
            if button(
                ui,
                rail(r),
                sym,
                hint,
                self.layers.focus.is_none() && a == self.audio_focus,
            ) {
                self.audio_focus = if self.layers.focus.is_none() && self.audio_focus == a {
                    !a
                } else {
                    a
                };
                self.layers.focus = None;
                self.layers.active_audio = 0;
            }
        }
        let automation = self.automation_gesture(ui, [audio, rows[2]], anchor);
        // Item drags start only when no automation point or line took the press.
        self.item_gestures(ui, rows_input, zoom);
        automation
    }
    /// D: splits the selected text, top-track or music item at the playhead. The main track is
    /// left as it is.
    /// The selected optional-track items, by start: the group when there is one, otherwise
    /// just the selected item.
    pub(super) fn selected_items(&self) -> Vec<u64> {
        let Some(primary) = self.layers.selected else {
            return Vec::new();
        };
        let items = &self.project.tracks.items;
        let Some(kind) = items.iter().find(|i| i.id == primary).map(|i| i.kind) else {
            return Vec::new();
        };
        if !self.layers.group.contains(&primary) {
            return vec![primary];
        }
        let mut chosen: Vec<&Item> = items
            .iter()
            .filter(|i| i.kind == kind && self.layers.group.contains(&i.id))
            .collect();
        chosen.sort_by_key(|i| i.start);
        chosen.iter().map(|i| i.id).collect()
    }
    /// Makes `ids` (all on one track) the selection, with `primary` the one the panels edit.
    fn select_items(&mut self, ids: std::collections::HashSet<u64>, primary: Option<u64>) {
        let primary = primary.filter(|p| ids.contains(p)).or_else(|| {
            self.project
                .tracks
                .items
                .iter()
                .filter(|i| ids.contains(&i.id))
                .min_by_key(|i| i.start)
                .map(|i| i.id)
        });
        self.layers.group = ids;
        self.layers.selected = primary;
        if let Some(id) = primary {
            self.selection.set(None);
            if self
                .project
                .tracks
                .items
                .iter()
                .any(|i| i.id == id && i.kind == Kind::Text)
            {
                self.layers.text_selected = Some(id);
            }
        }
    }
    pub(super) fn split_item(&mut self) {
        let t = self.playhead;
        let Some(item) = self
            .layers
            .selected
            .and_then(|id| self.project.tracks.items.iter().find(|i| i.id == id))
            .cloned()
        else {
            return;
        };
        if t <= item.start || t >= item.end() {
            return;
        }
        let before = self.project.clone();
        let cut = t - item.start;
        let endless = item
            .media
            .and_then(|m| self.project.media(m))
            .is_none_or(|m| m.is_image());
        let mut right = item.clone();
        right.id = self.project.alloc_id();
        right.start = t;
        right.duration = item.duration - cut;
        if !endless {
            right.source_in = item.source_in + cut;
        }
        if let Some(left) = self
            .project
            .tracks
            .items
            .iter_mut()
            .find(|i| i.id == item.id)
        {
            left.duration = cut;
            left.fit_fades();
        }
        right.fit_fades();
        self.project.tracks.items.push(right);
        self.changed(before);
    }
    /// Moving an item along its track, or trimming either edge, within its neighbours, the
    /// main track's length and (for video and sound) its source.
    fn item_gestures(&mut self, ui: &egui::Ui, rows: Vec<RowInput>, zoom: f32) {
        let ctx = ui.ctx();
        for (kind, response, hovered) in &rows {
            if response.drag_started()
                && self.layers.drag.is_none()
                && self.layers.item_drag.is_none()
            {
                let Some((item, edge)) = hovered.clone() else {
                    continue;
                };
                if ctx.input(|i| i.pointer.press_origin()).is_none() {
                    continue;
                }
                self.playing = false;
                self.playback.stop();
                // Grabbing the middle of one of several selected items moves them all.
                let group = edge.is_none()
                    && self.selected_items().len() > 1
                    && self.selected_items().contains(&item.id);
                if !group {
                    self.layers.group.clear();
                }
                self.layers.selected = Some(item.id);
                self.selection.set(None);
                if *kind == Kind::Text {
                    self.layers.text_selected = Some(item.id);
                }
                self.layers.item_drag = Some(ItemDrag {
                    edge,
                    origin: ctx.input(|i| i.pointer.press_origin()).map_or(0.0, |p| p.x),
                    original: item,
                    before: self.project.clone(),
                    group,
                });
            }
        }
        let Some(drag) = &self.layers.item_drag else {
            return;
        };
        let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) else {
            return;
        };
        let dt = ((pos.x - drag.origin) / zoom * 30.).round() as Tick;
        let o = &drag.original;
        let total = self.project.duration();
        if drag.group {
            // All selected items move by the same amount, so the spaces between them stay.
            // They stop at the start, the end and at any other item on the track.
            let ids: std::collections::HashSet<u64> = self.layers.group.clone();
            let base = &drag.before.tracks.items;
            let (moving, staying): (Vec<&Item>, Vec<&Item>) = base
                .iter()
                .filter(|i| i.kind == o.kind)
                .partition(|i| ids.contains(&i.id));
            let mut lo = -moving.iter().map(|i| i.start).min().unwrap_or(0);
            let mut hi = total - moving.iter().map(|i| i.end()).max().unwrap_or(total);
            for m in &moving {
                for s in &staying {
                    if s.end() <= m.start {
                        lo = lo.max(s.end() - m.start);
                    } else if s.start >= m.end() {
                        hi = hi.min(s.start - m.end());
                    }
                }
            }
            let dt = dt.clamp(lo, hi.max(lo));
            for slot in self.project.tracks.items.iter_mut() {
                if let Some(start) = base
                    .iter()
                    .find(|i| i.id == slot.id && ids.contains(&i.id))
                    .map(|i| i.start)
                {
                    slot.start = start + dt;
                }
            }
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                let before = self.layers.item_drag.take().unwrap().before;
                self.project = before;
            } else if ctx.input(|i| !i.pointer.primary_down()) {
                let before = self.layers.item_drag.take().unwrap().before;
                self.changed(before);
            }
            return;
        }
        // Positions are worked out from the track as it was when the drag began, so pushed
        // neighbours follow the pointer back as well as forward.
        let base = &drag.before.tracks.items;
        let others = base.iter().filter(|i| i.kind == o.kind && i.id != o.id);
        let before_end = others
            .clone()
            .filter(|i| i.end() <= o.start)
            .map(|i| i.end())
            .max()
            .unwrap_or(0);
        let following: Vec<&Item> = others.filter(|i| i.start >= o.end()).collect();
        let after_start = following
            .iter()
            .map(|i| i.start)
            .min()
            .unwrap_or(total)
            .min(total);
        // How far the following items can be pushed before the last reaches the main track's end.
        let room = following
            .iter()
            .map(|i| total - i.end())
            .min()
            .unwrap_or(0)
            .max(0);
        // How far the source reaches each way (images and titles have no limit).
        let media = o.media.and_then(|id| self.project.media(id));
        let endless = media.is_none_or(|m| m.is_image());
        let source_end = media.map_or(Tick::MAX, |m| if endless { Tick::MAX } else { m.duration });
        let mut item = o.clone();
        let mut push = 0;
        match drag.edge {
            None => {
                item.start =
                    (o.start + dt).clamp(before_end, (after_start - o.duration).max(before_end))
            }
            Some(true) => {
                if dt < 0 {
                    // Dragging left brings back earlier source (any amount for images and
                    // titles). It first fills the empty space before the item; once the edge
                    // meets the item before it (or the start), the item grows to the right
                    // instead, pushing the following items, as on the main track.
                    let wanted = if endless { -dt } else { (-dt).min(o.source_in) };
                    let left = wanted.min(o.start - before_end);
                    let latest = (after_start + room).min(total).max(o.end());
                    let end = (o.end() + wanted - left).min(latest);
                    let gained = left + (end - o.end());
                    item.start = o.start - left;
                    item.duration = end - item.start;
                    if !endless {
                        item.source_in = o.source_in - gained;
                    }
                    push = (end - after_start).max(0);
                } else {
                    // Dragging right trims from the start; the edge follows the pointer.
                    let cut = dt.min(o.duration - 1);
                    item.start = o.start + cut;
                    item.duration = o.duration - cut;
                    if !endless {
                        item.source_in = o.source_in + cut;
                    }
                }
            }
            Some(false) => {
                // Extending into the next item pushes it, and those after it, forward, as on
                // the main track; within the source and the main track's length.
                let latest = (after_start + room).min(total).min(
                    o.start
                        .saturating_add(source_end.saturating_sub(o.source_in)),
                );
                let end = (o.end() + dt).clamp(o.start + 1, latest.max(o.start + 1));
                item.duration = end - o.start;
                push = (end - after_start).max(0);
            }
        }
        item.fit_fades();
        let ids: std::collections::HashSet<u64> = following.iter().map(|i| i.id).collect();
        for slot in self.project.tracks.items.iter_mut() {
            if slot.id == item.id {
                *slot = item.clone();
            } else if ids.contains(&slot.id) {
                let start = base
                    .iter()
                    .find(|i| i.id == slot.id)
                    .map_or(slot.start, |i| i.start);
                slot.start = start + push;
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            let before = self.layers.item_drag.take().unwrap().before;
            self.project = before;
        } else if ctx.input(|i| !i.pointer.primary_down()) {
            let before = self.layers.item_drag.take().unwrap().before;
            self.changed(before);
        }
    }
}

fn level_y(row: Rect, db: f32) -> f32 {
    row.top() + 2. + (12. - db.clamp(-60., 12.)) / 72. * (row.height() - 4.).max(1.)
}
fn level_delta(row: Rect, dy: f32) -> f32 {
    -72. * dy / (row.height() - 4.).max(1.)
}

impl MiniCut {
    fn automation_gesture(&mut self, ui: &egui::Ui, rows: [Rect; 2], anchor: f64) -> bool {
        let ctx = ui.ctx();
        let total = self.project.duration();
        let zoom = self.zoom as f64;
        let center = rows[0].center().x;
        let tick = |x: f32, base: f64| {
            (base + (x - center) as f64 * 30. / zoom)
                .round()
                .clamp(0., total as f64) as Tick
        };
        let x = |t: Tick| center + ((t as f64 - anchor) * zoom / 30.) as f32;
        let pos = ctx.input(|i| i.pointer.interact_pos());
        let hover = pos.and_then(|p| {
            rows.iter()
                .position(|r| r.contains(p) && ctx.layer_id_at(p) == Some(ui.layer_id()))
        });
        if let Some(lane) = hover {
            self.layers.active_audio = lane;
        }
        let add = std::mem::take(&mut self.layers.add_point);
        if self.layers.draft.is_some() || total == 0 {
            return false;
        }
        if add {
            let lane = self.layers.active_audio;
            let t = pos
                .filter(|_| hover.is_some())
                .map_or(self.playhead, |p| tick(p.x, anchor));
            let before = self.project.clone();
            self.project.tracks.curves[lane].insert(t);
            self.project.version = self.project.version.max(11);
            self.changed(before);
        }
        if self.layers.automation && ctx.input(|i| i.pointer.secondary_clicked()) {
            if let (Some(lane), Some(p)) = (hover, pos) {
                let points = &self.project.tracks.curves[lane].0;
                if let Some((i, _)) = points
                    .iter()
                    .enumerate()
                    .map(|(i, &(t, v))| (i, p.distance(Pos2::new(x(t), level_y(rows[lane], v)))))
                    .filter(|(_, d)| *d <= 7.)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                {
                    let before = self.project.clone();
                    self.project.tracks.curves[lane].0.remove(i);
                    self.changed(before);
                }
            }
        }
        let press = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers,
                } => Some((*pos, *modifiers)),
                _ => None,
            })
        });
        if let Some((p, m)) = press.filter(|(p, _)| ctx.layer_id_at(*p) == Some(ui.layer_id())) {
            if let Some(lane) = rows.iter().position(|r| r.contains(p)) {
                let row = rows[lane];
                let t = tick(p.x, anchor);
                let curve = &self.project.tracks.curves[lane];
                let target = if m.command && m.alt {
                    Some(GainTarget::Range)
                } else if self.layers.automation
                    && !m.command
                    && !m.alt
                    && p.x >= x(0) - 4.
                    && p.x <= x(total) + 4.
                {
                    let near = curve
                        .0
                        .iter()
                        .enumerate()
                        .map(|(i, &(pt, db))| (i, p.distance(Pos2::new(x(pt), level_y(row, db)))))
                        .filter(|(_, d)| *d <= 7.)
                        .min_by(|a, b| a.1.total_cmp(&b.1));
                    let i = curve.0.partition_point(|&(pt, _)| pt <= t);
                    if let Some((i, _)) = near {
                        (!m.shift).then_some(GainTarget::Point(i))
                    } else if i > 0
                        && i < curve.0.len()
                        && (p.y - level_y(row, curve.at(t as f64))).abs() < 7.
                    {
                        let j = i - 1;
                        let pts = &curve.0;
                        let (a, b) = (pts[j], pts[j + 1]);
                        // The flat floor (or top) of an earlier valley moves as a whole.
                        let floor = j > 0
                            && j + 2 < pts.len()
                            && (a.1 - b.1).abs() < 0.01
                            && (pts[j - 1].1 - a.1).abs() > 0.01
                            && (pts[j + 2].1 - b.1).abs() > 0.01;
                        Some(if m.shift || floor || b.0 - a.0 < 3 {
                            GainTarget::Line(j)
                        } else {
                            GainTarget::Carve(j)
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(target) = target {
                    self.playing = false;
                    self.playback.stop();
                    self.playhead = self.view_tick.round() as Tick;
                    self.slide = None;
                    self.layers.automation = true;
                    self.layers.drag = Some(GainDrag {
                        lane,
                        origin: p,
                        tick: t,
                        anchor,
                        initial: curve.clone(),
                        target,
                    });
                }
            }
        }
        let captured = self.layers.drag.is_some();
        let mut live = None;
        if let Some(d) = &self.layers.drag {
            let p = pos.unwrap_or(d.origin);
            let t = tick(p.x, d.anchor);
            let row = rows[d.lane];
            let delta = level_delta(row, p.y - d.origin.y);
            let mut curve = d.initial.clone();
            match d.target {
                GainTarget::Point(i) => {
                    let min = i.checked_sub(1).map_or(0, |j| curve.0[j].0 + 1);
                    let max = curve.0.get(i + 1).map_or(total, |p| (p.0 - 1).min(total));
                    if min <= max {
                        curve.0[i].0 = (curve.0[i].0 + t - d.tick).clamp(min, max);
                    }
                    curve.0[i].1 = (curve.0[i].1 + delta).clamp(-60., 12.);
                }
                GainTarget::Line(i) => {
                    let a = curve.0[i].1;
                    let b = curve.0[i + 1].1;
                    let delta = delta.clamp(-60. - a.min(b), 12. - a.max(b));
                    curve.0[i].1 += delta;
                    curve.0[i + 1].1 += delta;
                }
                GainTarget::Carve(i) => {
                    // Ramps of a sixth of the segment, at most half a second, each side.
                    let ((ta, _), (tb, _)) = (curve.0[i], curve.0[i + 1]);
                    let ramp = ((tb - ta) as f64 / 6.).round().clamp(1., 15.) as Tick;
                    let (l, r) = (ta + ramp, tb - ramp);
                    let (vl, vr) = (curve.at(l as f64), curve.at(r as f64));
                    let delta = delta.clamp(-60. - vl.min(vr), 12. - vl.max(vr));
                    curve.0.insert(i + 1, (r, vr + delta));
                    curve.0.insert(i + 1, (l, vl + delta));
                }
                GainTarget::Range => {
                    curve.insert(d.tick);
                    curve.insert(t);
                    let bounds = Rect::from_min_max(
                        Pos2::new(x(t.min(d.tick)), row.top()),
                        Pos2::new(x(t.max(d.tick)), row.bottom()),
                    )
                    .intersect(row);
                    if bounds.is_positive() {
                        ui.painter().rect_filled(
                            bounds,
                            1,
                            Color32::from_rgba_unmultiplied(138, 193, 183, 45),
                        );
                    }
                }
            }
            if !matches!(d.target, GainTarget::Range) {
                let value = match d.target {
                    GainTarget::Point(i) | GainTarget::Line(i) => curve.0[i].1,
                    GainTarget::Carve(i) => curve.0[i + 1].1,
                    _ => 0.,
                };
                ui.painter().with_clip_rect(row).text(
                    Pos2::new(p.x + 8., p.y.clamp(row.top() + 8., row.bottom() - 2.)),
                    Align2::LEFT_BOTTOM,
                    format!("{value:+.1} dB"),
                    FontId::monospace(10.),
                    theme::c(Color32::WHITE),
                );
            }
            if ctx.input(|i| !i.focused || i.key_pressed(Key::Escape)) {
                self.layers.drag = None;
            } else if ctx.input(|i| i.pointer.primary_released()) {
                let before = self.project.clone();
                self.project.tracks.curves[d.lane] = curve;
                self.project.version = self.project.version.max(11);
                self.layers.drag = None;
                self.changed(before);
            } else {
                live = Some((d.lane, curve));
            }
        }
        if self.layers.automation {
            for (lane, row) in rows.into_iter().enumerate() {
                if lane == 1
                    && self.layers.focus != Some(Kind::Audio)
                    && !self
                        .project
                        .tracks
                        .items
                        .iter()
                        .any(|i| i.kind == Kind::Audio)
                {
                    continue;
                }
                let curve = live
                    .as_ref()
                    .filter(|(l, _)| *l == lane)
                    .map_or(&self.project.tracks.curves[lane], |(_, c)| c);
                let p = ui.painter().with_clip_rect(row);
                let color = theme::c(Color32::from_rgb(238, 201, 126));
                let mut last = Pos2::new(x(0), level_y(row, curve.at(0.)));
                for &(t, v) in &curve.0 {
                    if t > total {
                        break;
                    }
                    let pt = Pos2::new(x(t), level_y(row, v));
                    p.line_segment([last, pt], Stroke::new(1.5_f32, color));
                    if pt.x >= row.left() - 4. && pt.x <= row.right() + 4. {
                        p.circle_filled(pt, 3.6, color);
                    }
                    last = pt;
                }
                p.line_segment(
                    [
                        last,
                        Pos2::new(x(total), level_y(row, curve.at(total as f64))),
                    ],
                    Stroke::new(1.5_f32, color),
                );
            }
        }
        captured
    }
}

/// ⇧ or ⌘ held: a click or box adds to the track selection. Read from the press as well, as
/// the main track does, so a press that carries the key counts.
fn adding(ui: &egui::Ui) -> bool {
    ui.input(|i| {
        i.modifiers.shift
            || i.modifiers.command
            || i.events.iter().any(|e| {
                matches!(e, egui::Event::PointerButton { modifiers, .. }
                    if modifiers.shift || modifiers.command)
            })
    })
}
