use super::*;
use minicut::tracks::{
    title_size, Backdrop, Decoration, Item, Kind, TextAlignment, Typography, FONTS, TEXT_STYLES,
};

/// The text panel's tabs: what it says, how it looks, where it sits, and when it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum TextTab {
    #[default]
    Text,
    Style,
    Layout,
    Timing,
}
impl TextTab {
    const ALL: [(Self, &'static str, &'static str); 4] = [
        (
            Self::Text,
            "Text",
            "The words, and a ready-made style to start from",
        ),
        (
            Self::Style,
            "Style",
            "Font, size, color, background and decoration",
        ),
        (
            Self::Layout,
            "Layout",
            "Alignment and where the title sits in the frame",
        ),
        (
            Self::Timing,
            "Timing",
            "When the title shows, and how it fades in and out",
        ),
    ];
}

impl MiniCut {
    pub(super) fn add_title(&mut self, time: Tick) {
        if let Some(before) = self.layers.text_before.take() {
            self.changed(before);
        }
        if self.project.duration() == 0 {
            return;
        }
        let start = time.clamp(0, self.project.duration() - 1);
        if let Some(item) = self
            .project
            .tracks
            .items
            .iter()
            .find(|i| i.kind == Kind::Text && i.start <= start && start < i.end())
        {
            self.layers.text_selected = Some(item.id);
        } else {
            let before = self.project.clone();
            let end = self
                .project
                .tracks
                .items
                .iter()
                .filter(|i| i.kind == Kind::Text && i.start > start)
                .map(|i| i.start)
                .min()
                .unwrap_or(self.project.duration());
            let id = self.project.alloc_id();
            self.project.tracks.items.push(Item {
                id,
                kind: Kind::Text,
                start,
                duration: (end - start).min(90),
                source_in: 0,
                media: None,
                text: "Your text".into(),
                typography: Typography::default(),
                overlay: Default::default(),
                effects: Default::default(),
            });
            self.project.version = self.project.version.max(14);
            self.layers.text_selected = Some(id);
            self.changed(before);
        }
        self.layers.text_panel = true;
        self.layers.image_panel = false;
        self.inspector_tab = None;
        self.seek(start, Duration::ZERO);
    }
    pub(super) fn text_inspector(&mut self, ctx: &egui::Context) {
        let active = self
            .layers
            .text_selected
            .and_then(|id| {
                self.project
                    .tracks
                    .items
                    .iter()
                    .position(|i| i.id == id && i.kind == Kind::Text)
            })
            .or_else(|| {
                self.project.tracks.items.iter().position(|i| {
                    i.kind == Kind::Text && i.start <= self.playhead && self.playhead < i.end()
                })
            });
        let mut item = active.map(|i| self.project.tracks.items[i].clone());
        // The titles selected together on the timeline, when the one shown is one of them.
        let group: Vec<u64> = self
            .selected_items()
            .into_iter()
            .filter(|id| {
                self.project
                    .tracks
                    .items
                    .iter()
                    .any(|i| i.id == *id && i.kind == Kind::Text)
            })
            .collect();
        let shown = item.as_ref().map(|i| i.id);
        let several =
            (group.len() > 1 && shown.is_some_and(|id| group.contains(&id))).then_some(group.len());
        let mut add = false;
        let mut remove = false;
        let mut reveal = false;
        egui::SidePanel::right("text-inspector")
            .exact_width(theme::INSPECTOR_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| theme::workspace(ui, 10, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 12.0);
                ui.horizontal(|ui| {
                    theme::panel_title(ui, "Text");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        add = ui.add_enabled(
                            self.project.duration() > 0,
                            egui::Button::new("Add text").frame(false),
                        ).clicked();
                    });
                });
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let width = (ui.available_width() - 24.0) / 4.0;
                    for (tab, name, tip) in TextTab::ALL {
                        let r = crate::controls::quiet_button(ui, name, self.layers.text_tab == tab, width)
                            .on_hover_text(tip);
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(format!("test-text-tab-{name}")), r.rect));
                        if r.clicked() {
                            self.layers.text_tab = tab;
                        }
                    }
                });
                if let Some(n) = several {
                    ui.label(
                        egui::RichText::new(format!("{n} titles selected · changes to the look apply to all"))
                            .size(11.0).color(muted()),
                    );
                }
                ui.add_space(6.0);
                let tab = self.layers.text_tab;
                egui::ScrollArea::vertical()
                    .id_salt("text-controls")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let Some(d) = &mut item else {
                            ui.add_space(20.0);
                            ui.label(
                                egui::RichText::new(
                                    "Add text at the playhead, or select a text clip on the timeline.",
                                ).color(muted()).size(12.0),
                            );
                            return;
                        };
                        // While the item is being moved or trimmed, judge by where it was when the
                        // drag began, so the button doesn't flicker in and out (and shift the
                        // panel) as an edge passes the playhead.
                        let shown_item = match &self.layers.item_drag {
                            Some(drag) if drag.original.id == d.id => &drag.original,
                            _ => &*d,
                        };
                        let outside =
                            self.playhead < shown_item.start || self.playhead >= shown_item.end();
                        #[cfg(test)]
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(egui::Id::new("test-reveal"), outside));
                        if outside {
                            reveal = crate::controls::quiet_button(
                                ui, "Show in preview", false, ui.available_width(),
                            ).clicked();
                            ui.add_space(8.0);
                        }
                        if tab == TextTab::Text {
                        crate::controls::card(ui, |ui| {
                        text_section(ui, "Content");
                        ui.add(
                            egui::TextEdit::multiline(&mut d.text)
                                .hint_text("Title")
                                .desired_rows(2)
                                .desired_width(f32::INFINITY)
                                .char_limit(256)
                                .margin(Vec2::splat(10.0)),
                        );
                        ui.checkbox(&mut d.typography.subtitle_enabled, "Subtitle");
                        if d.typography.subtitle_enabled {
                            ui.add(
                                egui::TextEdit::multiline(&mut d.typography.subtitle)
                                    .hint_text("Subtitle")
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY)
                                    .char_limit(256)
                                    .margin(Vec2::splat(10.0)),
                            );
                        }
                        });
                        ui.add_space(2.0);
                        crate::controls::card(ui, |ui| {
                        text_section(ui, "Styles");
                        for row in 0..3 {
                            ui.horizontal(|ui| {
                                let width = (ui.available_width() - 10.0) / 2.0;
                                for index in row * 2..row * 2 + 2 {
                                    if title_style_card(ui, index, width) {
                                        d.typography.apply_preset(index);
                                    }
                                }
                            });
                        }
                        });
                        }
                        if tab == TextTab::Style {
                        crate::controls::card(ui, |ui| {
                        text_section(ui, "Typography");
                        egui::ComboBox::from_id_salt("title-font")
                            .width(ui.available_width())
                            .selected_text(FONTS[d.typography.font])
                            .show_ui(ui, |ui| {
                                for (i, name) in FONTS.iter().enumerate() {
                                    ui.selectable_value(&mut d.typography.font, i, *name);
                                }
                            });
                        title_size_control(ui, "Title size", &mut d.typography.size);
                        if d.typography.subtitle_enabled {
                            title_size_control(ui, "Subtitle size", &mut d.typography.subtitle_size);
                        }
                        ui.horizontal(|ui| {
                            ui.label("Color");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.color_edit_button_srgb(&mut d.typography.color);
                            });
                        });
                        ui.checkbox(&mut d.typography.shadow, "Shadow");
                        let mut opacity = d.typography.opacity * 100.0;
                        if control(ui, "Opacity %", &mut opacity, 0.0..=100.0, 100.0, false) {
                            d.typography.opacity = (opacity / 100.0).clamp(0.0, 1.0);
                        }
                        });
                        ui.add_space(2.0);
                        crate::controls::card(ui, |ui| {
                        text_section(ui, "Background");
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 20.0) / 3.0;
                            for (label, bg) in [
                                ("None", Backdrop::None),
                                ("Black", Backdrop::Black),
                                ("Paper", Backdrop::White),
                            ] {
                                if crate::controls::quiet_button(
                                    ui, label, d.typography.background == bg, width,
                                ).clicked() {
                                    d.typography.background = bg;
                                }
                            }
                        });
                        if d.typography.background != Backdrop::None {
                            let mut opacity = d.typography.background_opacity * 100.0;
                            let changed = ui.push_id("background-opacity", |ui| {
                                control(ui, "Opacity %", &mut opacity, 0.0..=100.0, 100.0, false)
                            }).inner;
                            if changed {
                                d.typography.background_opacity = (opacity / 100.0).clamp(0.0, 1.0);
                            }
                        }
                        ui.add_space(6.0);
                        text_section(ui, "Decoration");
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 20.0) / 3.0;
                            for (label, decoration) in [
                                ("None", Decoration::None),
                                ("Line", Decoration::Rule),
                                ("Accent", Decoration::Accent),
                            ] {
                                if crate::controls::quiet_button(
                                    ui, label, d.typography.decoration == decoration, width,
                                ).clicked() {
                                    d.typography.decoration = decoration;
                                }
                            }
                        });
                        });
                        }
                        if tab == TextTab::Layout {
                        crate::controls::card(ui, |ui| {
                        text_section(ui, "Alignment");
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 20.0) / 3.0;
                            for (icon, label, alignment) in [
                                ("AlignLeft", "Left", TextAlignment::Left),
                                ("AlignCenter", "Center", TextAlignment::Center),
                                ("AlignRight", "Right", TextAlignment::Right),
                            ] {
                                if crate::controls::icon_button(
                                    ui, icon, label, d.typography.alignment == alignment, width,
                                ).clicked() {
                                    d.typography.alignment = alignment;
                                }
                            }
                        });
                        ui.add_space(12.0);
                        text_section(ui, "Position");
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 20.0) / 3.0;
                            for (icon, label, pos) in [
                                ("PlaceTop", "Top", [0.5, 0.18]),
                                ("PlaceMiddle", "Center", [0.5, 0.5]),
                                ("PlaceBottom", "Bottom", [0.5, 0.82]),
                            ] {
                                if crate::controls::icon_button(
                                    ui, icon, label, d.typography.position == pos, width,
                                ).clicked() {
                                    d.typography.position = pos;
                                }
                            }
                        });
                        ui.label(
                            egui::RichText::new("Drag the title in the preview to position it.")
                                .size(11.0).color(muted()),
                        );
                        });
                        crate::controls::card(ui, |ui| {
                        text_section(ui, "Spacing");
                        let mut line_height = d.typography.line_height;
                        if control(
                            ui,
                            "Line height",
                            &mut line_height,
                            minicut::tracks::LINE_HEIGHT,
                            minicut::tracks::DEFAULT_LINE_HEIGHT,
                            false,
                        ) {
                            d.typography.line_height = (line_height * 100.0).round() / 100.0;
                        }
                        ui.label(
                            egui::RichText::new("Space between lines of the title, and of the subtitle, as a multiple of the type size.")
                                .size(11.0).color(muted()),
                        );
                        });
                        }
                        if tab == TextTab::Timing {
                        crate::controls::card(ui, |ui| {
                        text_section(ui, "Timing");
                        egui::Grid::new("title-timing")
                            .spacing([24.0, 14.0])
                            .show(ui, |ui| {
                                let mut start = model::seconds(d.start);
                                let mut duration = model::seconds(d.duration);
                                ui.label("Start");
                                if ui.add(
                                    egui::DragValue::new(&mut start)
                                        .speed(1.0 / 30.0)
                                        .range(0.0..=model::seconds(self.project.duration() - 1))
                                        .suffix(" s"),
                                ).changed() {
                                    d.start = model::ticks(start);
                                    d.duration = d.duration.min(self.project.duration() - d.start);
                                }
                                ui.end_row();
                                ui.label("Duration");
                                if ui.add(
                                    egui::DragValue::new(&mut duration)
                                        .speed(1.0 / 30.0)
                                        .range(1.0 / 30.0..=model::seconds(self.project.duration() - d.start))
                                        .suffix(" s"),
                                ).changed() {
                                    d.duration = model::ticks(duration).max(1);
                                    // Fades never last longer than the title.
                                    let t = &mut d.typography;
                                    t.fade_out = t.fade_out.min(d.duration);
                                    t.fade_in = t.fade_in.min(d.duration - t.fade_out);
                                }
                                ui.end_row();
                            });
                        });
                        crate::controls::card(ui, |ui| {
                        text_section(ui, "Fades");
                        let max = d.duration.min(minicut::transitions::MAX_DURATION);
                        let t = &mut d.typography;
                        let mut fade_in = model::seconds(t.fade_in) as f32;
                        if control(ui, "Fade in · s", &mut fade_in, 0.0..=model::seconds(max) as f32, 0.0, false) {
                            t.fade_in = model::ticks(fade_in as f64).clamp(0, max);
                            t.fade_out = t.fade_out.min(d.duration - t.fade_in);
                        }
                        let mut fade_out = model::seconds(t.fade_out) as f32;
                        if control(ui, "Fade out · s", &mut fade_out, 0.0..=model::seconds(max) as f32, 0.0, false) {
                            t.fade_out = model::ticks(fade_out as f64).clamp(0, max);
                            t.fade_in = t.fade_in.min(d.duration - t.fade_out);
                        }
                        ui.label(
                            egui::RichText::new("The title appears and disappears gradually instead of cutting in and out.")
                                .size(11.0).color(muted()),
                        );
                        });
                        if let Err(error) = self.project.tracks.validate_item(&self.project, d) {
                            ui.colored_label(Color32::LIGHT_RED, error);
                        }
                        }
                        ui.add_space(2.0);
                        remove = crate::controls::quiet_button(
                            ui, "Remove text", false, ui.available_width(),
                        ).clicked();
                    });
            }));
        if let (Some(index), Some(mut item)) = (active, item) {
            let (w, h) = self.project.canvas();
            // With several titles selected, a change to the look goes to all of them; what
            // each one says and where it sits in time stay its own.
            let others: Vec<usize> = if group.len() > 1 && group.contains(&item.id) {
                let old = &self.project.tracks.items[index].typography;
                let mut changed = Vec::new();
                for (i, other) in self.project.tracks.items.iter().enumerate() {
                    if i == index || !group.contains(&other.id) {
                        continue;
                    }
                    let mut copy = other.clone();
                    copy.typography = carry_style(old, &item.typography, &other.typography);
                    copy.fit_fades();
                    minicut::tracks::keep_aligned_edge(other, &mut copy, w as f32, h as f32);
                    if copy != *other {
                        changed.push((i, copy));
                    }
                }
                if !changed.is_empty() && self.layers.text_before.is_none() {
                    self.layers.text_before = Some(self.project.clone());
                }
                changed
                    .into_iter()
                    .map(|(i, copy)| {
                        self.project.tracks.items[i] = copy;
                        i
                    })
                    .collect()
            } else {
                Vec::new()
            };
            if !others.is_empty() {
                self.dirty_at = Some(Instant::now());
                self.request_preview(Duration::from_millis(35));
            }
            minicut::tracks::keep_aligned_edge(
                &self.project.tracks.items[index],
                &mut item,
                w as f32,
                h as f32,
            );
            if item != self.project.tracks.items[index]
                && self
                    .project
                    .tracks
                    .validate_item(&self.project, &item)
                    .is_ok()
                && item.end() <= self.project.duration()
            {
                if self.layers.text_before.is_none() {
                    self.layers.text_before = Some(self.project.clone());
                }
                // Fades and transparency are format 16, line height 17: older versions would
                // show the title without them.
                let t = &item.typography;
                let fades = t.fade_in > 0
                    || t.fade_out > 0
                    || t.opacity < 1.0
                    || t.background_opacity < 1.0;
                let spaced = t.line_height != minicut::tracks::DEFAULT_LINE_HEIGHT;
                self.project.tracks.items[index] = item;
                self.project.version = self.project.version.max(if spaced {
                    17
                } else if fades {
                    16
                } else {
                    14
                });
                self.dirty_at = Some(Instant::now());
                self.request_preview(Duration::from_millis(35));
            }
        }
        if !ctx.input(|i| i.pointer.primary_down()) && !ctx.wants_keyboard_input() {
            if let Some(before) = self.layers.text_before.take() {
                self.changed(before);
            }
        }
        if remove {
            let before = self
                .layers
                .text_before
                .take()
                .unwrap_or_else(|| self.project.clone());
            if let Some(id) = active.map(|i| self.project.tracks.items[i].id) {
                // Every selected title goes when the one shown is among them.
                let gone: std::collections::HashSet<u64> = if group.contains(&id) {
                    group.iter().copied().collect()
                } else {
                    [id].into()
                };
                self.project.tracks.items.retain(|i| !gone.contains(&i.id));
                if self.layers.selected.is_some_and(|s| gone.contains(&s)) {
                    self.layers.selected = None;
                    self.layers.group.clear();
                }
            }
            self.layers.text_selected = None;
            self.changed(before);
        } else if reveal {
            if let Some(i) = active {
                self.seek(self.project.tracks.items[i].start, Duration::ZERO);
            }
        }
        if add {
            self.add_title(self.playhead);
        }
    }
    pub(super) fn title_frame(&mut self, ui: &egui::Ui, dest: Rect) -> bool {
        let Some(index) = self.project.tracks.items.iter().position(|i| {
            i.kind == Kind::Text && i.start <= self.playhead && self.playhead < i.end()
        }) else {
            return false;
        };
        let item = &self.project.tracks.items[index];
        let (w, h, _) = title_size(&item.text, &item.typography, dest.width(), dest.height());
        let center = dest.min
            + Vec2::new(
                item.typography.position[0] * dest.width(),
                item.typography.position[1] * dest.height(),
            );
        let bounds = Rect::from_center_size(center, Vec2::new(w.max(20.), h)).expand(7.);
        let response = ui.interact(
            bounds.intersect(dest),
            ui.id().with("title-position"),
            Sense::click_and_drag(),
        );
        let selected = self.layers.text_selected == Some(item.id);
        if selected || response.hovered() {
            ui.painter().with_clip_rect(dest).rect_stroke(
                bounds,
                3,
                Stroke::new(1.0_f32, accent()),
                StrokeKind::Inside,
            );
        }
        if response.drag_started() {
            let id = item.id;
            let position = item.typography.position;
            if let Some(before) = self.layers.text_before.take() {
                self.changed(before);
            }
            self.layers.text_drag = Some((
                self.project.clone(),
                response.interact_pointer_pos().unwrap() - response.drag_delta(),
                position,
            ));
            self.layers.text_selected = Some(id);
            self.playing = false;
            self.playback.stop();
        }
        if let Some((_, origin, initial)) = &self.layers.text_drag {
            if let Some(p) = response.interact_pointer_pos() {
                let delta = p - *origin;
                let style = &mut self.project.tracks.items[index].typography;
                style.position = [
                    (initial[0] + delta.x / dest.width()).clamp(0., 1.),
                    (initial[1] + delta.y / dest.height()).clamp(0., 1.),
                ];
                self.project.version = self.project.version.max(14);
                self.dirty_at = Some(Instant::now());
                self.request_preview(Duration::from_millis(30));
            }
        }
        if response.drag_stopped() {
            if let Some((before, _, _)) = self.layers.text_drag.take() {
                self.changed(before);
            }
        }
        response.hovered() || response.dragged() || response.drag_stopped()
    }
}

