//! The rail: Home, a tile per space and per friend (with unread counts), and at its foot
//! the guide and Settings. On every screen except the first run's.

use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Justify};
use remedy_ui::reactive::{Memo, Signal};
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
const CLEAN_CLOSED_WIDTH: f32 = 30.0;

pub(crate) fn width(fs: &Fs) -> Memo<f32> {
    let collapsed = super::Sidebar::Navigation.collapsed(fs);
    let f = fs.clone();
    // Clean folds the rail to a sliver: just its expand chevron.
    Memo::new(move || match (collapsed.get(), crate::themes::clean::on_now(&f)) {
        (true, true) => CLEAN_CLOSED_WIDTH,
        (true, false) => CLOSED_WIDTH,
        _ => OPEN_WIDTH,
    })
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
    // A tile is built once per key, so the key holds what it shows: a new name or unread count rebuilds it.
    let _ = w::for_each(&list, items, |t| (t.place.clone(), t.name.clone(), t.unread), move |tile_| {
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
    let places = w::column(ui).gap(unit * 2.0).align(Align::Center)
        .child(home).child(line).child(list);
    let places = crate::settings::hide_when(places, move || first_run.get());
    let scroller = w::scroll(ui).grow(1.0).fill_width().variant("rail-scroll").child(places);
    let settings = tile(ui, crate::views::glyphs::glyph(ui, crate::views::glyphs::Glyph::Sliders, 20.0), || t("Settings").to_owned(), move || overlay.get() == Overlay::Settings, false, None, move || {
        overlay.update(|o| *o = if *o == Overlay::Settings { Overlay::None } else { Overlay::Settings });
    });
    let mascot = tile(ui, crate::nook::widget(ui, fs), || t("Visit the Nook").to_owned(),
        move || overlay.get() == Overlay::Nook, false, None,
        move || overlay.update(|o| *o = if *o == Overlay::Nook { Overlay::None } else { Overlay::Nook }));
    let foot = w::column(ui).gap(unit * 2.0).align(Align::Center)
        .child(w::column(ui).align(Align::Center).child(mascot).child(crate::nook::interaction::rail(ui, fs)))
        .child(more_menu(ui, fs)).child(settings);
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
        .on_click(move || super::Sidebar::toggle_rail(&f))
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

/// The rail's one menu, for the app as a whole: switching, catching up, help, plugin panels,
/// workspaces and the rail's side.
fn more_menu(ui: &Ui, fs: &Fs) -> El {
    let (f, u) = (fs.clone(), ui.clone());
    let anchor = ui.el("rail_more");
    let a2 = anchor.clone();
    let button = w::icon_button(ui, w::Icon::Menu, t("App menu"), move || {
        let overlay = f.overlay;
        let mut items = Vec::new();
        if !f.with(|m| matches!(m.screen, Screen::FirstRun(_))) {
            for (label, to, icon, keys) in [
                (t("Quick switcher"), Overlay::QuickSwitch, w::Icon::ListBullet, "Ctrl+K"),
                (t("Catch up"), Overlay::CatchUp, w::Icon::ListTask, "Ctrl+Shift+K"),
            ] {
                let f = f.clone();
                items.push(w::MenuItem::new(label, move || crate::views::navigation::toggle(&f, to)).icon(icon).shortcut(keys));
            }
        }
        items.push(w::MenuItem::new(t("Help"), move || overlay.set(Overlay::Help)).icon(w::Icon::Info).shortcut("F1"));
        let panels = f.with(|m| m.plugins.panels());
        if !panels.is_empty() {
            items.push(w::MenuItem::separator());
        }
        for (id, title) in panels {
            let f = f.clone();
            items.push(w::MenuItem::new(title, move || {
                let id = id.clone();
                f.act_on(crate::model::dirty::PLUGINS, move |m| m.plugins.open = Some(id));
                overlay.set(Overlay::Plugin);
            }).icon(w::Icon::Code));
        }
        items.push(w::MenuItem::separator());
        let layouts = super::workspaces::items(&f);
        if !layouts.is_empty() {
            items.push(w::MenuItem::submenu(t("Workspaces"), layouts).icon(w::Icon::Theater));
        }
        items.push(super::Sidebar::Navigation.move_item(&f));
        let _ = w::menu(&u, &a2, items);
    }).variant("quiet");
    anchor.child(button)
}
