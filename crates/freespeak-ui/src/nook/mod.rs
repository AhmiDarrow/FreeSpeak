//! The personal habitat shared by FreeSpeak's theme mascots.
mod adopt;
mod attention;
mod catalog;
mod games;
mod hub_games;
pub(crate) mod interaction;
mod locomotion;
mod outings;
mod partner;
pub(crate) mod roaming;
mod state;
mod transition;
mod tricks;

use crate::{
    fs::{Fs, Overlay},
    lang::t,
    tf, tk,
};
use catalog::{Resident, RESIDENTS};
use remedy_ui::{
    core::Insets,
    image::{Fit, Source},
    layout::Align,
    reactive::{untrack, Memo, Signal},
    widgets as w, El, Ui,
};
use state::{Book, Memory, Pose};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone)]
pub(crate) struct Home {
    root: PathBuf,
    book: Rc<RefCell<Book>>,
    load_error: Option<String>,
    revision: Signal<u64>,
    visitor: Signal<Option<Rc<interaction::Visitor>>>,
    mascot_edit: Rc<std::cell::Cell<u64>>,
}

impl Home {
    pub(crate) fn open(root: &Path) -> Self {
        let (book, load_error) = match Book::read(root) {
            Ok(book) => (book, None),
            Err(err) => (Book::default(), Some(err)),
        };
        Self {
            root: root.into(),
            book: Rc::new(RefCell::new(book)),
            load_error,
            revision: Signal::new(0),
            visitor: Signal::new(None),
            mascot_edit: Default::default(),
        }
    }
}

fn change(fs: &Fs, edit: impl FnOnce(&mut Book)) {
    let home = &fs.nook;
    let mut next = home.book.borrow().clone();
    edit(&mut next);
    if let Some(err) = home
        .load_error
        .clone()
        .or_else(|| next.write(&home.root).err())
    {
        fs.act(|m| m.error = Some(err));
        return;
    }
    *home.book.borrow_mut() = next;
    home.revision.update(|n| *n = n.wrapping_add(1));
}

fn resident(id: &str) -> Option<&'static Resident> {
    RESIDENTS.iter().find(|r| r.id == id)
}

fn name(book: &Book, id: &str) -> String {
    resident(id)
        .map(|r| r.name.to_owned())
        .or_else(|| book.custom.get(id).map(|pet| pet.name.clone()))
        .unwrap_or_else(|| t("Companion").into())
}

fn pose(book: &Book, id: &str) -> Pose {
    let phase = id.bytes().map(u64::from).sum::<u64>() % 60;
    book.memories
        .get(id)
        .unwrap_or(&Memory::default())
        .pose(state::now(), phase)
}

fn portrait(ui: &Ui, fs: &Fs, id: &str, pose: Pose, size: f32) -> El {
    let index = match pose {
        Pose::Idle => 0,
        Pose::Play => 1,
        Pose::Sleep => 2,
    };
    if id.is_empty() {
        // No mascot in this theme: the Nook's door, so the person can still pick one.
        return w::row(ui).width(size).height(size).align(Align::Center)
            .justify(remedy_ui::layout::Justify::Center)
            .child(crate::views::glyphs::glyph(ui, crate::views::glyphs::Glyph::Paw, size * 0.55));
    }
    let source = if let Some(r) = resident(id) {
        Source::Bytes(r.shared.get_or_init(|| r.clips.map(Arc::from))[index].clone())
    } else if let Some(path) = fs
        .nook
        .book
        .borrow()
        .custom
        .get(id)
        .and_then(|pet| state::custom_file(&fs.nook.root, &pet.clips[index]))
    {
        Source::File(path)
    } else {
        return w::text(ui, t("Companion"));
    };
    let alt = name(&fs.nook.book.borrow(), id);
    let reduced = ui.reduced_motion() || fs.with(|m| m.settings.reduced_motion);
    // A crossfade can retain the outgoing portrait after its binding runs again.
    // Keep the image's signals and decoder alive until that portrait is removed.
    w::row(ui).width(size).height(size).pass_through().child_with(|| {
        let image = if reduced {
            remedy_ui::image::image(ui, source, alt, Fit::Contain)
        } else {
            remedy_ui::anim::animated(ui, source, alt, Fit::Contain)
        };
        image.width(size).height(size).pass_through()
    })
}