fn text_section(ui: &mut egui::Ui, title: &str) {
    crate::controls::section_heading(ui, title);
}
fn title_size_control(ui: &mut egui::Ui, label: &str, size: &mut f32) {
    ui.label(label);
    ui.add(
        egui::Slider::new(size, 0.015..=0.3).custom_formatter(|v, _| format!("{:.0}", v * 1080.)),
    );
}
fn title_style_card(ui: &mut egui::Ui, index: usize, width: f32) -> bool {
    let id = egui::Id::new(("text-style-preview", index));
    let texture = ui
        .ctx()
        .data(|d| d.get_temp::<TextureHandle>(id))
        .unwrap_or_else(|| {
            let mut typography = Typography {
                position: [0.5, 0.5],
                size: 0.16,
                subtitle: "A little more to say".into(),
                subtitle_size: 0.08,
                ..Default::default()
            };
            typography.apply_preset(index);
            typography.size *= 3.;
            typography.subtitle_size = 0.10;
            let item = Item {
                id: 0,
                kind: Kind::Text,
                start: 0,
                duration: 1,
                source_in: 0,
                media: None,
                text: "Your story".into(),
                typography,
                overlay: Default::default(),
                effects: Default::default(),
            };
            let mut rgb = [44, 52, 57].repeat(280 * 132);
            minicut::tracks::paint_title(&item, 280, 132, &mut rgb);
            let texture = ui.ctx().load_texture(
                format!("text-style-{index}"),
                egui::ColorImage::from_rgb([280, 132], &rgb),
                egui::TextureOptions::LINEAR,
            );
            ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, width * 132. / 280. + 25.), Sense::click());
    ui.painter()
        .rect_filled(rect, 5, theme::c(Color32::from_rgb(33, 36, 38)));
    let image = Rect::from_min_max(
        rect.min + Vec2::splat(2.),
        Pos2::new(rect.right() - 2., rect.bottom() - 25.),
    );
    ui.painter().image(
        texture.id(),
        image,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
        Color32::WHITE,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 8., rect.bottom() - 12.),
        Align2::LEFT_CENTER,
        TEXT_STYLES[index],
        FontId::proportional(11.),
        if response.hovered() {
            accent()
        } else {
            muted()
        },
    );
    if response.hovered() {
        ui.painter()
            .rect_stroke(rect, 5, Stroke::new(1.0_f32, accent()), StrokeKind::Inside);
    }
    response.on_hover_text(TEXT_STYLES[index]).clicked()
}

/// `other` with every look setting that differs between `old` and `new` taken from `new`. The
/// subtitle is a title's own words, so it is left alone.
fn carry_style(
    old: &minicut::tracks::Typography,
    new: &minicut::tracks::Typography,
    other: &minicut::tracks::Typography,
) -> minicut::tracks::Typography {
    let (Ok(serde_json::Value::Object(old)), Ok(serde_json::Value::Object(new))) =
        (serde_json::to_value(old), serde_json::to_value(new))
    else {
        return other.clone();
    };
    let Ok(serde_json::Value::Object(mut out)) = serde_json::to_value(other) else {
        return other.clone();
    };
    for (key, value) in new {
        if key != "subtitle" && old.get(&key) != Some(&value) {
            out.insert(key, value);
        }
    }
    serde_json::from_value(serde_json::Value::Object(out)).unwrap_or_else(|_| other.clone())
}
