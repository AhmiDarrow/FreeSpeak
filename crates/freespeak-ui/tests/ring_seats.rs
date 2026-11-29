//! A seat on the ring rides up and down with how loud that person is for you: it follows a
//! drag while it happens and stays where the new volume puts it. (Constellation's planets do
//! the same on an orbit that turns, so their place is not compared here.)

#[path = "theme_metro/support.rs"]
mod support;

use remedy_ui::a11y::Role;
use support::*;

fn seat_y(run: &Run, name: &str) -> f32 {
    let b = run.el(name, &[Role::Slider]).and_then(|e| e.bounds()).unwrap_or_else(|| panic!("{name}'s seat: {:?}", run.names()));
    (b.min.y + b.max.y) / 2.0
}

fn volume_of(run: &Run, leaf: u32) -> f32 {
    run.session(|s| s.members.iter().find(|m| m.leaf == leaf).map_or(0.0, |m| m.volume))
}

fn seats_follow_their_volume(theme: &str) {
    let mut run = start(theme, "1280x800");
    let leaves = populate(&mut run);
    let maple = leaves[0];
    let level = seat_y(&run, "Maple Wren");

    assert!(run.drag("Maple Wren", &[Role::Slider], 0.0, 60.0));
    let quiet = volume_of(&run, maple);
    assert!(quiet < 0.7, "{theme}: dragged down is quieter: {quiet}");
    let low = seat_y(&run, "Maple Wren");
    assert!(low > level + 4.0, "{theme}: the seat went down with the drag and stayed ({level} to {low})");

    assert!(run.drag("Maple Wren", &[Role::Slider], 0.0, -150.0));
    let loud = volume_of(&run, maple);
    assert!(loud > 1.3, "{theme}: dragged up is louder: {loud}");
    let high = seat_y(&run, "Maple Wren");
    assert!(high < level - 4.0, "{theme}: the seat went up with the drag and stayed ({level} to {high})");

    // Set from anywhere else (the volume menu, keys), the seat goes where the volume puts it.
    run.fs.act_on(0, move |m| m.set_member_volume(maple, 1.0));
    run.settle(4);
    let back = seat_y(&run, "Maple Wren");
    assert!((back - level).abs() < 1.5, "{theme}: back at 100% the seat is back in its place ({level}, {back})");
}

/// A volume and Mute for me set for someone are kept by their key and put back when they are
/// met again (here: as if new to the session).
#[test]
fn volumes_and_mute_for_me_are_kept() {
    let mut run = start("traditional", "1280x800");
    let leaves = populate(&mut run);
    let maple = leaves[0];
    // A key press on the seat: one step quieter; Enter mutes for me.
    let seat = run.el("Maple Wren", &[Role::Slider]).expect("Maple's seat");
    seat.focus();
    run.app.key(remedy_ui::input::KeyEvent::press(remedy_ui::input::Key::PageDown));
    run.app.key(remedy_ui::input::KeyEvent::press(remedy_ui::input::Key::Enter));
    run.settle(4);
    assert!((volume_of(&run, maple) - 0.75).abs() < 1e-4, "Page Down is 25% quieter: {}", volume_of(&run, maple));
    let key = fp(maple);
    let k2 = key.clone();
    assert!(run.fs.with(move |m| m.muted_for_me.contains(&maple) && m.settings.muted_for_me.contains(&k2)), "muted for me, and kept");
    assert!((run.fs.with(|m| m.settings.person_volume(&key)) - 0.75).abs() < 1e-4, "the volume is kept by key");
    // Met again: back at 100% and not muted, until the kept values are put back.
    run.fs.act(move |m| {
        m.mix_restored.clear();
        m.muted_for_me.clear();
    });
    run.edit(move |s| {
        if let Some(r) = s.members.iter_mut().find(|r| r.leaf == maple) {
            r.volume = 1.0;
        }
    });
    run.settle(4);
    assert!((volume_of(&run, maple) - 0.75).abs() < 1e-4, "put back: {}", volume_of(&run, maple));
    assert!(run.fs.with(move |m| m.muted_for_me.contains(&maple)), "Mute for me put back");
}

#[test]
fn traditional_ring_seats_follow_their_volume() {
    seats_follow_their_volume("traditional");
}

#[test]
fn notebook_doodles_follow_their_volume() {
    seats_follow_their_volume("notebook");
}

#[test]
fn river_seats_follow_their_volume() {
    seats_follow_their_volume("river");
}

#[test]
fn terrarium_creatures_follow_their_volume() {
    seats_follow_their_volume("terrarium");
}