// The animation player owns frame timing. This slower clock changes behavior only.
fn live(ui: &Ui, fs: &Fs, fixed: Option<String>, size: f32) -> El {
    let holder = w::row(ui).width(size).height(size);
    let tick = crate::settings::ticker(fs, &holder, 1000);
    let (f, u, inner) = (fs.clone(), ui.clone(), holder.clone());
    let f2 = fs.clone();
    let view = Memo::new(move || {
        tick.get();
        f.nook.revision.get();
        f.revs.settings.get();
        f.revs.rooms.get();
        f.revs.screen.get();
        let book = f.nook.book.borrow();
        let (theme, reduced) =
            f.with(|m| (crate::themes::current(m).id, m.settings.reduced_motion));
        let id = fixed.clone().unwrap_or_else(|| book.companion(theme));
        let mut pose = pose(&book, &id);
        // A brief greeting when somebody speaks in the active voice room.
        if fixed.is_none()
            && pose == Pose::Idle
            && f.with(|m| {
                m.session_ref().is_some_and(|s| {
                    s.voice_on && s.last_spoke.values().any(|at| at.elapsed().as_secs() < 5)
                })
            })
        {
            pose = Pose::Play;
        }
        (id, pose, reduced)
    });
    let mut blend = transition::Portraits::default();
    holder.bind(move || {
        let (id, pose, reduced) = view.get();
        untrack(|| {
            blend.show(&inner, &id, pose, reduced || u.reduced_motion(), || {
                portrait(&u, &f2, &id, pose, size)
            });
        });
    })
}

pub(crate) fn widget(ui: &Ui, fs: &Fs) -> El {
    tricks::widget(ui, fs)
}

fn import(fs: &Fs, selected: Signal<String>) {
    let mut dialog = remedy_ui::host::FileDialog::default();
    dialog.title = t("Adopt a custom mascot").into();
    dialog.filters = vec![(
        t("Mascot artwork").into(),
        [
            "nook", "sheet", "fsa", "png", "apng", "gif", "webp", "jpg", "jpeg",
        ]
        .map(String::from)
        .to_vec(),
    )];
    crate::views::path_prompt::ask_path(
        fs,
        dialog,
        move |f, path| {
            if let Some(app) = f.app() {
                let root = f.nook.root.clone();
                let f = f.clone();
                app.background(
                    move || adopt::import(&root, &path),
                    move |res| match res {
                        Ok((id, label)) => {
                            change(&f, |b| {
                                b.custom.insert(id.clone(), label);
                            });
                            if f.nook.book.borrow().custom.contains_key(&id) {
                                let _ = selected.try_update(|s| *s = id);
                            }
                        }
                        Err(e) => f.act(|m| m.error = Some(e)),
                    },
                );
            }
        },
        |_| {},
    );
}

fn button(ui: &Ui, label: impl Into<String>, action: impl Fn() + 'static) -> El {
    w::button(ui, label.into(), action).variant("quiet")
}

