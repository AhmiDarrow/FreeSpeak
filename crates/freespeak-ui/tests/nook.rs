#[path = "theme_metro/support.rs"]
mod support;

#[test]
fn theme_resident_lives_in_the_widget_and_remembers_play() {
    let mut run = support::start("river", "920x760");
    assert!(run.press("Visit the Nook"));
    assert!(run.has("Reed bed"));
    for _ in 0..3 { assert!(run.press("Green pebble")); }
    assert!(run.has("Favorite so far · Green pebble"));
    assert!(run.has("Keepsake · a river-smoothed stone"));
    // Care changes must preserve the live stage and any transition already in flight.
    let stage_button = run.el("Call over", &[remedy_ui::a11y::Role::Button]).unwrap().id();
    run.settle(40);
    let art = run.app.reader_view().into_iter()
        .filter(|n| n.role == remedy_ui::a11y::Role::Image && n.name.as_deref() == Some("Riffle"))
        .filter_map(|n| run.app.ui()?.element_by_node_id(n.id))
        .find(|el| el.bounds().is_some_and(|r| r.width() > 85.0))
        .expect("the habitat portrait");
    // The image lives in a scoped portrait wrapper. Its parent holds the crossfade layers.
    let layers = art.parent().and_then(|portrait| portrait.parent()).unwrap();
    assert_eq!(layers.child_elements().len(), 1);
    assert!(run.press("Settle for a nap"));
    assert_eq!(layers.child_elements().len(), 2, "the outgoing pose remains during the blend");
    assert!(run.press("Wake gently"));
    assert_eq!(run.el("Call over", &[remedy_ui::a11y::Role::Button]).unwrap().id(), stage_button);
    run.settle(40);
    assert_eq!(layers.child_elements().len(), 1, "an interrupted blend releases the outgoing clip");
    assert!(run.press("Invite to shared shelf"));
    assert!(run.press("Cinder"));
    assert!(run.has("Riffle is visiting Cinder"));
    assert!(run.press("Take everywhere"));
    assert!(run.press("Back"));
    assert!(run.press("Visit the Nook"));
    assert!(run.has("Ember ring"));
    assert!(run.press("Restore theme resident"));
    assert!(run.press("Back"));
    assert!(run.press("Visit the Nook"));
    assert!(run.has("Reed bed"));
    assert!(run.press("Echo"));
    assert!(run.press("Cover the pattern"));
    for key in ["Tap", "Clap", "Knock"] {
        assert!(run.app.press(remedy_ui::a11y::Role::Button, key));
        run.settle(2);
    }
    assert!(run.has("A perfect duet!"));
    assert!(run.press("Smudge"));
    assert!(run.press("Sketch a loop"));
    assert!(run.press("Let Smudge finish"));
    assert!(run.has("two wheels"));
    assert!(run.press("Riffle"));
    let path = run.fs.with(|m| m.data_dir.join("nook.json"));
    let book: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(book["memories"]["riffle"]["toys"][0], 3);
    if let Some(path) = std::env::var_os("FREESPEAK_NOOK_SHOT") {
        run.shot(std::path::Path::new(&path));
    }
}

#[test]
fn resident_is_reachable_on_a_narrow_screen() {
    let mut run = support::start("arcade", "420x800");
    assert!(run.press("Visit the Nook"));
    assert!(run.has("Cabinet floor"));
    assert!(run.press("Share a snack"));
    assert!(run.has("Well fed"));
    assert!(run.press("Open the gate"));
    assert!(run.press("Ember ring"));
    assert!(run.has("Visiting Ember ring"));
    assert!(run.press("Stay here"));
    assert!(run.press("Resume wandering"));
    assert!(run.press("Call over"));
    assert!(run.has("Bonus peeks over the sill"));
    if let Some(path) = std::env::var_os("FREESPEAK_OUTING_SHOT") {
        run.shot(std::path::Path::new(&path));
    }
    assert!(run.press("Keep a postcard"));
    assert!(run.has("Postcard from Ember ring"));
    assert!(run.press("Come home"));
    assert!(!run.has("Visiting Ember ring"));
    assert!(run.has("Postcard from Ember ring"));
    assert!(run.press("Back"));
}

