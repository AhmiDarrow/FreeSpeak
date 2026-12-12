//! Turn-based hub games. A round advances only when its player presses a control.
mod diagram;
mod strategy;

use super::{games, interaction::Visitor, resident, Fs};
use remedy_ui::{
    core::Insets,
    layout::Length,
    reactive::{untrack, Signal},
    widgets as w, El, Ui,
};
use crate::{lang::t, tf, tk};
use std::{cell::RefCell, rc::Rc};

pub(super) fn title(id: &str) -> &'static str {
    t(resident(id).map_or(tk!("Fetch the ribbon"), |r| r.game))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Board {
    Echo {
        phrase: [usize; 3],
        beat: usize,
        covered: bool,
    },
    Parcel {
        lane: i8,
        gate: usize,
    },
    Wick {
        low: i8,
        high: i8,
        buoy: i8,
    },
    Smudge {
        at: usize,
        lines: u8,
    },
    Fader {
        bass: u8,
        hat: u8,
    },
    Bonus {
        points: u8,
        combo: bool,
    },
    Stub {
        station: usize,
        stamped: bool,
    },
    Dewey {
        leaf: u8,
        jar: u8,
    },
    Lyra {
        star: usize,
        lit: u8,
    },
    Hertz {
        dial: i8,
        station: i8,
    },
    Cinder {
        toast: [u8; 2],
        side: usize,
    },
    Riffle {
        ripple: u8,
        power: u8,
    },
    Purl {
        room: usize,
        key: bool,
    },
    Fetch {
        distance: u8,
    },
}

const GATES: [(i8, i8); 3] = [(1, 2), (-1, 1), (0, 0)];
const STOPS: [&str; 4] = [tk!("Depot"), tk!("Museum"), tk!("Market"), tk!("Terminus")];
const STARS: [&str; 5] = [tk!("Den"), tk!("Tail"), tk!("Wing"), tk!("Crown"), tk!("Moon")];
const PADS: [&str; 3] = [tk!("Tap"), tk!("Clap"), tk!("Knock")];

impl Board {
    fn new(id: &str, seed: u32) -> Self {
        use Board::*;
        match id {
            "echo" => Echo {
                phrase: [
                    seed as usize % 3,
                    (seed as usize / 3 + 1) % 3,
                    (seed as usize / 7 + 2) % 3,
                ],
                beat: 0,
                covered: false,
            },
            "parcel" => Parcel { lane: 1, gate: 0 },
            "wick" => Wick {
                low: 1,
                high: 9,
                buoy: 1 + (seed % 9) as i8,
            },
            "smudge" => Smudge { at: 0, lines: 0 },
            "fader" => Fader { bass: 0, hat: 0 },
            "bonus" => Bonus {
                points: 0,
                combo: false,
            },
            "stub" => Stub {
                station: 0,
                stamped: false,
            },
            "dewey" => Dewey { leaf: 0, jar: 0 },
            "lyra" => Lyra { star: 0, lit: 1 },
            "hertz" => Hertz {
                dial: 0,
                station: 3 + (seed % 6) as i8,
            },
            "cinder" => Cinder {
                toast: [0, 0],
                side: 0,
            },
            "riffle" => Riffle {
                ripple: 0,
                power: 4,
            },
            "purl" => Purl {
                room: 0,
                key: false,
            },
            _ => Fetch { distance: 0 },
        }
    }

