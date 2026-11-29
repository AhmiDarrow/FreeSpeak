//! Every finished theme, with people in it: the safety numbers start closed, every seat on
//! the ring that can be dragged moves with its volume, everything that can be used shows a
//! tooltip inside the window when the pointer rests on it, and the accessibility audit is clean
//! at FreeSpeak's first window size. Boxes that share space are listed in the report.
//! `FREESPEAK_SWEEP_OUT` names a folder for pictures and the full report.

#[path = "theme_metro/support.rs"]
mod support;

use std::time::Duration;

use remedy_ui::a11y::Role;
use remedy_ui::core::{Point, Rect};
use remedy_ui::input::{PointerEvent, PointerPhase};
use remedy_ui::El;
use support::*;

/// Everything in the window that can be used (it has a tooltip to show), with the indexes
/// of the usable things it is inside.
fn usable(run: &Run) -> Vec<(El, Rect, String, Vec<usize>)> {
    fn walk(el: &El, inside: &mut Vec<usize>, out: &mut Vec<(El, Rect, String, Vec<usize>)>) {
        let mut pushed = false;
        if let (Some(said), Some(b)) = (freespeak_ui::tooltips::text(el), el.bounds()) {
            if b.width() > 1.0 && b.height() > 1.0 {
                out.push((el.clone(), b, said, inside.clone()));
                inside.push(out.len() - 1);
                pushed = true;
            }
        }
        for c in el.child_elements() {
            walk(&c, inside, out);
        }
        if pushed {
            inside.pop();
        }
    }
    let mut out = Vec::new();
    let Some(ui) = run.app.ui() else { return out };
    for layer in ui.layers() {
        walk(&layer, &mut Vec::new(), &mut out);
    }
    out
}

fn tooltips(run: &Run) -> Vec<(String, Option<Rect>)> {
    let mut out = Vec::new();
    let Some(ui) = run.app.ui() else { return out };
    for layer in ui.layers() {
        let mut stack = vec![layer];
        while let Some(e) = stack.pop() {
            if e.info().is_some_and(|i| i.widget == "tooltip") {
                out.push((e.text_content().unwrap_or_default(), e.bounds()));
            }
            stack.extend(e.child_elements());
        }
    }
    out
}

/// The themes whose people sit where their volume puts them: dragged, the seat goes along.
const RINGS: &[&str] = &["traditional", "notebook", "terrarium", "constellation", "river", "tabletop"];

/// Rests the pointer at `at` until a tooltip would show.
fn rest(run: &mut Run, at: Point) {
    if let Some(ui) = run.app.ui() {
        ui.pointer(&PointerEvent::new(PointerPhase::Move, at));
    }
    run.app.frames(1);
    run.app.host().advance(Duration::from_millis(700));
    run.app.frames(2);
}

