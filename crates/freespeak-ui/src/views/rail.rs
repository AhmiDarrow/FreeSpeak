//! The rail: Home, a tile per space and per friend (with unread counts), and at its foot
//! the guide and Settings. On every screen except the first run's.

use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Justify};
use remedy_ui::reactive::{untrack, Memo, Signal};
use remedy_ui::style::States;
use remedy_ui::widgets::{self as w};
use remedy_ui::{El, Ui};

use crate::fs::{Fs, Overlay};
use crate::lang::t;
use crate::model::{Model, Screen};
use crate::tf;

/// What a rail tile leads to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Place {
    Space([u8; 16]),
    Friend([u8; 16]),
}

#[derive(Clone, Debug, PartialEq)]
struct Tile {
    place: Place,
    name: String,
    unread: u32,
}

const OPEN_WIDTH: f32 = 60.0;
const CLOSED_WIDTH: f32 = 36.0;

pub(crate) fn width(fs: &Fs) -> Memo<f32> {
    let collapsed = super::Sidebar::Navigation.collapsed(fs);
    Memo::new(move || if collapsed.get() { CLOSED_WIDTH } else { OPEN_WIDTH })
}

/// The rail.
pub fn rail(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let (home_rev, screen_rev) = (fs.revs.home, fs.revs.screen);
    let fs2 = fs.clone();
    let tiles = Memo::new(move || {
        home_rev.get();
        screen_rev.get();
        fs2.with(|m| {
            let mut v: Vec<Tile> =
                m.roster.spaces.iter().map(|s| Tile { place: Place::Space(s.id), name: s.name.clone(), unread: 0 }).collect();
            v.extend(m.roster.friends.iter().filter(|f| !f.blocked).map(|f| Tile {
                place: Place::Friend(f.id),
                name: f.name.clone(),
                unread: f.unread,
            }));
            v.sort_by_key(|tile| {
                let (friend, id) = match &tile.place {
                    Place::Space(id) => (false, id),
                    Place::Friend(id) => (true, id),
                };
                (friend, !m.navigation.is_favorite(id))
            });
            v
        })
    });
    let fs3 = fs.clone();
    let current = Memo::new(move || {
        screen_rev.get();
        fs3.with(|m| match &m.screen {
            Screen::Session(s) => s.roster_id,
            _ => None,
        })
    });
    let fs4 = fs.clone();
    let first_run = Memo::new(move || {
        screen_rev.get();
        fs4.with(|m| matches!(m.screen, Screen::FirstRun(_)))
    });
    let overlay = fs.overlay;
    let items: Signal<Vec<Tile>> = Signal::new(Vec::new());
    let _ = remedy_ui::reactive::Effect::new(move || items.set(tiles.get()));

    // Home, then a line, then the places.
    let fs5 = fs.clone();
    let home = tile(ui, crate::views::glyphs::home_mark(ui, 40.0), move || {
        if current.get().is_some() { t("Leave this hub and go home").to_owned() } else { t("Your hubs and friends").to_owned() }
    }, move || overlay.get() == Overlay::None && current.get().is_none() && !first_run.get(), false, None, move || {
        fs5.overlay.set(Overlay::None);
        fs5.act(Model::leave_session);
    });
    let list = w::column(ui).gap(unit * 2.0).align(Align::Center);
    let fs6 = fs.clone();
    let u = ui.clone();
    let _ = w::for_each(&list, items, |t| t.place.clone(), move |tile_| {
        let fs7 = fs6.clone();
        let place = tile_.place.clone();
        let name = tile_.name.clone();
        let unread = tile_.unread;
        let tip = if unread > 0 { tf!("{}, {} unread", name, unread) } else { name.clone() };
        let round = matches!(place, Place::Friend(_));
        let letters = match place {
            Place::Space(id) => super::hub_icon::mark(&u, &fs6, id, &name, 36.0),
            Place::Friend(_) => w::text(&u, crate::views::initials(&name)).variant("rail-letters"),
        };
        let here_place = place.clone();
        let place_menu = place.clone();
        let el = tile(&u, letters, move || tip.clone(), move || {
            let id = match &here_place {
                Place::Space(id) | Place::Friend(id) => *id,
            };
            overlay.get() == Overlay::None && current.get() == Some(id)
        }, round, (unread > 0).then_some(unread), move || {
            fs7.overlay.set(Overlay::None);
            let place = place.clone();
            fs7.act(move |m| {
                let here = match &m.screen {
                    Screen::Session(s) => s.roster_id,
                    _ => None,
                };
                match place {
                    Place::Space(id) if here != Some(id) => {
                        m.leave_session();
                        m.open_space(id);
                    }
                    Place::Friend(id) if here != Some(id) => {
                        m.leave_session();
                        m.open_friend_dm(id);
                    }
                    _ => {}
                }
            });
        });
        let f = fs6.clone();
        w::context_menu(&el, move || match place_menu {
            Place::Space(id) => super::home::hub_menu(&f, id),
            Place::Friend(id) => super::home::friend_menu(&f, id),
        })
    });
    let line = w::divider(ui, false).width(unit * 9.0);
    let f_jump = fs.clone();
    let jump = tile(ui, w::icon(ui, w::Icon::ListBullet, 20.0),
        || t("Quick switcher (Ctrl+K)").to_owned(),
        move || overlay.get() == Overlay::QuickSwitch, false, None,
        move || crate::views::navigation::toggle(&f_jump, Overlay::QuickSwitch));
    let f_catch = fs.clone();
    let catch_up = tile(ui, w::icon(ui, w::Icon::ListTask, 20.0),
        || t("Catch up (Ctrl+Shift+K)").to_owned(),
        move || overlay.get() == Overlay::CatchUp, false, None,
        move || crate::views::navigation::toggle(&f_catch, Overlay::CatchUp));
    let places = w::column(ui).gap(unit * 2.0).align(Align::Center)
        .child(home).child(jump).child(catch_up).child(line).child(list);
    let places = crate::settings::hide_when(places, move || first_run.get());
    let scroller = w::scroll(ui).grow(1.0).fill_width().variant("rail-scroll").child(places);
    let help = tile(ui, crate::views::glyphs::glyph(ui, crate::views::glyphs::Glyph::Help, 20.0), || t("Help and guide (F1)").to_owned(), move || overlay.get() == Overlay::Help, false, None, move || {
        overlay.update(|o| *o = if *o == Overlay::Help { Overlay::None } else { Overlay::Help });
    });
    let settings = tile(ui, crate::views::glyphs::glyph(ui, crate::views::glyphs::Glyph::Sliders, 20.0), || t("Settings").to_owned(), move || overlay.get() == Overlay::Settings, false, None, move || {
        overlay.update(|o| *o = if *o == Overlay::Settings { Overlay::None } else { Overlay::Settings });
    });
    // Finding messages, while in a hub.
    let find = tile(ui, w::icon(ui, w::Icon::Search, 20.0), || t("Find messages (Ctrl+F)").to_owned(), move || overlay.get() == Overlay::Find, false, None, move || {
        overlay.update(|o| *o = if *o == Overlay::Find { Overlay::None } else { Overlay::Find });
    });
    let (screen, f_find) = (fs.revs.screen, fs.clone());
    let find = crate::settings::hide_when(find, move || {
        screen.get();
        f_find.with(crate::model::Model::screen_kind) != 3
    });
    let (screen, f_nodes) = (fs.revs.screen, fs.clone());
    let detached = fs.nodes_detached;
    let drawer = fs.rooms_open;
    let nodes = tile(ui, w::icon(ui, w::Icon::External, 20.0),
        move || if detached.get() { t("Dock node sidebar") } else { t("Pop out node sidebar") }.to_owned(),
        move || detached.get(), false, None, move || {
            drawer.set_if_changed(false);
            detached.update(|v| *v = !*v);
        });
    let settings_rev = fs.revs.settings;
    let nodes = crate::settings::hide_when(nodes, move || {
        screen.get();
        settings_rev.get();
        !super::session::can_detach_nodes() || !f_nodes.with(|m| m.session_ref().is_some_and(|s| !s.is_dm)
            && (detached.get() || crate::themes::current(m).id != crate::themes::TRADITIONAL))
    });
    // A tile for each plugin panel.
    let panels = w::column(ui).gap(unit * 2.0).align(Align::Center);
    let (p2, u, f_pl, rev) = (panels.clone(), ui.clone(), fs.clone(), fs.revs.plugins);
    let panels = panels.bind(move || {
        rev.get();
        untrack(|| {
            p2.clear();
            for (id, title) in f_pl.with(|m| m.plugins.panels()) {
                let (f_a, id_a, f_b, id_b) = (f_pl.clone(), id.clone(), f_pl.clone(), id.clone());
                let active = move || overlay.get() == Overlay::Plugin && f_a.with(|m| m.plugins.open.as_deref() == Some(id_a.as_str()));
                let tip = title.clone();
                let el = tile(&u, w::icon(&u, w::Icon::Code, 20.0), move || tip.clone(), active, false, None, move || {
                    let (id, open) = (id_b.clone(), overlay.get_untracked().ok() == Some(Overlay::Plugin) && f_b.with(|m| m.plugins.open.as_deref() == Some(id_b.as_str())));
                    if open {
                        overlay.set(Overlay::None);
                    } else {
                        f_b.act_on(crate::model::dirty::PLUGINS, move |m| m.plugins.open = Some(id));
                        overlay.set(Overlay::Plugin);
                    }
                });
                let _ = p2.clone().child(el);
            }
        });
    });
    let mascot = tile(ui, crate::nook::widget(ui, fs), || t("Visit the Nook").to_owned(),
        move || overlay.get() == Overlay::Nook, false, None,
        move || overlay.update(|o| *o = if *o == Overlay::Nook { Overlay::None } else { Overlay::Nook }));
    let move_rail = super::Sidebar::Navigation.move_button(ui, fs);
    let workspaces = super::workspaces::rail_button(ui, fs);
    let foot = w::column(ui).gap(unit * 2.0).align(Align::Center)
        .child(w::column(ui).align(Align::Center).child(mascot).child(crate::nook::interaction::rail(ui, fs)))
        .child(panels).child(nodes).child(move_rail).child(workspaces).child(find).child(help).child(settings);
    let collapsed = super::Sidebar::Navigation.collapsed(fs);
    let at_end = super::Sidebar::Navigation.at_end(fs);
    let label = move || if collapsed.get() { t("Expand navigation rail") } else { t("Collapse navigation rail") }.to_owned();
    let f = fs.clone();
    let icon_size = ui.theme().type_scale.body + 3.0;
    let points_end = move || at_end.get() != collapsed.get();
    let toggle = ui.el("icon_button").variant("quiet")
        .align(Align::Center).justify(Justify::Center)
        .child(crate::settings::hide_when(w::icon(ui, w::Icon::ChevronLeft, icon_size), points_end))
        .child(crate::settings::hide_when(w::icon(ui, w::Icon::ChevronRight, icon_size), move || !points_end()))
        .on_click(move || f.act(|m| m.change_settings(|s| s.navigation_collapsed = !s.navigation_collapsed)))
        .semantics(move || Semantics::new(Role::Button).label(label()).expanded(!collapsed.get()).action(remedy_ui::a11y::Action::Click));
    w::tooltip(&toggle, label);

    let rail = w::column(ui)
        .layout(|l| l.shrink = 0.0)
        .padding(Insets::symmetric(unit * 3.0, 0.0))
        .gap(unit * 2.0)
        .align(Align::Center)
        .variant("rail")
        .semantics(Semantics::new(Role::Group).label(t("Places")))
        .child(toggle)
        .child(crate::settings::hide_when(scroller, move || collapsed.get()))
        .child(crate::settings::hide_when(foot, move || collapsed.get()));
    let target = rail.clone();
    let width = width(fs);
    rail.bind(move || { let _ = target.clone().width(width.get()); })
}

