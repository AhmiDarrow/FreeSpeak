//! Why an idle hub keeps marking work: groups the marks of a quiet stretch by what caused them.
//! Prints only; run with `--ignored --nocapture`.

#[path = "theme_metro/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::time::Duration;

use freespeak_ui::model::Screen;
use support::*;

#[test]
#[ignore = "a diagnostic, not a check"]
fn why_an_idle_hub_marks_work() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let theme = std::env::var("DIAG_THEME").unwrap_or_else(|_| "traditional".into());
    let mut run = start(&theme, "1280x800");
    let people = populate(&mut run);
    let room = run.session(|s| s.current_text_room);
    for i in 0..12 {
        add_message(&mut run, room, people[i % people.len()], "River", "A line of chat to look at, with some words in it.", 12 - i as u64);
    }
    run.settle(20);
    run.fs.act(|m| {
        m.levels.clear();
        if let Screen::Session(s) = &mut m.screen {
            s.last_spoke.clear();
        }
    });
    run.settle(60);
    let _trace = remedy_ui::reactive::debug::trace();
    let ui = run.app.ui().expect("window");
    let seen = std::rc::Rc::new(std::cell::RefCell::new(BTreeMap::<String, usize>::new()));
    let s2 = seen.clone();
    ui.add_dirty_observer(std::rc::Rc::new(move |d: &remedy_ui::view::DirtyRecord| {
        let key = match &d.cause {
            Some(c) => format!("{} @ {} because {}", d.verb(), c.created_at, c.because()),
            None => format!("{} (no recorded cause: input, focus or direct)", d.verb()),
        };
        *s2.borrow_mut().entry(key).or_default() += 1;
    }));
    for _ in 0..240 {
        run.app.frames(1);
        std::thread::sleep(Duration::from_micros(16_667));
    }
    let mut v: Vec<_> = seen.borrow().iter().map(|(k, n)| (*n, k.clone())).collect();
    v.sort_by(|a, b| b.cmp(a));
    for (n, k) in v.iter().take(25) {
        eprintln!("{n:6}  {k}");
    }
}
