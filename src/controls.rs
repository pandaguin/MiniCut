use crate::theme::{self, accent, muted};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use minicut::{
    equalizer::{hertz, Band, Edge, Equalizer, MAX_BANDS, MAX_HZ, MIN_HZ, RANGE},
    grading::Wheel,
    model::Effects,
};

pub fn section_heading(ui: &mut egui::Ui, name: &str) {
    ui.label(
        egui::RichText::new(name)
            .size(12.0)
            .strong()
            .color(theme::subheading()),
    );
    ui.add_space(4.0);
}

pub fn card(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    theme::card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        contents(ui);
    });
}

pub fn quiet_button(ui: &mut egui::Ui, name: &str, selected: bool, width: f32) -> egui::Response {
    ui.add_sized(
        [width, 27.0],
        egui::Button::new(egui::RichText::new(name).size(12.0).color(if selected {
            accent()
        } else {
            muted()
        }))
        .fill(if selected {
            theme::c(Color32::from_rgb(43, 51, 43))
        } else {
            Color32::TRANSPARENT
        })
        .stroke(Stroke::new(
            1.0_f32,
            if selected {
                theme::c(Color32::from_rgb(104, 127, 96))
            } else {
                theme::c(Color32::from_rgb(61, 65, 64))
            },
        ))
        .corner_radius(6.0)
        .truncate(),
    )
}

pub fn style_tile(
    ui: &mut egui::Ui,
    name: &str,
    texture: Option<&egui::TextureHandle>,
    selected: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, width * 9.0 / 16.0 + 26.0), Sense::click());
    let color = if selected || response.hovered() {
        accent()
    } else {
        theme::c(Color32::from_rgb(61, 65, 64))
    };
    let image = Rect::from_min_size(
        rect.min + Vec2::splat(2.0),
        Vec2::new(width - 4.0, (width - 4.0) * 9.0 / 16.0),
    );
    let p = ui.painter();
    p.rect_filled(rect, 4, theme::c(Color32::from_rgb(21, 23, 24)));
    if let Some(texture) = texture {
        p.image(
            texture.id(),
            image,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    p.rect_stroke(
        rect,
        4,
        Stroke::new(if selected { 1.5_f32 } else { 1.0_f32 }, color),
        StrokeKind::Inside,
    );
    p.with_clip_rect(rect.shrink(5.0)).text(
        Pos2::new(rect.center().x, rect.bottom() - 13.0),
        Align2::CENTER_CENTER,
        name,
        FontId::proportional(11.0),
        if selected { accent() } else { muted() },
    );
    response
}

// Keep the pointer capture through a release frame even if the platform
// coalesces a complete movement and release before egui reports dragging.
fn edit_position(ui: &egui::Ui, response: &egui::Response) -> Option<Pos2> {
    let id = response.id.with("pointer-capture");
    let pressed_here = ui
        .input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } if response.rect.contains(*pos) && ui.clip_rect().contains(*pos) => Some(*pos),
                _ => None,
            })
        })
        .is_some_and(|pos| ui.ctx().layer_id_at(pos) == Some(ui.layer_id()));
    if ui.is_enabled()
        && (pressed_here
            || (response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())))
    {
        ui.data_mut(|d| d.insert_temp(id, true));
    }
    let captured = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let position =
        if captured || response.clicked() || response.dragged() || response.drag_stopped() {
            ui.input(|i| i.pointer.interact_pos())
        } else {
            None
        };
    if ui.input(|i| i.pointer.primary_released() || !i.pointer.primary_down()) {
        ui.data_mut(|d| d.remove::<bool>(id));
    }
    position
}

/// What a drag in the equalizer holds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Band(usize),
    Low,
    High,
}
/// A drag in progress: the handle, where the pointer went down, the values then, and whether
/// Option (shape) or plain (position) editing is active.
#[derive(Clone, Copy, Debug)]
struct EqDrag {
    handle: Handle,
    origin: Pos2,
    band: Band,
    edge: Edge,
    shape: bool,
}