    /// The words of each control, in English: show them through `t`.
    fn controls(&self) -> &'static [&'static str] {
        use Board::*;
        match self {
            Echo { covered: false, .. } => &[tk!("Cover rhythm")],
            Echo { .. } => &PADS,
            Parcel { .. } => &[tk!("Bank left"), tk!("Glide straight"), tk!("Bank right")],
            Wick { .. } => &[tk!("Ring near buoy"), tk!("Ring middle buoy"), tk!("Ring far buoy")],
            Smudge { .. } => &[tk!("Nib A"), tk!("Nib B"), tk!("Nib C"), tk!("Nib D")],
            Fader { .. } => &[tk!("Add kick"), tk!("Add hi-hat"), tk!("Cut a kick")],
            Bonus { .. } => &[tk!("Left bumper"), tk!("Right bumper"), tk!("Take the ramp")],
            Stub { .. } => &[tk!("Local train"), tk!("Express train"), tk!("Stamp ticket")],
            Dewey { .. } => &[tk!("Fill leaf"), tk!("Pour into jar"), tk!("Empty jar")],
            Lyra { .. } => &[tk!("Hop one star"), tk!("Leap two stars")],
            Hertz { .. } => &[tk!("Down one"), tk!("Up one"), tk!("Scan three"), tk!("Lock signal")],
            Cinder { .. } => &[tk!("Warm over coals"), tk!("Turn stick"), tk!("Serve toast")],
            Riffle { .. } => &[tk!("Short skip"), tk!("Long skip"), tk!("Skim to recharge")],
            Purl { .. } => &[tk!("Raise shield"), tk!("Search chest"), tk!("Unlock keep")],
            Fetch { .. } => &[tk!("Roll ribbon"), tk!("Toss ribbon"), tk!("Catch ribbon")],
        }
    }

    fn contact(&self, action: usize) -> remedy_ui::core::Point {
        use Board::*;
        let (x, y) = match self {
            Echo { beat, .. } => (30. + 42. * beat.saturating_sub(1).min(2) as f32, 16.),
            Parcel { lane, gate } => (12. + 36. * (*gate as f32), 6. + 9. * (*lane as f32)),
            Wick { low, high, .. } => (
                6. + 14. * [*low, (low + high) / 2, *high][action.min(2)] as f32,
                11.,
            ),
            Smudge { at, .. } => [(55., 16.), (76., 4.), (89., 24.), (14., 23.)][*at],
            Fader { bass, hat } => {
                let (level, y) = if action == 1 {
                    (*hat, 20.)
                } else {
                    (*bass, 9.)
                };
                (28. + 42. * level.saturating_sub(1) as f32, y)
            }
            Bonus { points, .. } => (10. + 11. * points.saturating_sub(1) as f32, 14.),
            Stub { station, .. } => (12. + 40. * (*station as f32), 15.),
            Dewey { .. } => {
                if action == 0 {
                    (38., 16.)
                } else {
                    (99., 16.)
                }
            }
            Lyra { star, .. } => {
                [(10., 22.), (39., 9.), (72., 18.), (101., 6.), (132., 17.)][*star]
            }
            Hertz { dial, .. } => (10. + 13. * (*dial as f32), 18.),
            Cinder { side, .. } => (56. + 26. * (*side as f32), 16.),
            Riffle { ripple, .. } => (10. + 20. * (*ripple as f32), 16.),
            Purl { room, .. } => (26. + 43. * (*room as f32), 16.),
            Fetch { distance } => (12. + 28. * (*distance as f32), 16.),
        };
        remedy_ui::core::Point::new(x, y)
    }

    fn status(&self) -> String {
        use Board::*;
        match self {
            Echo { phrase, covered: false, .. } => tf!("Remember Echo’s phrase: {}.", phrase.map(|i| t(PADS[i])).join(" · ")),
            Echo { beat, .. } => tf!("Repeat Echo’s phrase · {} of 3 beats.", beat),
            Parcel { lane, gate } => {
                let (wind, target) = GATES[*gate];
                let wind = match wind {1 => t("pushes right"), -1 => t("pushes left"), _ => t("is still")};
                tf!("Mailbox {} of 3 · fly from lane {} to {}. Wind {}.", gate + 1, lane + 1, target + 1, wind)
            }
            Wick { low, high, .. } => tf!("Find the ferry in the fog. Near bell {} · middle bell {} · far bell {}.", low, (low + high) / 2, high),
            Smudge { at, lines } => tf!("Draw AB, BC, CA and AD once each. Nib at {} · {} of 4 lines.", ["A", "B", "C", "D"][*at], lines.count_ones()),
            Fader { bass, hat } => tf!("Mix 2 kicks and 3 hats. Each kick also opens one hat. Current mix: {} kicks · {} hats.", bass, hat),
            Bonus { points, combo } => tf!("Bank exactly 11. Bumpers score 2 or 3. The ramp scores 4 after a left bumper. Score {} · ramp {}.", points, if *combo { t("lit") } else { t("dark") }),
            Stub { station, stamped } => tf!("Stamp your ticket at Museum, then reach Terminus. Local travels one stop, express two. Depot → Museum → Market → Terminus → Depot. At {} · ticket {}.", t(STOPS[*station]), if *stamped { t("stamped") } else { t("blank") }),
            Dewey { leaf, jar } => tf!("Leave exactly 2 drops in the leaf. Leaf {}/5 · jar {}/3. Pour until the jar is full.", leaf, jar),
            Lyra { star, lit } => tf!("Light all five stars without landing twice. Finish at Moon. At {} · lit: {}.", t(STARS[*star]), (0..5).filter(|i| lit & (1 << i) != 0).map(|i| t(STARS[i])).collect::<Vec<_>>().join(", ")),
            Hertz { dial, station } => tf!("Tune by ear, then lock. Dial {}/9 · {}.", dial, match (dial - station).abs() { 0 => t("clear music"), 1 => t("a faint melody"), 2 => t("a hint of rhythm"), _ => t("static") }),
            Cinder { toast, side } => tf!("Toast each side twice, then serve. Side A {} / 2 · side B {} / 2 · {} faces the coals.", toast[0], toast[1], ["A", "B"][*side]),
            Riffle { ripple, power } => tf!("Reach ripple 6. Skip 1 or 2 for that much power. Recharge on even ripples. Ripple {}/6 · power {}/4.", ripple, power),
            Purl { room, key } => format!("{} · {}.", [t("A bramble guards the bridge"), t("A chest stands by the keep"), t("The keep door is locked")][*room], if *key { t("holding the brass key") } else { t("button shield ready") }),
            Fetch { distance } => tf!("Land the ribbon three steps away, then catch it. Distance {}.", distance),
        }
    }

    // Invalid moves leave a playable position and a short clue (in English: show
    // it through `t`). Completion is explicit.
    fn turn(&mut self, action: usize) -> (bool, &'static str) {
        use Board::*;
        if action >= self.controls().len() {
            return (false, "");
        }
        let won = match self {
            Echo {
                phrase,
                beat,
                covered,
            } => {
                if !*covered {
                    *covered = true;
                    false
                } else if phrase[*beat] == action {
                    *beat += 1;
                    *beat == 3
                } else {
                    *beat = 0;
                    *covered = false;
                    return (false, tk!("Echo plays the phrase again."));
                }
            }
            Parcel { lane, gate } => {
                let (wind, target) = GATES[*gate];
                let landing = (*lane + action as i8 - 1 + wind).clamp(0, 2);
                if landing != target {
                    return (false, tk!("Parcel circles for another approach."));
                }
                *lane = landing;
                *gate += 1;
                *gate == 3
            }
            Wick { low, high, buoy } => {
                let middle = [*low, (*low + *high) / 2, *high][action];
                if middle < *buoy {
                    *low = middle + 1;
                    return (false, tk!("Wick hears the ferry farther out."));
                }
                if middle > *buoy {
                    *high = middle - 1;
                    return (false, tk!("The ferry answers closer to shore."));
                }
                true
            }
            Smudge { at, lines } => {
                let edge = match ((*at).min(action), (*at).max(action)) {
                    (0, 1) => 1,
                    (1, 2) => 2,
                    (0, 2) => 4,
                    (0, 3) => 8,
                    _ => 0,
                };
                if edge == 0 || *lines & edge != 0 {
                    return (false, tk!("Follow an unused line."));
                }
                *lines |= edge;
                *at = action;
                if action == 3 && *lines != 15 {
                    *at = 0;
                    *lines = 0;
                    return (false, tk!("That was the tail! Draw the loop first."));
                }
                *lines == 15
            }
            Fader { bass, hat } => {
                match action {
                    0 => {
                        *bass = (*bass + 1) % 4;
                        *hat = (*hat + 1) % 4;
                    }
                    1 => *hat = (*hat + 1) % 4,
                    _ => *bass = (*bass + 3) % 4,
                }
                (*bass, *hat) == (2, 3)
            }
            Bonus { points, combo } => {
                if action == 2 && !*combo {
                    return (false, tk!("Light the ramp with the left bumper."));
                }
                *points += [2, 3, 4][action];
                *combo = action == 0;
                if *points > 11 {
                    *points = 0;
                    *combo = false;
                    return (false, tk!("Tilt! Bonus feeds you a fresh token."));
                }
                *points == 11
            }
            Stub { station, stamped } => {
                if action == 2 {
                    if *station != 1 {
                        return (false, tk!("The stamp is at Museum."));
                    }
                    *stamped = true;
                } else {
                    *station = (*station + action + 1) % 4;
                }
                *station == 3 && *stamped
            }
            Dewey { leaf, jar } => {
                match action {
                    0 => *leaf = 5,
                    1 => {
                        let drops = (*leaf).min(3 - *jar);
                        *leaf -= drops;
                        *jar += drops;
                    }
                    _ => *jar = 0,
                }
                *leaf == 2
            }
            Lyra { star, lit } => {
                let next = (*star + action + 1) % 5;
                if *lit & (1 << next) != 0 || (next == 4 && lit.count_ones() != 4) {
                    *star = 0;
                    *lit = 1;
                    return (false, tk!("Lyra returns to Den. Save Moon for last."));
                }
                *star = next;
                *lit |= 1 << next;
                *lit == 31
            }
            Hertz { dial, station } => {
                match action {
                    0 => *dial = (*dial + 9) % 10,
                    1 => *dial = (*dial + 1) % 10,
                    2 => *dial = (*dial + 3) % 10,
                    _ => return (*dial == *station, tk!("Listen for clear music before locking.")),
                }
                false
            }
            Cinder { toast, side } => {
                match action {
                    0 => {
                        toast[*side] += 1;
                        if toast[*side] > 2 {
                            *toast = [0, 0];
                            return (false, tk!("A singed edge! Cinder offers a fresh marshmallow."));
                        }
                    }
                    1 => *side = 1 - *side,
                    _ => return (*toast == [2, 2], tk!("Both sides need to be golden.")),
                }
                false
            }
            Riffle { ripple, power } => {
                if action == 2 {
                    if *ripple % 2 != 0 {
                        return (false, tk!("The still pools are on even ripples."));
                    }
                    *power = 4;
                } else {
                    let cost = action as u8 + 1;
                    if cost > *power || *ripple + cost > 6 {
                        return (false, tk!("Try a shorter skip or recharge."));
                    }
                    *power -= cost;
                    *ripple += cost;
                }
                *ripple == 6
            }
            Purl { room, key } => {
                match (*room, action) {
                    (0, 0) => *room = 1,
                    (1, 1) => {
                        *key = true;
                        *room = 2;
                    }
                    (2, 2) if *key => return (true, ""),
                    _ => return (false, tk!("Purl points back at the obstacle.")),
                }
                false
            }
            Fetch { distance } => {
                match action {
                    0 => *distance = (*distance + 1) % 5,
                    1 => *distance = (*distance + 2) % 5,
                    _ => return (*distance == 3, tk!("Aim three steps away.")),
                }
                false
            }
        };
        (won, "")
    }
}