fn care(ui: &Ui, fs: &Fs, id: &str, memory: &Memory) -> El {
    let (f, key) = (fs.clone(), id.to_owned());
    let feed = button(ui, t("Share a snack"), move || {
        change(&f, |b| {
            let m = b.memories.entry(key.clone()).or_default();
            m.snacks = m.snacks.saturating_add(1);
            m.exertion = m.fatigue(state::now()).saturating_sub(5);
            m.nap = false;
            m.last = state::now();
            m.fed_at = m.last;
            m.note = t("Saved the last crumb for you.").into();
        })
    });
    let (f, key) = (fs.clone(), id.to_owned());
    let last = memory.last;
    let nap = memory.nap;
    let holder = w::column(ui).gap(6.0);
    let tick = crate::settings::ticker(fs, &holder, 15000);
    let asleep = move || nap && state::now().saturating_sub(last) < 1800;
    let rest = w::button(
        ui,
        move || {
            tick.get();
            if asleep() {
                t("Wake gently")
            } else {
                t("Settle for a nap")
            }
            .to_owned()
        },
        move || {
            change(&f, |b| {
                let m = b.memories.entry(key.clone()).or_default();
                m.exertion = m.fatigue(state::now());
                m.nap = !asleep();
                if m.nap {
                    m.outing = None;
                }
                m.last = state::now();
                m.note = if asleep() {
                    t("Stretched and came to the windowsill.")
                } else {
                    t("Curled up for a quiet half hour.")
                }
                .into();
            })
        },
    );
    let snapshot = memory.clone();
    holder
        .child(
            w::text(ui, move || {
                tick.get();
                t(snapshot.mood(state::now())).to_owned()
            })
            .variant("muted"),
        )
        .child(w::wrap(ui).gap(8.0).child(feed).child(rest))
}

fn activity(ui: &Ui, fs: &Fs, id: &str, memory: &Memory) -> El {
    let r = resident(id);
    let toys = r.map_or(DEFAULT_TOYS, |r| r.toys);
    let mut area =
        w::column(ui)
            .gap(8.0)
            .child(w::heading(ui, 3, t(r.map_or(tk!("Play together"), |r| r.game))));
    let mut choices = w::wrap(ui).gap(8.0);
    for (i, label) in toys.into_iter().enumerate() {
        let (f, key) = (fs.clone(), id.to_owned());
        choices = choices.child(button(ui, t(label), move || {
            play_toy(&f, &key, Some(i));
        }));
    }
    if let Some(i) = memory.favorite() {
        area = area.child(w::text(ui, tf!("Favorite so far · {}", t(toys[i]))).variant("muted"));
    }
    area.child(choices)
        .child(games::workbench(ui, fs, id, memory.rounds()))
}

/// The toys of a companion that is not one of the residents.
const DEFAULT_TOYS: [&str; 3] = [tk!("Ribbon"), tk!("Button"), tk!("Pebble")];

/// The keepsake of a companion that is not one of the residents.
const DEFAULT_GIFT: &str = tk!("a friendship button");

fn gift(id: &str) -> &'static str {
    t(resident(id).map_or(DEFAULT_GIFT, |r| r.gift))
}

// A direct hub round uses the toy the resident has played with most.
fn play_toy(fs: &Fs, id: &str, choice: Option<usize>) {
    let r = resident(id);
    let toys = r.map_or(DEFAULT_TOYS, |r| r.toys);
    change(fs, |book| {
        let m = book.memories.entry(id.to_owned()).or_default();
        let i = choice.or_else(|| m.favorite()).unwrap_or(0);
        m.toys[i] = m.toys[i].saturating_add(1);
        m.play(state::now());
        m.note = play_result(id, i, m.rounds(), t(toys[i]));
        if m.rounds() == 3 {
            m.note.push(' ');
            m.note.push_str(&tf!("A keepsake for your shelf: {}.", gift(id)));
        }
    })
}