/// The point equalizer: ⌘-click adds a bell; drag moves a point; ⌥-drag up/down changes the
/// width (or an end's slope) and left/right the flat top; double-click removes a point or
/// flattens an end. The ends are shelves, and become cuts below the bottom of the graph.
pub fn equalizer(ui: &mut egui::Ui, effects: &mut Effects) -> bool {
    let (outer, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 176.0),
        Sense::click_and_drag(),
    );
    let rect = Rect::from_min_max(
        outer.min + Vec2::new(9.0, 12.0),
        outer.max - Vec2::new(9.0, 22.0),
    );
    let span = (MAX_HZ / MIN_HZ).ln();
    let x_of = |hz: f32| rect.left() + (hz / MIN_HZ).ln() / span * rect.width();
    let hz_of =
        |x: f32| (MIN_HZ * ((x - rect.left()) / rect.width() * span).exp()).clamp(MIN_HZ, MAX_HZ);
    let y_of = |db: f32| rect.center().y - db / RANGE * rect.height() * 0.5;
    let db_of = |y: f32| (rect.center().y - y) / (rect.height() * 0.5) * RANGE;
    let mut eq = effects.equalizer.clone();
    let position = |eq: &Equalizer, h: Handle| match h {
        Handle::Band(i) => Pos2::new(x_of(eq.bands[i].hz), y_of(eq.bands[i].gain)),
        Handle::Low | Handle::High => {
            let e = if h == Handle::Low { &eq.low } else { &eq.high };
            Pos2::new(x_of(e.hz), if e.cut { rect.bottom() } else { y_of(e.gain) })
        }
    };
    let handles = |eq: &Equalizer| {
        let mut all: Vec<Handle> = (0..eq.bands.len()).map(Handle::Band).collect();
        all.extend([Handle::Low, Handle::High]);
        all
    };
    let hit = |eq: &Equalizer, pos: Pos2| {
        handles(eq)
            .into_iter()
            .map(|h| (h, position(eq, h).distance(pos)))
            .filter(|(_, d)| *d < 11.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    };
    let id = response.id.with("eq-drag");
    let mut drag: Option<EqDrag> = ui.data(|d| d.get_temp(id));
    let mut changed = false;
    let enabled = ui.is_enabled();
    let (events, modifiers) = ui.input(|i| (i.events.clone(), i.modifiers));
    let start = |eq: &Equalizer, handle: Handle, origin: Pos2, shape: bool| EqDrag {
        handle,
        origin,
        band: match handle {
            Handle::Band(i) => eq.bands[i],
            _ => Band::new(1000.0, 0.0, 1.0, 0.0),
        },
        edge: if handle == Handle::High {
            eq.high
        } else {
            eq.low
        },
        shape,
    };
    // Events in order: some input sources deliver press, moves and release in one frame.
    for event in events {
        match event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: m,
            } if enabled
                && outer.contains(pos)
                && ui.clip_rect().contains(pos)
                && ui.ctx().layer_id_at(pos) == Some(ui.layer_id()) =>
            {
                let mut handle = hit(&eq, pos);
                if handle.is_none()
                    && m.command
                    && eq.bands.len() < MAX_BANDS
                    && rect.expand(4.0).contains(pos)
                {
                    eq.bands.push(Band::new(
                        hz_of(pos.x),
                        db_of(pos.y).clamp(-RANGE, RANGE),
                        1.0,
                        0.0,
                    ));
                    handle = Some(Handle::Band(eq.bands.len() - 1));
                    changed = true;
                }
                drag = handle.map(|h| start(&eq, h, pos, m.alt));
            }
            egui::Event::PointerMoved(pos)
            | egui::Event::PointerButton {
                pos,
                pressed: false,
                ..
            } => {
                let Some(d) = drag.as_mut() else { continue };
                if modifiers.alt != d.shape {
                    // Switching between moving and shaping mid-drag continues from here.
                    *d = start(&eq, d.handle, pos, modifiers.alt);
                }
                let delta = pos - d.origin;
                match (d.handle, d.shape) {
                    (Handle::Band(i), false) => {
                        let from = Pos2::new(x_of(d.band.hz), y_of(d.band.gain)) + delta;
                        eq.bands[i].hz = hz_of(from.x);
                        eq.bands[i].gain = db_of(from.y).clamp(-RANGE, RANGE);
                    }
                    (Handle::Band(i), true) => {
                        // Up narrows, down widens; right flattens the top.
                        eq.bands[i].width =
                            (d.band.width * 2f32.powf(delta.y / 60.0)).clamp(0.05, 6.0);
                        eq.bands[i].plateau = (d.band.plateau + delta.x / 150.0).clamp(0.0, 1.0);
                    }
                    (edge, shape) => {
                        let low = edge == Handle::Low;
                        let e = if low { &mut eq.low } else { &mut eq.high };
                        if shape {
                            // Up makes the corner sharper (a steeper cut).
                            e.slope = (d.edge.slope * 2f32.powf(-delta.y / 80.0)).clamp(1.0, 8.0);
                        } else {
                            let y = if d.edge.cut {
                                rect.bottom()
                            } else {
                                y_of(d.edge.gain)
                            } + delta.y;
                            e.hz = hz_of(x_of(d.edge.hz) + delta.x).clamp(
                                if low { MIN_HZ } else { 500.0 },
                                if low { 2000.0 } else { MAX_HZ },
                            );
                            e.cut = y > rect.bottom() - 2.0;
                            e.gain = if e.cut {
                                0.0
                            } else {
                                db_of(y).clamp(-RANGE, RANGE)
                            };
                        }
                    }
                }
                changed = true;
                if matches!(event, egui::Event::PointerButton { .. }) {
                    drag = None;
                }
            }
            _ => {}
        }
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        drag = None;
    }
    if response.double_clicked() {
        if let Some(h) = response.interact_pointer_pos().and_then(|p| hit(&eq, p)) {
            match h {
                Handle::Band(i) => {
                    eq.bands.remove(i);
                }
                Handle::Low => eq.low = Equalizer::default().low,
                Handle::High => eq.high = Equalizer::default().high,
            }
            drag = None;
            changed = true;
        }
    }
    ui.data_mut(|d| match drag {
        Some(v) => d.insert_temp(id, v),
        None => d.remove::<EqDrag>(id),
    });
    if changed {
        effects.equalizer = eq.clone();
    }

    // Drawing.
    let painter = ui.painter();
    painter.rect_filled(outer, 5, theme::c(Color32::from_rgb(21, 23, 24)));
    for db in [-18.0, -9.0, 0.0, 9.0, 18.0] {
        let y = y_of(db);
        painter.line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            Stroke::new(
                1.0_f32,
                theme::c(Color32::from_gray(if db == 0.0 { 65 } else { 40 })),
            ),
        );
    }
    for (hz, label) in [
        (20.0_f32, "20"),
        (100.0, "100"),
        (1000.0, "1k"),
        (10000.0, "10k"),
        (20000.0, "20k"),
    ] {
        let x = x_of(hz);
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0_f32, theme::c(Color32::from_gray(40))),
        );
        painter.text(
            Pos2::new(x, outer.bottom() - 9.0),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(9.0),
            muted(),
        );
    }
    painter.text(
        rect.left_top() + Vec2::new(4.0, 3.0),
        Align2::LEFT_TOP,
        "+18 dB",
        FontId::proportional(9.0),
        muted(),
    );
    painter.text(
        rect.left_bottom() - Vec2::new(-4.0, 3.0),
        Align2::LEFT_BOTTOM,
        "−18 dB",
        FontId::proportional(9.0),
        muted(),
    );
    let curve = |db: &dyn Fn(f32) -> f32| -> Vec<Pos2> {
        let steps = rect.width().max(2.0) as usize;
        (0..=steps)
            .map(|i| {
                let x = rect.left() + i as f32 / steps as f32 * rect.width();
                Pos2::new(
                    x,
                    y_of(db(hz_of(x))).clamp(rect.top() - 6.0, rect.bottom() + 6.0),
                )
            })
            .collect()
    };
    let painter = painter.with_clip_rect(rect.expand(6.0));
    let hovered = response.hover_pos().and_then(|p| hit(&eq, p));
    let active = drag.map(|d| d.handle).or(hovered);
    // The active point's own contribution, faintly, under the total.
    if let Some(Handle::Band(i)) =
        active.filter(|h| matches!(h, Handle::Band(i) if *i < eq.bands.len()))
    {
        let band = eq.bands[i];
        let own = Equalizer {
            bands: vec![band],
            ..Default::default()
        };
        painter.add(egui::Shape::line(
            curve(&|f| own.db(f)),
            Stroke::new(
                1.0_f32,
                if effects.eq_on {
                    accent()
                } else {
                    theme::c(Color32::from_gray(120))
                }
                .gamma_multiply(0.35),
            ),
        ));
    }
    let total = curve(&|f| eq.db(f));
    for pair in total.windows(2) {
        let zero = y_of(0.0);
        painter.add(egui::Shape::convex_polygon(
            vec![
                pair[0],
                pair[1],
                Pos2::new(pair[1].x, zero),
                Pos2::new(pair[0].x, zero),
            ],
            if effects.eq_on {
                accent().gamma_multiply(0.08)
            } else {
                theme::c(Color32::from_gray(88)).gamma_multiply(0.06)
            },
            Stroke::NONE,
        ));
    }
    // Off: the curve stays editable but is drawn in gray, since it is not heard.
    let on = effects.eq_on;
    let line = if on {
        accent()
    } else {
        theme::c(Color32::from_gray(88))
    };
    let dot = if on {
        accent()
    } else {
        theme::c(Color32::from_gray(120))
    };
    painter.add(egui::Shape::line(total, Stroke::new(1.8_f32, line)));
    for h in handles(&eq) {
        let p = position(&eq, h);
        let big = Some(h) == active;
        match h {
            Handle::Band(_) => {
                painter.circle_filled(p, if big { 6.0 } else { 4.5 }, dot);
            }
            _ => {
                let e = if h == Handle::Low { eq.low } else { eq.high };
                if e.neutral() {
                    painter.circle_stroke(
                        p,
                        if big { 5.5 } else { 4.0 },
                        Stroke::new(1.5_f32, muted()),
                    );
                } else {
                    painter.circle_filled(p, if big { 6.0 } else { 4.5 }, dot);
                    painter.circle_filled(p, 2.0, theme::c(Color32::from_rgb(21, 23, 24)));
                }
            }
        }
    }
    let info = active.map(|h| match h {
        Handle::Band(i) => {
            let b = eq.bands[i];
            format!(
                "{} · {:+.1} dB · width {:.2} oct · flat top {:.0}%",
                hertz(b.hz),
                b.gain,
                b.width,
                b.plateau * 100.0
            )
        }
        Handle::Low => eq.low.describe(true),
        Handle::High => eq.high.describe(false),
    });
    // One line under the graph: the point being touched.
    let text = info.unwrap_or_default();
    let line = ui
        .allocate_exact_size(Vec2::new(ui.available_width(), 14.0), Sense::hover())
        .0;
    ui.painter().text(
        line.left_center() + Vec2::new(2.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(10.5),
        theme::c(Color32::from_gray(200)),
    );
    if drag.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if hovered.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if hovered.is_none() && drag.is_none() {
        response.on_hover_text(
            "⌘-click to add a point · drag a point to move it\n⌥-drag up/down: narrower/wider · ⌥-drag left/right: pointed/flat top\nThe end points are shelves; drag them below the bottom for a cut. ⌥-drag up/down changes their slope.\nDouble-click a point to remove it",
        );
    }
    changed
}

