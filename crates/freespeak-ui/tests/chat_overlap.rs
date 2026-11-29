//! No control lies over a chat message's words, in any theme, at the usual window size, a
//! narrow one and a phone's: with the pointer away, and with it on each message (where hover
//! toolbars show). A control is anything that takes a press: a button, a link, a reaction
//! chip, a seat or slider, a toolbar's button.

#[path = "theme_metro/support.rs"]
mod support;

use freespeak_core::rooms::GENERAL_TEXT_ROOM_ID;
use remedy_ui::a11y::Role;
use remedy_ui::core::{Point, Rect};
use remedy_ui::input::{PointerEvent, PointerPhase};
use remedy_ui::view::ElementId;
use remedy_ui::Ui;
use support::*;

/// What the test messages say, as a part each one's text holds.
const SAID: &[&str] = &[
    "bring the setlist",
    "pushing the build now",
    "save me a seat",
    "GG everyone",
    "a long message that wraps",
    "and a short one after it",
];

const LONG: &str = "This is a long message that wraps over several lines in every theme, so whatever sits at the right or the end of a message would land on its words: the toolbar, the reactions, the time.";

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let (x0, y0, x1, y1) = (a.min.x.max(b.min.x), a.min.y.max(b.min.y), a.max.x.min(b.max.x), a.max.y.min(b.max.y));
    // More than a pixel each way (`Rect::new` would put the corners in order).
    (x1 - x0 > 1.0 && y1 - y0 > 1.0).then(|| Rect::new(x0, y0, x1, y1))
}

/// The part of `id` that can be seen: inside every clipping element round it and the window,
/// and not hidden.
fn visible(ui: &Ui, id: ElementId, window: Rect) -> Option<Rect> {
    let tree = ui.tree();
    let mut r = intersect(tree.bounds(id)?, window)?;
    let mut at = Some(id);
    while let Some(i) = at {
        let info = ui.element(i).info()?;
        if info.hidden {
            return None;
        }
        if i != id && info.clips {
            r = intersect(r, info.bounds?)?;
        }
        at = tree.parent(i);
    }
    Some(r)
}

fn is_control(ui: &Ui, id: ElementId) -> bool {
    let Some(info) = ui.element(id).info() else { return false };
    let role = info.semantics.as_ref().map(|s| s.role());
    info.clickable || matches!(role, Some(Role::Button | Role::Link | Role::Tab | Role::Check | Role::Switch | Role::Radio | Role::Slider | Role::ComboBox | Role::MenuItem))
}

fn describe(ui: &Ui, id: ElementId) -> String {
    let info = ui.element(id).info();
    let role = info.as_ref().and_then(|i| i.semantics.as_ref()).map(|s| format!("{:?} '{}'", s.role(), s.name().unwrap_or_default()));
    let at = info.as_ref().and_then(|i| i.created_at).map(|l| format!("{}:{}", l.file().rsplit(['/', '\\']).next().unwrap_or_default(), l.line()));
    format!("[{} {} {}]", info.as_ref().map_or("?", |i| i.widget), role.unwrap_or_default(), at.unwrap_or_default())
}

/// Every overlap of a control on a message's words now, described.
fn overlaps(run: &Run) -> (usize, Vec<String>) {
    let ui = run.app.ui().expect("ui");
    let tree = ui.tree();
    let window = ui.layers()[0].bounds().expect("window");
    let mut all = Vec::new();
    for layer in ui.layers() {
        all.push(layer.id());
        all.extend(tree.descendants(layer.id()));
    }
    let texts: Vec<(ElementId, Rect)> = all
        .iter()
        .filter(|id| ui.element(**id).info().and_then(|i| i.text).is_some_and(|t| SAID.iter().any(|s| t.contains(s))))
        .filter_map(|id| visible(&ui, *id, window).map(|r| (*id, r)))
        .collect();
    let controls: Vec<(ElementId, Rect)> = all.iter().filter(|id| is_control(&ui, **id)).filter_map(|id| visible(&ui, *id, window).map(|r| (*id, r))).collect();
    let mut found = Vec::new();
    for (t, tr) in &texts {
        for (c, cr) in &controls {
            // A message that is itself pressable (a row to open) holds its words.
            if tree.is_ancestor_or_self(*c, *t) || tree.is_ancestor_or_self(*t, *c) {
                continue;
            }
            if let Some(o) = intersect(*tr, *cr) {
                let text = ui.element(*t).info().and_then(|i| i.text).unwrap_or_default();
                found.push(format!("{} covers {:?} by {:.0}x{:.0} at ({:.0}, {:.0})", describe(&ui, *c), text.chars().take(30).collect::<String>(), o.max.x - o.min.x, o.max.y - o.min.y, o.min.x, o.min.y));
            }
        }
    }
    (texts.len(), found)
}

