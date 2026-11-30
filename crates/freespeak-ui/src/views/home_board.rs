//! Home on screen (`docs/widgets.md`): the space's front page, the first thing a space
//! shows. Each section of the page on screen is a RemedyUI board ([`remedy_ui::board`]):
//! every block is an area of its own on the section's grid holding that block's widget,
//! drawn by FreeSpeak's widget kinds with the block's live data (posts, reactions, comments,
//! votes, RSVPs, rooms, who is online, published values) and custom widgets' element trees.
//!
//! People who may edit Home arrange it with the board's editing (select, drag and drop,
//! keys for every move, undo and redo, settings panels built from each kind's schema). The
//! board document is only a view of FreeSpeak's Home: every change to it becomes FreeSpeak's
//! own edit ops ([`HomeOp`]), checked here, sent to the host, and the document follows the
//! Home the host answers with. Narrow windows stack the blocks in reading order (or put them
//! where their narrow places say), and arranging there sets those narrow places.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use freespeak_core::home::{widget as kind_of, Block, FieldType, Home, HomeOp, Page, Place, Section, MAX_BLOCK_HEIGHT};
use freespeak_core::home_data::{BlockView, HomeAct, ItemView, Rsvp, VALUES_BLOCK};
use freespeak_core::roles::{PERM_JOIN, PERM_VIEW};
use freespeak_core::rooms::{RoomKind, SpaceRoom};
use freespeak_core::widget::{self, Action as WAction, Colour, Element, Gap, Size};
use freespeak_core::widgets::{Request, ScriptWidget, WidgetContext, WidgetLimits};
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::board::{self, Area, Board, BoardLabels, BoardOptions, BoardState, Context, Panel, Placed, Reaction, Registry, SettingKind, SettingSpec, WidgetKind};
use remedy_ui::core::{Color, Insets};
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::style::{States, StylePatch};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};
use serde_json::{Map, Value};

use crate::fs::Fs;
use crate::home;
use crate::lang::t;
use crate::markdown::{self, Block as MdBlock};
use crate::model::{dirty, Model, Screen, SessionState};
use crate::tf;
use crate::views::rich::{self, Target};

mod library;
mod sections;

/// Windows narrower than this stack Home's blocks.
const NARROW: f32 = 720.0;
/// The reactions a feed post offers besides the ones it has.
const OFFERED: [&str; 4] = ["👍", "❤️", "😂", "🎉"];

// ---------------------------------------------------------------- reaching the session

/// Runs `f` on the session, if there is one.
fn on_session(m: &Model, f: impl FnOnce(&SessionState)) {
    if let Screen::Session(s) = &m.screen {
        f(s);
    }
}

/// Acts on a block of Home.
fn act(fs: &Fs, block: u64, a: HomeAct) {
    fs.act(move |m| on_session(m, |s| home::act(s, block, a)));
}

/// Where a link on Home goes: a room, another Home page, or a web page (shown and asked
/// about first, as in chat).
fn go(fs: &Fs, target: &str) {
    let target = target.trim();
    if let Some(id) = target.strip_prefix("room:").and_then(|n| n.parse::<u32>().ok()) {
        open_room(fs, id);
    } else if let Some(id) = target.strip_prefix("page:").and_then(|n| n.parse::<u64>().ok()) {
        fs.act(move |m| on_session(m, |s| home::set_page(s, id)));
    } else if target.starts_with("https://") {
        crate::views::chat::open_link_as(fs, target, Some(""));
    }
}

/// Opens room `id`: a text room leaves Home for its chat, a voice room is joined.
fn open_room(fs: &Fs, id: u32) {
    fs.act(move |m| enter_room(m, id));
}

fn enter_room(m: &mut Model, id: u32) {
    let voice = crate::views::session::with_session(m, |s| s.rooms.room(id).filter(|_| s.is_host || s.role_state.has(&s.own_fp, Some(id), PERM_VIEW)).map(|r| r.kind == RoomKind::Voice));
    match voice {
        Some(true) => crate::views::session::switch_voice(m, id),
        Some(false) => crate::views::session::on_session(m, |s, _| {
            s.switch_text_room(id);
            home::set_shown(s, false);
        }),
        None => {}
    }
}

fn starting_room(s: &SessionState, kind: RoomKind) -> Option<&SpaceRoom> {
    let policy = s.space_policy.as_ref()?;
    let recommendation = policy.recommended_room(kind)?;
    let room = s.rooms.room(recommendation.id)?;
    let required = match kind {
        RoomKind::Text => PERM_VIEW,
        RoomKind::Voice => PERM_VIEW | PERM_JOIN,
    };
    if room.private || room.kind != kind || !s.role_state.has(&s.own_fp, Some(room.id), required) {
        return None;
    }
    Some(room)
}

fn welcome(ui: &Ui, fs: &Fs) -> El {
    let (rooms, chat, f) = (fs.revs.rooms, fs.revs.chat, fs.clone());
    let content = Memo::new(move || {
        rooms.get();
        chat.get();
        f.with(|m| crate::views::session::with_session(m, |s| {
            if s.is_dm {
                return (String::new(), Vec::new());
            }
            let note = s.space_policy.as_ref().map_or_else(String::new, |p| p.welcome_note.clone());
            let links = [RoomKind::Text, RoomKind::Voice].into_iter()
                .filter_map(|kind| starting_room(s, kind).map(|r| (kind, r.id, r.name.clone())))
                .collect::<Vec<_>>();
            (note, links)
        }))
    });
    let unit = ui.theme().spacing.unit;
    let holder = w::column(ui).fill_width().gap(unit * 2.0);
    let (h, u, f) = (holder.clone(), ui.clone(), fs.clone());
    holder.bind(move || {
        let (note, links) = content.get();
        untrack(|| {
            h.clear();
            let _ = h.clone().hidden(note.is_empty() && links.is_empty());
            if note.is_empty() && links.is_empty() {
                return;
            }
            let _ = h.clone().child(w::heading(&u, 3, t("Welcome to this hub")));
            if !note.is_empty() {
                let _ = h.clone().child(w::text(&u, note));
            }
            if links.is_empty() {
                return;
            }
            let mut buttons = w::wrap(&u).fill_width().gap(unit * 2.0);
            for (kind, id, name) in links {
                let f = f.clone();
                let label = match kind {
                    RoomKind::Text => tf!("Open {}", name),
                    RoomKind::Voice => tf!("Join {}", name),
                };
                buttons = buttons.child(w::button(&u, label, move || f.act(move |m| {
                    if crate::views::session::with_session(m, |s| starting_room(s, kind).is_some_and(|r| r.id == id)) {
                        enter_room(m, id);
                    }
                })).variant("quiet"));
            }
            let _ = h.clone().child(buttons);
        });
    })
}

// ---------------------------------------------------------------- the entry and the clock

/// The "Home" entry over the rooms: shows Home; it is selected while Home is on screen.
pub fn entry(ui: &Ui, fs: &Fs) -> El {
    let on = showing_home(fs);
    let f2 = fs.clone();
    let b = w::button(ui, t("Home"), move || f2.act(|m| on_session(m, |s| home::set_shown(s, true)))).variant("quiet").fill_width();
    let b2 = b.clone();
    b.bind(move || {
        b2.state(States::SELECTED, on.get());
    })
    .semantics(move || Semantics::new(Role::Button).label(t("Home").to_owned()).selected(on.get()).action(Action::Click))
}

/// The session's rooms column with the Home entry over it (a space's; a direct call has
/// no Home).
pub fn with_entry(ui: &Ui, fs: &Fs, side: El) -> El {
    if fs.with(|m| crate::views::session::with_session(m, |s| s.is_dm)) {
        return side;
    }
    let unit = ui.theme().spacing.unit;
    w::column(ui)
        .gap(0.0)
        .variant("sidebar")
        .child(w::column(ui).fill_width().padding(Insets::symmetric(unit * 2.0, unit * 3.0)).child(entry(ui, fs)))
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(side.grow(1.0))
}

fn showing_home(fs: &Fs) -> Memo<bool> {
    let (rooms, chat, f) = (fs.revs.rooms, fs.revs.chat, fs.clone());
    Memo::new(move || {
        rooms.get();
        chat.get();
        f.with(home::shown)
    })
}

/// Give a themed hub the shared Home board and a route back to its room layout.
pub fn with_themed_stage(ui: &Ui, fs: &Fs, stage: impl Fn() -> El + 'static) -> El {
    if fs.with(|m| crate::views::session::with_session(m, |s| s.is_dm)) {
        return stage();
    }
    let on = showing_home(fs);
    let f = fs.clone();
    let switch = w::button(ui, move || if on.get() { t("Chat") } else { t("Home") }, move || {
        f.act(|m| {
            let to_home = !home::shown(m);
            on_session(m, |s| home::set_shown(s, to_home));
        });
    })
    .variant("quiet");
    let unit = ui.theme().spacing.unit;
    let (u, f) = (ui.clone(), fs.clone());
    let body = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let holder = body.clone();
    let body = body.bind(move || {
        let show_home = on.get();
        untrack(|| {
            holder.clear();
            let body = if show_home {
                w::column(&u).fill_width()
                    .layout(|l| l.min_height = Length::Px(0.0))
                    .child(crate::stage::trust_strip(&u, &f))
                    .child(view(&u, &f).grow(1.0))
            } else {
                stage()
            };
            let _ = holder.clone().child(body.grow(1.0));
        });
    });
    w::column(ui).fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(w::row(ui).fill_width().padding(Insets::symmetric(unit, unit * 3.0)).child(switch))
        .child(body.grow(1.0))
}

/// Home in place of `chat` while it is on screen (a space opens on it); the room's chat
/// when a room is opened.
pub fn home_or_chat(ui: &Ui, fs: &Fs, chat: El) -> El {
    let on = showing_home(fs);
    let homev = view(ui, fs);
    let (h2, c2) = (homev.clone(), chat.clone());
    let homev = homev.bind(move || {
        let _ = h2.clone().hidden(!on.get());
    });
    let chat = chat.bind(move || {
        let _ = c2.clone().hidden(on.get());
    });
    // Sized by the room it is given, not by Home's length (Home scrolls).
    let fit = |l: &mut remedy_ui::layout::LayoutStyle| {
        l.min_height = Length::Px(0.0);
        l.basis = Length::Px(0.0);
    };
    w::column(ui).fill_width().layout(fit).child(homev.grow(1.0).layout(fit)).child(chat.grow(1.0))
}

thread_local! {
    /// The clock running for the Home on screen; an older one stops.
    static CLOCK: Cell<u64> = const { Cell::new(0) };
}

/// Once a second while Home is on screen: asks the host again when an answer is late, and
/// moves `clock` (countdowns, custom widgets' ticks).
fn start_clock(fs: &Fs, clock: Signal<u64>) {
    let Some(app) = fs.app() else { return };
    let gen = CLOCK.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    fn step(fs: Fs, app: remedy_ui::App, clock: Signal<u64>, gen: u64) {
        if CLOCK.with(Cell::get) != gen || !clock.is_alive() || fs.with(|m| m.session_ref().is_none()) {
            return;
        }
        fs.act_on(0, |m| {
            let before = home::read(m, |_, h| (h.rev, h.data_rev, h.answered));
            on_session(m, home::pump);
            if home::read(m, |_, h| (h.rev, h.data_rev, h.answered)) != before {
                m.dirty |= dirty::ROOMS;
            }
        });
        if fs.with(home::shown) {
            clock.update(|c| *c += 1);
        }
        let app2 = app.clone();
        app.after(Duration::from_secs(1), move || step(fs, app2, clock, gen));
    }
    let app2 = app.clone();
    let f = fs.clone();
    // The first time at once: a space opens on Home.
    app.after(Duration::from_millis(1), move || step(f, app2, clock, gen));
}

// ---------------------------------------------------------------- Home

/// What decides the shape of the page on screen: rebuilt only when it changes.
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    page: u64,
    page_order: Vec<u64>,
    sections: Vec<(u64, String, String)>,
    narrow: bool,
    scripts: Vec<String>,
    may_edit: bool,
    may_add_scripts: bool,
}

/// The page on screen as it may change while shown: Home's revision and our edits' answers.
#[derive(Clone, Debug, PartialEq, Default)]
struct Pulse {
    rev: u64,
    answered: u64,
}