pub fn wheel(ui: &mut egui::Ui, name: &str, w: &mut Wheel, mixed: [bool; 3]) -> [bool; 3] {
    let mut touched = [false; 3];
    ui.push_id(name, |ui| {
        ui.label(
            egui::RichText::new(if mixed.iter().any(|m| *m) {
                format!("{name} —")
            } else {
                name.to_string()
            })
            .size(12.0)
            .strong()
            .color(theme::subheading()),
        );
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            let (rect, response) =
                ui.allocate_exact_size(Vec2::splat(106.0), Sense::click_and_drag());
            let center = rect.center();
            let radius = 47.0;
            let edit = edit_position(ui, &response);
            if response.double_clicked() {
                *w = Wheel::default();
                touched = [true; 3];
            } else if let Some(pos) = edit {
                touched[0] = true;
                touched[1] = true;
                let delta = pos - center;
                w.hue = (-delta.y).atan2(delta.x).to_degrees().rem_euclid(360.0);
                w.saturation = (delta.length() / radius).clamp(0.0, 1.0);
            }
            let painter = ui.painter();
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(center, theme::c(Color32::from_gray(95)));
            for i in 0..=72 {
                let hue = i as f32 / 72.0;
                let angle = hue * std::f32::consts::TAU;
                // Matches the opponent RGB directions used by the grading LUT.
                let rgb = [
                    angle.cos(),
                    (angle - 2.0943952).cos(),
                    (angle + 2.0943952).cos(),
                ];
                let color = Color32::from_rgb(
                    (125.0 + rgb[0] * 95.0) as u8,
                    (125.0 + rgb[1] * 95.0) as u8,
                    (125.0 + rgb[2] * 95.0) as u8,
                );
                mesh.colored_vertex(
                    center + Vec2::new(angle.cos(), -angle.sin()) * radius,
                    color,
                );
                if i > 0 {
                    mesh.add_triangle(0, i, i + 1);
                }
            }
            painter.add(egui::Shape::mesh(mesh));
            painter.circle_stroke(
                center,
                radius,
                Stroke::new(1.0_f32, theme::c(Color32::from_gray(65))),
            );
            painter.line_segment(
                [center - Vec2::new(4.0, 0.0), center + Vec2::new(4.0, 0.0)],
                Stroke::new(1.0_f32, theme::c(Color32::from_gray(180))),
            );
            painter.line_segment(
                [center - Vec2::new(0.0, 4.0), center + Vec2::new(0.0, 4.0)],
                Stroke::new(1.0_f32, theme::c(Color32::from_gray(180))),
            );
            let angle = w.hue.to_radians();
            let point = center + Vec2::new(angle.cos(), -angle.sin()) * radius * w.saturation;
            painter.circle_stroke(point, 5.0, Stroke::new(3.0_f32, Color32::from_gray(20)));
            painter.circle_stroke(point, 5.0, Stroke::new(1.5_f32, Color32::WHITE));
            response.on_hover_text("Drag to balance color · Double-click to reset");
            ui.vertical(|ui| {
                ui.spacing_mut().slider_width = ui.available_width().clamp(60.0, 112.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                for (i, (label, value, range)) in [
                    ("Hue", &mut w.hue, 0.0..=360.0),
                    ("Saturation", &mut w.saturation, 0.0..=1.0),
                    ("Range", &mut w.range, 0.0..=1.0),
                ]
                .into_iter()
                .enumerate()
                {
                    ui.label(
                        egui::RichText::new(if mixed[i] {
                            format!("{label} —")
                        } else {
                            label.to_string()
                        })
                        .size(11.0)
                        .color(muted()),
                    );
                    let default = [0.0, 0.0, minicut::grading::Wheel::default().range][i];
                    let response =
                        ui.add(egui::Slider::new(&mut *value, range.clone()).show_value(false));
                    if !mixed[i] {
                        slider_fill(ui, &response, *value, range, default);
                    }
                    touched[i] |= response.changed()
                        || response.clicked()
                        || response.dragged()
                        || response.drag_stopped();
                    response.on_hover_text(if label == "Range" {
                        "Widen the tonal range affected by this wheel"
                    } else {
                        label
                    });
                    if i < 2 {
                        ui.add_space(4.0);
                    }
                }
            });
        });
    });
    touched
}