fn hover(run: &mut Run, at: Point) {
    let ui = run.app.ui().expect("ui");
    ui.pointer(&PointerEvent::new(PointerPhase::Move, at));
    run.settle(3);
}

fn check(theme: &str, size: &str) -> Vec<String> {
    // The window takes the asked size only in quiet test runs.
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut run = start(theme, size);
    let leaves = populate(&mut run);
    let _ = add_message(&mut run, GENERAL_TEXT_ROOM_ID, leaves[2], "Otter Lynn", LONG, 20);
    let _ = add_message(&mut run, GENERAL_TEXT_ROOM_ID, leaves[2], "Otter Lynn", "and a short one after it", 10);
    run.settle(10);
    let mut problems = Vec::new();
    hover(&mut run, Point::new(1.0, 1.0));
    let (mut seen, mut found) = overlaps(&run);
    // A phone's page may hold the chat further down, or a theme behind a button.
    if seen == 0 {
        let ui = run.app.ui().expect("ui");
        let first = ui.tree().descendants(ui.layers()[0].id()).into_iter().find(|id| ui.element(*id).info().and_then(|i| i.text).is_some_and(|t| SAID.iter().any(|s| t.contains(s))));
        if let Some(id) = first {
            let _ = ui.accessibility_action(ui.element(id).node_id(), remedy_ui::a11y::Action::ScrollIntoView);
            run.settle(4);
        }
        (seen, found) = overlaps(&run);
    }
    if seen == 0 && run.press("All messages") {
        (seen, found) = overlaps(&run);
    }
    if seen == 0 {
        return vec![format!("{theme} {size}: no message's words were found on screen")];
    }
    problems.extend(found.into_iter().map(|f| format!("{theme} {size}, pointer away: {f}")));
    // The pointer on each message in turn.
    let ui = run.app.ui().expect("ui");
    let window = ui.layers()[0].bounds().expect("window");
    let spots: Vec<Point> = ui
        .tree()
        .descendants(ui.layers()[0].id())
        .into_iter()
        .filter(|id| ui.element(*id).info().and_then(|i| i.text).is_some_and(|t| SAID.iter().any(|s| t.contains(s))))
        .filter_map(|id| visible(&ui, id, window))
        .map(|r| Point::new(r.min.x + 4.0, (r.min.y + r.max.y) / 2.0))
        .collect();
    for at in spots {
        hover(&mut run, at);
        let (_, found) = overlaps(&run);
        problems.extend(found.into_iter().map(|f| format!("{theme} {size}, pointer at {at:?}: {f}")));
    }
    if std::env::var_os("FREESPEAK_THEME_SHOTS").is_some() {
        hover(&mut run, Point::new(1.0, 1.0));
        run.shot(&shots_dir().join(format!("overlap-{theme}-{size}.png")));
    }
    problems.sort();
    problems.dedup();
    problems
}

fn themes() -> Vec<&'static str> {
    let only = std::env::var("FREESPEAK_THEME").ok();
    freespeak_ui::themes::all()
        .iter()
        .map(|i| i.id)
        .filter(|id| match only.as_deref() {
            Some(o) => o.split(',').any(|o| o.trim() == *id),
            None => freespeak_ui::themes::is_finished(id),
        })
        .collect()
}

fn every_theme_at(size: &str) {
    let mut problems = Vec::new();
    for id in themes() {
        problems.extend(check(id, size));
    }
    assert!(problems.is_empty(), "controls over messages' words:\n{}", problems.join("\n"));
}

#[test]
fn no_control_covers_a_message_at_the_usual_size() {
    every_theme_at("1280x800");
}

#[test]
fn no_control_covers_a_message_in_a_narrow_window() {
    every_theme_at("760x600");
}

#[test]
fn no_control_covers_a_message_on_a_phone() {
    every_theme_at("400x800");
}
