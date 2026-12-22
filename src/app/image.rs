//! The Image panel: an image on the top (B-roll) track as a layer over the main picture —
//! its size and place in the frame, how solid it is, which plain background is taken out, and
//! how it fades in and out.
use super::*;
use minicut::tracks::{Item, Key, Kind};

/// Gap between the frame's edge and an image placed against it, as a share of the frame's
/// shorter side.
const MARGIN: f32 = 0.05;

impl MiniCut {
    /// The image the panel edits: the selected top-track image, else the one at the playhead.
    pub(super) fn image_item(&self) -> Option<usize> {
        let is_image = |i: &Item| {
            i.kind == Kind::Broll
                && i.media
                    .and_then(|m| self.project.media(m))
                    .is_some_and(Media::is_image)
        };
        let items = &self.project.tracks.items;
        self.layers
            .selected
            .and_then(|id| items.iter().position(|i| i.id == id && is_image(i)))
            .or_else(|| {
                items.iter().position(|i| {
                    is_image(i) && i.start <= self.playhead && self.playhead < i.end()
                })
            })
    }
    /// Opens the Image panel on an image item.
    pub(super) fn open_image_panel(&mut self, id: u64) {
        self.layers.image_panel = true;
        self.layers.text_panel = false;
        self.inspector_tab = None;
        self.layers.selected = Some(id);
        self.layers.group.clear();
        self.selection.set(None);
    }
    pub(super) fn image_inspector(&mut self, ctx: &egui::Context) {
        let active = self.image_item();
        let mut item = active.map(|i| self.project.tracks.items[i].clone());
        let (cw, ch) = self.project.canvas();
        let (cw, ch) = (cw as f32, ch as f32);
        let aspect = item
            .as_ref()
            .and_then(|i| i.media)
            .and_then(|m| self.project.media(m))
            .map_or(16.0 / 9.0, |m| m.width as f32 / m.height.max(1) as f32);
        let mut remove = false;
        let mut reveal = false;
        egui::SidePanel::right("image-inspector")
            .exact_width(theme::INSPECTOR_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                theme::workspace(ui, 10, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 12.0);
                    theme::panel_title(ui, "Image");
                    egui::ScrollArea::vertical()
                        .id_salt("image-controls")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let Some(d) = &mut item else {
                                ui.add_space(20.0);
                                ui.label(
                                    egui::RichText::new(
                                        "Drag an image from the media library onto the B-roll track, or select one there.",
                                    )
                                    .color(muted())
                                    .size(12.0),
                                );
                                return;
                            };
                            if self.playhead < d.start || self.playhead >= d.end() {
                                reveal = crate::controls::quiet_button(
                                    ui,
                                    "Show in preview",
                                    false,
                                    ui.available_width(),
                                )
                                .clicked();
                            }
                            self.image_place_card(ui, d, (cw, ch), aspect);
                            image_look_card(ui, d);
                            image_fades_card(ui, d);
                            if let Err(error) = self.project.tracks.validate_item(&self.project, d) {
                                ui.colored_label(Color32::LIGHT_RED, error);
                            }
                            ui.add_space(2.0);
                            let r = crate::controls::quiet_button(
                                ui,
                                "Remove image",
                                false,
                                ui.available_width(),
                            );
                            #[cfg(test)]
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(egui::Id::new("test-image-remove"), r.rect)
                            });
                            remove = r.clicked();
                        });
                })
            });
        if let (Some(index), Some(mut item)) = (active, item) {
            item.effects.transform.sanitize();
            if item != self.project.tracks.items[index]
                && self
                    .project
                    .tracks
                    .validate_item(&self.project, &item)
                    .is_ok()
            {
                if self.layers.image_before.is_none() {
                    self.layers.image_before = Some(self.project.clone());
                }
                // Size and place are item settings (format 12); opacity, fades and a removed
                // background are format 18: older versions would show the image without them.
                if !item.overlay.is_default() {
                    self.project.version = self.project.version.max(18);
                }
                if item.effects != model::Effects::default() {
                    self.project.version = self.project.version.max(12);
                }
                self.project.tracks.items[index] = item;
                self.dirty_at = Some(Instant::now());
                self.request_preview(Duration::from_millis(35));
            }
        }
        if !ctx.input(|i| i.pointer.primary_down()) && !ctx.wants_keyboard_input() {
            if let Some(before) = self.layers.image_before.take() {
                self.changed(before);
            }
        }
        if remove {
            let before = self
                .layers
                .image_before
                .take()
                .unwrap_or_else(|| self.project.clone());
            if let Some(i) = active {
                let id = self.project.tracks.items[i].id;
                self.project.tracks.items.retain(|x| x.id != id);
                if self.layers.selected == Some(id) {
                    self.layers.selected = None;
                    self.layers.group.clear();
                }
            }
            self.changed(before);
        } else if reveal {
            if let Some(i) = active {
                self.seek(self.project.tracks.items[i].start, Duration::ZERO);
            }
        }
    }
    /// Size, place in the frame and rotation.
    fn image_place_card(
        &mut self,
        ui: &mut egui::Ui,
        d: &mut Item,
        canvas: (f32, f32),
        aspect: f32,
    ) {
        let t = &mut d.effects.transform;
        crate::controls::card(ui, |ui| {
            crate::controls::section_heading(ui, "Size and position");
            let mut size = t.scale * 100.0;
            let (lo, hi) = (
                minicut::transform::MIN_SCALE * 100.0,
                minicut::transform::MAX_SCALE * 100.0,
            );
            if control(ui, "Size · %", &mut size, lo..=hi, 100.0, false) {
                // Placed against an edge, it stays against that edge as it grows or shrinks.
                let place = placement(t, canvas, aspect);
                t.scale = (size / 100.0).clamp(lo / 100.0, hi / 100.0);
                if let Some((col, row)) = place {
                    (t.x, t.y) = place_at(col, row, t.scale, canvas, aspect);
                }
            }
            ui.add_space(2.0);
            // Nine places: corners, edges and the middle.
            let current = placement(t, canvas, aspect);
            for row in 0..3 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let width = (ui.available_width() - 12.0) / 3.0;
                    for col in 0..3 {
                        let r = crate::controls::place_button(
                            ui,
                            col,
                            row,
                            current == Some((col, row)),
                            width,
                        )
                        .on_hover_text(place_name(col, row));
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                egui::Id::new(format!("test-image-place-{col}-{row}")),
                                r.rect,
                            )
                        });
                        if r.clicked() {
                            t.rotation = 0.0;
                            (t.x, t.y) = place_at(col, row, t.scale, canvas, aspect);
                        }
                    }
                });
            }
            let mut x = t.x * 100.0;
            if ui
                .push_id("image-x", |ui| {
                    control(ui, "Left – right · %", &mut x, -100.0..=100.0, 0.0, false)
                })
                .inner
            {
                t.x = x / 100.0;
            }
            let mut y = t.y * 100.0;
            if ui
                .push_id("image-y", |ui| {
                    control(ui, "Up – down · %", &mut y, -100.0..=100.0, 0.0, false)
                })
                .inner
            {
                t.y = y / 100.0;
            }
            control(
                ui,
                "Rotation · °",
                &mut t.rotation,
                -180.0..=180.0,
                0.0,
                false,
            );
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 10.0) / 2.0;
                if crate::controls::quiet_button(ui, "Fit the frame", false, width)
                    .on_hover_text("The whole image, as large as fits, in the middle")
                    .clicked()
                {
                    (t.scale, t.x, t.y, t.rotation) = (1.0, 0.0, 0.0, 0.0);
                }
                if crate::controls::quiet_button(ui, "Fill the frame", false, width)
                    .on_hover_text("Cover the whole frame, cutting off what reaches past it")
                    .clicked()
                {
                    t.rotation = 0.0;
                    t.fill(canvas.0 / canvas.1, aspect);
                }
            });
            ui.label(
                egui::RichText::new(
                    "Drag the image in the preview to move it, or a corner to resize it.",
                )
                .size(11.0)
                .color(muted()),
            );
        });
    }
}

