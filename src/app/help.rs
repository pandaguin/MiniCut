//! The Help window: shortcuts, mouse gestures and tips, grouped by what you are doing.
use super::*;

/// One page of the Help window.
pub(super) struct Section {
    pub name: &'static str,
    /// How the tools on this page work, in a sentence or two.
    pub intro: &'static str,
    /// Keys or gestures, then what they do.
    pub keys: &'static [(&'static str, &'static str)],
    pub tips: &'static [&'static str],
}

pub(super) const SECTIONS: &[Section] = &[
    Section {
        name: "Project",
        intro: "The MiniCut icon at the bottom right opens the control pad: Home, New, Open, Save, Export, Shortcuts, Undo, Redo and Settings. Every button's tooltip shows its key.",
        keys: &[
            ("⌘N", "New project (the previous session is kept as a recovery file)"),
            ("⌘O", "Open a project"),
            ("⌘S / ⇧⌘S", "Save / save as"),
            ("⌘I", "Import video, images or sound"),
            ("⌘E", "Export video or audio"),
            ("⌘Z / ⇧⌘Z", "Undo / redo"),
            ("⌘,", "Settings: light, dark or system appearance, and the accent color"),
            ("Click the project name", "Rename it (Enter keeps, Escape cancels)"),
            ("Double-click the title bar", "Zoom the window"),
            ("Escape", "Close this window, the control pad or Home"),
        ],
        tips: &[
            "Home lists your recent projects with a thumbnail, length and clip count. Click a card to open it.",
            "Export renders from the original files, not the proxies, so it is sharper than the preview.",
        ],
    },
    Section {
        name: "Playback",
        intro: "The playhead stays in the middle of the timeline and the footage moves beneath it. The buttons under the preview step, jump and play.",
        keys: &[
            ("Space", "Play / pause (at the very end, it plays the last 3 seconds; Home goes to the start)"),
            ("Click the preview", "Play / pause"),
            ("← / →", "One frame; hold the key to keep going"),
            ("⌘← / ⌘→", "Ten frames"),
            ("⇧← / ⇧→", "One second"),
            ("↑", "Start of this segment, or the previous one when already there"),
            ("↓", "Start of the next segment"),
            ("⌘↑ / ⌘↓", "Start / end of the timeline"),
            ("Home / End", "Start / end of the timeline"),
            ("Click the timeline", "Seek there; if it was playing, it keeps playing from there"),
            ("Scroll the timeline", "Move it beneath the playhead, from the main track or any lane above or below it; playing pauses while you scroll and carries on when you stop"),
            ("Escape", "Stop playback"),
        ],
        tips: &[
            "Frame steps pause playback so you land on an exact frame; jumps to a segment keep playing.",
            "Hold the back or forward button under the preview to keep stepping ten frames at a time.",
        ],
    },
    Section {
        name: "Cut & trim",
        intro: "Every deletion ripples: the clips after it move up to close the gap, and titles, top-track pictures, music and volume points after it move with them. Adding clips in the middle, trimming, or changing a clip's speed moves them all the same way. Splits keep the clip's effects, and each part can then be adjusted on its own.",
        keys: &[
            ("S", "Split at the playhead"),
            ("⌘ click", "Split where you click"),
            ("⌘ drag", "Split at both edges of the box"),
            ("C", "Cut at the playhead and remove the segment before it"),
            ("X", "Cut at the playhead and remove the segment after it"),
            ("⌥ click", "Remove the clicked clip's part before that point"),
            ("⌥ drag", "Remove the boxed time across all clips"),
            ("Delete", "Remove the selected clips and close the gaps"),
            ("Drag a bottom corner", "Trim, or drag outward to restore footage"),
            ("Drag a selected clip", "Move it, and any other selected clips, to another cut; titles, music and top-track items over them go along"),
            ("F", "Hold the frame at the playhead for 1.5 s"),
            ("⌘C / ⌘X / ⌘V", "Copy, cut and paste the selected clips at the playhead"),
            ("Escape", "Cancel a trim while dragging"),
        ],
        tips: &[
            "The small triangle appears when the pointer is near a clip's lower left or right corner. That is where trims start.",
            "A still made with F is a clip like any other: trim its corners to change how long it holds.",
            "If you hold ⌘ and ⌥ together, ⌥ wins.",
        ],
    },
    Section {
        name: "Select",
        intro: "The Video and Audio panels change every selected clip at once. A dash marks a value that differs between them.",
        keys: &[
            ("Click", "Select a clip"),
            ("Drag", "Select every clip the box touches"),
            ("⇧ click", "Add or remove a clip"),
            ("⇧ drag", "Add the boxed clips to the selection"),
            ("⌘A", "Select all clips"),
        ],
        tips: &[
            "⇧ selects so that ⌘ stays free for splitting.",
            "Apply to all (two ticks) at the bottom of a panel copies the current tab's settings to every clip in one undo step. Copy style (two sheets) and Paste style (a clipboard) beside it copy one clip's settings and paste the current tab's part onto the selected clips. Hover a symbol for what it does.",
        ],
    },
    Section {
        name: "Media",
        intro: "The library lists everything you import. Nothing goes onto the timeline until you place it. The button at the bottom right widens the library into a grid, and narrows it again. The icon beside the title folds the library to a thin strip; click the strip's icon to open it.",
        keys: &[
            ("+ beside Media", "Import (or drop files onto the window)"),
            ("Folder beside Media · ⇧⌘I", "Import everything in a folder and its subfolders"),
            ("Search field", "Show only items whose names contain every word typed (Escape or × clears it)"),
            ("Click", "Select an item"),
            ("⌘-click · ⇧-click", "Add an item, or a run of items, to the selection"),
            ("Drag across empty space", "Select every item the box touches"),
            ("Drag onto the timeline", "Place it: at the nearest cut on the main track, where you drop it on the others. Several selected items go onto the main track one after another"),
            ("Double-click", "Add it at the end of the main track"),
            ("Arrow button", "Choose a track and where to add it"),
            ("Double-click a name · Return", "Rename the item"),
            ("Delete · right-click", "Delete the selected items, and the clips made from them (⌘Z brings them back)"),
            ("Button at the bottom right", "Widen or narrow the library"),
            ("Icon beside the title", "Fold the library to a strip; the strip's icon opens it again"),
            ("All · Video · Image · Audio", "Filter the list"),
        ],
        tips: &[
            "An image becomes a 2-second still. Drag its corners to change its length.",
            "A sound file on the main track plays over a black picture; on the music track it plays under your clips.",
        ],
    },
    Section {
        name: "Tracks & text",
        intro: "The type, stacked-frame and waveform icons beside the timeline open the text, top (B-roll) and music tracks. Their items move and trim like clips.",
        keys: &[
            ("Double-click a lane", "Add an item there"),
            ("Double-click an item", "Edit it"),
            ("Click", "Select an item"),
            ("⇧-click", "Add an item to the selection, or take it out"),
            ("Drag across empty lane space", "Select every item the box touches (with ⇧, add them)"),
            ("Drag the middle", "Move it between its neighbours; several selected items move together, keeping their spacing"),
            ("Drag the right end", "Trim, or drag out to lengthen and push later items along"),
            ("Drag the left end", "Trim the start, or drag left to fill empty space first"),
            ("D", "Split the selected item at the playhead"),
            ("Delete", "Remove the selected items"),
            ("⌘C / ⌘X / ⌘V", "Copy, cut and paste the selected items; the copy goes at the playhead"),
            ("Escape", "Cancel a move or trim while dragging"),
            ("Drag text on the preview", "Position a title"),
            ("Double-click an image on the top track", "Open the Image panel"),
            ("Drag an image on the preview", "With the Image panel open: move it; a corner resizes, the round handle rotates, a side bar crops"),
        ],
        tips: &[
            "The green corner triangle shows which end a drag will trim.",
            "Lengthening never overlaps: later items on the track move right to make room.",
            "With several titles selected, changes to their look in the Text panel go to all of them; each keeps its own words and timing.",
            "Top-track footage covers the picture while the main sound keeps playing. A top-track image is a layer over it: the Image panel sets its size, place, opacity, removed background and fades, and transparent parts let the video show.",
            "With a top-track or music item selected, the Video and Audio panels edit that item.",
            "The Text panel has four tabs: Text for the words and ready-made styles, Style for the look and its transparency, Layout for placement and line height, and Timing for when it shows and how it fades.",
        ],
    },
    Section {
        name: "Volume points",
        intro: "Gain automation draws a line over each audio lane. Points on it raise or lower the volume over time, in playback and export, even when the line is hidden.",
        keys: &[
            ("A", "Show / hide volume lines"),
            ("H", "Add a point at the pointer, or at the playhead"),
            ("Drag a point", "Change its time and gain"),
            ("Drag a line", "Carve a dip (or a bump, dragging up)"),
            ("⇧ drag a line", "Move both of its points up or down together"),
            ("Right-click a point", "Remove it"),
            ("⌘⌥ drag audio", "Add a point at each end"),
        ],
        tips: &[
            "To duck music under speech, ⌘⌥ drag across the music lane, then drag the line between the points down.",
            "Dragging the flat floor of a dip moves the whole dip.",
        ],
    },
    Section {
        name: "Picture",
        intro: "The Video panel has Adjust, Styles, Color, Transform, Stabilize and Transitions. Turn on Edit on preview in Transform to work on the picture directly.",
        keys: &[
            ("Drag inside the frame", "Move the picture"),
            ("Drag a corner dot", "Resize"),
            ("Drag the round handle", "Rotate (snaps to 0°, ±90° and 180°)"),
            ("Drag a side bar", "Crop that side"),
            ("Drag a color wheel", "Tint toward that color"),
            ("Double-click a wheel", "Reset it"),
            ("Shape button under the preview", "Frame: Original, 16:9, 4:3, 1:1, 9:16 or 4:5"),
        ],
        tips: &[
            "The frame shape applies to the preview and the export. Clips of another shape get black bars until you Fill them.",
            "Fill zooms a picture until it covers the frame, such as a 16:9 video in a 9:16 frame.",
            "Styles thumbnails preview each look on a frame from the selected clip.",
            "Speed, under Transform, plays a clip from 0.25× to 4×. It keeps the same footage, so the clip gets shorter or longer and the clips after it move. Sound keeps its pitch.",
        ],
    },
    Section {
        name: "Sound",
        intro: "The Audio panel has Adjust (volume and voice cleanup), Dynamics, EQ and Fades. Each Dynamics stage and the EQ has a light: click it to hear the clip without that stage.",
        keys: &[
            ("⌘ click the EQ", "Add a point (up to eight)"),
            ("Drag a point", "Frequency left and right, gain up and down"),
            ("⌥ drag a point", "Narrower up, wider down, flat top to the right"),
            ("Drag an end point down", "A shelf, or below the graph a cut"),
            ("Double-click a point", "Remove it, or flatten an end point"),
            ("Bypass", "Hear the sound without compressor, normalize and limiter"),
        ],
        tips: &[
            "Presets are starting points for speech: pick one, then adjust its points.",
            "Normalize −14 LUFS suits YouTube; −16 LUFS suits podcasts.",
        ],
    },
    Section {
        name: "Controls",
        intro: "Sliders, numbers and icons work the same in every panel.",
        keys: &[
            ("Click a number", "Type a value"),
            ("Drag a number", "Fine-tune it"),
            ("Double-click a slider", "Reset its value"),
            ("Double-click a row's icon", "Reset that adjustment"),
        ],
        tips: &[
            "A slider moved from its default fills its line in green, so you can see what you have changed at a glance.",
            "Each adjustment gesture is one undo step.",
        ],
    },
];