pub(super) fn dock(ui: &Ui, fs: &Fs) -> El {
    let holder = w::column(ui).fill_width();
    let (out, ui, fs) = (holder.clone(), ui.clone(), fs.clone());
    holder.bind(move || {
        let active = fs.nook.visitor.get().filter(|v| v.game_open.get());
        untrack(|| {
            out.clear();
            if let Some(v) = active {
                let _ = out.clone().child(game_panel(&ui, &fs, v));
            }
        });
    })
}

// The displayed position is also the authoritative board. A cancelled reply never lands.
struct Round {
    board: Rc<RefCell<Board>>,
    mind: RefCell<strategy::Player>,
    visitor: Rc<Visitor>,
    fs: Fs,
    diagram: El,
    busy: Signal<bool>,
    message: Signal<String>,
    controls_version: Signal<u8>,
}

impl Round {
    fn finish(&self, lead: &str) {
        let v = &self.visitor;
        if !v.playing.replace(false) {
            return;
        }
        let note = format!(
            "{lead} {} · {}",
            title(&v.id),
            super::interaction::reply(&v.id, super::interaction::Touch::Play)
        );
        self.message.set(note.clone());
        games::finish(&self.fs, &v.id, note);
        if v.still {
            (v.end_game)(true);
            (v.dismiss)();
        }
        self.controls_version.update(|n| *n = n.wrapping_add(1));
    }