/// One rail tile: `mark` inside a 44 px square (round for friends), selected while
/// `active`, a count badge when `badge` is set, and `tip` on hover and for screen readers.
fn tile(
    ui: &Ui,
    mark: El,
    tip: impl Fn() -> String + 'static,
    active: impl Fn() -> bool + 'static,
    round: bool,
    badge: Option<u32>,
    on_press: impl Fn() + 'static,
) -> El {
    let tip = std::rc::Rc::new(tip);
    let t2 = tip.clone();
    let el = ui
        .el("rail_tile")
        .width(44.0)
        .height(44.0)
        .layout(|l| l.shrink = 0.0)
        .row()
        .align(Align::Center)
        .justify(Justify::Center)
        .variant(if round { "round" } else { "square" })
        .focusable(true)
        .child(mark)
        .on_click(on_press)
        .semantics(move || Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(t2()));
    let e2 = el.clone();
    let el = el.bind(move || {
        e2.state(States::SELECTED, active());
    });
    w::tooltip(&el, move || tip());
    match badge {
        Some(n) => {
            // On the tile's top corner, inside the rail: beside it, the rail would cut it off.
            let b = w::badge(ui, n.to_string()).variant("rail-badge").pass_through().layout(|l| {
                l.position = remedy_ui::layout::Position::Absolute;
                l.inset = Insets { top: 0.0, end: 0.0, start: remedy_ui::layout::AUTO, bottom: remedy_ui::layout::AUTO };
            });
            ui.el("rail_tile_wrap").width(44.0).height(44.0).layout(|l| {
                l.shrink = 0.0;
                l.position = remedy_ui::layout::Position::Relative;
            }).child(el).child(b)
        }
        None => el,
    }
}