#[test]
fn a_taught_move_can_be_performed_and_passed_between_residents() {
    let mut run = support::start("river", "960x760");
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Teach a move"));
    assert!(run.press("Remember this move"));
    assert!(run.has("Draw a longer trail"));
    for key in ["Left", "Up", "Right", "Down", "Quick"] {
        assert!(run.app.press(remedy_ui::a11y::Role::Button, key));
    }
    assert!(run.press("Remember this move"));
    assert!(run.has("Riffle learned Move 1"));
    // Export through the native save dialog, then load a different editable score.
    assert!(run.press("Teach a move"));
    let exported=run.fs.with(|m|m.data_dir.join("saved.nookmove"));
    run.app.host().answer_dialog(vec![exported.clone()]);
    assert!(run.press("Export Move 1"));
    run.settle(5);
    let saved: serde_json::Value=serde_json::from_slice(&std::fs::read(exported).unwrap()).unwrap();
    assert_eq!(saved["beat_ms"],1800);
    assert_eq!(saved["points"].as_array().unwrap().len(),32);
    assert!(saved.get("origin").is_none());
    let sample=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/firefly-eight.nookmove");
    run.app.host().answer_dialog(vec![sample]);
    assert!(run.press("Import move"));
    run.settle(5);
    assert!(run.press("Remember this move"));
    assert!(run.has("Riffle learned Firefly eight"));

    assert!(run.press("Perform Move 1"));
    assert!(run.press("Only perform when asked"));
    assert!(run.press("Open the gate"));
    assert!(run.press("Ember ring"));
    // Invite an awake host to perform the mirror part.
    assert!(run.press("Cinder"));
    assert!(run.press("Share a snack"));
    assert!(run.press("Riffle"));
    assert!(run.press("Perform Firefly eight"));
    capture_frames(&mut run, "FREESPEAK_MOVE_FRAMES");
    assert!(run.press("Teach Move 1 to the host"));
    assert!(run.has("Cinder learned Move 1"));
    assert!(run.press("Cinder"));
    assert!(run.has("Created by Riffle"));
    assert!(run.press("Perform Move 1"));
    assert!(run.press("Teach a move"));
    assert!(run.press("Forget Move 1"));
    assert!(!run.has("Perform Move 1"));
    assert!(run.press("Riffle"));
    assert!(run.has("Perform Move 1"));
}

#[test]
fn optional_hub_mascot_walks_over_the_workspace() {
    use remedy_ui::a11y::Role;
    let mut run = support::start("river", "920x760");
    let label = "Roaming mascot: Riffle";
    assert!(!run.has(label));
    measure_hub_frames(&mut run,"off");
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Share a snack"));
    assert!(run.press("Let Riffle roam in this hub"));
    assert!(run.press("Back"));
    let bounds = |run: &support::Run| {
        let el=run.el(label,&[Role::Image]).unwrap();
        el.bounds().unwrap().translate(el.drawn_offset().0)
    };
    let first = bounds(&run);
    run.settle(120);
    let later = bounds(&run);
    assert_ne!(first.min, later.min, "the resident travels across the hub");
    let at = remedy_ui::core::Point::new(later.min.x + 27.0, later.min.y + 27.0);
    let target = run.app.ui().unwrap().element_at(at).unwrap();
    let canvas = run.el(label, &[Role::Image]).unwrap().parent().unwrap().id();
    assert!(std::iter::successors(Some(target), |el| el.parent()).all(|el| el.id() != canvas));
    measure_hub_frames(&mut run,"roaming");
    capture_frames(&mut run, "FREESPEAK_ROAMING_FRAMES");
    if let Some(path) = std::env::var_os("FREESPEAK_ROAMING_SHOT") {
        run.shot(std::path::Path::new(&path));
    }
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Hide roaming mascot on this device"));
    assert!(run.press("Back"));
    assert!(!run.has(label));

    assert!(run.press("Visit the Nook"));
    assert!(run.press("Show roaming mascot on this device"));
    assert!(run.press("Back"));
    assert!(run.has(label));
    run.fs.act(|m| m.change_settings(|settings| settings.reduced_motion = true));
    run.settle(4);
    let still = bounds(&run);
    run.settle(95);
    assert_eq!(bounds(&run).min, still.min);
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Remove hub mascot"));
    assert!(run.press("Back"));
    assert!(!run.has(label));
    run.edit(|s| {
        s.is_host = false;
        s.space_policy.get_or_insert_with(Default::default).hub_mascot = "riffle".into();
    });
    run.settle(3);
    assert!(run.has(label));
    assert!(run.press("Visit the Nook"));
    assert!(!run.has("Remove hub mascot"));
    assert!(run.has("Hide roaming mascot on this device"));
    assert!(run.press("Back"));
    run.edit(|s| s.is_dm = true);
    run.settle(3);
    assert!(!run.has(label));
}