/// Paints the part of a horizontal slider's rail between `default` and `value` in the accent
/// color, then redraws the handle above it exactly as egui draws it. Linear sliders only.
pub fn slider_fill(
    ui: &egui::Ui,
    response: &egui::Response,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
) {
    let (lo, hi) = (*range.start(), *range.end());
    if hi <= lo || (value - default).abs() <= (hi - lo) * 1e-4 {
        return;
    }
    let rect = response.rect;
    let radius = rect.height() / 2.5;
    let track = rect.x_range().shrink(radius);
    let x = |v: f32| {
        egui::lerp(
            track.min..=track.max,
            ((v - lo) / (hi - lo)).clamp(0.0, 1.0),
        )
    };
    let (a, b) = (x(default).min(x(value)), x(default).max(x(value)));
    let half = (ui.spacing().slider_rail_height / 2.0).max(0.5);
    let y = rect.center().y;
    let painter = ui.painter();
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(a, y - half), Pos2::new(b, y + half)),
        half,
        if ui.is_enabled() {
            accent()
        } else {
            accent().gamma_multiply(0.45)
        },
    );
    let visuals = ui.style().interact(response);
    painter.add(egui::epaint::CircleShape {
        center: Pos2::new(x(value), y),
        radius: radius + visuals.expansion,
        fill: visuals.bg_fill,
        stroke: visuals.fg_stroke,
    });
}

pub fn panel_button(ui: &mut egui::Ui, audio: bool, selected: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    let color = if selected || r.hovered() {
        accent()
    } else {
        muted()
    };
    if selected || r.hovered() {
        p.rect_filled(rect, 5, theme::c(Color32::from_rgb(43, 47, 44)));
    }
    if audio {
        for (i, h) in [4.0, 8.0, 11.0, 6.0, 3.0].iter().enumerate() {
            let x = c.x - 8.0 + i as f32 * 4.0;
            p.line_segment(
                [Pos2::new(x, c.y - h), Pos2::new(x, c.y + h)],
                Stroke::new(1.5_f32, color),
            );
        }
    } else {
        p.rect_stroke(
            Rect::from_center_size(c, Vec2::new(20.0, 15.0)),
            3,
            Stroke::new(1.5_f32, color),
            StrokeKind::Inside,
        );
        p.circle_stroke(c, 4.0, Stroke::new(1.5_f32, color));
    }
    r.on_hover_text(if audio {
        "Show / hide audio controls"
    } else {
        "Show / hide video controls"
    })
}

/// An on/off light like a pedal's: a dark ring with a dot that glows light green when on.
/// Half lit when the selected clips differ.
pub fn light(ui: &mut egui::Ui, on: &mut bool, mixed: bool) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let lit = ui
        .ctx()
        .animate_bool_with_time(response.id, *on && !mixed, 0.12);
    let lit = if mixed { 0.45 } else { lit };
    let p = ui.painter();
    let c = rect.center();
    if lit > 0.0 {
        p.circle_filled(c, 10.0, accent().gamma_multiply(0.18 * lit));
    }
    p.circle_filled(c, 8.0, theme::c(Color32::from_rgb(21, 23, 24)));
    p.circle_stroke(
        c,
        8.0,
        Stroke::new(
            1.0_f32,
            if response.hovered() {
                theme::c(Color32::from_gray(120))
            } else {
                theme::c(Color32::from_rgb(61, 65, 64))
            },
        ),
    );
    let off = theme::c(Color32::from_rgb(48, 53, 51));
    let dot = Color32::from_rgb(
        egui::lerp(off.r() as f32..=accent().r() as f32, lit) as u8,
        egui::lerp(off.g() as f32..=accent().g() as f32, lit) as u8,
        egui::lerp(off.b() as f32..=accent().b() as f32, lit) as u8,
    );
    p.circle_filled(c, 4.5, dot);
    response
}

/// A section title with its on/off light at the right edge.
pub fn section_switch(ui: &mut egui::Ui, name: &str, on: &mut bool, mixed: bool) -> egui::Response {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(name)
                .size(12.0)
                .strong()
                .color(if *on || mixed {
                    theme::subheading()
                } else {
                    muted()
                }),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            light(ui, on, mixed)
        })
        .inner
    })
    .inner
}

/// A horizontal bar for a level in dB: `value` from `low` (empty) to `high` (full). Gain
/// reduction meters pass a reduction (≤ 0) with `reduction`: they fill from the left as the
/// reduction grows.
pub fn meter(ui: &mut egui::Ui, label: &str, value: f32, range: f32, text: String, warn: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.allocate_ui_with_layout(
            Vec2::new(72.0, 18.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(Vec2::new(72.0, 18.0));
                ui.label(egui::RichText::new(label).size(11.0).color(muted()));
            },
        );
        let width = (ui.available_width() - 80.0).max(24.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 8.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, 3.0, theme::c(Color32::from_rgb(21, 23, 24)));
        let share = if value.is_finite() {
            (value / range).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if share > 0.0 {
            let mut fill = rect;
            fill.set_width(rect.width() * share);
            p.rect_filled(
                fill,
                3.0,
                if warn {
                    theme::c(Color32::from_rgb(222, 170, 110))
                } else {
                    accent()
                },
            );
        }
        ui.label(
            egui::RichText::new(text)
                .size(11.0)
                .monospace()
                .color(muted()),
        );
    });
}