fn play_result(id: &str, choice: usize, round: u64, label: &str) -> String {
    let roll = (round % 6 + choice as u64 * 2) % 6 + 1;
    match id {
        "echo" => tf!("{}! Echo taps back {}.",
            label,
            [
                t("tap, tap, pause"),
                t("tap-tap, tap-tap"),
                t("one long beat, one short")
            ][choice]
        ),
        "purl" => {
            tf!("{}. Purl rolled a {} and marched {} spaces across the quest map.", label, roll, roll)
        }
        "riffle" => {
            tf!("The {} skipped {} times. Riffle dives after the last ripple.", label, roll)
        }
        "smudge" => tf!("Smudge turns your {} into {}.",
            crate::lang::within_sentence(label),
            [t("a beetle"), t("a bicycle"), t("a curled-up cat")][(choice + round as usize % 3) % 3]
        ),
        "stub" => tf!("Stub returns from {} with a freshly punched ticket.", label),
        "bonus" => {
            tf!("The token hit the {} and bounced {} times before Bonus caught it.", label, roll)
        }
        _ => format!(
            "{label}. {}",
            t(resident(id).map_or(
                tk!("Your companion brings the toy back for another round."),
                |r| r.response
            ))
        ),
    }
}

const DECOR: [(&str, &[u8]); 3] = [
    (
        tk!("Window shelf"),
        include_bytes!("../../assets/nook/shelf.webp"),
    ),
    (
        tk!("Reading lamp"),
        include_bytes!("../../assets/nook/lamp.webp"),
    ),
    (
        tk!("Field journal"),
        include_bytes!("../../assets/nook/journal.webp"),
    ),
];

fn shelf(ui: &Ui, fs: &Fs, id: &str, book: &Book) -> El {
    let decor = book.decor % DECOR.len();
    let (label, art) = DECOR[decor];
    let deco = remedy_ui::image::image(ui, Source::Bytes(Arc::from(art)), t(label), Fit::Contain)
        .width(68.0)
        .height(68.0);
    let mut row = w::wrap(ui).gap(12.0).align(Align::Center).child(deco);
    let mut words = t(label).to_string();
    if let Some(guest) = book.guest.as_ref().filter(|g| g.as_str() != id) {
        row = row.child(live(ui, fs, Some(guest.clone()), 68.0));
        words = tf!("{} is visiting {}.", name(book, guest), name(book, id));
        if book.memories.get(id).is_some_and(|m| m.rounds() >= 3) {
            words = tf!("{} brought out {} to show {}.",
                name(book, id),
                gift(id),
                name(book, guest)
            );
        }
    }
    let mut actions = w::wrap(ui).gap(8.0);
    for (index, (name, _)) in DECOR.iter().enumerate() {
        let f = fs.clone();
        actions = actions.child(button(ui, t(name), move || change(&f, |b| b.decor = index)));
    }
    let (f, key) = (fs.clone(), id.to_owned());
    let invited = book.guest.as_deref() == Some(id);
    actions = actions.child(button(
        ui,
        if invited {
            t("Leave shared shelf")
        } else {
            t("Invite to shared shelf")
        },
        move || change(&f, |b| b.guest = (!invited).then(|| key.clone())),
    ));
    w::column(ui)
        .gap(8.0)
        .child(w::heading(ui, 3, t("Shared shelf")))
        .child(row.child(w::text(ui, words)))
        .child(actions)
}

fn page(ui: &Ui, fs: &Fs, selected: Signal<String>, id: &str, theme: &str) -> El {
    let close = fs.overlay;
    let head = w::wrap(ui)
        .gap(12.0)
        .align(Align::Center)
        .child(w::heading(ui, 1, t("The Nook")))
        .child(button(ui, t("Back"), move || close.set(Overlay::None)));
    let key = id.to_owned();
    let detail = journal_section(ui, fs, move |u, f| details(u, f, &key));
    let terrarium = outings::window(ui, fs, id);
    let hero = w::wrap(ui)
        .align(Align::Center)
        .gap(16.0)
        .child(terrarium)
        .child(detail);
    let (key, theme) = (id.to_owned(), theme.to_owned());
    let controls = journal_section(ui, fs, move |u, f| {
        page_controls(u, f, selected, &key, &theme)
    });
    w::column(ui)
        .fill_width()
        .padding(Insets::all(16.0))
        .gap(16.0)
        .child(head)
        .child(hero)
        .child(controls)
}