/// Home: its pages, the page on screen as boards, and editing for those who may.
pub fn view(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let (rooms, chat) = (fs.revs.rooms, fs.revs.chat);
    let width = fs.width;
    let clock = Signal::new(0u64);
    start_clock(fs, clock);
    let editing = Signal::new(false);
    let added = Signal::new(None::<library::Added>);
    let f1 = fs.clone();
    let shape = Memo::new(move || {
        rooms.get();
        chat.get();
        let narrow = width.get() < NARROW;
        f1.with(|m| {
            home::read(m, |s, h| {
                let home = h.home.as_ref()?;
                let page = home.pages.iter().find(|p| p.id == h.page).or(home.pages.first())?;
                Some(Shape {
                    page: page.id,
                    page_order: home.pages.iter().map(|p| p.id).collect(),
                    sections: page.sections.iter().map(|s| (s.id, s.title.clone(), s.background.clone())).collect(),
                    narrow,
                    scripts: home.scripts.iter().map(|sc| format!("{}\n{}", sc.id, sc.source)).collect(),
                    may_edit: home::may_edit(s),
                    may_add_scripts: s.is_host || s.role_state.has(&s.own_fp, None, freespeak_core::roles::PERM_ADD_WIDGETS),
                })
            })
            .flatten()
        })
    });
    let f2 = fs.clone();
    let pulse = Memo::new(move || {
        rooms.get();
        chat.get();
        f2.with(|m| home::read(m, |_, h| Pulse { rev: h.rev, answered: h.answered }).unwrap_or_default())
    });
    // Editing needs someone who may, and stops when they no longer may.
    let _ = Effect::new(move || {
        let may = shape.with(|s| s.as_ref().is_some_and(|s| s.may_edit));
        if !may && untrack(|| editing.get_untracked().unwrap_or(false)) {
            editing.set(false);
        }
    });

    // The header: the title, the pages, the edit switch, and why something was refused.
    let tabs_items: Signal<Vec<remedy_ui::nav::Tab>> = Signal::new(Vec::new());
    let tab_sel: Signal<Option<String>> = Signal::new(None);
    let f3 = fs.clone();
    let _ = Effect::new(move || {
        let sh = shape.get();
        let _ = pulse.get();
        let pages = untrack(|| f3.with(|m| home::read(m, |_, h| h.home.as_ref().map(|x| x.pages.iter().map(|p| (p.id, p.title.clone())).collect::<Vec<_>>()))).flatten().unwrap_or_default());
        let items: Vec<remedy_ui::nav::Tab> = pages.iter().map(|(id, title)| remedy_ui::nav::Tab::new(id.to_string(), if title.is_empty() { t("Page").to_owned() } else { title.clone() })).collect();
        tabs_items.set_if_changed(items);
        tab_sel.set_if_changed(sh.map(|s| s.page.to_string()));
    });
    let f4 = fs.clone();
    let _ = Effect::new(move || {
        if let Some(id) = tab_sel.get().and_then(|s| s.parse::<u64>().ok()) {
            untrack(|| {
                let now = f4.with(|m| home::read(m, |_, h| h.page));
                if now != Some(id) {
                    f4.act(move |m| on_session(m, |s| home::set_page(s, id)));
                }
            });
        }
    });
    let tabs = remedy_ui::nav::tabs(ui, t("Home pages"), tabs_items, tab_sel, |_| {});
    let tabs = crate::settings::hide_when(tabs, move || tabs_items.with(|v| v.len() <= 1));
    let u1 = ui.clone();
    let edit_toggle = show(ui, move || shape.with(|s| s.as_ref().is_some_and(|s| s.may_edit)), move || w::toggle_button(&u1, t("Edit Home"), editing).variant("primary")).el();
    let f = fs.clone();
    let preference = Memo::new(move || {
        rooms.get();
        f.with(|m| home::read(m, |_, h| {
            let pages = &h.home.as_ref()?.pages;
            if pages.is_empty() || (pages.len() == 1 && h.start_page == 0) {
                return None;
            }
            Some(h.start_page == h.page || (pages.len() == 1 && h.start_page != 0))
        }).flatten())
    });
    let f = fs.clone();
    let personal = w::button(ui, move || if preference.get() == Some(true) { t("Use hub’s starting page") } else { t("Start here on this device") }, move || {
        let prefer = preference.get() == Some(false);
        f.act(|m| {
            if let Some(s) = m.session_ref() {
                if let Err(e) = home::prefer_current_page(s, prefer) {
                    m.error = Some(crate::lang::error(&e));
                }
            }
        });
    }).variant("quiet");
    let personal = crate::settings::hide_when(personal, move || preference.get().is_none());
    let f5 = fs.clone();
    let note = Memo::new(move || {
        rooms.get();
        chat.get();
        f5.with(|m| home::read(m, |_, h| h.rejected.clone().or_else(|| h.refused.clone())).flatten())
    });
    let alert = w::text(ui, move || note.get().unwrap_or_default()).variant("warn");
    let a2 = alert.clone();
    let alert = alert.bind(move || {
        let n = note.get();
        let _ = a2.clone().hidden(n.is_none()).semantics(Semantics::new(Role::Alert).label(n.unwrap_or_default()));
    });
    let header = w::wrap(ui)
        .fill_width()
        .gap(unit * 3.0)
        .align(Align::Center)
        .variant("home-toolbar")
        .padding(Insets::symmetric(unit * 2.0, unit * 3.0))
        .child(w::heading(ui, 2, t("Home")))
        .child(w::spacer(ui))
        .child(personal)
        .child(edit_toggle);

    // The page: its sections as boards, built again when its shape changes.
    let body = w::column(ui).fill_width().gap(unit * 6.0);
    let (b2, u2, f6) = (body.clone(), ui.clone(), fs.clone());
    let body = body.bind(move || {
        let sh = shape.get();
        untrack(|| {
            b2.clear();
            match sh {
                Some(sh) => build_page(&u2, &f6, &b2, &sh, editing, added, pulse, clock),
                None => {
                    let waiting = f6.with(|m| home::read(m, |_, h| h.home.is_none()).unwrap_or(true));
                    let _ = b2.clone().child(if waiting { w::spinner(&u2, t("Loading Home…")) } else { w::text(&u2, t("Nothing on Home for you yet.")).variant("muted") });
                }
            }
        });
    });
    let u = ui.clone();
    let hint = show(ui, editing, move || w::text(&u, t("Click a widget for settings. Drag a block onto another to swap their positions.")).variant("muted")).el();
    let content = w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .padding(Insets::all(unit * 4.0))
        .child(header)
        .child(hint)
        .child(tabs)
        .child(alert)
        .child(welcome(ui, fs))
        .child(body);
    w::scroll(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(content)
}

/// One section's board, and what its document was made from.
#[derive(Clone)]
struct SectionBoard {
    section: u64,
    state: BoardState,
    /// The document as Home last had it, or as last sent: what the editor's changes are
    /// changes from.
    base: Rc<RefCell<Board>>,
    /// Set while the document follows Home, so following is not taken for an edit.
    following: Rc<Cell<bool>>,
    narrow: bool,
}

/// The page `sh` describes, into `holder`.
#[allow(clippy::too_many_arguments)]
fn build_page(ui: &Ui, fs: &Fs, holder: &El, sh: &Shape, editing: Signal<bool>, added: Signal<Option<library::Added>>, pulse: Memo<Pulse>, clock: Signal<u64>) {
    let unit = ui.theme().spacing.unit;
    let registry = Rc::new(registry(fs, clock));
    let mut cx = Context::local({
        let f = fs.clone();
        move |url| crate::views::chat::open_link_as(&f, url, Some(""))
    });
    // The editor's own words, in the person's language.
    cx.labels = BoardLabels::default().translated(crate::lang::translate);
    // Pictures in settings show as Home shows them.
    let fp = fs.clone();
    cx.picture = Some(Rc::new(move |ui: &Ui, src: &str| picture(ui, &fp, src, t("Picture"))));
    let destinations: Vec<_> = sh.sections.iter().map(|(id, title, _)| (*id, title.clone())).collect();
    let _ = holder.clone().child(library::view(ui, fs, &destinations, sh.narrow, registry.clone(), editing, added));
    let panel = w::column(ui).fill_width();
    let _ = holder.clone().child(panel.clone());
    let _ = holder.clone().child(page_tools(ui, fs, sh, editing));
    let mut boards: Vec<SectionBoard> = Vec::new();
    for (id, title, background) in &sh.sections {
        // The section's row height is for its grid on a wide window. Narrow windows stack the
        // blocks, and there each is as tall as what it shows: its text wraps onto more lines
        // than the row was made for, and a fixed row would cut it off.
        let row = if sh.narrow {
            None
        } else {
            fs.with(|m| home::read(m, |_, h| h.home.as_ref().and_then(|x| section_of(x, *id)).map(|s| f32::from(s.row_height))).flatten())
        };
        let sb = SectionBoard {
            section: *id,
            // A block is one widget; rows are the section's height; one settings panel per section.
            state: BoardState::with_options(
                Board::default(),
                BoardOptions::default().one_widget_per_area(true).row_height(row).panel(Panel::Off),
            ),
            base: Rc::default(),
            following: Rc::default(),
            narrow: sh.narrow,
        };
        sb.state.editing.set(editing.get_untracked().unwrap_or(false));
        follow(fs, &sb);
        // The editor's changes, as Home edits.
        let (f, s2) = (fs.clone(), sb.clone());
        let settled = sb.state.settled;
        let _ = Effect::new(move || {
            let _ = settled.get();
            untrack(|| {
                if !s2.following.get() {
                    send_changes(&f, &s2);
                }
            });
        });
        let mut part = w::column(ui).fill_width().gap(unit * 3.0);
        if let Ok(color) = remedy_ui::core::Color::from_hex(background) {
            part = part.padding(Insets::all(unit * 2.0)).style(StylePatch::new().background(color.with_alpha(0.18)).radius(ui.theme().radii.medium));
        }
        if !title.is_empty() {
            part = part.child(w::heading(ui, 3, title.clone()));
        }
        let manage = section_tools(ui, fs, sh, *id, title, editing);
        part = part.child(manage).child(board::board(ui, &sb.state, registry.clone(), cx.clone()));
        let label = if title.is_empty() { t("Section").to_owned() } else { title.clone() };
        let _ = holder.clone().child(part.semantics(Semantics::new(Role::Group).label(label)));
        boards.push(sb);
    }
    let all = Rc::new(boards);
    // One editing panel for the page: the section whose block was picked last.
    let active: Signal<Option<usize>> = Signal::new(None);
    for (i, sb) in all.iter().enumerate() {
        let sel = sb.state.selected;
        let _ = Effect::new(move || {
            if sel.get().is_some() {
                untrack(|| active.set(Some(i)));
            }
        });
    }
    let (p2, u2, a0, r0, c0) = (panel.clone(), ui.clone(), all.clone(), registry.clone(), cx.clone());
    let _ = panel.bind(move || {
        let on = editing.get();
        let which = active.get();
        untrack(|| {
            p2.clear();
            if !on {
                return;
            }
            if let Some(sb) = which.and_then(|i| a0.get(i)).or_else(|| a0.first()) {
                let _ = p2.clone().child(board::board_panel(&u2, &sb.state, r0.clone(), &c0));
            }
        });
    });
    // Every board follows the switch, and Home as the host answers it.
    let a1 = all.clone();
    let _ = Effect::new(move || {
        let on = editing.get();
        for sb in a1.iter() {
            sb.state.editing.set_if_changed(on);
        }
    });
    let (a2, f2) = (all.clone(), fs.clone());
    let _ = Effect::new(move || {
        let progress = pulse.get();
        let pending = added.get();
        untrack(|| {
            for sb in a2.iter() {
                follow(&f2, sb);
            }
            if let Some(next) = pending {
                let id = widget_id(next.block);
                if let Some(board) = a2.iter().find(|sb| sb.section == next.section && sb.state.current().widget(&id).is_some()) {
                    board.state.selected.set(Some(board::Selection::Widget(id)));
                    added.set(None);
                } else if progress.answered > next.answered {
                    added.set(None);
                }
            }
        });
    });
}

/// Brings a section's document up to the Home this device has: taken whole when the
/// editor has nothing unsent, else what is unsent goes on top of it.
fn follow(fs: &Fs, sb: &SectionBoard) {
    let derived = fs.with(|m| home::read(m, |_, h| h.home.as_ref().and_then(|home| section_of(home, sb.section).map(|s| board_of(s, sb.narrow)))).flatten());
    let Some(derived) = derived else { return };
    let doc = sb.state.doc.get_untracked().unwrap_or_default();
    let base = sb.base.borrow().clone();
    if doc == base {
        sb.following.set(true);
        if doc != derived {
            sb.state.doc.set(derived.clone());
        }
        sb.following.set(false);
        *sb.base.borrow_mut() = derived;
    } else {
        send_changes(fs, sb);
    }
}

/// Sends what the editor changed since the base, as Home ops, when it makes a whole Home.
fn send_changes(fs: &Fs, sb: &SectionBoard) {
    // What the editor settled on: a setting being typed goes when typing pauses or ends.
    let doc = sb.state.settled.get_untracked().unwrap_or_default();
    let base = sb.base.borrow().clone();
    if doc == base {
        return;
    }
    let found = fs.with(|m| home::read(m, |_, h| (h.home.clone(), h.sending())).unwrap_or((None, false)));
    let (Some(cur), false) = found else { return };
    let Some(section) = section_of(&cur, sb.section) else { return };
    let ops = match diff(&cur, section, &base, &doc, sb.narrow) {
        Ok(ops) => ops,
        Err(why) => {
            // The board keeps one widget per area; anything else a block cannot be is
            // said, and the editor's change stays unsent until it is put right.
            sb.state.message.set(Some(why));
            return;
        }
    };
    if ops.is_empty() {
        *sb.base.borrow_mut() = doc;
        return;
    }
    // Checked here first, so a setting half typed is not sent.
    if let Err(e) = cur.apply(&ops) {
        sb.state.message.set(Some(crate::lang::error(&e)));
        return;
    }
    *sb.base.borrow_mut() = doc;
    fs.act(move |m| on_session(m, |s| {
        home::edit(s, ops);
    }));
}

/// Adding, naming and removing sections and pages, while editing.
fn section_tools(ui: &Ui, fs: &Fs, sh: &Shape, section: u64, title: &str, editing: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    let (u, f, title, last) = (ui.clone(), fs.clone(), title.to_owned(), sh.sections.len() <= 1);
    let page = sh.page;
    let index = sh.sections.iter().position(|(id, _, _)| *id == section).unwrap_or(0);
    let count = sh.sections.len();
    let hub = fs.with(|m| m.session_ref().and_then(|s| s.roster_id));
    show(ui, editing, move || {
        let field = w::text_input(&u, t("Section title (Enter to apply)"));
        field.set_value(&title);
        let (f1, fd) = (f.clone(), field.clone());
        let save = Rc::new(move || {
            let name = fd.value();
            edit_section(&f1, section, move |s| s.title = name.trim().to_owned());
        });
        let submit = save.clone();
        let field = field.on_submit(move || submit());
        let apply = w::button(&u, t("Save title"), move || save());
        let f2 = f.clone();
        let remove = remove_asking(&u, t("Remove section"), t("Remove this section and everything in it?"), last, move || {
            let op = HomeOp::RemoveSection { id: section };
            f2.act(move |m| on_session(m, |s| {
                home::edit(s, vec![op]);
            }));
        });
        let reorder = |label, target| {
            let f = f.clone();
            w::MenuItem::new(label, move || move_section(&f, section, page, target)).disabled(target == index)
        };
        let items = vec![reorder(t("Move up"), index.saturating_sub(1)), reorder(t("Move down"), (index + 1).min(count - 1))];
        let drag = w::menu_button(&u, t("Move section"), items).disabled(last).draggable(move || {
            Some(remedy_ui::view::Drag::new(Default::default()).with_local(SectionDrag(page, section)).allow(&[remedy_ui::host::DropEffect::Move]))
        }, |_| {});
        w::tooltip(&drag, t("Drag onto another section or click for move options."));
        let colors = [(t("Default"), ""), (t("Ocean"), "#277dca"), (t("Forest"), "#288858"), (t("Plum"), "#9c529d"), (t("Amber"), "#c48223")];
        let shades = colors.into_iter().map(|(label, value)| {
            let f = f.clone();
            w::MenuItem::new(label, move || edit_section(&f, section, |s| s.background = value.to_owned()))
        }).collect();
        let background = w::menu_button(&u, t("Section background"), shades);
        let (duplicate, export) = (f.clone(), f.clone());
        let layout = w::menu_button(&u, t("Section layout"), vec![
            w::MenuItem::new(t("Duplicate section"), move || sections::duplicate(&duplicate, hub, page, section)),
            w::MenuItem::new(t("Export section layout"), move || sections::export(&export, hub, page, section)),
        ]);
        let dest = f.clone();
        w::wrap(&u).fill_width().gap(unit * 2.0).align(Align::Center)
            .child(drag).child(field.el().width(220.0)).child(apply)
            .child(background).child(layout).child(remove)
            .on_drop(move |d, _| if d.local::<SectionDrag>().is_some_and(|s| s.0 == page && s.1 != section) {
                remedy_ui::host::DropEffect::Move
            } else { remedy_ui::host::DropEffect::None }, move |d, _, _| {
                if let Some(source) = d.local::<SectionDrag>().filter(|s| s.0 == page && s.1 != section) {
                    move_section(&dest, source.1, page, index);
                }
            })
    })
    .el()
}

struct SectionDrag(u64, u64);

fn move_section(fs: &Fs, id: u64, page: u64, index: usize) {
    fs.act(move |m| on_session(m, |s| { home::edit(s, vec![HomeOp::MoveSection { id, page, index: index as u32 }]); }));
}

/// Changes section `id`'s title or grid with `f`, as an edit.
fn edit_section(fs: &Fs, id: u64, f: impl FnOnce(&mut Section)) {
    let cur = fs.with(|m| home::read(m, |_, h| h.home.clone()).flatten());
    let Some(mut s) = cur.as_ref().and_then(|h| section_of(h, id)).cloned() else { return };
    f(&mut s);
    let op = HomeOp::SetSection { id, title: s.title, background: s.background, visible_to: s.visible_to, columns: s.columns, row_height: s.row_height, gap: s.gap };
    fs.act(move |m| on_session(m, |s| {
        home::edit(s, vec![op]);
    }));
}

/// A new id: one more than every id Home uses.
fn next_id(home: &Home) -> u64 {
    let mut max = 0;
    for p in &home.pages {
        max = max.max(p.id);
        for s in &p.sections {
            max = max.max(s.id);
            for b in &s.blocks {
                max = max.max(b.id);
            }
        }
    }
    max + 1
}

/// The page's own tools while editing: a new section, its name, a new page, removing it.
fn page_tools(ui: &Ui, fs: &Fs, sh: &Shape, editing: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    let (u, f, page) = (ui.clone(), fs.clone(), sh.page);
    let hub = fs.with(|m| m.session_ref().and_then(|s| s.roster_id));
    let index = sh.page_order.iter().position(|id| *id == page).unwrap_or(0);
    let count = sh.page_order.len();
    show(ui, editing, move || {
        let cur = f.with(|m| home::read(m, |_, h| h.home.clone()).flatten());
        let Some(cur) = cur else { return w::spacer(&u) };
        let p = cur.pages.iter().find(|p| p.id == page).cloned();
        let pages = cur.pages.len();
        let move_to = |label, target| {
            let f = f.clone();
            w::MenuItem::new(label, move || f.act(|m| on_session(m, |s| {
                home::edit(s, vec![HomeOp::MovePage { id: page, index: target as u32 }]);
            }))).disabled(target == index)
        };
        let order = w::menu_button(&u, t("Move page"), vec![
            move_to(t("Make hub’s starting page"), 0),
            move_to(t("Move earlier"), index.saturating_sub(1)),
            move_to(t("Move later"), (index + 1).min(count - 1)),
        ]).disabled(count <= 1);
        let f1 = f.clone();
        let add_section = w::button(&u, t("Add section"), move || {
            let Some(cur) = f1.with(|m| home::read(m, |_, h| h.home.clone()).flatten()) else { return };
            let op = HomeOp::AddSection { page, index: u32::MAX, section: Section::new(next_id(&cur)) };
            f1.act(move |m| on_session(m, |s| {
                home::edit(s, vec![op]);
            }));
        });
        let mut items: Vec<_> = sections::Starter::ALL.into_iter().map(|starter| {
            let f = f.clone();
            w::MenuItem::new(starter.name(), move || starter.add(&f, hub, page))
        }).collect();
        let import = f.clone();
        items.push(w::MenuItem::new(t("Import section layout"), move || sections::import(&import, hub, page)));
        let layouts = w::menu_button(&u, t("Add a layout"), items);
        let f2 = f.clone();
        let add_page = w::button(&u, t("Add page"), move || {
            let Some(cur) = f2.with(|m| home::read(m, |_, h| h.home.clone()).flatten()) else { return };
            let id = next_id(&cur);
            let ops = vec![
                HomeOp::AddPage { index: u32::MAX, page: Page { id, title: t("New page").to_owned(), icon: String::new(), visible_to: Vec::new(), sections: Vec::new() } },
                HomeOp::AddSection { page: id, index: 0, section: Section::new(id + 1) },
            ];
            f2.act(move |m| on_session(m, |s| {
                home::edit(s, ops);
                home::set_page(s, id);
            }));
        });
        let name = w::text_input(&u, t("Page title (Enter to apply)"));
        name.set_value(&p.as_ref().map(|p| p.title.clone()).unwrap_or_default());
        let (f3, nm, p3) = (f.clone(), name.clone(), p.clone());
        let save = Rc::new(move || {
            let Some(p) = p3.clone() else { return };
            let op = HomeOp::SetPage { id: p.id, title: nm.value().trim().to_owned(), icon: p.icon, visible_to: p.visible_to };
            f3.act(move |m| on_session(m, |s| {
                home::edit(s, vec![op]);
            }));
        });
        let submit = save.clone();
        let name = name.on_submit(move || submit());
        let apply = w::button(&u, t("Save title"), move || save());
        let f4 = f.clone();
        let remove = remove_asking(&u, t("Remove page"), t("Remove this page and everything on it?"), pages <= 1, move || {
            let op = HomeOp::RemovePage { id: page };
            f4.act(move |m| on_session(m, |s| {
                home::edit(s, vec![op]);
            }));
        });
        w::wrap(&u)
            .fill_width()
            .gap(unit * 2.0)
            .align(Align::End)
            .child(add_section).child(layouts)
            .child(name.el().width(220.0)).child(apply)
            .child(add_page)
            .child(order)
            .child(remove)
    })
    .el()
}

// ---------------------------------------------------------------- Home <-> the board document

fn section_of(home: &Home, id: u64) -> Option<&Section> {
    home.pages.iter().flat_map(|p| &p.sections).find(|s| s.id == id)
}

fn area_id(block: u64) -> String {
    format!("b{block}")
}

fn widget_id(block: u64) -> String {
    format!("w{block}")
}

/// The block a board widget is, by its id (a new one has none yet).
fn block_of_widget(id: &str) -> Option<u64> {
    id.strip_prefix('w').and_then(|n| n.parse().ok())
}

fn overlaps(a: &Area, b: &Area) -> bool {
    a.col < b.col + b.cols && b.col < a.col + a.cols && a.row < b.row + b.rows && b.row < a.row + a.rows
}

/// Section `s` as a board: each block an area of its own holding its widget, in reading
/// order. Narrow: blocks with a narrow place there, the rest stacked below in reading order.
/// Blocks that would cover each other are shown below, where they fit.
fn board_of(s: &Section, narrow: bool) -> Board {
    let mut blocks: Vec<&Block> = s.blocks.iter().collect();
    blocks.sort_by_key(|b| (b.place.row, b.place.col, b.id));
    let columns = u32::from(s.columns.max(1));
    let mut areas: Vec<Area> = Vec::new();
    let mut stacked: Vec<&Block> = Vec::new();
    let put = |b: &Block, p: Place, areas: &mut Vec<Area>| {
        let cols = u32::from(p.w.max(1)).min(columns);
        let mut a = Area {
            id: area_id(b.id),
            title: String::new(),
            col: u32::from(p.col).min(columns - cols),
            cols,
            row: u32::from(p.row),
            rows: u32::from(p.h.max(1)),
            widgets: vec![Placed { id: widget_id(b.id), kind: b.kind.clone(), settings: settings_of(b) }],
        };
        while areas.iter().any(|o| overlaps(o, &a)) {
            a.row += 1;
        }
        areas.push(a);
    };
    for b in &blocks {
        match (narrow, b.narrow) {
            (false, _) => put(b, b.place, &mut areas),
            (true, Some(p)) => put(b, p, &mut areas),
            (true, None) => stacked.push(b),
        }
    }
    let mut row = areas.iter().map(|a| a.row + a.rows).max().unwrap_or(0);
    for b in stacked {
        let h = u16::try_from(row).unwrap_or(u16::MAX);
        put(b, Place { col: 0, row: h, w: s.columns, h: 1 }, &mut areas);
        row = areas.iter().map(|a| a.row + a.rows).max().unwrap_or(row + 1);
    }
    Board { version: board::FORMAT, columns, areas }
}

/// A board area's cells as a block place.
fn place_of(a: &Area) -> Result<Place, String> {
    let bad = || t("That does not fit Home's grid.").to_owned();
    let h = u16::try_from(a.rows).map_err(|_| bad())?;
    if h > MAX_BLOCK_HEIGHT {
        return Err(bad());
    }
    Ok(Place { col: u8::try_from(a.col).map_err(|_| bad())?, row: u16::try_from(a.row).map_err(|_| bad())?, w: u8::try_from(a.cols).map_err(|_| bad())?, h })
}

/// The ops that turn section `s` of `home` from `base` into `doc`. A widget is its block:
/// it moves with its area, its settings are the block's, a new one is a new block, and
/// one gone is a block removed. Areas without a widget are kept on this device until one
/// is added; two widgets in one area are refused (a block is one widget).
fn diff(home: &Home, s: &Section, base: &Board, doc: &Board, narrow: bool) -> Result<Vec<HomeOp>, String> {
    let mut ops = Vec::new();
    let mut seen = HashSet::new();
    let mut fresh = next_id(home);
    for a in &doc.areas {
        let placed = match a.widgets.as_slice() {
            [] => continue,
            [one] => one,
            _ => return Err(t("A block holds one widget: give the other one an area of its own.").to_owned()),
        };
        let place = place_of(a)?;
        let config = config_of(&placed.kind, &placed.settings);
        let known = block_of_widget(&placed.id).and_then(|id| s.blocks.iter().find(|b| b.id == id));
        match known {
            Some(b) => {
                seen.insert(b.id);
                let was = base.widget_place(&placed.id).and_then(|(ai, _)| base.areas.get(ai));
                let moved = was.is_none_or(|w| (w.col, w.row, w.cols, w.rows) != (a.col, a.row, a.cols, a.rows));
                if moved {
                    ops.push(if narrow {
                        HomeOp::MoveBlock { id: b.id, section: s.id, place: b.place, narrow: Some(place) }
                    } else {
                        HomeOp::MoveBlock { id: b.id, section: s.id, place, narrow: b.narrow }
                    });
                }
                if normal(&b.kind, &config) != normal(&b.kind, &b.config) {
                    ops.push(HomeOp::ConfigureBlock { id: b.id, config, visible_to: b.visible_to.clone() });
                }
            }
            None => {
                let id = fresh;
                fresh += 1;
                let block = Block { id, kind: placed.kind.clone(), place, narrow: narrow.then_some(place), visible_to: Vec::new(), config };
                ops.push(HomeOp::AddBlock { section: s.id, block });
            }
        }
    }
    for b in &s.blocks {
        if !seen.contains(&b.id) && base.widget(&widget_id(b.id)).is_some() {
            ops.push(HomeOp::RemoveBlock { id: b.id });
        }
    }
    Ok(ops)
}

/// A block's settings without the ones at their defaults, in order: to compare.
fn normal(kind: &str, config: &[(String, String)]) -> Vec<(String, String)> {
    let def = |k: &str| kind_of(kind).and_then(|w| w.fields.iter().find(|f| f.key == k)).map(|f| f.default);
    let mut v: Vec<(String, String)> = config.iter().filter(|(k, x)| def(k) != Some(x.as_str())).cloned().collect();
    v.sort();
    v
}

/// A block's settings as the board's values: switches as true or false, numbers as numbers.
fn settings_of(b: &Block) -> Map<String, Value> {
    let mut out = Map::new();
    match kind_of(&b.kind) {
        Some(k) => {
            for f in k.fields {
                let v = b.setting(f.key).unwrap_or(f.default);
                let value = match f.ty {
                    FieldType::Switch => Value::Bool(v == "yes"),
                    FieldType::Number { .. } => v.parse::<i64>().map_or_else(|_| Value::String(v.to_owned()), Value::from),
                    FieldType::Lines { .. } => Value::Array(v.lines().filter(|l| !l.trim().is_empty()).map(|l| Value::String(l.to_owned())).collect()),
                    _ => Value::String(v.to_owned()),
                };
                out.insert(f.key.to_owned(), value);
            }
        }
        None => {
            for (k, v) in &b.config {
                out.insert(k.clone(), Value::String(v.clone()));
            }
        }
    }
    out
}

/// One board value as a Home setting.
fn text_of(v: &Value) -> String {
    match v {
        Value::Bool(on) => if *on { "yes" } else { "no" }.to_owned(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => n.as_f64().map_or_else(String::new, |f| (f.round() as i64).to_string()),
        },
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        // A list setting is one line per item in Home.
        Value::Array(items) => items.iter().map(text_of).filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n"),
        other => other.to_string(),
    }
}

/// The board's values as a block's settings: only the keys its kind has, and none at
/// its default.
fn config_of(kind: &str, settings: &Map<String, Value>) -> Vec<(String, String)> {
    match kind_of(kind) {
        Some(k) => k
            .fields
            .iter()
            .filter_map(|f| settings.get(f.key).map(|v| (f.key.to_owned(), text_of(v))).filter(|(_, v)| v != f.default))
            .collect(),
        None => settings.iter().map(|(k, v)| (k.clone(), text_of(v))).collect(),
    }
}

// ---------------------------------------------------------------- widget kinds

/// What a kind is called, in the person's language.
fn kind_title(id: &str) -> String {
    match id {
        "banner" => t("Banner"),
        "text" => t("Text"),
        "feed" => t("Feed"),
        "links" => t("Links"),
        "rooms" => t("Nodes"),
        "online" => t("Online"),
        "events" => t("Events"),
        "poll" => t("Poll"),
        "countdown" => t("Countdown"),
        "gallery" => t("Gallery"),
        "faq" => t("Questions"),
        "stats" => t("Numbers"),
        "built" => t("Built widget"),
        "feed-bot" => t("Bot data"),
        _ => t("Custom widget"),
    }
    .to_owned()
}

/// A setting's label, in the person's language.
fn field_label(kind: &str, key: &str) -> &'static str {
    match (kind, key) {
        (_, "title") => t("Title"),
        ("banner", "subtitle") => t("Subtitle"),
        ("banner", "image") => t("Picture"),
        ("banner", "colour") => t("Colour"),
        ("banner", "buttons") => t("Buttons (label | room:, page: or https:)"),
        ("text", "body") => t("Text"),
        ("feed", "reactions") => t("Reactions"),
        ("feed", "comments") => t("Comments"),
        ("feed", "show") => t("Posts shown"),
        ("links", "items") => t("Links (label | room:, page: or https:)"),
        ("links" | "feed-bot", "style") => t("Style"),
        ("rooms", "rooms") => t("Nodes (empty: all)"),
        ("rooms", "voice") => t("Show who is in voice"),
        ("rooms", "unread") => t("Show unread counts"),
        ("online", "by_role") => t("Group by role"),
        ("online", "max") => t("Most shown"),
        ("events", "rsvp") => t("RSVPs"),
        ("events", "show") => t("Events shown"),
        ("poll", "question") => t("Question"),
        ("poll", "choices") => t("Choices"),
        ("poll", "multiple") => t("More than one choice"),
        ("poll", "results") => t("Show results"),
        ("poll", "closes") => t("Closes (seconds since 1970)"),
        ("countdown", "until") => t("Until (seconds since 1970)"),
        ("countdown", "done") => t("When it is time"),
        ("gallery", "images") => t("Pictures (picture | caption)"),
        ("faq", "items") => t("Questions (question | answer)"),
        ("stats", "items") => t("Numbers (label | members, online or data:<key>)"),
        ("built", "outline") => t("Outline"),
        ("feed-bot", "key") => t("Data key"),
        _ => t("Setting"),
    }
}