/// A small round icon showing what a picture adjustment does.
pub fn adjust_icon(ui: &mut egui::Ui, kind: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    paint_icon(ui.painter(), rect, kind);
    response
}

/// A button with an icon before its name, like [`quiet_button`].
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: &str,
    name: &str,
    selected: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 27.0), Sense::click());
    let p = ui.painter();
    let hot = response.hovered();
    p.rect_filled(
        rect,
        4,
        if selected {
            theme::c(Color32::from_rgb(43, 51, 43))
        } else if hot {
            theme::c(Color32::from_rgb(36, 41, 37))
        } else {
            Color32::TRANSPARENT
        },
    );
    p.rect_stroke(
        rect,
        4,
        Stroke::new(
            1.0_f32,
            if selected || hot {
                theme::c(Color32::from_rgb(104, 127, 96))
            } else {
                theme::c(Color32::from_rgb(61, 65, 64))
            },
        ),
        StrokeKind::Inside,
    );
    let color = if selected { accent() } else { muted() };
    let text = p.layout_no_wrap(name.to_string(), FontId::proportional(12.0), color);
    // The text layout icons take only their own width and the button's colour; narrow
    // buttons draw the icon and label closer together.
    let drawn = text_icon_width(icon);
    let slot = drawn.unwrap_or(18.0);
    let gap = if slot + 7.0 + text.size().x > width - 12.0 {
        5.0
    } else {
        7.0
    };
    let total = slot + gap + text.size().x;
    let left = rect.center().x - total / 2.0;
    let middle = Pos2::new(left + slot / 2.0, rect.center().y);
    if drawn.is_some() {
        text_icon(p, middle, icon, color);
    } else {
        paint_icon(p, Rect::from_center_size(middle, Vec2::splat(18.0)), icon);
    }
    p.galley(
        Pos2::new(left + slot + gap, rect.center().y - text.size().y / 2.0),
        text,
        color,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    response
}