fn capture_frames(run: &mut support::Run, variable: &str) {
    if let Some(dir)=std::env::var_os(variable) {
        let dir=std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let start=std::time::Instant::now();
        for index in 0..80 {
            let frame=std::rc::Rc::new(std::cell::RefCell::new(None));
            let out=frame.clone();
            run.win.snapshot(move|img|*out.borrow_mut()=img);
            run.app.frames(1);
            let pic=frame.borrow_mut().take().unwrap();
            let rgba=image::RgbaImage::from_raw(pic.width,pic.height,pic.pixels.to_vec()).unwrap();
            image::DynamicImage::ImageRgba8(rgba).into_rgb8().save(dir.join(format!("frame-{index:02}.jpg"))).unwrap();
            let due=std::time::Duration::from_millis((index+1)*100);
            std::thread::sleep(due.saturating_sub(start.elapsed()));
        }
    }
}

#[test]
fn hub_resident_greets_a_joining_peer_and_hears_remote_voice() {
    use freespeak_core::{
        audio::AudioBackendKind,
        client,
        rooms::GENERAL_VOICE_ROOM_ID,
        voice::{VoiceConfig, VoiceMode},
    };
    use freespeak_ui::model::Live;
    let mut run = support::start("river", "920x760");
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Share a snack"));
    assert!(run.press("Let Riffle roam in this hub"));
    assert!(run.press("Back"));
    let token = run.session(|s| s.invite.clone()).unwrap();
    let dir = run.fs.with(|m| m.data_dir.join("greeting-peer"));
    client::join(dir.clone(), &token, Some("Aster".into())).unwrap();
    let (peer, _) = client::chat(dir).unwrap();
    for _ in 0..55 {
        run.settle(1);
        if run.has("greeting a new arrival") {
            break;
        }
    }
    assert!(run.has("greeting a new arrival"));
    if let Some(path) = std::env::var_os("FREESPEAK_GREETING_SHOT") {
        run.settle(10);
        run.shot(std::path::Path::new(&path));
    }
    // End the greeting and its cooldown before a second, distinct stimulus.
    run.settle(330);
    assert!(!run.has("greeting a new arrival"));
    let config = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        mode: VoiceMode::Open,
        noise_suppression: false,
        echo_cancellation: false,
        transport: freespeak_core::voice::VoiceTransport::Tcp,
        ..VoiceConfig::default()
    };
    peer.join_room(GENERAL_VOICE_ROOM_ID).unwrap();
    peer.start_voice(config.clone()).unwrap();
    run.edit(move |s| {
        let Live::Host(h) = &s.live else {
            panic!("test hub")
        };
        h.join_room(GENERAL_VOICE_ROOM_ID).unwrap();
        h.start_voice(config).unwrap();
        s.voice_requested = true;
        s.voice_on = true;
    });
    // A care action wakes Riffle even when its independent nap schedule crosses this test.
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Share a snack"));
    assert!(run.press("Back"));
    let wave: Vec<i16> = (0..960)
        .map(|i| ((i as f32 * 0.0576).sin() * 8500.0) as i16)
        .collect();
    for _ in 0..90 {
        peer.inject_pcm(&wave).unwrap();
        run.settle(1);
        if run.has("listening to a speaker") {
            break;
        }
    }
    assert!(
        run.has("listening to a speaker"),
        "voice state {:?}",
        run.session(|s| (
            s.voice_on,
            s.voice_room(),
            s.deafened,
            s.last_spoke.len(),
            s.hub_activity.speech.is_some()
        ))
    );
}

