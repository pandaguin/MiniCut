//! The Settings window: appearance (system, light or dark) and the accent color.
use super::*;
use crate::theme::{convert, Appearance, ACCENTS, CUSTOM, SAGE};

impl MiniCut {
    /// Applies the chosen look, following macOS when the appearance is System.
    pub(super) fn follow_theme(&mut self, ctx: &egui::Context) {
        let system = ctx.input(|i| i.raw.system_theme);
        if theme::set(self.settings.is_light(system), self.settings.accent_color()) {
            theme::apply(ctx);
            ctx.request_repaint();
        }
    }

    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let before = self.settings.clone();
        let mut close = false;
        let width = 452.0;
        egui::Window::new("Settings")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size([width, 0.0])
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(panel())
                    .stroke(Stroke::new(1.0_f32, rule()))
                    .corner_radius(14)
                    .inner_margin(egui::Margin {
                        left: 28,
                        right: 28,
                        top: 24,
                        bottom: 26,
                    }),
            )
            .show(ctx, |ui| {
                ui.set_width(width);
                // Title and close.
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Settings")
                            .size(20.0)
                            .strong()
                            .color(theme::c(Color32::WHITE)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (x, r) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                        let color = if r.hovered() { accent() } else { muted() };
                        let k = x.shrink(7.0);
                        let stroke = Stroke::new(1.5_f32, color);
                        ui.painter()
                            .line_segment([k.left_top(), k.right_bottom()], stroke);
                        ui.painter()
                            .line_segment([k.right_top(), k.left_bottom()], stroke);
                        close = r.on_hover_text("Close · Escape").clicked();
                    });
                });
                ui.add_space(22.0);

                // Appearance.
                caps(ui, "APPEARANCE");
                ui.add_space(10.0);
                let gap = 14.0;
                let tile = Vec2::new((width - 2.0 * gap) / 3.0, 112.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (mode, name) in [
                        (Appearance::System, "System"),
                        (Appearance::Light, "Light"),
                        (Appearance::Dark, "Dark"),
                    ] {
                        let on = self.settings.appearance == mode;
                        let (rect, r) = ui.allocate_exact_size(tile, Sense::click());
                        let p = ui.painter();
                        let preview = Rect::from_min_size(rect.min, Vec2::new(tile.x, 80.0));
                        let accent_now = self.settings.accent_color();
                        match mode {
                            Appearance::System => {
                                // Half light, half dark, split down the middle.
                                let left = Rect::from_min_max(
                                    preview.min,
                                    Pos2::new(preview.center().x, preview.bottom()),
                                );
                                let right = Rect::from_min_max(
                                    Pos2::new(preview.center().x, preview.top()),
                                    preview.max,
                                );
                                mini_window(&p.with_clip_rect(left), preview, true, accent_now);
                                mini_window(&p.with_clip_rect(right), preview, false, accent_now);
                            }
                            _ => mini_window(p, preview, mode == Appearance::Light, accent_now),
                        }
                        let (width, color) = if on {
                            (2.0_f32, accent())
                        } else if r.hovered() {
                            (1.0_f32, theme::c(Color32::from_rgb(104, 127, 96)))
                        } else {
                            (1.0_f32, rule())
                        };
                        p.rect_stroke(preview, 9, Stroke::new(width, color), StrokeKind::Outside);
                        p.text(
                            Pos2::new(rect.center().x, preview.bottom() + 18.0),
                            Align2::CENTER_CENTER,
                            name,
                            FontId::proportional(13.0),
                            if on {
                                accent()
                            } else {
                                theme::c(Color32::from_gray(215))
                            },
                        );
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new(format!("test-settings-{name}")), rect)
                        });
                        let tip = match mode {
                            Appearance::System => "Follow macOS: light by day, dark by night",
                            Appearance::Light => "Cool off-white panels",
                            Appearance::Dark => "Deep grey panels",
                        };
                        if r.on_hover_text(tip).clicked() {
                            self.settings.appearance = mode;
                        }
                    }
                });
                ui.add_space(26.0);

                // Accent color.
                caps(ui, "ACCENT COLOR");
                ui.add_space(12.0);
                let light = theme::light();
                let custom = theme::parse_hex(&self.settings.custom);
                let size = 30.0;
                let count = ACCENTS.len() + 1;
                // Inset so the ring around the chosen swatch (4 points outside it) isn't clipped.
                let inset = 6.0;
                let step = (width - size - 2.0 * inset) / (count - 1) as f32;
                let (row, _) = ui.allocate_exact_size(Vec2::new(width, size + 8.0), Sense::hover());
                for i in 0..count {
                    let (name, color) = match ACCENTS.get(i) {
                        Some((name, color)) => (*name, Some(*color)),
                        None => (CUSTOM, custom),
                    };
                    let center = Pos2::new(
                        row.left() + inset + size / 2.0 + i as f32 * step,
                        row.center().y,
                    );
                    let hit = Rect::from_center_size(center, Vec2::splat(size + 6.0));
                    let r = ui.interact(hit, ui.id().with(("accent", i)), Sense::click());
                    let on = self.settings.accent == name;
                    let p = ui.painter();
                    if on {
                        p.circle_stroke(
                            center,
                            size / 2.0 + 4.0,
                            Stroke::new(2.0_f32, theme::c(Color32::from_gray(225))),
                        );
                    } else if r.hovered() {
                        p.circle_stroke(center, size / 2.0 + 4.0, Stroke::new(1.0_f32, rule()));
                    }
                    match color {
                        // The custom swatch shows a color wheel until a custom color is in use.
                        Some(color) if name != CUSTOM || on => {
                            p.circle_filled(center, size / 2.0, convert(SAGE, light, color));
                        }
                        _ => color_wheel(p, center, size / 2.0, light),
                    }
                    if on {
                        // A check mark in the panel's color.
                        let mark = Stroke::new(2.2_f32, panel());
                        p.line_segment(
                            [center + Vec2::new(-6.0, 0.5), center + Vec2::new(-1.5, 5.0)],
                            mark,
                        );
                        p.line_segment(
                            [center + Vec2::new(-1.5, 5.0), center + Vec2::new(6.5, -4.5)],
                            mark,
                        );
                    }
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(egui::Id::new(format!("test-accent-{name}")), hit)
                    });
                    let tip = if name == CUSTOM {
                        "Custom: type a hex code below"
                    } else {
                        name
                    };
                    if r.on_hover_text(tip).clicked() {
                        self.settings.accent = name.to_string();
                    }
                }
                ui.add_space(16.0);

                // Custom color as a hex code. The draft may be half typed; a valid code is used
                // at once.
                let draft_id = egui::Id::new("settings-hex");
                let mut draft = ui
                    .data(|d| d.get_temp::<String>(draft_id))
                    .unwrap_or_else(|| self.settings.custom.clone());
                // Label, field and note on one centred line.
                ui.allocate_ui_with_layout(
                    Vec2::new(width, 28.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(
                            egui::RichText::new("Custom")
                                .size(13.0)
                                .color(theme::c(Color32::from_gray(215))),
                        );
                        ui.add_space(4.0);
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut draft)
                                .font(FontId::monospace(13.0))
                                .hint_text("#RRGGBB")
                                .char_limit(7)
                                .margin(egui::Margin::symmetric(8, 5))
                                .desired_width(86.0),
                        );
                        #[cfg(test)]
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("test-settings-hex"), field.rect)
                        });
                        let typed = theme::parse_hex(&draft);
                        if field.changed() {
                            if let Some(color) = typed {
                                self.settings.custom = theme::hex(color);
                                self.settings.accent = CUSTOM.to_string();
                            }
                        }
                        if field.lost_focus() {
                            // Tidy the code once typing is done: "#4ad" becomes "#44AADD".
                            if let Some(color) = typed {
                                draft = theme::hex(color);
                            }
                        }
                        ui.add_space(4.0);
                        let note = if draft.trim().is_empty() || typed.is_some() {
                            egui::RichText::new("As it looks in dark mode").color(muted())
                        } else {
                            egui::RichText::new("Use 6 hex digits, like #4FA3D9")
                                .color(theme::c(Color32::from_rgb(222, 150, 80)))
                        };
                        ui.label(note.size(12.0));
                    },
                );
                ui.data_mut(|d| d.insert_temp(draft_id, draft));
                ui.add_space(14.0);
                let name = if self.settings.accent == CUSTOM {
                    format!("Custom {}", self.settings.custom)
                } else {
                    self.settings.accent.clone()
                };
                ui.label(
                    egui::RichText::new(format!(
                        "{name} · used for selections, highlights and active controls"
                    ))
                    .size(12.0)
                    .color(muted()),
                );
            });
        if close {
            self.settings_open = false;
        }
        if self.settings != before {
            self.settings.save();
            self.follow_theme(ctx);
        }
    }
}