/// A Home setting's type as the board's: rooms and roles are picked by name and stored by
/// id, times with the date and time pickers, pictures shown as Home shows them.
fn setting_kind(ty: &FieldType, rooms: &[(String, String)], roles: &[(String, String)]) -> SettingKind {
    match ty {
        FieldType::RichText { .. } => SettingKind::LongText,
        FieldType::Lines { .. } => SettingKind::List,
        FieldType::Number { min, max } => SettingKind::Number { min: Some(*min as f64), max: Some(*max as f64) },
        FieldType::Switch => SettingKind::Bool,
        FieldType::Choice(list) => SettingKind::LabeledChoice(list.iter().map(|s| ((*s).to_owned(), choice_label(s))).collect()),
        FieldType::Colour => SettingKind::Color,
        FieldType::Time => SettingKind::Time,
        FieldType::Room => SettingKind::LabeledChoice(rooms.to_vec()),
        FieldType::Role => SettingKind::LabeledChoice(roles.to_vec()),
        FieldType::Image => SettingKind::Picture,
        _ => SettingKind::Text,
    }
}

/// A choice's stored value as people read it.
fn choice_label(v: &str) -> String {
    match v {
        "always" => t("Always"),
        "after_vote" => t("After voting"),
        "after_close" => t("After it closes"),
        "never" => t("Never"),
        "buttons" => t("Buttons"),
        "cards" => t("Cards"),
        "list" => t("List"),
        "grid" => t("Grid"),
        "everyone" => t("Everyone"),
        _ => return v.replace('_', " "),
    }
    .to_owned()
}