    fn play(self: &Rc<Self>, action: usize) {
        let v = &self.visitor;
        if !v.playing.get() || self.busy.get_untracked().unwrap_or(true) {
            return;
        }
        let mut board = self.board.borrow_mut();
        let prior = board.clone();
        let (won, hint) = board.turn(action);
        if !won && prior == *board {
            self.message.set(
                tf!("{} Your turn. {}", t(hint), board.status())
                    .trim_start()
                    .into(),
            );
            return;
        }
        self.diagram.repaint();
        if won {
            let target = board.contact(action);
            drop(board);
            v.partner
                .borrow_mut()
                .play(target, false, true, v.still, || {});
            self.finish(t("You finish the round."));
            return;
        }

        let reply = self.mind.borrow_mut().choose(&board);
        let choice = board.controls()[reply];
        let mut next = board.clone();
        let (win, _) = next.turn(reply);
        // Ring the selected buoy before the search interval narrows.
        let target = if matches!(*board, Board::Wick { .. }) {
            board.contact(reply)
        } else {
            next.contact(reply)
        };
        self.busy.set(true);
        self.message.set(
            tf!("{} {} chooses {}. {}", t(hint), v.name, t(choice), board.status())
                .trim_start()
                .into(),
        );
        drop(board);
        let weak = Rc::downgrade(self);
        let land = move || {
            let Some(round) = weak.upgrade().filter(|r| r.visitor.playing.get()) else {
                return;
            };
            let lead = tf!("{} played {}.", round.visitor.name, t(choice));
            let changed = prior.controls() != next.controls();
            if !win {
                round
                    .message
                    .set(tf!("{} Your turn. {}", lead, next.status()));
            }
            *round.board.borrow_mut() = next;
            round.diagram.repaint();
            if win {
                round.finish(&lead);
            } else if changed {
                round.controls_version.update(|n| *n = n.wrapping_add(1));
            }
            round.busy.set(false);
        };
        if v.still {
            v.partner
                .borrow_mut()
                .play(target, false, false, true, || {});
            (v.act)(
                super::interaction::Touch::Play,
                remedy_ui::core::Point::ZERO,
            );
            land();
        } else {
            v.partner
                .borrow_mut()
                .play(target, !hint.is_empty(), win, false, land);
        }
    }
}