/// Opt-in comparison on the same mounted River hub. Time servicing each frame
/// separately from pacing sleeps. This measures the headless UI, not GPU time.
fn measure_hub_frames(run: &mut support::Run, label: &str) {
    let Some(path) = std::env::var_os("FREESPEAK_MASCOT_FRAME_LOG") else {
        return;
    };
    use std::io::Write;
    use std::time::{Duration, Instant};
    let mut samples = Vec::with_capacity(180);
    for _ in 0..180 {
        let now = Instant::now();
        run.app.frames(1);
        samples.push(now.elapsed().as_micros());
        std::thread::sleep(Duration::from_millis(17).saturating_sub(now.elapsed()));
    }
    samples.sort_unstable();
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(
        out,
        "{label}: median {} us, p95 {} us (180 headless frames)",
        samples[90], samples[170]
    )
    .unwrap();
}

#[test]
fn hub_pet_control_visits_and_respects_visibility() {
    use remedy_ui::a11y::Role;
    let mut run = support::start("river", "920x760");
    assert!(!run.has("Interact with Riffle"));
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Let Riffle roam in this hub"));
    assert!(run.press("Back"));
    assert!(run.press("Interact with Riffle"));
    let sprite = run.el("Roaming mascot: Riffle", &[Role::Image]).unwrap();
    let start = sprite.drawn_offset().0;
    assert!(run.press("Call over"));
    assert!(run.has("paddles over with a pebble"));
    run.settle(55);
    assert_ne!(sprite.drawn_offset().0, start);
    assert!(run.press("Pet mascot"));
    assert!(run.has("balances its pebble"));
    assert!(run.press("Play together"));
    assert!(run.has("dives after the last ripple"));
    measure_hub_frames(&mut run, "hub interaction");
    if let Some(path) = std::env::var_os("FREESPEAK_HUB_VISIT_SHOT") {
        run.shot(std::path::Path::new(&path));
    }
    run.fs.act(|m| m.change_settings(|s| s.reduced_motion = true));
    run.settle(4);
    assert!(!run.has("Play together"));
    assert!(run.press("Interact with Riffle"));
    let still = run.el("Roaming mascot: Riffle", &[Role::Image]).unwrap();
    let resting = still.drawn_offset().0;
    assert!(run.press("Call over"));
    let summoned = still.drawn_offset().0;
    assert_ne!(summoned, resting);
    run.settle(6);
    assert_eq!(still.drawn_offset().0, summoned);
    assert!(run.press("Interact with Riffle"));
    assert_eq!(still.drawn_offset().0, resting);
    run.edit(|s| s.is_dm = true);
    run.settle(3);
    assert!(!run.has("Interact with Riffle"));
}