/// Draws the icon for `kind` in an 18-point square.
pub fn paint_icon(p: &egui::Painter, rect: Rect, kind: &str) {
    let c = rect.center();
    let r = 8.0;
    let ink = theme::c(Color32::from_gray(170));
    let dim = theme::c(Color32::from_gray(70));
    let thin = Stroke::new(1.2_f32, ink);
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let ring = |color: Color32| {
        p.circle_stroke(c, r, Stroke::new(1.0_f32, color));
    };
    match kind {
        "Exposure" => {
            // Aperture-like: a ring with + and −.
            ring(ink);
            p.line_segment([at(-5.0, 5.0), at(5.0, -5.0)], thin);
            p.line_segment([at(-5.0, -3.0), at(-1.5, -3.0)], thin);
            p.line_segment([at(-3.25, -4.75), at(-3.25, -1.25)], thin);
            p.line_segment([at(1.5, 3.0), at(5.0, 3.0)], thin);
        }
        "Brightness" => {
            // A sun: a dot and eight short rays.
            p.circle_filled(c, 3.0, ink);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (s, co) = a.sin_cos();
                p.line_segment([at(co * 5.2, s * 5.2), at(co * 7.8, s * 7.8)], thin);
            }
        }
        "Contrast" => {
            // Half black, half white.
            ring(ink);
            let half: Vec<Pos2> = (0..=16)
                .map(|k| {
                    let a = -std::f32::consts::FRAC_PI_2 + k as f32 / 16.0 * std::f32::consts::PI;
                    at(a.cos() * r, a.sin() * r)
                })
                .collect();
            p.add(egui::Shape::convex_polygon(half, ink, Stroke::NONE));
        }
        "Highlights" | "Shadows" => {
            // The bright or dark half of a gradient disc.
            ring(dim);
            let top = kind == "Highlights";
            let start = if top { std::f32::consts::PI } else { 0.0 };
            let half: Vec<Pos2> = (0..=16)
                .map(|k| {
                    let a = start + k as f32 / 16.0 * std::f32::consts::PI;
                    at(a.cos() * (r - 1.0), a.sin() * (r - 1.0))
                })
                .collect();
            p.add(egui::Shape::convex_polygon(
                half,
                if top {
                    theme::c(Color32::from_gray(225))
                } else {
                    theme::c(Color32::from_gray(55))
                },
                Stroke::new(1.0_f32, ink),
            ));
        }
        "Saturation" => {
            // Three overlapping color dots.
            for (k, color) in [
                (0, (228, 112, 104)),
                (1, (120, 196, 120)),
                (2, (112, 150, 230)),
            ] {
                let a = -std::f32::consts::FRAC_PI_2 + k as f32 * 2.0 * std::f32::consts::PI / 3.0;
                p.circle_filled(
                    at(a.cos() * 3.3, a.sin() * 3.3),
                    3.6,
                    theme::c(Color32::from_rgb(color.0, color.1, color.2)).gamma_multiply(0.85),
                );
            }
        }
        "Vibrance" => {
            // A four-pointed sparkle.
            let s = 7.5;
            let w = 1.8;
            p.add(egui::Shape::convex_polygon(
                vec![
                    at(0.0, -s),
                    at(w, -w),
                    at(s, 0.0),
                    at(w, w),
                    at(0.0, s),
                    at(-w, w),
                    at(-s, 0.0),
                    at(-w, -w),
                ],
                Color32::TRANSPARENT,
                thin,
            ));
            p.circle_filled(
                at(5.0, -5.0),
                1.3,
                theme::c(Color32::from_rgb(228, 170, 110)),
            );
        }
        "Temperature" => {
            // Warm half and cool half.
            p.circle_filled(c, r - 1.0, theme::c(Color32::from_rgb(90, 130, 200)));
            let half: Vec<Pos2> = (0..=16)
                .map(|k| {
                    let a = std::f32::consts::FRAC_PI_2 + k as f32 / 16.0 * std::f32::consts::PI;
                    at(a.cos() * (r - 1.0), a.sin() * (r - 1.0))
                })
                .collect();
            p.add(egui::Shape::convex_polygon(
                half,
                theme::c(Color32::from_rgb(222, 150, 80)),
                Stroke::NONE,
            ));
            ring(ink);
        }
        "Tint" => {
            // Green and magenta halves.
            p.circle_filled(c, r - 1.0, theme::c(Color32::from_rgb(200, 100, 190)));
            let half: Vec<Pos2> = (0..=16)
                .map(|k| {
                    let a = std::f32::consts::PI + k as f32 / 16.0 * std::f32::consts::PI;
                    at(a.cos() * (r - 1.0), a.sin() * (r - 1.0))
                })
                .collect();
            p.add(egui::Shape::convex_polygon(
                half,
                theme::c(Color32::from_rgb(110, 190, 110)),
                Stroke::NONE,
            ));
            ring(ink);
        }
        "Sharpen" => {
            // A sharp-edged triangle.
            p.add(egui::Shape::convex_polygon(
                vec![at(0.0, -6.5), at(6.5, 5.0), at(-6.5, 5.0)],
                Color32::TRANSPARENT,
                Stroke::new(1.4_f32, ink),
            ));
            p.line_segment([at(0.0, -2.0), at(0.0, 2.5)], thin);
        }
        "Denoise" => {
            // Grain fading out.
            ring(dim);
            for (x, y, a) in [
                (-4.0, -3.0, 1.0),
                (-1.0, -5.0, 1.0),
                (-5.0, 1.5, 1.0),
                (-2.0, 0.0, 0.8),
                (1.0, -2.0, 0.6),
                (-1.5, 4.0, 0.6),
                (2.5, 2.0, 0.4),
                (4.5, -1.0, 0.3),
            ] {
                p.circle_filled(at(x, y), 1.1, ink.gamma_multiply(a));
            }
        }
        "Vignette" => {
            // A bright center with darkened edges.
            p.circle_filled(c, r, theme::c(Color32::from_gray(40)));
            p.circle_filled(c, r - 3.0, theme::c(Color32::from_gray(185)));
            ring(ink);
        }
        "Size" => {
            // A small frame growing toward the top right.
            p.rect_stroke(
                Rect::from_min_max(at(-7.0, -1.0), at(1.0, 7.0)),
                1,
                thin,
                StrokeKind::Middle,
            );
            p.line_segment([at(-1.0, 1.0), at(6.5, -6.5)], thin);
            p.line_segment([at(6.5, -6.5), at(2.0, -6.5)], thin);
            p.line_segment([at(6.5, -6.5), at(6.5, -2.0)], thin);
        }
        "Rotation" => {
            // An open circle with an arrowhead.
            let arc: Vec<Pos2> = (0..=20)
                .map(|k| {
                    let a = (-50.0 + k as f32 * 13.0).to_radians();
                    at(a.cos() * 6.0, a.sin() * 6.0)
                })
                .collect();
            p.add(egui::Shape::line(arc, thin));
            let tip = at(
                (-50.0f32).to_radians().cos() * 6.0,
                (-50.0f32).to_radians().sin() * 6.0,
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    tip + Vec2::new(-3.5, -1.0),
                    tip + Vec2::new(1.8, -3.2),
                    tip + Vec2::new(0.6, 2.4),
                ],
                ink,
                Stroke::NONE,
            ));
        }
        "PositionX" | "PositionY" => {
            // A double arrow along the axis.
            let (a, b) = if kind == "PositionX" {
                (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0))
            } else {
                (Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0))
            };
            p.line_segment([c - a * 7.0, c + a * 7.0], thin);
            for d in [-1.0, 1.0] {
                let tip = c + a * 7.0 * d;
                p.line_segment([tip, tip - a * 3.0 * d + b * 3.0], thin);
                p.line_segment([tip, tip - a * 3.0 * d - b * 3.0], thin);
            }
            p.circle_filled(c, 1.6, ink);
        }
        "Crop" => {
            // Two crop marks.
            p.add(egui::Shape::line(
                vec![at(-4.0, -7.5), at(-4.0, 4.0), at(7.5, 4.0)],
                thin,
            ));
            p.add(egui::Shape::line(
                vec![at(-7.5, -4.0), at(4.0, -4.0), at(4.0, 7.5)],
                thin,
            ));
        }
        "FlipH" | "FlipV" => {
            // A solid shape and its outlined mirror image across a dashed line.
            let flip = |x: f32, y: f32| if kind == "FlipH" { at(x, y) } else { at(y, x) };
            for k in 0..4 {
                let y = -7.5 + k as f32 * 4.2;
                p.line_segment(
                    [flip(0.0, y), flip(0.0, y + 2.4)],
                    Stroke::new(1.0_f32, ink),
                );
            }
            p.add(egui::Shape::convex_polygon(
                vec![flip(-2.0, -5.0), flip(-2.0, 5.0), flip(-7.5, 5.0)],
                ink,
                Stroke::NONE,
            ));
            p.add(egui::Shape::closed_line(
                vec![flip(2.0, -5.0), flip(2.0, 5.0), flip(7.5, 5.0)],
                thin,
            ));
        }
        "Fill" => {
            // A small picture stretching out to the frame's corners.
            p.rect_stroke(
                Rect::from_min_max(at(-7.5, -5.5), at(7.5, 5.5)),
                1,
                Stroke::new(1.0_f32, ink),
                StrokeKind::Middle,
            );
            p.rect_filled(Rect::from_min_max(at(-2.5, -1.8), at(2.5, 1.8)), 0, ink);
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                p.line_segment([at(x * 3.5, y * 2.6), at(x * 6.0, y * 4.2)], thin);
            }
        }
        "AlignLeft" | "AlignCenter" | "AlignRight" | "PlaceTop" | "PlaceMiddle" | "PlaceBottom" => {
            text_icon(p, c, kind, ink);
        }
        _ => ring(dim),
    }
}

/// The width of a text layout icon (alignment or position), or `None` for other icons.
fn text_icon_width(kind: &str) -> Option<f32> {
    match kind {
        "AlignLeft" | "AlignCenter" | "AlignRight" => Some(15.0),
        "PlaceTop" | "PlaceMiddle" | "PlaceBottom" => Some(9.0),
        _ => None,
    }
}