fn hint() -> Color32 {
    theme::c(Color32::from_rgb(110, 116, 115))
}
/// Width of the left column of each row, where the keys or gesture sit.
const KEY_WIDTH: f32 = 172.0;
const SIDEBAR: f32 = 150.0;

impl MiniCut {
    pub(super) fn help_window(&mut self, ctx: &egui::Context) {
        if !self.help {
            return;
        }
        let id = egui::Id::new("help-page");
        let (mut page, mut search) =
            ctx.data_mut(|d| d.get_temp::<(usize, String)>(id).unwrap_or_default());
        let size = Vec2::new(760.0, 520.0);
        egui::Window::new("Help")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(size)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(panel())
                    .stroke(Stroke::new(1.0_f32, rule()))
                    .corner_radius(10)
                    .inner_margin(0),
            )
            .show(ctx, |ui| {
                ui.set_min_size(size);
                let full = ui.max_rect();
                // Sidebar: search and the page list.
                let side = egui::Rect::from_min_size(full.min, Vec2::new(SIDEBAR, full.height()));
                ui.painter().rect_filled(
                    side,
                    egui::CornerRadius {
                        nw: 10,
                        sw: 10,
                        ne: 0,
                        se: 0,
                    },
                    bg(),
                );
                ui.painter()
                    .vline(side.right(), full.y_range(), Stroke::new(1.0_f32, rule()));
                let mut close = false;
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(side.shrink2(Vec2::new(10.0, 14.0)))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                    |ui| {
                        ui.label(
                            egui::RichText::new("HELP")
                                .size(11.0)
                                .strong()
                                .color(muted()),
                        );
                        ui.add_space(8.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut search)
                                .hint_text("Search")
                                .background_color(panel())
                                .margin(egui::Margin::symmetric(8, 5))
                                .desired_width(ui.available_width()),
                        );
                        ui.add_space(10.0);
                        for (i, section) in SECTIONS.iter().enumerate() {
                            let on = search.trim().is_empty() && i == page;
                            let (rect, r) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 28.0),
                                Sense::click(),
                            );
                            if on || r.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    6,
                                    if on {
                                        theme::c(Color32::from_rgb(40, 48, 40))
                                    } else {
                                        theme::c(Color32::from_rgb(33, 36, 37))
                                    },
                                );
                            }
                            ui.painter().text(
                                rect.left_center() + Vec2::new(10.0, 0.0),
                                egui::Align2::LEFT_CENTER,
                                section.name,
                                egui::FontId::proportional(13.5),
                                if on {
                                    accent()
                                } else {
                                    theme::c(Color32::from_gray(205))
                                },
                            );
                            if r.clicked() {
                                page = i;
                                search.clear();
                            }
                        }
                    },
                );
                // Page.
                let body =
                    egui::Rect::from_min_max(egui::pos2(side.right() + 1.0, full.top()), full.max);
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(body)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Frame::new()
                                    .inner_margin(egui::Margin {
                                        left: 26,
                                        right: 30,
                                        top: 20,
                                        bottom: 20,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        if search.trim().is_empty() {
                                            section_page(
                                                ui,
                                                &SECTIONS[page.min(SECTIONS.len() - 1)],
                                            );
                                        } else {
                                            search_results(ui, search.trim());
                                        }
                                    });
                            });
                        // Close button, top right, after the page so it gets the click.
                        let x = egui::Rect::from_center_size(
                            egui::pos2(body.right() - 22.0, body.top() + 22.0),
                            Vec2::splat(24.0),
                        );
                        let r = ui.interact(x, ui.id().with("help-close"), Sense::click());
                        let c = if r.hovered() { accent() } else { muted() };
                        let k = x.shrink(7.0);
                        let stroke = Stroke::new(1.5_f32, c);
                        ui.painter()
                            .line_segment([k.left_top(), k.right_bottom()], stroke);
                        ui.painter()
                            .line_segment([k.right_top(), k.left_bottom()], stroke);
                        close = r.clicked();
                    },
                );
                if close {
                    self.help = false;
                }
            });
        ctx.data_mut(|d| d.insert_temp(id, (page, search)));
    }
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(11.0).strong().color(muted()));
    ui.add_space(6.0);
}

