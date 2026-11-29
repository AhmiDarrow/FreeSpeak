//! On a first join the safety numbers show large over the window for a few seconds, then fold
//! into the strip's Safety number chip, which opens them again; the pointer resting on them
//! keeps them up. The same in every theme, since the strip and the dialog are shared.

#[path = "theme_metro/support.rs"]
mod support;

use std::time::Duration;

use freespeak_ui::model::Screen;
use support::*;

fn up(run: &Run) -> bool {
    run.names().iter().any(|(_, n)| n.contains("Check who you're talking to"))
}

fn first_join(run: &mut Run) {
    run.fs.act(|m| {
        if let Screen::Session(s) = &mut m.screen {
            s.show_safety = true;
        }
    });
    run.settle(3);
}

fn wait(run: &mut Run, by: Duration) {
    run.app.host().advance(by);
    run.settle(3);
}

fn shows_then_folds(theme: &str) {
    let mut run = start(theme, "1280x800");
    first_join(&mut run);
    assert!(up(&run), "{theme}: the numbers are up on a first join: {:?}", run.names());
    wait(&mut run, Duration::from_secs(2));
    assert!(up(&run), "{theme}: still up after two seconds");
    wait(&mut run, Duration::from_secs(4));
    assert!(!up(&run), "{theme}: folded away after five seconds");
    assert!(run.names().iter().any(|(_, n)| n.starts_with("Safety number")), "{theme}: the chip that opens them again is there");
    // Asked once: a rebuilt screen does not bring them back.
    run.fs.act(|_| ());
    run.settle(3);
    assert!(!up(&run), "{theme}: they stay folded");
}

#[test]
fn traditional_shows_the_numbers_then_folds_them() {
    shows_then_folds("traditional");
}

#[test]
fn a_drawn_theme_does_the_same() {
    shows_then_folds("treehouse");
}