/// How solid the image is, and which plain background is taken out.
fn image_look_card(ui: &mut egui::Ui, d: &mut Item) {
    crate::controls::card(ui, |ui| {
        crate::controls::section_heading(ui, "Transparency");
        let mut opacity = d.overlay.opacity * 100.0;
        if control(ui, "Opacity · %", &mut opacity, 0.0..=100.0, 100.0, false) {
            d.overlay.opacity = (opacity / 100.0).clamp(0.0, 1.0);
        }
        ui.label("Remove background");
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 20.0) / 3.0;
            for (label, key, tip) in [
                ("None", Key::None, "Show the whole image"),
                (
                    "White",
                    Key::White,
                    "Make a plain white background see-through, as behind a logo",
                ),
                (
                    "Black",
                    Key::Black,
                    "Make a plain black background see-through",
                ),
            ] {
                let r = crate::controls::quiet_button(ui, label, d.overlay.key == key, width)
                    .on_hover_text(tip);
                #[cfg(test)]
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::new(format!("test-image-key-{label}")), r.rect)
                });
                if r.clicked() {
                    d.overlay.key = key;
                }
            }
        });
        ui.label(
            egui::RichText::new(
                "Transparent parts of an image, as in many PNG logos, always let the video show through.",
            )
            .size(11.0)
            .color(muted()),
        );
    });
}

