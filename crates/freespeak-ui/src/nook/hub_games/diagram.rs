use super::Board;
use remedy_ui::{
    core::{Color, CornerRadii, Point, Rect},
    paint::{Brush, Item, Path, Stroke},
    widgets as w, El, PaintCx, Ui,
};
use std::{cell::RefCell, rc::Rc};

fn pill(cx: &mut PaintCx<'_>, x: f32, y: f32, w: f32, h: f32, color: Color) {
    cx.list.fill_rounded(
        Rect::new(x, y, x + w, y + h),
        CornerRadii::all(w.min(h) * 0.5),
        Brush::Solid(color),
    );
}
fn line(cx: &mut PaintCx<'_>, a: (f32, f32), b: (f32, f32), color: Color) {
    let mut path = Path::new();
    path.move_to(Point::new(a.0, a.1));
    path.line_to(Point::new(b.0, b.1));
    cx.list.push(Item::StrokePath {
        path,
        brush: Brush::Solid(color),
        stroke: Stroke::new(2.),
    });
}
fn dot(cx: &mut PaintCx<'_>, pos: (f32, f32), r: f32, c: Color) {
    pill(cx, pos.0 - r, pos.1 - r, 2. * r, 2. * r, c);
}

// All geometry is in the board's 144 × 30 logical pixels. Repaint only on a turn.
pub(super) fn view(ui: &Ui, board: Rc<RefCell<Board>>) -> El {
    let colors = ui.theme().colors.clone();
    let accent = colors.accent;
    let dim = accent.with_alpha(0.38);
    let ink = colors.text;
    w::canvas(ui, move |cx| {
        use Board::*;
        pill(cx, 0., 0., 144., 30., colors.panel);
        match &*board.borrow() {
            Echo {
                phrase,
                beat,
                covered,
            } => {
                for (i, pad) in phrase.iter().enumerate() {
                    let x = 17. + 42. * i as f32;
                    let h = if *covered {
                        8.
                    } else {
                        8. + 5. * (*pad as f32)
                    };
                    pill(
                        cx,
                        x,
                        15. - h / 2.,
                        27.,
                        h,
                        if i < *beat { accent } else { dim },
                    );
                }
            }
            Parcel { lane, gate } => {
                for i in 0..3 {
                    let y = 6. + 9. * i as f32;
                    line(cx, (7., y), (136., y), dim);
                }
                let x = 12. + 36. * (*gate as f32);
                let y = 6. + 9. * (*lane as f32);
                line(cx, (x - 5., y - 3.), (x + 5., y), ink);
                line(cx, (x + 5., y), (x - 5., y + 3.), accent);
            }
            Wick { low, high, .. } => {
                for n in 1..=9 {
                    let x = 6. + 14. * n as f32;
                    pill(cx, x - 2., 13., 4., 10., dim);
                    dot(
                        cx,
                        (x, 11.),
                        4.,
                        if (*low..=*high).contains(&n) {
                            accent
                        } else {
                            dim
                        },
                    );
                }
            }
            Smudge { at, lines } => {
                let pts = [(55., 16.), (76., 4.), (89., 24.), (14., 23.)];
                for (i, (a, b)) in [(0, 1), (1, 2), (0, 2), (0, 3)].into_iter().enumerate() {
                    line(
                        cx,
                        pts[a],
                        pts[b],
                        if lines & (1 << i) != 0 { accent } else { dim },
                    );
                }
                for (i, p) in pts.into_iter().enumerate() {
                    dot(cx, p, if i == *at { 4. } else { 2. }, ink);
                }
            }
            Fader { bass, hat } => {
                for (i, level) in [*bass, *hat].into_iter().enumerate() {
                    for j in 0..3 {
                        pill(
                            cx,
                            10. + j as f32 * 42.,
                            5. + i as f32 * 12.,
                            38.,
                            8.,
                            if j < level { accent } else { dim },
                        );
                    }
                }
            }
            Bonus { points, combo } => {
                for i in 0..11 {
                    pill(
                        cx,
                        7. + 11. * i as f32,
                        11.,
                        7.,
                        9.,
                        if i < *points { accent } else { dim },
                    );
                }
                dot(cx, (134., 15.), 4., if *combo { ink } else { dim });
            }
            Stub { station, stamped } => {
                line(cx, (12., 15.), (132., 15.), dim);
                for i in 0..4 {
                    dot(
                        cx,
                        (12. + 40. * i as f32, 15.),
                        if *station == i { 6. } else { 3. },
                        if *station == i || (*stamped && i == 1) {
                            accent
                        } else {
                            ink
                        },
                    );
                }
            }
            Dewey { leaf, jar } => {
                for (i, (n, cap)) in [(*leaf, 5), (*jar, 3)].into_iter().enumerate() {
                    for j in 0..cap {
                        dot(
                            cx,
                            (12. + 76. * i as f32 + 12. * j as f32, 16.),
                            5.,
                            if j < n { accent } else { dim },
                        );
                    }
                }
            }
            Lyra { star, lit } => {
                let pts = [(10., 22.), (39., 9.), (72., 18.), (101., 6.), (132., 17.)];
                for ab in pts.windows(2) {
                    line(cx, ab[0], ab[1], dim);
                }
                for (i, pos) in pts.into_iter().enumerate() {
                    dot(
                        cx,
                        pos,
                        if i == *star { 5. } else { 3. },
                        if lit & (1 << i) != 0 { ink } else { dim },
                    );
                }
            }
            Hertz { dial, .. } => {
                for i in 0..10 {
                    let h = if i % 3 == 0 { 12. } else { 6. };
                    pill(cx, 10. + 13. * i as f32, 20. - h, 2., h, dim);
                }
                pill(cx, 9. + 13. * (*dial as f32), 4., 4., 22., accent);
            }
            Cinder { toast, side } => {
                line(cx, (9., 24.), (130., 8.), dim);
                for (i, n) in toast.iter().enumerate() {
                    pill(
                        cx,
                        45. + 26. * i as f32,
                        7.,
                        25.,
                        16.,
                        ink.mix_oklab(accent, *n as f32 / 2.),
                    );
                }
                pill(cx, 50. + 26. * (*side as f32), 25., 15., 2., accent);
            }
            Riffle { ripple, power } => {
                for i in 0..=6 {
                    let x = 9. + 20. * i as f32;
                    pill(
                        cx,
                        x - 6.,
                        18.,
                        15.,
                        3.,
                        if i <= *ripple { accent } else { dim },
                    );
                }
                dot(cx, (10. + 20. * (*ripple as f32), 13.), 4., ink);
                for i in 0..*power {
                    pill(cx, 6. + 6. * i as f32, 3., 4., 2., accent);
                }
            }
            Purl { room, key } => {
                for i in 0..3 {
                    pill(
                        cx,
                        12. + 43. * i as f32,
                        9.,
                        28.,
                        14.,
                        if i <= *room { accent } else { dim },
                    );
                }
                if *key {
                    dot(cx, (71., 16.), 3., ink);
                    line(cx, (72., 16.), (79., 16.), ink);
                }
            }
            Fetch { distance } => {
                line(cx, (10., 21.), (132., 21.), dim);
                dot(cx, (12. + 28. * (*distance as f32), 15.), 5., accent);
            }
        }
    })
    .width(144.)
    .height(30.)
    .pass_through()
}