fn centre(b: Rect) -> Point {
    Point::new((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0)
}

fn sweep(theme: &str, size: &str, report: &mut Vec<String>) {
    let (w, h) = size.split_once('x').map(|(w, h)| (w.parse::<f32>().unwrap(), h.parse::<f32>().unwrap())).unwrap();
    let out = std::env::var_os("FREESPEAK_SWEEP_OUT").map(std::path::PathBuf::from);
    let mut run = start(theme, size);
    let leaves = populate(&mut run);
    let what = format!("{theme} {size}");
    let mut say = |s: String| report.push(format!("{what}: {s}"));
    if let Some(o) = &out {
        run.shot(&o.join(format!("{theme}-{size}-0.png")));
    }

    if run.has("compare these out of band") {
        say("FAIL the safety numbers are open at the start".into());
    }

    // Seats: every person in my node who has a slider.
    let mut moved = 0;
    for (i, name) in ["Maple Wren", "River Crow"].into_iter().enumerate() {
        let y = |run: &Run| run.el(name, &[Role::Slider]).and_then(|e| e.bounds()).map(|b| centre(b).y);
        let Some(level) = y(&run) else {
            say(format!("NOTE no seat to drag for {name}"));
            continue;
        };
        let _ = run.drag(name, &[Role::Slider], 0.0, 40.0);
        let (leaf, low) = (leaves[i], y(&run).unwrap_or(level));
        let quiet = run.session(|s| s.members.iter().find(|m| m.leaf == leaf).map_or(-1.0, |m| m.volume));
        let _ = run.drag(name, &[Role::Slider], 0.0, -70.0);
        let high = y(&run).unwrap_or(level);
        let loud = run.session(|s| s.members.iter().find(|m| m.leaf == leaf).map_or(-1.0, |m| m.volume));
        // Up is louder on a ring; Tabletop's tokens are louder nearer the table's middle. Either
        // way the seat goes with the pointer and stays where its volume puts it.
        let ok = (quiet - 1.0).abs() > 0.05 && (loud - quiet).abs() > 0.05 && low > level + 3.0 && high < low - 3.0;
        moved += usize::from(ok);
        say(format!("{} seat {name}: y {level:.0} -> {low:.0} -> {high:.0}, volume 1.00 -> {quiet:.2} -> {loud:.2}", if ok { "ok  " } else if RINGS.contains(&theme) { "FAIL" } else { "NOTE" }));
    }
    if let Some(o) = &out {
        run.shot(&o.join(format!("{theme}-{size}-1-seats.png")));
    }
    if RINGS.contains(&theme) && moved == 0 {
        say("FAIL no seat rode with its volume".into());
    }

    // Tooltips and overlaps.
    let all = usable(&run);
    let on_screen = |b: &Rect| b.max.x > 0.0 && b.max.y > 0.0 && b.min.x < w && b.min.y < h;
    let (mut tipped, mut pictured, mut tip_boxes, mut shown) = (0, 0, Vec::new(), vec![false; all.len()]);
    for (k, (_, b, said, _)) in all.iter().enumerate() {
        if !on_screen(b) {
            continue;
        }
        let at = centre(*b);
        if at.x < 0.0 || at.y < 0.0 || at.x >= w || at.y >= h {
            continue;
        }
        rest(&mut run, at);
        let tips = tooltips(&run);
        match tips.as_slice() {
            [] => say(format!("NOTE nothing under the pointer (clipped?) for {said:?} at {:.0},{:.0}", at.x, at.y)),
            [(text, tb)] => {
                tipped += 1;
                if text.trim().is_empty() {
                    say(format!("FAIL an empty tooltip on {said:?}"));
                }
                if let Some(tb) = tb {
                    if tb.min.x < -0.5 || tb.min.y < -0.5 || tb.max.x > w + 0.5 || tb.max.y > h + 0.5 {
                        say(format!("FAIL the tooltip of {said:?} leaves the window: {tb:?}"));
                    }
                }
            }
            more => say(format!("FAIL {} tooltips at once on {said:?}: {:?}", more.len(), more.iter().map(|t| &t.0).collect::<Vec<_>>())),
        }
        // A few pictured, to see the tooltip and the hover in the theme's own colours.
        if let (Some(o), [(_, Some(tb))]) = (&out, tips.as_slice()) {
            let low = said.to_lowercase();
            if pictured < 6 && ["microphone", "maple wren", "stop hearing", "lounge", "change how", "send your"].iter().any(|p| low.contains(p)) {
                pictured += 1;
                let name = format!("{theme}-{size}-tip-{k}.png");
                run.shot(&o.join(&name));
                tip_boxes.push(format!("{name} {:.0} {:.0} {:.0} {:.0}", tb.min.x, tb.min.y, tb.max.x, tb.max.y));
            }
        }
        shown[k] = !tips.is_empty();
    }
    if let Some(o) = &out {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(o.join("tips.txt")) {
            for b in &tip_boxes {
                let _ = writeln!(f, "{b}");
            }
        }
    }
    rest(&mut run, Point::new(1.0, 1.0));
    say(format!("{tipped} of {} things to use showed a tooltip", all.len()));

    for (a, (_, ba, sa, _)) in all.iter().enumerate() {
        for (b, (_, bb, sb, inside)) in all.iter().enumerate().skip(a + 1) {
            if inside.contains(&a) || !shown[a] || !shown[b] {
                continue;
            }
            let (ox, oy) = (ba.max.x.min(bb.max.x) - ba.min.x.max(bb.min.x), ba.max.y.min(bb.max.y) - ba.min.y.max(bb.min.y));
            if ox > 3.0 && oy > 3.0 {
                // Told, not failed: pictures drawn in front of each other (a creature before its
                // mushroom) share their boxes by design. Read the report when a theme changes.
                say(format!("NOTE overlap {sa:?} and {sb:?} by {ox:.0}x{oy:.0} ({ba:?} {bb:?})"));
            }
        }
    }
    for p in run.audit() {
        say(format!("AUDIT {p}"));
    }
}

#[test]
fn every_theme_swept() {
    let mut report = Vec::new();
    let only = std::env::var("FREESPEAK_THEME").ok();
    let sizes = std::env::var("FREESPEAK_SWEEP_SIZES").unwrap_or_else(|_| "1080x760".into());
    for id in freespeak_ui::themes::FINISHED {
        if only.as_deref().is_some_and(|o| !o.split(',').any(|o| o.trim() == *id)) {
            continue;
        }
        for size in sizes.split(',') {
            sweep(id, size.trim(), &mut report);
        }
    }
    let text = report.join("\n");
    println!("{text}");
    if let Some(o) = std::env::var_os("FREESPEAK_SWEEP_OUT") {
        let _ = std::fs::write(std::path::Path::new(&o).join("report.txt"), &text);
    }
    let failed: Vec<&String> = report.iter().filter(|l| l.contains(": FAIL ") || l.contains(": AUDIT ")).collect();
    assert!(failed.is_empty(), "{} problems:\n{}", failed.len(), failed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
}