fn section_page(ui: &mut egui::Ui, section: &Section) {
    ui.label(
        egui::RichText::new(section.name)
            .size(20.0)
            .strong()
            .color(theme::c(Color32::WHITE)),
    );
    ui.add_space(6.0);
    ui.add(egui::Label::new(egui::RichText::new(section.intro).color(muted())).wrap());
    ui.add_space(18.0);
    heading(ui, "SHORTCUTS");
    key_rows(ui, section.keys.iter());
    if !section.tips.is_empty() {
        ui.add_space(20.0);
        heading(ui, "TIPS");
        for tip in section.tips {
            tip_box(ui, tip);
        }
    }
}

fn tip_box(ui: &mut egui::Ui, tip: &str) {
    egui::Frame::new()
        .fill(theme::c(Color32::from_rgb(33, 38, 34)))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(symbols(tip, 13.5, theme::c(Color32::from_gray(215)))).wrap());
        });
    ui.add_space(6.0);
}

/// Each row: the keys or gesture on the left in a key cap, what it does on the right.
fn key_rows<'a>(ui: &mut egui::Ui, rows: impl Iterator<Item = &'a (&'static str, &'static str)>) {
    for (i, (keys, action)) in rows.enumerate() {
        if i > 0 {
            let y = ui.cursor().top();
            ui.painter().hline(
                ui.max_rect().x_range(),
                y,
                Stroke::new(1.0_f32, theme::c(Color32::from_rgb(36, 39, 40))),
            );
        }
        ui.add_space(5.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(KEY_WIDTH, 0.0),
                egui::Layout::left_to_right(egui::Align::Min),
                |ui| {
                    ui.set_width(KEY_WIDTH);
                    egui::Frame::new()
                        .fill(theme::c(Color32::from_rgb(40, 44, 45)))
                        .stroke(Stroke::new(
                            1.0_f32,
                            theme::c(Color32::from_rgb(55, 60, 60)),
                        ))
                        .corner_radius(4)
                        .inner_margin(egui::Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(symbols(keys, 12.5, accent()));
                        });
                },
            );
            ui.add_space(8.0);
            ui.add(egui::Label::new(*action).wrap());
        });
        ui.add_space(5.0);
    }
}