#[test]
fn direct_mascot_taps_pet_and_play_but_leave_hub_controls_alone() {
    use remedy_ui::{
        a11y::Role,
        core::{Point, Vec2},
        input::{PointerEvent, PointerKind, PointerPhase},
        motion::Target,
    };
    let mut run = support::start("river", "920x760");
    let general = run.room_id("General").expect("default text room");
    freespeak_ui::stage::open_text(&run.fs, general);
    run.settle(2);
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Flat slate"));
    assert!(run.press("Let Riffle roam in this hub"));
    assert!(run.press("Back"));
    let ui = run.app.ui().unwrap();
    let sprite = run.el("Roaming mascot: Riffle", &[Role::Image]).unwrap();
    let origin = sprite.bounds().unwrap().min;
    let over = |pt: Point| {
        sprite.set_animated(Target::Translate(Vec2::new(
            pt.x - origin.x - 32.,
            pt.y - origin.y - 32.,
        )));
    };
    let send = |phase, at, kind| {
        ui.pointer(&PointerEvent::new(phase, at).with_kind(kind));
    };
    let tap = |at, kind| {
        send(PointerPhase::Down, at, kind);
        send(PointerPhase::Up, at, kind);
    };
    let open = Point::new(origin.x + 180., origin.y + 105.);
    over(open);
    send(PointerPhase::Down, open, PointerKind::Touch);
    send(
        PointerPhase::Move,
        Point::new(open.x + 30., open.y),
        PointerKind::Touch,
    );
    send(PointerPhase::Up, open, PointerKind::Touch);
    run.app.frames(1);
    assert!(!run.has("balances its pebble"));
    over(open);
    tap(open, PointerKind::Mouse);
    run.app.frames(1);
    assert!(
        run.has("balances its pebble"),
        "pointer over {:?}",
        ui.element_at(open)
            .and_then(|el| el.info())
            .map(|i| i.widget)
    );
    over(open);
    tap(open, PointerKind::Touch);
    run.app.frames(1);
    assert!(run.has("dives after the last ripple"));

    for (label, role) in [
        ("Message", Role::MultilineTextInput),
        ("Open mic", Role::Radio),
    ] {
        let control = run.el(label, &[role]).unwrap();
        let b = control.bounds().unwrap();
        let pt = b.center();
        over(pt);
        let hit = ui.element_at(pt).unwrap();
        assert!(
            std::iter::successors(Some(hit), |el| el.parent()).any(|el| el.id() == control.id())
        );
        tap(pt, PointerKind::Mouse);
        run.app.frames(1);
        assert!(!run.has("balances its pebble"));
        if role == Role::MultilineTextInput {
            assert!(control.is_focused());
        } else {
            assert_eq!(
                control.info().unwrap().semantics.unwrap().checked_state(),
                Some(true)
            );
        }
    }
    assert!(run.press("Visit the Nook"));
    assert!(run.has("The Flat slate skipped 5 times"));
}

#[test]
fn river_game_plays_alongside_voice_and_chat() {
    use remedy_ui::a11y::Role;
    let mut run = support::start("river", "920x760");
    let general = run.room_id("General").expect("default text room");
    freespeak_ui::stage::open_text(&run.fs, general);
    run.settle(2);
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Let Riffle roam in this hub"));
    assert!(run.press("Back"));
    measure_hub_frames(&mut run, "roaming before game");
    assert!(run.press("Interact with Riffle"));
    assert!(run.press("Start game"));
    assert!(run.has("Ripple 0/6"));
    assert!(run.el("Message", &[Role::MultilineTextInput]).is_some());
    let field = run.el("Message", &[Role::MultilineTextInput]).unwrap();
    field.focus();
    run.app.type_text("Playing a round with Riffle");
    assert!(run.press("Send"));
    assert!(run.has("Playing a round with Riffle"));
    assert!(run.has("Ripple 0/6"));
    let mic = run.el("Open mic", &[Role::Radio]).unwrap();
    let pt = mic.bounds().unwrap().center();
    let ui = run.app.ui().unwrap();
    for phase in [
        remedy_ui::input::PointerPhase::Down,
        remedy_ui::input::PointerPhase::Up,
    ] {
        ui.pointer(&remedy_ui::input::PointerEvent::new(phase, pt));
    }
    run.settle(2);
    assert_eq!(
        mic.info().unwrap().semantics.unwrap().checked_state(),
        Some(true)
    );
    assert!(run.press("Long skip"));
    assert!(run.has("Ripple 2/6"));
    // Observe the actual compositor position and the actor's turn on the diagram.
    let mut acted = false;
    for _ in 0..340 {
        run.settle(1);
        if run.has("taking a board turn") {
            let diagram = run
                .el("Riffle game board", &[Role::Image])
                .unwrap()
                .bounds()
                .unwrap();
            let actor = run.el("Roaming mascot: Riffle", &[Role::Image]).unwrap();
            let art = actor.bounds().unwrap().translate(actor.drawn_offset().0);
            assert!(art.max.y > diagram.min.y && art.min.y < diagram.max.y);
            assert!(art.max.x > diagram.min.x && art.min.x < diagram.max.x);
            acted = true;
            break;
        }
    }
    assert!(acted, "Riffle takes the turn on the board");
    measure_hub_frames(&mut run, "open Riffle game");
    if let Some(path) = std::env::var_os("FREESPEAK_GAME_SHOT") {
        run.shot(std::path::Path::new(&path));
    }
    for _ in 0..100 {
        if run.has("Riffle played Skim to recharge") {break;}
        run.settle(1);
    }
    assert!(run.has("Riffle played Skim to recharge"));
    assert!(run.has("power 4/4"));
    assert!(run.press("Long skip"));
    assert!(run.has("Riffle chooses Long skip"));
    for _ in 0..100 {
        if run.has("dives after the last ripple") {break;}
        run.settle(1);
    }
    assert!(run.has("Riffle played Long skip"));
    assert!(run.has("dives after the last ripple"));
    assert!(!run.has("Skim to recharge"));
    let filming = std::env::var_os("FREESPEAK_BOARD_PARTNER_FRAMES").is_some();
    if filming {
        capture_frames(&mut run, "FREESPEAK_BOARD_PARTNER_FRAMES");
    } else {
        for _ in 0..130 {
            if run.has("celebrating the win") {
                break;
            }
            run.settle(1);
        }
        assert!(run.has("celebrating the win"));
    }

    let sprite = run.el("Roaming mascot: Riffle", &[Role::Image]).unwrap();
    let end_position = sprite.drawn_offset().0;
    run.settle(160);
    assert_ne!(
        sprite.drawn_offset().0,
        end_position,
        "Riffle leaves the game even while the result stays open"
    );
    assert!(run.press("Close game"));
    assert!(!run.has("Close game"));
    assert!(run.press("Visit the Nook"));
    assert!(run.has("dives after the last ripple"));
}