/// How the image appears and disappears.
fn image_fades_card(ui: &mut egui::Ui, d: &mut Item) {
    crate::controls::card(ui, |ui| {
        crate::controls::section_heading(ui, "Fades");
        let max = d.duration.min(minicut::transitions::MAX_DURATION);
        let o = &mut d.overlay;
        let mut fade_in = model::seconds(o.fade_in) as f32;
        if ui
            .push_id("image-fade-in", |ui| {
                control(
                    ui,
                    "Fade in · s",
                    &mut fade_in,
                    0.0..=model::seconds(max) as f32,
                    0.0,
                    false,
                )
            })
            .inner
        {
            o.fade_in = model::ticks(fade_in as f64).clamp(0, max);
            o.fade_out = o.fade_out.min(d.duration - o.fade_in);
        }
        let mut fade_out = model::seconds(o.fade_out) as f32;
        if ui
            .push_id("image-fade-out", |ui| {
                control(
                    ui,
                    "Fade out · s",
                    &mut fade_out,
                    0.0..=model::seconds(max) as f32,
                    0.0,
                    false,
                )
            })
            .inner
        {
            o.fade_out = model::ticks(fade_out as f64).clamp(0, max);
            o.fade_in = o.fade_in.min(d.duration - o.fade_out);
        }
        ui.label(
            egui::RichText::new("The image appears and disappears gradually over the video.")
                .size(11.0)
                .color(muted()),
        );
    });
}

/// The offset (as a share of the frame) that puts an image of this size in place `col`,
/// `row` (0 to 2): against an edge with a small margin, or in the middle.
fn place_at(col: usize, row: usize, scale: f32, canvas: (f32, f32), aspect: f32) -> (f32, f32) {
    let [_, _, pw, ph] = minicut::transform::Transform::picture(canvas, aspect);
    let margin = MARGIN * canvas.0.min(canvas.1);
    let along = |i: usize, size: f32, frame: f32| -> f32 {
        let half = size * scale / 2.0;
        let center = match i {
            0 => margin + half,
            1 => frame / 2.0,
            _ => frame - margin - half,
        };
        // A picture larger than the frame stays centered.
        if half * 2.0 + margin * 2.0 > frame {
            0.0
        } else {
            (center - frame / 2.0) / frame
        }
    };
    (along(col, pw, canvas.0), along(row, ph, canvas.1))
}
/// Which of the nine places the image is in, if any.
fn placement(
    t: &minicut::transform::Transform,
    canvas: (f32, f32),
    aspect: f32,
) -> Option<(usize, usize)> {
    if t.rotation != 0.0 {
        return None;
    }
    // The middle first: an image too large for the edges is there in every place.
    [4, 0, 1, 2, 3, 5, 6, 7, 8]
        .map(|i| (i % 3, i / 3))
        .into_iter()
        .find(|&(col, row)| {
            let (x, y) = place_at(col, row, t.scale, canvas, aspect);
            (x - t.x).abs() < 0.002 && (y - t.y).abs() < 0.002
        })
}
fn place_name(col: usize, row: usize) -> &'static str {
    [
        ["Top left", "Top", "Top right"],
        ["Left", "Middle", "Right"],
        ["Bottom left", "Bottom", "Bottom right"],
    ][row][col]
}