/// Text layout icons, centred on `c` in `color`. Alignment: lines of text of different
/// lengths, lined up on one side or centred. Position: three short lines with the one in the
/// chosen place drawn in `color` and the other two faint.
fn text_icon(p: &egui::Painter, c: Pos2, kind: &str, color: Color32) {
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let side = match kind {
        "AlignLeft" => Some(0.0),
        "AlignCenter" => Some(0.5),
        "AlignRight" => Some(1.0),
        _ => None,
    };
    if let Some(side) = side {
        let stroke = Stroke::new(1.6_f32, color);
        for (k, length) in [15.0, 9.0, 13.0, 7.0].into_iter().enumerate() {
            let y = -6.0 + k as f32 * 4.0;
            let left = -7.5 + (15.0 - length) * side;
            p.line_segment([at(left, y), at(left + length, y)], stroke);
        }
        return;
    }
    let lit = match kind {
        "PlaceTop" => 0,
        "PlaceMiddle" => 1,
        _ => 2,
    };
    for k in 0..3 {
        let y = -4.5 + k as f32 * 4.5;
        let (shade, half) = if k == lit {
            (color, 4.5)
        } else {
            (color.gamma_multiply(0.3), 3.5)
        };
        p.line_segment([at(-half, y), at(half, y)], Stroke::new(1.8_f32, shade));
    }
}

/// A small pencil, pointing down-left: "edit".
pub fn pencil(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let at = |x: f32, y: f32| c + Vec2::new(x, y) * rect.width() / 14.0;
    let stroke = Stroke::new(1.3_f32, color);
    // The body, the tip and the eraser end.
    painter.add(egui::Shape::closed_line(
        vec![at(3.5, -6.0), at(6.0, -3.5), at(-2.5, 5.0), at(-5.0, 2.5)],
        stroke,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![at(-5.0, 2.5), at(-2.5, 5.0), at(-6.2, 6.2)],
        color,
        Stroke::NONE,
    ));
    painter.line_segment([at(1.8, -4.3), at(4.3, -1.8)], stroke);
}