/// A FreeSpeak widget kind on the board: its settings from Home's catalogue (or the
/// custom widget's own), drawn with the block's live data.
struct Kind {
    id: String,
    title: String,
    settings: Vec<SettingSpec>,
    fs: Fs,
    clock: Signal<u64>,
}

impl WidgetKind for Kind {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> String {
        self.title.clone()
    }
    fn settings(&self) -> Vec<SettingSpec> {
        self.settings.clone()
    }
    fn label(&self, settings: &Map<String, Value>) -> Option<String> {
        let title = ["title", "question", "name"].iter().find_map(|k| settings.get(*k).map(text_of)).filter(|s| !s.trim().is_empty());
        Some(match title {
            Some(t) => format!("{}: {t}", self.title),
            None => self.title.clone(),
        })
    }
    fn build(&self, ui: &Ui, id: &str, settings: &Map<String, Value>, _cx: &Context) -> El {
        let block = Block {
            id: block_of_widget(id).unwrap_or(0),
            kind: self.id.clone(),
            place: Place { col: 0, row: 0, w: 1, h: 1 },
            narrow: None,
            visible_to: Vec::new(),
            config: config_of(&self.id, settings),
        };
        block_el(ui, &self.fs, block, self.clock)
    }
}

/// Every kind this Home can show: the built-in ones and its custom widgets.
fn registry(fs: &Fs, clock: Signal<u64>) -> Registry {
    let mut r = Registry::default();
    // Rooms and roles to pick from, by name, stored by id; and whether custom widgets may
    // be added here (Add custom widgets).
    let (rooms, roles, may_add_scripts) = fs.with(|m| {
        let mut out = (Vec::new(), Vec::new(), false);
        on_session(m, |s| {
            out.0 = s.rooms.rooms.iter()
                .filter(|r| s.is_host || s.role_state.has(&s.own_fp, Some(r.id), PERM_VIEW))
                .map(|r| (r.id.to_string(), r.name.clone())).collect();
            out.1 = s.role_state.roles.iter().map(|r| (r.id.to_string(), r.name.clone())).collect();
            out.2 = s.is_host || s.role_state.has(&s.own_fp, None, freespeak_core::roles::PERM_ADD_WIDGETS);
        });
        out
    });
    for k in freespeak_core::home::WIDGETS {
        let settings = k
            .fields
            .iter()
            .map(|f| {
                let default = match f.ty {
                    FieldType::Switch => Value::Bool(f.default == "yes"),
                    FieldType::Number { .. } => f.default.parse::<i64>().map_or_else(|_| Value::String(f.default.to_owned()), Value::from),
                    _ => Value::String(f.default.to_owned()),
                };
                SettingSpec::new(f.key, field_label(k.id, f.key), setting_kind(&f.ty, &rooms, &roles), default)
            })
            .collect();
        r.add(Rc::new(Kind { id: k.id.to_owned(), title: kind_title(k.id), settings, fs: fs.clone(), clock }));
    }
    let scripts = fs.with(|m| home::read(m, |_, h| h.home.as_ref().map(|x| x.scripts.clone()).unwrap_or_default()).unwrap_or_default());
    for sc in scripts {
        let settings = ScriptWidget::load(&sc.source, WidgetLimits::default())
            .map(|w| {
                w.settings
                    .iter()
                    .map(|f| {
                        let kind = match f.kind.as_str() {
                            "number" => SettingKind::Number { min: None, max: None },
                            "switch" => SettingKind::Bool,
                            "choice" => SettingKind::Choice(f.choices.clone()),
                            "colour" => SettingKind::Color,
                            "room" => SettingKind::LabeledChoice(std::iter::once((String::new(), t("None").to_owned())).chain(rooms.iter().cloned()).collect()),
                            "role" => SettingKind::LabeledChoice(roles.clone()),
                            "time" => SettingKind::Time,
                            "long-text" => SettingKind::LongText,
                            _ => SettingKind::Text,
                        };
                        let default = match kind {
                            SettingKind::Bool => Value::Bool(f.default == "yes"),
                            _ => Value::String(f.default.clone()),
                        };
                        SettingSpec::new(f.key.clone(), f.label.clone(), kind, default)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let title = if sc.name.is_empty() { tf!("Custom widget {}", sc.id) } else { sc.name.clone() };
        let id = format!("script:{}", sc.id);
        r.add(Rc::new(Kind { id: id.clone(), title, settings, fs: fs.clone(), clock }));
        // Shown to everyone; offered in "Add widget" only to those who may add them.
        r.set_addable(&id, may_add_scripts);
    }
    r
}

// ---------------------------------------------------------------- live data

/// A room as the rooms widget shows it.
#[derive(Clone, Debug, PartialEq)]
struct RoomRow {
    id: u32,
    name: String,
    voice: bool,
    people: Vec<String>,
    unread: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct OnlineMember {
    leaf: u32,
    name: String,
    fingerprint: String,
    role: String,
    voice_node: Option<u32>,
}

/// What a block shows besides its settings, compared as a whole so it is drawn again only
/// when it changed.
#[derive(Clone, Debug, PartialEq, Default)]
struct Live {
    view: Option<BlockView>,
    values: Vec<(String, String)>,
    names: HashMap<u32, String>,
    people: Vec<OnlineMember>,
    rooms: Vec<RoomRow>,
    members: u32,
    online: u32,
    may_post: bool,
    scripts: Vec<(String, String)>,
}

impl Live {
    fn of(m: &Model, block: &Block) -> Live {
        let kind = block.kind.as_str();
        let script_id = kind.strip_prefix("script:");
        home::read(m, |s, h| {
            let mut live = Live::default();
            let show_rooms = kind == "rooms";
            let show_people = kind == "online";
            let show_names = kind == "feed";
            if show_names || show_people || (show_rooms && block.setting("voice") == Some("yes")) {
                let labels = crate::model::space_view_labels(&s.members);
                let name = |member: &crate::model::MemberRow| {
                    labels.get(&member.fingerprint).unwrap_or(&member.name).clone()
                };
                if show_names {
                    live.names = s.members.iter().map(|member| (member.leaf, name(member))).collect();
                }
                if show_people {
                    live.people = s.members.iter().map(|member| {
                        let role = s.role_state.role(s.role_state.role_id_of(&member.fingerprint))
                            .map(|r| r.name.clone()).unwrap_or_default();
                        let voice_node = s.rooms.voice_room_of(member.leaf)
                            .filter(|id| s.is_host || s.role_state.has(&s.own_fp, Some(*id), PERM_VIEW));
                        OnlineMember { leaf: member.leaf, name: name(member), fingerprint: member.fingerprint.clone(), role, voice_node }
                    }).collect();
                }
                if show_rooms {
                    let names = s.members.iter().map(|member| (member.leaf, name(member))).collect::<HashMap<_, _>>();
                    live.rooms = Self::rooms(s, block, &names);
                }
            } else if show_rooms {
                live.rooms = Self::rooms(s, block, &HashMap::new());
            }
            if matches!(kind, "feed" | "events" | "poll") {
                live.view = h.data.get(&block.id).cloned();
            }
            if matches!(kind, "stats" | "feed-bot" | "built") || script_id.is_some() {
                live.values = h.data.get(&VALUES_BLOCK).map(|v| v.values.clone()).unwrap_or_default();
            }
            if matches!(kind, "stats" | "built") || script_id.is_some() {
                let recorded = s.roster_id.and_then(|id| m.roster.space(&id)).map_or(0, |r| r.member_count);
                live.online = s.members.len() as u32;
                live.members = recorded.max(live.online);
            }
            live.may_post = matches!(kind, "feed" | "events") && home::may_post(s);
            if let Some(id) = script_id {
                if let Some(script) = h.home.as_ref().and_then(|home| home.scripts.iter().find(|sc| sc.id == id)) {
                    live.scripts.push((script.id.clone(), script.source.clone()));
                }
            }
            live
        }).unwrap_or_default()
    }

    fn rooms(s: &SessionState, block: &Block, names: &HashMap<u32, String>) -> Vec<RoomRow> {
        let show_unread = block.setting("unread") == Some("yes");
        s.rooms.rooms.iter()
            .filter(|r| s.is_host || s.role_state.has(&s.own_fp, Some(r.id), PERM_VIEW))
            .map(|r| RoomRow {
                id: r.id,
                name: r.name.clone(),
                voice: r.kind == RoomKind::Voice,
                people: if r.kind == RoomKind::Voice && !names.is_empty() {
                    s.rooms.members_in(r.id).iter().filter_map(|leaf| names.get(leaf).cloned()).collect()
                } else {
                    Vec::new()
                },
                unread: if show_unread && r.kind != RoomKind::Voice { s.unread.get(&r.id).copied().unwrap_or(0) } else { 0 },
            }).collect()
    }

    fn name_of(&self, leaf: u32) -> String {
        self.names.get(&leaf).cloned().unwrap_or_else(|| tf!("Member {}", leaf))
    }

    fn value(&self, key: &str) -> Option<&str> {
        self.values.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// A Remove button that asks `question` first, with Remove and Cancel.
fn remove_asking(ui: &Ui, label: &str, question: &str, disabled: bool, remove: impl Fn() + 'static) -> El {
    let unit = ui.theme().spacing.unit;
    let sure = Signal::new(false);
    let ask = w::button(ui, label.to_owned(), move || sure.set(true)).variant("danger").disabled(disabled);
    let (u, question, remove) = (ui.clone(), question.to_owned(), Rc::new(remove));
    let confirm = show(ui, sure, move || {
        let r = remove.clone();
        w::wrap(&u)
            .gap(unit * 2.0)
            .align(Align::Center)
            .child(w::text(&u, question.clone()))
            .child(w::button(&u, t("Remove"), move || {
                sure.set(false);
                r();
            }).variant("danger"))
            .child(w::button(&u, t("Cancel"), move || sure.set(false)).variant("quiet"))
    })
    .el();
    w::wrap(ui).gap(unit * 2.0).align(Align::Center).child(ask).child(confirm)
}

/// A block drawn with its live data, drawn again when that changes (and every second for
/// the kinds that count time).
fn block_el(ui: &Ui, fs: &Fs, block: Block, clock: Signal<u64>) -> El {
    let (rooms, members) = (fs.revs.rooms, fs.revs.members);
    let f1 = fs.clone();
    let snapshot_block = block.clone();
    let live = Memo::new(move || {
        rooms.get();
        members.get();
        f1.with(|m| Live::of(m, &snapshot_block))
    });
    // Countdowns and scripts follow the clock; a poll is drawn again when it closes and events
    // when one is over, not every second (that would drop what is half typed in them).
    let (kind, closes) = (block.kind.clone(), block.setting("closes").and_then(|c| c.parse::<u64>().ok()));
    let phase = Memo::new(move || match kind.as_str() {
        "countdown" => clock.get(),
        k if k.starts_with("script:") => clock.get(),
        "poll" => {
            clock.get();
            u64::from(closes.is_some_and(|c| now_secs() >= c))
        }
        "events" => {
            clock.get();
            let now = now_secs();
            live.with(|l| l.view.as_ref().map_or(0, |v| v.items.iter().filter(|i| field_value(&i.fields, "at").parse::<u64>().is_ok_and(|at| at > 0 && at < now)).count() as u64))
        }
        _ => 0,
    });
    let redraw = Signal::new(0u64);
    let holder = w::column(ui).fill_width().gap(ui.theme().spacing.unit * 2.0);
    let (h2, u2, f2) = (holder.clone(), ui.clone(), fs.clone());
    holder.bind(move || {
        let l = live.get();
        let now = phase.get();
        redraw.get();
        untrack(|| {
            h2.clear();
            let _ = h2.clone().child(kind_el(&u2, &f2, &block, &l, now, redraw));
        });
    })
}

fn kind_el(ui: &Ui, fs: &Fs, b: &Block, l: &Live, tick: u64, redraw: Signal<u64>) -> El {
    match b.kind.as_str() {
        "banner" => banner(ui, fs, b),
        "text" => text_block(ui, fs, b.setting("body").unwrap_or("")),
        "feed" => feed(ui, fs, b, l),
        "links" => links(ui, fs, b),
        "rooms" => rooms(ui, fs, b, l),
        "online" => online(ui, fs, b, l),
        "events" => events(ui, fs, b, l),
        "poll" => poll(ui, fs, b, l),
        "countdown" => countdown(ui, b),
        "gallery" => gallery(ui, fs, b),
        "faq" => faq(ui, b),
        "stats" => stats(ui, b, l),
        "feed-bot" => bot_data(ui, b, l),
        "built" => built(ui, fs, b, l),
        k if k.starts_with("script:") => script(ui, fs, b, l, tick, redraw),
        other => w::text(ui, tf!("This Home uses a widget this version does not have ({}).", other)).variant("muted"),
    }
}

/// The lines of a list setting, each split into its parts.
fn lines(v: &str) -> Vec<Vec<String>> {
    v.lines().filter(|l| !l.trim().is_empty()).map(|l| l.split('|').map(|p| p.trim().to_owned()).collect()).collect()
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A day and time in the person's time zone: `2026-11-19 18:30`.
fn date_time(unix: u64) -> String {
    let local = unix as i64 + crate::model::local_utc_offset_secs();
    let days = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    // Days since 1970 to a date (Howard Hinnant's civil_from_days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// `2026-11-19 18:30` (the person's time zone) as seconds since 1970.
fn parse_date_time(s: &str) -> Option<u64> {
    let (date, time) = s.trim().split_once(' ').unwrap_or((s.trim(), "00:00"));
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut tm = time.trim().split(':').map(|x| x.parse::<i64>().ok());
    let (h, min) = (tm.next()??, tm.next().flatten().unwrap_or(0));
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || !(0..24).contains(&h) || !(0..60).contains(&min) {
        return None;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + min * 60 - crate::model::local_utc_offset_secs()).ok()
}

/// A link or button target's words for a screen reader and a tooltip.
fn target_button(ui: &Ui, fs: &Fs, label: &str, target: &str, variant: &'static str) -> El {
    let (f, to) = (fs.clone(), target.to_owned());
    let b = w::button(ui, label.to_owned(), move || go(&f, &to)).variant(variant);
    if target.starts_with("https://") {
        w::tooltip(&b, target.to_owned());
    }
    b
}

fn banner(ui: &Ui, fs: &Fs, b: &Block) -> El {
    let unit = ui.theme().spacing.unit;
    let mut card = w::card(ui).fill_width().gap(unit * 2.0).padding(Insets::all(unit * 6.0));
    if let Some(c) = b.setting("colour").filter(|c| !c.is_empty()).and_then(|c| remedy_ui::core::Color::from_hex(c).ok()) {
        card = card.style(StylePatch::default().background(c));
    }
    let title = b.setting("title").unwrap_or("");
    if !title.is_empty() {
        card = card.child(w::heading(ui, 2, title.to_owned()));
    }
    let sub = b.setting("subtitle").unwrap_or("");
    if !sub.is_empty() {
        card = card.child(w::text(ui, sub.to_owned()).variant("muted"));
    }
    card = card.child(picture(ui, fs, b.setting("image").unwrap_or(""), title));
    let buttons = lines(b.setting("buttons").unwrap_or(""));
    if !buttons.is_empty() {
        let mut row = w::wrap(ui).gap(unit * 2.0);
        for (i, parts) in buttons.iter().enumerate() {
            if let [label, target] = parts.as_slice() {
                row = row.child(target_button(ui, fs, label, target, if i == 0 { "primary" } else { "quiet" }));
            }
        }
        card = card.child(row);
    }
    card.semantics(Semantics::new(Role::Group).label(if title.is_empty() { t("Banner").to_owned() } else { title.to_owned() }))
}

/// A picture setting. A web picture opens in the browser (after the link check); pictures
/// the host keeps (`asset:`) have no way to this device yet, and say so.
fn picture(ui: &Ui, fs: &Fs, src: &str, what: &str) -> El {
    if src.starts_with("https://") {
        let (f, url) = (fs.clone(), src.to_owned());
        let label = if what.is_empty() { t("Open the picture").to_owned() } else { tf!("Open the picture: {}", what) };
        let l = w::link(ui, label, move || crate::views::chat::open_link_as(&f, &url, Some("")));
        w::tooltip(&l, src.to_owned());
        l
    } else if src.starts_with("asset:") {
        w::text(ui, t("This picture is kept by the host; this version cannot show it yet.")).variant("muted")
    } else {
        w::spacer(ui).height(0.0)
    }
}

/// Home's rich text: the chat Markdown with headings and lists. Room and page links go
/// there; web links are checked and asked about first.
fn text_block(ui: &Ui, fs: &Fs, body: &str) -> El {
    let unit = ui.theme().spacing.unit;
    let look = rich::Look::of(&ui.theme());
    let mut col = w::column(ui).fill_width().gap(unit * 2.0);
    for block in markdown::blocks(body) {
        let el = match block {
            MdBlock::Heading(level, text) => w::heading(ui, level.clamp(2, 4), markdown::plain(&text)),
            MdBlock::Para(text) => para(ui, fs, &text, &look, None),
            MdBlock::Bullet(text) => para(ui, fs, &text, &look, Some("•".to_owned())),
            MdBlock::Numbered(n, text) => para(ui, fs, &text, &look, Some(format!("{n}."))),
            MdBlock::Code(text) => w::card(ui).fill_width().padding(Insets::all(unit * 3.0)).child(w::text(ui, text).variant("code").selectable(true)),
            MdBlock::Note(text) => w::card(ui).fill_width().variant("accent").padding(Insets::all(unit * 3.0)).child(para(ui, fs, &text, &look, None)),
        };
        col = col.child(el);
    }
    col
}

fn para(ui: &Ui, fs: &Fs, text: &str, look: &rich::Look, marker: Option<String>) -> El {
    let unit = ui.theme().spacing.unit;
    let (rt, targets) = rich::paragraph(text, true, look, &[]);
    let f = fs.clone();
    let hints = targets.clone();
    let words = ui.el("paragraph").text(rt).selectable(true).grow(1.0).on_link(move |id| match targets.get(id as usize) {
        Some(Target::Web(url)) => crate::views::chat::open_link(&f, url),
        Some(Target::Named(url, label)) => crate::views::chat::open_link_as(&f, url, Some(label)),
        Some(Target::Page(p)) => go(&f, p),
        _ => {}
    });
    for (n, link) in words.link_elements().into_iter().enumerate() {
        if let Some(Target::Web(url) | Target::Named(url, _)) = hints.get(n) {
            w::tooltip(&link, url.clone());
        }
    }
    match marker {
        Some(m) => w::row(ui).fill_width().gap(unit * 2.0).align(Align::Start).child(w::text(ui, m).variant("muted").width(18.0)).child(words),
        None => words,
    }
}

fn field_value(fields: &[(String, String)], key: &str) -> String {
    fields.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default()
}

/// A post or event's reactions: the board's reactions, each a toggle of this member's.
fn item_reactions(ui: &Ui, fs: &Fs, block: u64, it: &ItemView) -> El {
    let shown: Vec<Reaction> = it.reactions.iter().map(|(e, n, mine)| Reaction { emoji: e.clone(), count: *n, mine: *mine }).collect();
    let mine: HashSet<String> = it.reactions.iter().filter(|r| r.2).map(|r| r.0.clone()).collect();
    let (f, item) = (fs.clone(), it.id);
    board::reactions(ui, Signal::new(shown), OFFERED.iter().map(|s| (*s).to_owned()).collect(), move |e| {
        act(&f, block, HomeAct::React { item, emoji: e.to_owned(), on: !mine.contains(e) });
    })
    .semantics(Semantics::new(Role::Group).label(t("Reactions").to_owned()))
}

/// A form folded behind a button: `fields` are (key, label, many lines); `send` gets the
/// filled ones.
fn post_form(ui: &Ui, open_label: &str, send_label: &str, fields: &[(&'static str, &'static str, bool)], send: impl Fn(Vec<(String, String)>) + 'static) -> El {
    let unit = ui.theme().spacing.unit;
    let open = Signal::new(false);
    let (u, fields, send_label) = (ui.clone(), fields.to_vec(), send_label.to_owned());
    let send = Rc::new(send);
    let form = show(ui, open, move || {
        let mut col = w::card(&u).fill_width().gap(unit * 2.0).padding(Insets::all(unit * 3.0));
        let mut inputs = Vec::new();
        for (key, label, many) in &fields {
            let f = if *many { w::text_area(&u, *label) } else { w::text_input(&u, *label) };
            let el = f.el().fill_width();
            col = col.child(if *many { el.height(96.0) } else { el });
            inputs.push((*key, f));
        }
        let s = send.clone();
        col.child(
            w::button(&u, send_label.clone(), move || {
                let filled: Vec<(String, String)> = inputs.iter().map(|(k, f)| ((*k).to_owned(), f.value().trim().to_owned())).filter(|(_, v)| !v.is_empty()).collect();
                s(filled);
                open.set(false);
            })
            .variant("primary"),
        )
    })
    .el();
    let toggle = w::toggle_button(ui, open_label.to_owned(), open);
    w::column(ui).fill_width().gap(unit * 2.0).child(toggle).child(form)
}

fn feed(ui: &Ui, fs: &Fs, b: &Block, l: &Live) -> El {
    let unit = ui.theme().spacing.unit;
    let block = b.id;
    let mut col = w::column(ui).fill_width().gap(unit * 3.0);
    let title = b.setting("title").unwrap_or("");
    if !title.is_empty() {
        col = col.child(w::heading(ui, 3, title.to_owned()));
    }
    if l.may_post && block != 0 {
        let f = fs.clone();
        col = col.child(post_form(ui, t("New post"), t("Post"), &[("title", t("Post title"), false), ("body", t("Post text"), true), ("tags", t("Tags"), false)], move |fields| {
            act(&f, block, HomeAct::Post { fields });
        }));
    }
    let reactions_on = b.setting("reactions") == Some("yes");
    let comments_on = b.setting("comments") == Some("yes");
    let items = l.view.as_ref().map(|v| v.items.clone()).unwrap_or_default();
    if items.is_empty() {
        col = col.child(w::text(ui, t("No posts yet.")).variant("muted"));
    }
    for it in &items {
        let title = field_value(&it.fields, "title");
        let mut card = w::card(ui).fill_width().gap(unit * 2.0).padding(Insets::all(unit * 3.0)).child(w::heading(ui, 4, title.clone()));
        card = card.child(w::text(ui, tf!("{}, {}", l.name_of(it.author), date_time(it.at))).variant("muted"));
        let body = field_value(&it.fields, "body");
        if !body.is_empty() {
            card = card.child(text_block(ui, fs, &body));
        }
        let image = field_value(&it.fields, "image");
        card = card.child(picture(ui, fs, &image, &title));
        let tags = field_value(&it.fields, "tags");
        if !tags.trim().is_empty() {
            let mut row = w::wrap(ui).gap(unit);
            for tag in tags.split([',', ' ']).filter(|s| !s.trim().is_empty()) {
                row = row.child(w::badge(ui, tag.trim().to_owned()));
            }
            card = card.child(row);
        }
        if reactions_on {
            card = card.child(item_reactions(ui, fs, block, it));
        }
        if comments_on {
            card = card.child(comments(ui, fs, block, it, &title, l));
        }
        col = col.child(card.semantics(Semantics::new(Role::Group).label(tf!("Post: {}", title))));
    }
    col
}

fn comments(ui: &Ui, fs: &Fs, block: u64, it: &ItemView, title: &str, l: &Live) -> El {
    let unit = ui.theme().spacing.unit;
    let mut col = w::column(ui).fill_width().gap(unit);
    let count = match it.comment_count {
        0 => t("No comments yet.").to_owned(),
        n => crate::lang::tn(u64::from(n), "{} comment", "{} comments"),
    };
    col = col.child(w::text(ui, count).variant("caption"));
    for c in &it.comments {
        col = col.child(w::text(ui, tf!("{}: {}", l.name_of(c.author), c.text)).selectable(true));
    }
    let field = w::text_input(ui, tf!("Comment on {}", title));
    let (f, fd, item) = (fs.clone(), field.clone(), it.id);
    let send = move || {
        let text = fd.value();
        if text.trim().is_empty() {
            return;
        }
        fd.set_value("");
        act(&f, block, HomeAct::Comment { item, text: text.trim().to_owned() });
    };
    let send = Rc::new(send);
    let s2 = send.clone();
    let field = field.on_submit(move || s2());
    col.child(w::row(ui).fill_width().gap(unit).align(Align::Center).child(field.el().grow(1.0)).child(w::button(ui, t("Send comment"), move || send())))
}

fn links(ui: &Ui, fs: &Fs, b: &Block) -> El {
    let unit = ui.theme().spacing.unit;
    let items = lines(b.setting("items").unwrap_or(""));
    let style = b.setting("style").unwrap_or("buttons");
    let mut out = if style == "list" { w::column(ui).gap(unit) } else { w::wrap(ui).gap(unit * 2.0) }.fill_width();
    if items.is_empty() {
        return w::text(ui, t("No links yet.")).variant("muted");
    }
    for parts in &items {
        let [label, target] = parts.as_slice() else { continue };
        let el = match style {
            "list" => {
                let (f, to) = (fs.clone(), target.clone());
                let l = w::link(ui, label.clone(), move || go(&f, &to));
                if target.starts_with("https://") {
                    w::tooltip(&l, target.clone());
                }
                l
            }
            "cards" => w::card(ui).padding(Insets::all(unit * 3.0)).child(target_button(ui, fs, label, target, "quiet")),
            _ => target_button(ui, fs, label, target, "quiet"),
        };
        out = out.child(el);
    }
    out.semantics(Semantics::new(Role::Group).label(t("Links").to_owned()))
}

/// A row anyone can press: named for screen readers, pressed by the keyboard too.
fn pressable(row: El, name: String, f: impl Fn() + 'static) -> El {
    row.variant("widget-action").focusable(true).on_click(f).semantics(Semantics::new(Role::Button).label(name).action(Action::Click))
}

fn rooms(ui: &Ui, fs: &Fs, b: &Block, l: &Live) -> El {
    let unit = ui.theme().spacing.unit;
    let chosen: Vec<u32> = lines(b.setting("rooms").unwrap_or("")).iter().filter_map(|p| p.first().and_then(|x| x.parse().ok())).collect();
    let voice_on = b.setting("voice") == Some("yes");
    let unread_on = b.setting("unread") == Some("yes");
    let list: Vec<&RoomRow> = if chosen.is_empty() { l.rooms.iter().collect() } else { chosen.iter().filter_map(|id| l.rooms.iter().find(|r| r.id == *id)).collect() };
    let mut col = w::column(ui).fill_width().gap(unit).child(w::heading(ui, 3, t("Nodes")));
    if list.is_empty() {
        col = col.child(w::text(ui, t("No nodes to show.")).variant("muted"));
    }
    for r in list {
        let mut row = w::row(ui).fill_width().gap(unit * 2.0).align(Align::Center).padding(Insets::symmetric(unit, unit * 2.0)).variant("voice-room");
        let kind = if r.voice { t("voice") } else { t("text") };
        row = row.child(w::text(ui, r.name.clone()).grow(1.0)).child(w::text(ui, kind.to_owned()).variant("muted"));
        let mut name = tf!("{}, {} node", r.name, kind);
        if r.voice && voice_on && !r.people.is_empty() {
            row = row.child(w::badge(ui, r.people.len().to_string()));
            name = tf!("{}, in voice: {}", name, r.people.join(", "));
        }
        if !r.voice && unread_on && r.unread > 0 {
            row = row.child(w::badge(ui, r.unread.to_string()));
            name = tf!("{}, {} unread", name, r.unread);
        }
        let (f, id) = (fs.clone(), r.id);
        let row = crate::stage::node_context(fs, pressable(row, name, move || open_room(&f, id)), id);
        let mut block = w::column(ui).fill_width().gap(unit * 0.5).child(row);
        if r.voice && voice_on && !r.people.is_empty() {
            block = block.child(w::text(ui, r.people.join(", ")).variant("small").padding(Insets::symmetric(0.0, unit * 4.0)));
        }
        col = col.child(block);
    }
    col
}

fn online(ui: &Ui, fs: &Fs, b: &Block, l: &Live) -> El {
    let unit = ui.theme().spacing.unit;
    let by_role = b.setting("by_role") == Some("yes");
    let max = b.setting("max").and_then(|m| m.parse::<usize>().ok()).unwrap_or(50);
    let mut col = w::column(ui).fill_width().gap(unit).child(w::heading(ui, 3, tf!("Online, {}", l.people.len())));
    let mut people: Vec<&OnlineMember> = l.people.iter().take(max).collect();
    if by_role {
        people.sort_by(|a, b| (a.role.as_str(), a.name.as_str()).cmp(&(b.role.as_str(), b.name.as_str())));
    }
    let mut group: Option<&str> = None;
    for p in people {
        if by_role && group != Some(p.role.as_str()) {
            group = Some(p.role.as_str());
            col = col.child(crate::views::caption(ui, if p.role.is_empty() { t("Members") } else { &p.role }));
        }
        let member = fs.with(|m| m.session_ref().map(|s| super::session::MemberView {
            leaf: p.leaf, name: p.name.clone(), fp: p.fingerprint.clone(), you: p.leaf == s.own_leaf,
            room: p.voice_node, actionable: false,
        }));
        if let Some(member) = member {
            col = col.child(super::session::member_row(ui, fs, &member));
        }
    }
    if l.people.len() > max {
        col = col.child(w::text(ui, tf!("and {} more", l.people.len() - max)).variant("muted"));
    }
    col
}

fn events(ui: &Ui, fs: &Fs, b: &Block, l: &Live) -> El {
    let unit = ui.theme().spacing.unit;
    let block = b.id;
    let mut col = w::column(ui).fill_width().gap(unit * 3.0);
    let title = b.setting("title").unwrap_or("");
    if !title.is_empty() {
        col = col.child(w::heading(ui, 3, title.to_owned()));
    }
    if l.may_post && block != 0 {
        let f = fs.clone();
        col = col.child(post_form(
            ui,
            t("New event"),
            t("Add event"),
            &[("title", t("Event title"), false), ("at", t("When (YYYY-MM-DD HH:MM, your time)"), false), ("where", t("Where"), false), ("about", t("About"), true)],
            move |mut fields| {
                // An event needs its time (an empty field is left out of `fields`).
                let Some((at, secs)) = fields.iter_mut().find(|(k, _)| k == "at").and_then(|at| parse_date_time(&at.1).map(|s| (at, s))) else {
                    f.act(|m| m.error = Some(t("Give the time as YYYY-MM-DD HH:MM.").into()));
                    return;
                };
                at.1 = secs.to_string();
                act(&f, block, HomeAct::Post { fields });
            },
        ));
    }
    let mut items = l.view.as_ref().map(|v| v.items.clone()).unwrap_or_default();
    // Upcoming events go first, followed by recent past events and undated entries.
    let at_of = |i: &ItemView| field_value(&i.fields, "at").parse::<u64>().ok().filter(|at| *at > 0);
    let now = now_secs();
    items.sort_by_key(|i| match at_of(i) {
        Some(at) if at >= now => (0, at),
        Some(at) => (1, u64::MAX - at),
        None => (2, 0),
    });
    if items.is_empty() {
        col = col.child(w::text(ui, t("No events yet.")).variant("muted"));
    }
    let rsvp_on = b.setting("rsvp") == Some("yes");
    for it in &items {
        let name = field_value(&it.fields, "title");
        let mut card = w::card(ui).fill_width().gap(unit * 2.0).padding(Insets::all(unit * 3.0)).child(w::heading(ui, 4, name.clone()));
        let when = match at_of(it) {
            Some(at) if at < now => tf!("{}, over", date_time(at)),
            Some(at) => date_time(at),
            None => t("No time set.").to_owned(),
        };
        card = card.child(w::text(ui, when).variant("muted"));
        let place = field_value(&it.fields, "where");
        if !place.is_empty() {
            card = card.child(w::text(ui, place));
        }
        let about = field_value(&it.fields, "about");
        if !about.is_empty() {
            card = card.child(text_block(ui, fs, &about));
        }
        if rsvp_on {
            let mut row = w::wrap(ui).gap(unit);
            for (i, (answer, word)) in [(Rsvp::Yes, t("Going")), (Rsvp::Maybe, t("Maybe")), (Rsvp::No, t("Not going"))].into_iter().enumerate() {
                let n = it.rsvp[[0, 2, 1][i]];
                let mine = it.my_rsvp == Some(answer);
                let (f, item) = (fs.clone(), it.id);
                let label = tf!("{}, {}", word, n);
                let bt = w::button(ui, label.clone(), move || act(&f, block, HomeAct::Rsvp { item, answer: if mine { Rsvp::None } else { answer } }))
                    .variant(if mine { "primary" } else { "quiet" })
                    .semantics(Semantics::new(Role::Button).label(label).checked(mine).action(Action::Click));
                row = row.child(bt);
            }
            card = card.child(row);
        }
        col = col.child(card.semantics(Semantics::new(Role::Group).label(tf!("Event: {}", name))));
    }
    col
}

fn poll(ui: &Ui, fs: &Fs, b: &Block, l: &Live) -> El {
    let unit = ui.theme().spacing.unit;
    let block = b.id;
    let question = b.setting("question").unwrap_or("");
    let choices: Vec<String> = lines(b.setting("choices").unwrap_or("")).into_iter().filter_map(|p| p.into_iter().next()).collect();
    let multiple = b.setting("multiple") == Some("yes");
    let closed = b.setting("closes").and_then(|c| c.parse::<u64>().ok()).is_some_and(|c| now_secs() >= c);
    let view = l.view.clone().unwrap_or_default();
    let mut col = w::column(ui).fill_width().gap(unit * 2.0);
    if !question.is_empty() {
        col = col.child(w::heading(ui, 3, question.to_owned()));
    }
    let total: u32 = view.votes.iter().sum();
    for (i, choice) in choices.iter().enumerate() {
        let idx = u8::try_from(i).unwrap_or(u8::MAX);
        let mine = view.my_vote.contains(&idx);
        let label = match view.votes.get(i) {
            Some(n) => tf!("{}, {}", choice, crate::lang::tn(u64::from(*n), "{} vote", "{} votes")),
            None => choice.clone(),
        };
        let mut next: Vec<u8> = if multiple { view.my_vote.clone() } else { Vec::new() };
        if mine {
            next.retain(|c| *c != idx);
        } else {
            next.push(idx);
        }
        next.sort_unstable();
        let f = fs.clone();
        let bt = w::button(ui, label.clone(), move || act(&f, block, HomeAct::Vote { choices: next.clone() }))
            .variant(if mine { "primary" } else { "quiet" })
            .disabled(closed || block == 0)
            .semantics(Semantics::new(Role::Button).label(label.clone()).checked(mine).action(Action::Click));
        col = col.child(bt);
        if let Some(n) = view.votes.get(i) {
            let share = if total == 0 { 0.0 } else { *n as f32 / total as f32 };
            col = col.child(w::progress(ui, tf!("{}: share of votes", choice), Signal::new(Some(share))).fill_width());
        }
    }
    let footer = match (view.voters, closed) {
        (n, true) => tf!("Closed. {} voted.", n),
        (n, false) => crate::lang::tn(u64::from(n), "{} person voted.", "{} people voted."),
    };
    col = col.child(w::text(ui, footer).variant("muted"));
    if view.votes.is_empty() && !closed {
        let when = match b.setting("results") {
            Some("after_close") => t("Results show when the poll closes."),
            _ => t("Results show once you vote."),
        };
        col = col.child(w::text(ui, when).variant("muted"));
    }
    col.semantics(Semantics::new(Role::Group).label(if question.is_empty() { t("Poll").to_owned() } else { tf!("Poll: {}", question) }))
}

fn countdown(ui: &Ui, b: &Block) -> El {
    let unit = ui.theme().spacing.unit;
    let mut col = w::column(ui).fill_width().gap(unit * 2.0);
    let title = b.setting("title").unwrap_or("");
    if !title.is_empty() {
        col = col.child(w::heading(ui, 3, title.to_owned()));
    }
    let Some(until) = b.setting("until").and_then(|u| u.parse::<u64>().ok()) else {
        return col.child(w::text(ui, t("No time set.")).variant("muted"));
    };
    let now = now_secs();
    let text = if now >= until {
        b.setting("done").unwrap_or("").to_owned()
    } else {
        let left = until - now;
        let (d, h, m, s) = (left / 86_400, left % 86_400 / 3600, left % 3600 / 60, left % 60);
        if d > 0 {
            tf!("{}, {} h {} min {} s", crate::lang::tn(d, "{} day", "{} days"), h, m, s)
        } else {
            tf!("{} h {} min {} s", h, m, s)
        }
    };
    col.child(w::heading(ui, 2, text)).child(w::text(ui, date_time(until)).variant("muted"))
}

fn gallery(ui: &Ui, fs: &Fs, b: &Block) -> El {
    let unit = ui.theme().spacing.unit;
    let items = lines(b.setting("images").unwrap_or(""));
    if items.is_empty() {
        return w::text(ui, t("No pictures yet.")).variant("muted");
    }
    let mut row = w::wrap(ui).fill_width().gap(unit * 3.0);
    for parts in &items {
        let [src, caption] = parts.as_slice() else { continue };
        let card = w::card(ui).gap(unit).padding(Insets::all(unit * 3.0)).child(picture(ui, fs, src, caption));
        let card = if caption.is_empty() { card } else { card.child(w::text(ui, caption.clone())) };
        row = row.child(card);
    }
    row.semantics(Semantics::new(Role::Group).label(t("Gallery").to_owned()))
}

fn faq(ui: &Ui, b: &Block) -> El {
    let unit = ui.theme().spacing.unit;
    let items = lines(b.setting("items").unwrap_or(""));
    if items.is_empty() {
        return w::text(ui, t("No questions yet.")).variant("muted");
    }
    let mut col = w::column(ui).fill_width().gap(unit);
    for parts in &items {
        let [q, a] = parts.as_slice() else { continue };
        let open = Signal::new(false);
        let q2 = q.clone();
        let button = w::button(ui, q.clone(), move || open.update(|o| *o = !*o)).variant("quiet").semantics(move || {
            Semantics::new(Role::Button).label(q2.clone()).expanded(open.get()).action(Action::Click)
        });
        let (u, a) = (ui.clone(), a.clone());
        let answer = show(ui, open, move || w::text(&u, a.clone()).selectable(true).padding(Insets::symmetric(0.0, unit * 3.0))).el();
        col = col.child(button).child(answer);
    }
    col
}

/// A number's value: the member count, who is online, or a published value.
fn stat_value(v: &str, l: &Live) -> String {
    match v {
        "members" => l.members.to_string(),
        "online" => l.online.to_string(),
        other => match other.strip_prefix("data:").and_then(|k| l.value(k)) {
            Some(x) => x.to_owned(),
            None => t("not published").to_owned(),
        },
    }
}

fn stats(ui: &Ui, b: &Block, l: &Live) -> El {
    let unit = ui.theme().spacing.unit;
    let items = lines(b.setting("items").unwrap_or(""));
    if items.is_empty() {
        return w::text(ui, t("No numbers yet.")).variant("muted");
    }
    let mut row = w::wrap(ui).fill_width().gap(unit * 3.0);
    for parts in &items {
        let [label, value] = parts.as_slice() else { continue };
        let v = stat_value(value, l);
        row = row.child(
            w::card(ui)
                .gap(unit)
                .padding(Insets::all(unit * 3.0))
                .child(w::heading(ui, 2, v.clone()))
                .child(w::text(ui, label.clone()).variant("muted"))
                .semantics(Semantics::new(Role::Group).label(tf!("{}: {}", label, v))),
        );
    }
    row
}

fn bot_data(ui: &Ui, b: &Block, l: &Live) -> El {
    let unit = ui.theme().spacing.unit;
    let key = b.setting("key").unwrap_or("").to_owned();
    let mut col = w::column(ui).fill_width().gap(unit);
    let prefix = format!("{key}.");
    let mine: Vec<&(String, String)> = l.values.iter().filter(|(k, _)| *k == key || k.starts_with(&prefix)).collect();
    if key.is_empty() || mine.is_empty() {
        return col.child(w::text(ui, tf!("Nothing published under {} yet.", key)).variant("muted"));
    }
    match b.setting("style").unwrap_or("values") {
        "list" => {
            for line in l.value(&key).unwrap_or("").lines().filter(|x| !x.trim().is_empty()) {
                col = col.child(w::text(ui, tf!("• {}", line.trim())));
            }
        }
        "table" => {
            for line in l.value(&key).unwrap_or("").lines().filter(|x| !x.trim().is_empty()) {
                let mut row = w::row(ui).fill_width().gap(unit * 3.0);
                for cell in line.split('|') {
                    row = row.child(w::text(ui, cell.trim().to_owned()).grow(1.0));
                }
                col = col.child(row);
            }
        }
        _ => {
            for (k, v) in mine {
                let name = k.strip_prefix(&prefix).unwrap_or(k);
                col = col.child(w::row(ui).fill_width().gap(unit * 3.0).child(w::text(ui, name.to_owned()).variant("muted").grow(1.0)).child(w::text(ui, v.clone())));
            }
        }
    }
    col
}

/// A built widget: its outline filled with values, drawn as its element tree.
fn built(ui: &Ui, fs: &Fs, b: &Block, l: &Live) -> El {
    let outline = b.setting("outline").unwrap_or("");
    if outline.trim().is_empty() {
        return w::text(ui, t("This widget is empty.")).variant("muted");
    }
    let ctx = widget::Context { data: l.values.clone(), settings: b.config.clone(), members: l.members, online: l.online };
    match widget::Built::parse(outline).and_then(|bw| bw.eval(&ctx)) {
        Ok(e) => {
            let f = fs.clone();
            let on: OnPress = Rc::new(move |_: &str, a: &WAction| carry_out(&f, 0, a));
            element_el(ui, &e, &on)
        }
        Err(e) => w::text(ui, tf!("This widget stopped: {}", crate::lang::error(&e))).variant("error"),
    }
}

/// What a widget's button asks for. Asking the host's bots for fresh data has no way to
/// the host yet, and says so.
fn carry_out(fs: &Fs, _block: u64, a: &WAction) {
    match a {
        WAction::OpenRoom(id) => open_room(fs, *id),
        WAction::OpenPage(id) => go(fs, &format!("page:{id}")),
        WAction::OpenLink(url) => crate::views::chat::open_link_as(fs, url, Some("")),
        WAction::Request(_) | WAction::Click => {}
    }
}

/// What a custom widget's buttons call: with the button's id and its action.
pub(crate) type OnPress = Rc<dyn Fn(&str, &WAction)>;

/// A running custom widget, shared by the buttons drawn from its view.
type Running = Rc<RefCell<ScriptWidget>>;

fn gap_px(ui: &Ui, g: Gap) -> f32 {
    let unit = ui.theme().spacing.unit;
    match g {
        Gap::None => 0.0,
        Gap::Small => unit,
        Gap::Normal => unit * 2.0,
        Gap::Large => unit * 4.0,
    }
}

fn readable_widget_ink(ink: Color, text: Color, panel: Color, bg: Color) -> Color {
    for weight in [0.0, 0.25, 0.5, 0.75] {
        let candidate = ink.mix_oklab(text, weight);
        if candidate.contrast(panel).min(candidate.contrast(bg)) >= 4.5 {
            return candidate;
        }
    }
    text
}

/// A custom widget's element tree. Buttons call `on` with their id and action.
pub(crate) fn element_el(ui: &Ui, e: &Element, on: &OnPress) -> El {
    panel_element(ui, e, on, &|_, _, _| w::spacer(ui))
}

pub(crate) fn panel_element(ui: &Ui, e: &Element, on: &OnPress, native: &dyn Fn(freespeak_core::widget::NativeControl, &freespeak_core::widget::ControlProps, Vec<El>) -> El) -> El {
    let unit = ui.theme().spacing.unit;
    match e {
        Element::Native { kind, props, children } => native(*kind, props, children.iter().map(|x| panel_element(ui, x, on, native)).collect()),
        Element::Column { gap, children } => children.iter().fold(w::column(ui).fill_width().gap(gap_px(ui, *gap)), |c, x| c.child(panel_element(ui, x, on, native))),
        Element::Row { gap, children } => children.iter().fold(w::wrap(ui).gap(gap_px(ui, *gap)).align(Align::Center), |c, x| c.child(panel_element(ui, x, on, native))),
        Element::Grid { children, .. } => children.iter().fold(w::wrap(ui).fill_width().gap(unit * 2.0), |c, x| c.child(panel_element(ui, x, on, native))),
        Element::Text { text, size, colour, bold } => {
            let el = match size {
                Size::Title => w::heading(ui, 2, text.clone()),
                Size::Large => w::heading(ui, 3, text.clone()),
                Size::Small => w::text(ui, text.clone()).variant("small"),
                Size::Normal if *bold => w::text(ui, text.clone()).variant("strong"),
                Size::Normal => w::text(ui, text.clone()),
            };
            let c = ui.theme().colors;
            match colour {
                Colour::Text => el,
                Colour::Muted => el.variant("muted"),
                Colour::Accent => el.style(StylePatch::default().foreground(readable_widget_ink(c.accent, c.text, c.panel, c.bg))),
                Colour::Good => el.style(StylePatch::default().foreground(readable_widget_ink(c.ok, c.text, c.panel, c.bg))),
                Colour::Warn => el.variant("warn"),
                Colour::Bad => el.variant("error"),
            }
        }
        Element::Image { src, alt } => {
            if src.starts_with("https://") {
                let (on, url) = (on.clone(), src.clone());
                let label = if alt.is_empty() { t("Open the picture").to_owned() } else { tf!("Open the picture: {}", alt) };
                w::link(ui, label, move || on("", &WAction::OpenLink(url.clone())))
            } else {
                w::text(ui, if alt.is_empty() { t("A picture kept by the host").to_owned() } else { alt.clone() }).variant("muted")
            }
        }
        Element::Button { id, label, action } => {
            let (on2, id2, a2) = (on.clone(), id.clone(), action.clone());
            let b = w::button(ui, label.clone(), move || on2(&id2, &a2));
            match action {
                WAction::Request(_) => {
                    let b = b.disabled(true);
                    w::tooltip(&b, t("Asking the host's bots for fresh data is not available in this version."));
                    b
                }
                WAction::OpenLink(url) => {
                    w::tooltip(&b, url.clone());
                    b
                }
                _ => b,
            }
        }
        Element::Progress { value } => w::progress(ui, t("Progress"), Signal::new(Some(value.clamp(0.0, 1.0)))).fill_width(),
        Element::Badge { text, colour } => {
            let el = w::badge(ui, text.clone()).layout(|l| l.align_self = Some(Align::Start));
            let colours = ui.theme().colors;
            let hue = match colour {
                Colour::Accent => colours.accent,
                Colour::Good => colours.ok,
                Colour::Warn => colours.warn,
                Colour::Bad => colours.danger,
                Colour::Muted => colours.muted,
                Colour::Text => return el,
            };
            let fill = colours.panel.mix_oklab(hue, 0.24);
            let ink = readable_widget_ink(hue, colours.text, fill, colours.bg);
            el.style(StylePatch::default().background(fill).foreground(ink))
        }
        Element::Divider => w::divider(ui, false),
        Element::Spacer => w::spacer(ui).height(unit * 2.0),
    }
}

/// Running widgets belong to the session's Home. Block IDs are only unique within a hub.
#[derive(Default)]
pub(crate) struct ScriptCache {
    widgets: HashMap<u64, Started>,
}

struct Started {
    source: String,
    widget: Running,
    memory: usize,
    seen: Instant,
    last_tick: u64,
}

/// Memory all running custom widgets may use between them, so a Home full of them cannot take the device's.
const ALL_WIDGETS_MEMORY: usize = 128 << 20;
/// Least memory a widget starts with; past that the Home has too many.
const LEAST_WIDGET_MEMORY: usize = 1 << 20;
/// A widget not drawn for this long is off screen (another Home, a removed block): let it go.
const UNSEEN: Duration = Duration::from_secs(60);

/// The memory a new widget may use, given what the running ones may.
fn allot(running: impl Iterator<Item = usize>) -> Option<usize> {
    let left = ALL_WIDGETS_MEMORY.saturating_sub(running.sum());
    let m = left.min(WidgetLimits::default().memory);
    (m >= LEAST_WIDGET_MEMORY).then_some(m)
}

impl ScriptCache {
    /// Reuse the widget while its source matches, and tick at most once per clock step.
    fn running(&mut self, block: u64, source: &str, tick: u64) -> Result<(Running, bool), String> {
        let now = Instant::now();
        self.widgets.retain(|_, entry| now.duration_since(entry.seen) < UNSEEN);
        if let Some(entry) = self.widgets.get_mut(&block).filter(|entry| entry.source == source) {
            entry.seen = now;
            let due = tick > 0 && entry.last_tick != tick;
            entry.last_tick = tick;
            return Ok((entry.widget.clone(), due));
        }
        self.widgets.remove(&block);
        let memory = allot(self.widgets.values().map(|entry| entry.memory))
            .ok_or_else(|| t("this Home's custom widgets use all the memory they may").to_string())?;
        let widget = ScriptWidget::load(source, WidgetLimits { memory, ..WidgetLimits::default() })
            .map_err(|e| crate::lang::error(&e))?;
        let widget = Rc::new(RefCell::new(widget));
        self.widgets.insert(block, Started { source: source.to_owned(), widget: widget.clone(), memory, seen: now, last_tick: tick });
        Ok((widget, tick > 0))
    }
}

/// A custom widget, run on this device in its sandbox: its view, its buttons, and its
/// tick (at most once a second, when `tick` moves). A press draws it again (`redraw`).
fn script(ui: &Ui, fs: &Fs, b: &Block, l: &Live, tick: u64, redraw: Signal<u64>) -> El {
    let unit = ui.theme().spacing.unit;
    let id = b.kind.trim_start_matches("script:");
    let Some((_, source)) = l.scripts.iter().find(|(s, _)| s == id) else {
        return w::text(ui, t("This custom widget is not on this Home any more.")).variant("muted");
    };
    let ctx = WidgetContext { settings: b.config.clone(), data: l.values.clone(), members: l.members, online: l.people.len() as u32, now: now_secs() };
    let block = b.id;
    let stopped = |ui: &Ui, why: String| {
        let fs = fs.clone();
        w::column(ui)
            .gap(unit)
            .child(w::text(ui, tf!("This widget stopped: {}", why)).variant("error"))
            .child(w::button(ui, t("Start again"), move || {
                fs.with(|m| home::read(m, |_, h| h.widgets.borrow_mut().widgets.remove(&block)));
                redraw.update(|v| *v += 1);
            }))
    };
    let running = fs.with(|m| home::read(m, |_, h| h.widgets.borrow_mut().running(block, source, tick)));
    let (widget, due) = match running {
        Some(Ok(running)) => running,
        Some(Err(why)) => return stopped(ui, why),
        None => return w::spacer(ui),
    };
    if due {
        if let Err(e) = widget.borrow_mut().tick(&ctx) {
            return stopped(ui, crate::lang::error(&e));
        }
    }
    let shown = widget.borrow_mut().view(&ctx);
    match shown {
        Ok(e) => {
            let (f, wd, cx) = (fs.clone(), widget.clone(), ctx.clone());
            let on: OnPress = Rc::new(move |id: &str, a: &WAction| match a {
                WAction::Click => {
                    let r = wd.borrow_mut().click(&cx, id);
                    match r {
                        Ok(reqs) => requests(&f, block, reqs),
                        Err(e) => {
                            let why = crate::lang::error(&e);
                            f.act(move |m| m.error = Some(why));
                        }
                    }
                    redraw.update(|v| *v += 1);
                }
                other => carry_out(&f, block, other),
            });
            let content = element_el(ui, &e, &on);
            library::starter_frame(ui, source, &e, content, tick)
        }
        Err(e) => stopped(ui, crate::lang::error(&e)),
    }
}

/// Carries out what a custom widget asked for in response to a button press.
fn requests(fs: &Fs, block: u64, reqs: Vec<Request>) {
    for r in reqs {
        match r {
            Request::OpenRoom(id) => open_room(fs, id),
            Request::OpenPage(id) => go(fs, &format!("page:{id}")),
            Request::OpenLink(url) => crate::views::chat::open_link_as(fs, &url, Some("")),
            Request::React { item, emoji } => act(fs, block, HomeAct::React { item, emoji, on: true }),
            Request::Vote(choices) => act(fs, block, HomeAct::Vote { choices }),
            Request::Data(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_widgets_keep_state_only_in_their_own_home() {
        const SOURCE: &str = "local n = 0; return { on_click = function() n = n + 1 end, view = function() return ui.text { tostring(n) } end }";
        let mut first_home = ScriptCache::default();
        let mut second_home = ScriptCache::default();
        let ctx = WidgetContext::default();
        let (first, due) = first_home.running(1, SOURCE, 1).unwrap();
        assert!(due);
        first.borrow_mut().click(&ctx, "count").unwrap();
        let (same, due) = first_home.running(1, SOURCE, 1).unwrap();
        assert!(!due);
        let (other, due) = second_home.running(1, SOURCE, 1).unwrap();
        assert!(due);
        assert!(matches!(same.borrow_mut().view(&ctx).unwrap(), Element::Text { text, .. } if text == "1"));
        assert!(matches!(other.borrow_mut().view(&ctx).unwrap(), Element::Text { text, .. } if text == "0"));
    }

    #[test]
    fn custom_widgets_share_one_memory_budget() {
        let full = WidgetLimits::default().memory;
        assert_eq!(allot(std::iter::empty()), Some(full));
        // The last one gets what is left; past the budget a Home's widgets are refused.
        assert_eq!(allot(std::iter::repeat_n(full, 31).chain([full / 2])), Some(full / 2));
        assert_eq!(allot(std::iter::repeat_n(full, ALL_WIDGETS_MEMORY / full)), None);
    }
}