#[test]
fn leaving_a_hub_game_discards_the_unfinished_board() {
    let mut run = support::start("arcade", "420x800");
    run.fs
        .act(|m| m.change_settings(|s| s.reduced_motion = true));
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Let Bonus roam in this hub"));
    assert!(run.press("Back"));
    assert!(run.press("Interact with Bonus"));
    assert!(run.press("Start game"));
    assert!(run.press("Left bumper"));
    assert!(run.has("Bonus played Take the ramp"));
    assert!(run.has("Score 6"));
    let board = run
        .el("Bonus game board", &[remedy_ui::a11y::Role::Image])
        .unwrap()
        .bounds()
        .unwrap();
    let resident = run
        .el("Roaming mascot: Bonus", &[remedy_ui::a11y::Role::Image])
        .unwrap();
    let pose = resident
        .bounds()
        .unwrap()
        .translate(resident.drawn_offset().0);
    assert!(pose.max.y >= board.min.y && pose.min.y < board.max.y);
    assert!(pose.max.x > board.min.x && pose.min.x < board.max.x);
    run.settle(6);
    assert_eq!(
        resident
            .bounds()
            .unwrap()
            .translate(resident.drawn_offset().0),
        pose
    );
    assert!(run.press("Close game"));
    assert!(run.press("Interact with Bonus"));
    assert!(run.press("Start game"));
    assert!(run.has("Score 0"));
    run.edit(|s| s.is_dm = true);
    run.settle(3);
    assert!(!run.has("Close game"));
    assert!(!run.has("Interact with Bonus"));
}

#[test]
fn cancelling_a_pending_partner_reply_preserves_the_next_round() {
    let mut run = support::start("river", "920x760");
    assert!(run.press("Visit the Nook"));
    assert!(run.press("Let Riffle roam in this hub"));
    assert!(run.press("Back"));
    assert!(run.press("Interact with Riffle"));
    assert!(run.press("Start game"));
    assert!(run.press("Long skip"));
    assert!(run.has("Riffle chooses Skim to recharge"));
    // Even if accessibility delivers a second click, only the first move counts.
    let _ = run.press("Long skip");
    assert!(run.has("Ripple 2/6"));
    assert!(run.press("Close game"));
    assert!(run.press("Interact with Riffle"));
    assert!(run.press("Start game"));
    run.settle(55);
    assert!(run.has("Ripple 0/6"));
    assert!(!run.has("Riffle played Skim to recharge"));
}