fn game_panel(ui: &Ui, fs: &Fs, visitor: Rc<Visitor>) -> El {
    let seed = fs
        .nook
        .book
        .borrow()
        .memories
        .get(&visitor.id)
        .map_or(0, |m| m.games);
    let board = Board::new(&visitor.id, seed);
    let message = Signal::new(tf!("{} Your turn. {}", strategy::Player::style(&board), board.status()));
    let busy = Signal::new(false);
    let board = Rc::new(RefCell::new(board));
    let weak = Rc::downgrade(&visitor);
    let diagram = diagram::view(ui, board.clone())
        .semantics(
            remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Image)
                .label(tf!("{} game board", visitor.name)),
        )
        .on_resize(move |_| {
            if let Some(v) = weak.upgrade().filter(|v| v.still && v.playing.get()) {
                (v.act)(
                    super::interaction::Touch::Play,
                    remedy_ui::core::Point::ZERO,
                );
            }
        });
    visitor
        .partner
        .borrow_mut()
        .mount(diagram.clone(), board.borrow().contact(0));
    let layout_version = Signal::new(0u8);
    let round = Rc::new(Round {
        board,
        mind: RefCell::default(),
        visitor: visitor.clone(),
        fs: fs.clone(),
        diagram: diagram.clone(),
        busy,
        message,
        controls_version: layout_version,
    });
    let toolbar = w::wrap(ui).gap(4.);
    let (u, row) = (ui.clone(), toolbar.clone());
    let toolbar = toolbar.bind(move || {
        layout_version.get();
        untrack(|| {
            row.clear();
            if !round.visitor.playing.get() {
                return;
            }
            for (i, label) in round.board.borrow().controls().iter().enumerate() {
                let round = round.clone();
                let _ = row.clone().child(
                    super::button(&u, t(label), move || round.play(i)).disabled(move || busy.get()),
                );
            }
        });
    });
    let v = visitor.clone();
    let close = super::button(ui, t("Close game"), move || {
        v.game_open.set(false);
    });
    let heading = w::wrap(ui)
        .align(remedy_ui::layout::Align::Center)
        .gap(8.)
        .child(w::heading(
            ui,
            3,
            format!("{} · {}", visitor.name, title(&visitor.id)),
        ))
        .child(
            w::column(ui)
                .padding(Insets::symmetric(0., 28.))
                .child(ui.el("board_headroom").height(62.))
                .child(diagram),
        )
        .child(close);
    w::column(ui)
        .padding(Insets::symmetric(4., 8.))
        .gap(2.)
        .fill_width()
        .layout(|l| l.max_height = Length::Px(164.))
        .scroll()
        .child(heading)
        .child(w::text(ui, move || message.get()))
        .child(toolbar)
        .on_removed(move || {
            let celebrating = visitor.partner.borrow().winning();
            visitor.partner.borrow_mut().reset();
            if visitor.playing.replace(false) || celebrating {
                (visitor.end_game)(false);
            }
            (visitor.dismiss)();
            busy.dispose();
            message.dispose();
            layout_version.dispose();
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashSet, VecDeque};

    #[test]
    fn every_resident_has_a_distinct_winnable_game() {
        let mut titles = HashSet::new();
        let mut controls = HashSet::new();
        for r in &super::super::RESIDENTS {
            assert!(titles.insert(title(r.id)));
            assert!(controls.insert(Board::new(r.id, 0).controls()));
            for seed in 0..12 {
                let start = Board::new(r.id, seed);
                let mut seen = HashSet::from([start.clone()]);
                let mut queue = VecDeque::from([start]);
                let mut won = false;
                while let Some(board) = queue.pop_front() {
                    for i in 0..board.controls().len() {
                        let mut next = board.clone();
                        if next.turn(i).0 {
                            won = true;
                            break;
                        }
                        assert!(!next.status().is_empty());
                        if seen.insert(next.clone()) {
                            queue.push_back(next);
                        }
                    }
                    if won {
                        break;
                    }
                }
                assert!(won, "{} / {seed}", r.name);
            }
        }
    }
}