/// A footer symbol button the height of [`quiet_button`]: "reset" (a turning-back arrow),
/// "copy", "paste", "bypass" (a line around a box) or "all" (two ticks). The explanation goes
/// in the tooltip.
pub fn symbol_button(ui: &mut egui::Ui, symbol: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(30.0, 27.0), Sense::click());
    let enabled = ui.is_enabled();
    let hot = enabled && response.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        6,
        if selected {
            theme::c(Color32::from_rgb(43, 51, 43))
        } else if hot {
            theme::c(Color32::from_rgb(36, 41, 37))
        } else {
            Color32::TRANSPARENT
        },
    );
    p.rect_stroke(
        rect,
        6,
        Stroke::new(
            1.0_f32,
            if selected || hot {
                theme::c(Color32::from_rgb(104, 127, 96))
            } else {
                theme::c(Color32::from_rgb(61, 65, 64))
            },
        ),
        StrokeKind::Inside,
    );
    let color = if !enabled {
        muted().gamma_multiply(0.4)
    } else if selected || hot {
        accent()
    } else {
        muted()
    };
    draw_symbol(p, rect.center(), symbol, color);
    response
}
fn draw_symbol(p: &egui::Painter, c: Pos2, symbol: &str, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let path = |points: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    match symbol {
        "reset" => {
            // An arc turning back on itself, arrowhead at its start.
            let r = 5.5;
            let arc: Vec<Pos2> = (0..=20)
                .map(|k| {
                    let a = (-150.0 + k as f32 * 13.5_f32).to_radians();
                    at(r * a.cos(), r * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(arc, stroke));
            let a = (-150.0_f32).to_radians();
            let tip = (r * a.cos(), r * a.sin());
            path(&[(tip.0 - 0.5, tip.1 - 4.0), tip, (tip.0 + 3.8, tip.1 + 0.6)]);
        }
        "copy" => {
            p.rect_stroke(
                Rect::from_min_max(at(-2.5, -2.5), at(5.5, 6.0)),
                1.5,
                stroke,
                StrokeKind::Middle,
            );
            path(&[
                (-2.5, 3.0),
                (-5.5, 3.0),
                (-5.5, -6.0),
                (2.5, -6.0),
                (2.5, -2.5),
            ]);
        }
        "paste" => {
            // A clipboard: the board, its clip, and lines of the pasted sheet.
            p.rect_stroke(
                Rect::from_min_max(at(-5.5, -5.0), at(5.5, 7.0)),
                1.5,
                stroke,
                StrokeKind::Middle,
            );
            p.rect_filled(
                Rect::from_min_max(at(-2.5, -7.0), at(2.5, -4.0)),
                1.0,
                color,
            );
            path(&[(-3.0, -0.5), (3.0, -0.5)]);
            path(&[(-3.0, 2.5), (3.0, 2.5)]);
        }
        "bypass" => {
            // The sound jumps over the box (the processing) instead of going through it.
            p.rect_stroke(
                Rect::from_min_max(at(-2.5, 1.5), at(2.5, 6.5)),
                1.0,
                stroke,
                StrokeKind::Middle,
            );
            let arc: Vec<Pos2> = (0..=16)
                .map(|k| {
                    let a = std::f32::consts::PI * (1.0 + k as f32 / 16.0);
                    at(6.0 * a.cos(), 2.0 + 7.0 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(arc, stroke));
            path(&[(-9.5, 2.0), (-6.0, 2.0)]);
            path(&[(6.0, 2.0), (9.5, 2.0)]);
            path(&[(7.0, -1.0), (9.5, 2.0), (7.0, 5.0)]);
        }
        "all" => {
            let bold = Stroke::new(1.7_f32, color);
            for dx in [-4.0, 2.0] {
                p.add(egui::Shape::line(
                    vec![at(dx - 4.0, 0.0), at(dx - 1.0, 3.5), at(dx + 5.0, -4.0)],
                    bold,
                ));
            }
        }
        _ => {}
    }
}

/// One of nine places in the frame for an image: a small frame with a block at that place.
pub fn place_button(
    ui: &mut egui::Ui,
    col: usize,
    row: usize,
    selected: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::click());
    let hot = response.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        5,
        if selected {
            theme::c(Color32::from_rgb(43, 51, 43))
        } else if hot {
            theme::c(Color32::from_rgb(36, 41, 37))
        } else {
            Color32::TRANSPARENT
        },
    );
    p.rect_stroke(
        rect,
        5,
        Stroke::new(
            1.0_f32,
            if selected || hot {
                theme::c(Color32::from_rgb(104, 127, 96))
            } else {
                theme::c(Color32::from_rgb(61, 65, 64))
            },
        ),
        StrokeKind::Inside,
    );
    let color = if selected || hot { accent() } else { muted() };
    let frame = Rect::from_center_size(rect.center(), Vec2::new(22.0, 14.0));
    p.rect_stroke(
        frame,
        2,
        Stroke::new(1.0_f32, color.gamma_multiply(0.6)),
        StrokeKind::Inside,
    );
    let block = Vec2::new(8.0, 5.0);
    let at = |i: usize, lo: f32, hi: f32, size: f32| match i {
        0 => lo + 2.5 + size / 2.0,
        1 => (lo + hi) / 2.0,
        _ => hi - 2.5 - size / 2.0,
    };
    let center = Pos2::new(
        at(col, frame.left(), frame.right(), block.x),
        at(row, frame.top(), frame.bottom(), block.y),
    );
    p.rect_filled(Rect::from_center_size(center, block), 1, color);
    response
}

/// A picture: a frame with a sun and a mountain.
pub fn image_glyph(p: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5_f32, color);
    p.rect_stroke(
        Rect::from_center_size(c, Vec2::new(20.0, 15.0)),
        3,
        stroke,
        StrokeKind::Inside,
    );
    p.circle_filled(c + Vec2::new(4.5, -3.0), 1.8, color);
    p.add(egui::Shape::line(
        [
            (-9.0, 5.5),
            (-3.0, -1.0),
            (1.5, 3.5),
            (4.0, 1.0),
            (9.0, 5.5),
        ]
        .iter()
        .map(|&(x, y)| c + Vec2::new(x, y))
        .collect(),
        stroke,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame<R>(
        ctx: &egui::Context,
        time: f64,
        events: Vec<egui::Event>,
        mut draw: impl FnMut(&mut egui::Ui) -> R,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 400.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| draw(ui));
        });
    }
    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    fn press(pos: Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        }
    }
    #[test]
    fn eq_points_are_added_moved_shaped_and_removed() {
        // The graph spans 20 Hz–20 kHz across x 17–383, and ±18 dB around y 91.
        let ctx = egui::Context::default();
        let mut effects = Effects::default();
        let draw = |ctx: &egui::Context, t: f64, events: Vec<egui::Event>, e: &mut Effects| {
            frame(ctx, t, events, |ui| equalizer(ui, e))
        };
        draw(&ctx, 0.0, vec![], &mut effects);
        let command = egui::Modifiers::COMMAND;
        // A plain click on the flat line adds nothing.
        let at = Pos2::new(200.0, 91.0);
        draw(
            &ctx,
            0.1,
            vec![
                egui::Event::PointerMoved(at),
                press(at, true, Default::default()),
                press(at, false, Default::default()),
            ],
            &mut effects,
        );
        assert!(effects.equalizer.bands.is_empty());
        // ⌘-press adds a point there; dragging up raises it.
        let up = Pos2::new(200.0, 41.0);
        draw(
            &ctx,
            1.0,
            vec![egui::Event::PointerMoved(at), press(at, true, command)],
            &mut effects,
        );
        draw(
            &ctx,
            1.1,
            vec![egui::Event::PointerMoved(up), press(up, false, command)],
            &mut effects,
        );
        let band = effects.equalizer.bands[0];
        assert!(band.gain > 10.0, "{band:?}");
        assert!((band.hz - 20.0 * 1000f32.powf((200.0 - 17.0) / 366.0)).abs() / band.hz < 0.05);
        // ⌥-drag up narrows it and right flattens its top.
        let alt = egui::Modifiers::ALT;
        let shaped = Pos2::new(260.0, -19.0);
        draw(
            &ctx,
            2.0,
            vec![egui::Event::PointerMoved(up), press(up, true, alt)],
            &mut effects,
        );
        frame(
            &ctx,
            2.1,
            vec![egui::Event::PointerMoved(shaped), press(shaped, false, alt)],
            |ui| {
                ui.ctx().input_mut(|i| i.modifiers = alt);
                equalizer(ui, &mut effects)
            },
        );
        let band = effects.equalizer.bands[0];
        // 60 points up halves the width.
        assert!(
            (band.width - 0.5).abs() < 0.01 && band.plateau > 0.3,
            "{band:?}"
        );
        // Press, move and release in one frame still lands, and the end drags into a cut.
        let mut effects = Effects::default();
        let ctx = egui::Context::default();
        draw(&ctx, 0.0, vec![], &mut effects);
        let low = Pos2::new(17.0 + (80f32 / 20.0).ln() / 1000f32.ln() * 366.0, 91.0);
        let bottom = Pos2::new(low.x, 175.0);
        draw(
            &ctx,
            0.1,
            vec![
                egui::Event::PointerMoved(low),
                press(low, true, Default::default()),
                egui::Event::PointerMoved(bottom),
                press(bottom, false, Default::default()),
            ],
            &mut effects,
        );
        assert!(effects.equalizer.low.cut, "{:?}", effects.equalizer.low);
        // Double-click on a point removes it.
        effects
            .equalizer
            .bands
            .push(Band::new(1000.0, 6.0, 1.0, 0.0));
        let p = Pos2::new(
            17.0 + (1000f32 / 20.0).ln() / 1000f32.ln() * 366.0,
            91.0 - 6.0 / 18.0 * 71.0,
        );
        for t in [1.0, 1.05] {
            draw(
                &ctx,
                t,
                vec![
                    egui::Event::PointerMoved(p),
                    press(p, true, Default::default()),
                ],
                &mut effects,
            );
            draw(
                &ctx,
                t + 0.01,
                vec![press(p, false, Default::default())],
                &mut effects,
            );
        }
        assert!(effects.equalizer.bands.is_empty());
    }
    #[test]
    fn fast_drag_commits_final_wheel_position() {
        let ctx = egui::Context::default();
        let mut value = Wheel::default();
        frame(&ctx, 0.0, vec![], |ui| {
            wheel(ui, "Global", &mut value, [false; 3])
        });
        let from = Pos2::new(61.0, 85.0);
        let to = Pos2::new(100.0, 85.0);
        frame(
            &ctx,
            0.1,
            vec![egui::Event::PointerMoved(from), button(from, true)],
            |ui| wheel(ui, "Global", &mut value, [false; 3]),
        );
        frame(
            &ctx,
            0.2,
            vec![egui::Event::PointerMoved(to), button(to, false)],
            |ui| wheel(ui, "Global", &mut value, [false; 3]),
        );
        assert!(value.saturation > 0.6);
    }
}