fn journal_section(ui: &Ui, fs: &Fs, render: impl Fn(&Ui, &Fs) -> El + 'static) -> El {
    let section = w::column(ui);
    let (u, f, out) = (ui.clone(), fs.clone(), section.clone());
    section.bind(move || {
        f.nook.revision.get();
        untrack(|| {
            out.clear();
            let _ = out.clone().child(render(&u, &f));
        });
    })
}

fn details(ui: &Ui, fs: &Fs, id: &str) -> El {
    let book = fs.nook.book.borrow().clone();
    let memory = book.memories.get(id).cloned().unwrap_or_default();
    let habitat = outings::habitat_or(&book, id, t("Your habitat"));
    let who = name(&book, id);
    let mut details = w::column(ui)
        .gap(8.0)
        .child(w::text(ui, habitat.to_owned()).variant("muted"))
        .child(w::heading(ui, 2, who))
        .child(care(ui, fs, id, &memory));
    if let Some(r) = resident(id) {
        details = details.child(w::text(ui, t(r.character)).width(240.0));
    }
    if !memory.note.is_empty() {
        details = details.child(w::text(ui, memory.note.clone()));
    }
    if memory.rounds() >= 3 {
        details = details.child(w::text(
            ui,
            tf!("Keepsake · {}", gift(id)),
        ));
    }
    details
}

fn page_controls(ui: &Ui, fs: &Fs, selected: Signal<String>, id: &str, theme: &str) -> El {
    let book = fs.nook.book.borrow().clone();
    let memory = book.memories.get(id).cloned().unwrap_or_default();
    let mut lineup = w::wrap(ui).gap(8.0);
    for (key, label) in RESIDENTS.iter().map(|r| (r.id, r.name)).chain(
        book.custom
            .iter()
            .map(|(k, v)| (k.as_str(), v.name.as_str())),
    ) {
        let k = key.to_owned();
        let portrait = if let Some(r) = resident(key) {
            remedy_ui::image::image(ui, Source::Bytes(Arc::from(r.thumb)), "", Fit::Contain)
                .width(38.0)
                .height(38.0)
        } else {
            portrait(ui, fs, key, Pose::Idle, 38.0)
        };
        let select = w::button(ui, label.to_owned(), move || selected.set(k.clone()))
            .variant(if key == id { "primary" } else { "quiet" });
        lineup = lineup.child(
            w::column(ui)
                .align(Align::Center)
                .gap(2.0)
                .child(portrait)
                .child(select),
        );
    }
    let (f, key) = (fs.clone(), id.to_owned());
    let pin = button(ui, t("Take everywhere"), move || {
        change(&f, |b| b.pinned = Some(key.clone()))
    });
    let (f, key, theme1) = (fs.clone(), id.to_owned(), theme.to_owned());
    let assign = button(ui, t("Use for this theme"), move || {
        change(&f, |b| {
            b.pinned = None;
            b.theme_pets.insert(theme1.clone(), key.clone());
        })
    });
    let (f, theme2) = (fs.clone(), theme.to_owned());
    let reset = button(ui, t("Restore theme resident"), move || {
        change(&f, |b| {
            b.pinned = None;
            b.theme_pets.remove(&theme2);
        })
    });
    let f = fs.clone();
    let adopt = button(ui, t("Adopt a custom mascot"), move || import(&f, selected));
    let mut content = w::column(ui)
        .fill_width()
        .gap(16.0)
        .child(tricks::panel(ui, fs, id, &book))
        .child(activity(ui, fs, id, &memory))
        .child(outings::gate(ui, fs, id, &book))
        .child(shelf(ui, fs, id, &book))
        .child(roaming::controls(ui, fs, id))
        .child(w::heading(ui, 3, t("Residents")))
        .child(lineup)
        .child(w::text(
            ui,
            tf!("Widget companion · {} · {}",
                match book.companion(theme) {
                    id if id.is_empty() => t("None").to_owned(),
                    id => name(&book, &id),
                },
                if book.pinned.is_some() {
                    t("all themes")
                } else {
                    theme
                }
            ),
        ))
        .child(
            w::wrap(ui)
                .gap(8.0)
                .child(assign)
                .child(pin)
                .child(reset)
                .child(adopt),
        );
    content = content.child(theme_mascots(ui, fs, &book));
    if let Some(e) = &fs.nook.load_error {
        content = content.child(w::text(ui, e.clone()));
    }
    content
}