/// Rows and tips from every page that mention `query`, under their page's name.
fn search_results(ui: &mut egui::Ui, query: &str) {
    let query = query.to_lowercase();
    let hit = |text: &str| text.to_lowercase().contains(&query);
    let mut any = false;
    for section in SECTIONS {
        let rows: Vec<_> = section
            .keys
            .iter()
            .filter(|(k, a)| hit(k) || hit(a) || hit(section.name))
            .collect();
        let tips: Vec<_> = section.tips.iter().filter(|t| hit(t)).collect();
        if rows.is_empty() && tips.is_empty() {
            continue;
        }
        any = true;
        heading(ui, &section.name.to_uppercase());
        key_rows(ui, rows.into_iter());
        for tip in tips {
            tip_box(ui, tip);
        }
        ui.add_space(14.0);
    }
    if !any {
        ui.label(egui::RichText::new("Nothing matches.").color(hint()));
    }
}

/// Key text with the Shift and Option symbols enlarged: the symbol font draws them small.
fn symbols(keys: &str, size: f32, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for c in keys.chars() {
        let big = matches!(c, '⇧' | '⌥');
        job.append(
            &c.to_string(),
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(if big { size * 1.3 } else { size }),
                color,
                valign: egui::Align::Center,
                ..Default::default()
            },
        );
    }
    job
}
