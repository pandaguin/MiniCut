use super::*;

/// All timeline glyphs share a 24-point grid and rounded, quiet outlines.
pub(super) fn draw(p: &egui::Painter, rect: Rect, kind: &str, color: Color32) {
    let size = rect.width().min(rect.height()).min(19.);
    let origin = rect.center() - Vec2::splat(size / 2.);
    let at = |x: f32, y: f32| origin + Vec2::new(x, y) * (size / 24.);
    let stroke = Stroke::new(1.35_f32, color);
    let line = |points: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let box_at = |a: (f32, f32), b: (f32, f32)| {
        p.rect_stroke(
            Rect::from_two_pos(at(a.0, a.1), at(b.0, b.1)),
            2,
            stroke,
            StrokeKind::Inside,
        );
    };
    match kind {
        "T" => {
            line(&[(5., 5.), (19., 5.)]);
            line(&[(12., 5.), (12., 20.)]);
            line(&[(9., 20.), (15., 20.)]);
            line(&[(5., 5.), (5., 8.)]);
            line(&[(19., 5.), (19., 8.)]);
        }
        "V" => {
            box_at((3., 5.), (21., 19.));
            line(&[(10., 9.), (15., 12.), (10., 15.), (10., 9.)]);
        }
        "B" => {
            box_at((6., 4.), (22., 17.));
            line(&[(2., 8.), (2., 21.), (18., 21.)]);
            line(&[(12., 8.), (16., 10.5), (12., 13.), (12., 8.)]);
        }
        "♫" => {
            line(&[(9., 18.), (9., 5.), (20., 3.), (20., 16.)]);
            line(&[(9., 8.), (20., 6.)]);
            p.add(egui::Shape::ellipse_filled(
                at(6., 18.),
                Vec2::new(3.5, 2.5) * (size / 24.),
                color,
            ));
            p.add(egui::Shape::ellipse_filled(
                at(17., 16.),
                Vec2::new(3.5, 2.5) * (size / 24.),
                color,
            ));
        }
        "♪" => {
            for (x, h) in [(4., 4.), (8., 10.), (12., 16.), (16., 10.), (20., 5.)] {
                line(&[(x, 12. - h / 2.), (x, 12. + h / 2.)]);
            }
        }
        "+" | "−" => {
            p.circle_stroke(at(10., 10.), size * 7. / 24., stroke);
            line(&[(15., 15.), (22., 22.)]);
            line(&[(6., 10.), (14., 10.)]);
            if kind == "+" {
                line(&[(10., 6.), (10., 14.)]);
            }
        }
        "↔" => {
            line(&[(3., 4.), (3., 20.)]);
            line(&[(21., 4.), (21., 20.)]);
            line(&[(6., 12.), (18., 12.)]);
            line(&[(9., 9.), (6., 12.), (9., 15.)]);
            line(&[(15., 9.), (18., 12.), (15., 15.)]);
        }
        "⋮" => {
            p.circle_stroke(at(6., 17.), size * 3. / 24., stroke);
            p.circle_stroke(at(18., 17.), size * 3. / 24., stroke);
            line(&[(8., 15.), (19., 3.)]);
            line(&[(16., 15.), (5., 3.)]);
        }
        "✎" => {
            line(&[
                (5., 19.),
                (5., 15.),
                (15.5, 4.5),
                (19.5, 8.5),
                (9., 19.),
                (5., 19.),
            ]);
            line(&[(13., 7.), (17., 11.)]);
        }
        "⧉" => {
            box_at((8., 8.), (21., 21.));
            line(&[(16., 5.), (16., 3.), (3., 3.), (3., 16.), (5., 16.)]);
        }
        "×" => {
            line(&[(4., 6.), (20., 6.)]);
            line(&[(9., 6.), (9., 3.), (15., 3.), (15., 6.)]);
            line(&[(6., 6.), (7., 21.), (17., 21.), (18., 6.)]);
            line(&[(10., 10.), (10., 17.)]);
            line(&[(14., 10.), (14., 17.)]);
        }
        "A" => {
            line(&[(2., 17.), (9., 8.), (16., 15.), (22., 5.)]);
            for (x, y) in [(2., 17.), (9., 8.), (16., 15.), (22., 5.)] {
                p.circle_filled(at(x, y), 2., color);
            }
        }
        _ => {}
    }
}