/// One picker per theme, built-in and imported, so any theme can show any mascot.
fn theme_mascots(ui: &Ui, fs: &Fs, book: &Book) -> El {
    let mascots: Vec<(String, String)> = RESIDENTS
        .iter()
        .map(|r| (r.id.to_owned(), r.name.to_owned()))
        .chain(book.custom.iter().map(|(k, v)| (k.clone(), v.name.clone())))
        .collect();
    let mut themes: Vec<(String, String)> = crate::themes::all()
        .iter()
        .map(|i| (i.id.to_owned(), t(i.name).to_owned()))
        .collect();
    themes.extend(fs.with(|m| {
        m.custom_themes
            .own()
            .iter()
            .map(|e| (e.id.to_string(), e.pkg.manifest.name.clone()))
            .collect::<Vec<_>>()
    }));
    let mut area = w::column(ui)
        .gap(8.0)
        .child(w::heading(ui, 3, t("Mascot for each theme")))
        .child(w::text(ui, t("Choosing one here stops taking a mascot everywhere.")).variant("muted"));
    for (theme, theme_name) in themes {
        // Index 0 is the theme's own resident; the rest follow `mascots`.
        let own = Book::default().companion(&theme);
        let mut names = vec![if own.is_empty() {
            t("None").to_owned()
        } else {
            format!("{} · {}", t("Theme's own"), name(book, &own))
        }];
        names.extend(mascots.iter().map(|(_, n)| n.clone()));
        let ids: Vec<String> = mascots.iter().map(|(id, _)| id.clone()).collect();
        let now = book
            .theme_pets
            .get(&theme)
            .and_then(|id| ids.iter().position(|k| k == id))
            .map_or(0, |i| i + 1);
        let index = Signal::new(now);
        let f = fs.clone();
        let _ = remedy_ui::reactive::Effect::new(move || {
            let i = index.get();
            if i == now {
                return;
            }
            let pick = i.checked_sub(1).and_then(|i| ids.get(i).cloned());
            let theme = theme.clone();
            untrack(|| {
                change(&f, |b| {
                    b.pinned = None;
                    match pick {
                        Some(id) => b.theme_pets.insert(theme, id),
                        None => b.theme_pets.remove(&theme),
                    };
                })
            });
        });
        area = area.child(w::field(ui, theme_name.clone(), w::select(ui, theme_name, names, index)));
    }
    area
}

pub(crate) fn screen(ui: &Ui, fs: &Fs) -> El {
    let theme = fs.with(|m| crate::themes::current(m).id);
    let shown = fs.nook.book.borrow().companion(theme);
    let selected = Signal::new(if shown.is_empty() { RESIDENTS[0].id.to_owned() } else { shown });
    let body = w::column(ui).fill_width();
    let (out, f, u) = (body.clone(), fs.clone(), ui.clone());
    let effective = Memo::new({
        let f = fs.clone();
        move || {
            f.revs.settings.get();
            f.revs.rooms.get();
            f.revs.screen.get();
            f.with(|m| crate::themes::current(m).id)
        }
    });
    let body = body.bind(move || {
        let id = selected.get();
        let theme = effective.get();
        untrack(|| {
            out.clear();
            let _ = out.clone().child(page(&u, &f, selected, &id, theme));
        });
    });
    w::scroll(ui).grow(1.0).fill_width().child(body)
}

#[cfg(test)]
mod tests;