/// A small heading in capitals.
fn caps(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(11.0).strong().color(muted()));
}

/// A tiny MiniCut window in a given look: media sidebar, preview, timeline with a clip.
fn mini_window(p: &egui::Painter, rect: Rect, light: bool, accent: Color32) {
    let k = |c: Color32| convert(c, light, accent);
    let frame = if light {
        theme::backdrop_in(true)
    } else {
        k(Color32::from_rgb(21, 23, 24))
    };
    p.rect_filled(rect, 9, frame);
    let inner = rect.shrink(7.0);
    let side = Rect::from_min_size(inner.min, Vec2::new(inner.width() * 0.24, inner.height()));
    p.rect_filled(side, 4, k(Color32::from_rgb(27, 29, 30)));
    for i in 0..3 {
        let y = side.top() + 7.0 + i as f32 * 9.0;
        p.rect_filled(
            Rect::from_min_size(
                Pos2::new(side.left() + 5.0, y),
                Vec2::new(side.width() - 10.0, 4.0),
            ),
            2,
            k(Color32::from_rgb(47, 50, 51)),
        );
    }
    let main = Rect::from_min_max(Pos2::new(side.right() + 6.0, inner.top()), inner.max);
    let screen = Rect::from_min_size(main.min, Vec2::new(main.width(), main.height() * 0.52));
    p.rect_filled(screen, 4, k(Color32::from_rgb(33, 36, 37)));
    let track = Rect::from_min_max(Pos2::new(main.left(), screen.bottom() + 6.0), main.max);
    p.rect_filled(track, 4, k(Color32::from_rgb(27, 29, 30)));
    let clip = Rect::from_min_size(
        track.min + Vec2::new(5.0, 5.0),
        Vec2::new(track.width() * 0.45, track.height() - 10.0),
    );
    p.rect_filled(clip, 3, k(Color32::from_rgb(67, 83, 61)));
    p.rect_stroke(clip, 3, Stroke::new(1.0_f32, k(SAGE)), StrokeKind::Inside);
    // Playhead.
    let x = track.left() + track.width() * 0.62;
    p.line_segment(
        [
            Pos2::new(x, screen.bottom() + 3.0),
            Pos2::new(x, track.bottom()),
        ],
        Stroke::new(1.5_f32, k(SAGE)),
    );
}

/// A small hue wheel: the custom color swatch before a custom color is chosen.
fn color_wheel(p: &egui::Painter, center: Pos2, radius: f32, light: bool) {
    let n = 24;
    for k in 0..n {
        let a0 = k as f32 / n as f32 * std::f32::consts::TAU;
        let a1 = (k + 1) as f32 / n as f32 * std::f32::consts::TAU;
        let hue = k as f32 / n as f32;
        let color: Color32 =
            egui::ecolor::Hsva::new(hue, if light { 0.65 } else { 0.45 }, 0.9, 1.0).into();
        p.add(egui::Shape::convex_polygon(
            vec![
                center,
                center + Vec2::angled(a0) * radius,
                center + Vec2::angled(a1) * radius,
            ],
            color,
            Stroke::NONE,
        ));
    }
}
