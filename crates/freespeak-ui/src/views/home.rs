//! Home: who you are on this device, your friends, the spaces you host and the ones you
//! joined, each as a card with Open (or Rejoin) and a menu; and the dialogs for joining,
//! adding a friend, renaming, removing, the friend invite and a friend's safety number.

mod feed_views;
mod collections;
mod name_dialog;

use freespeak_core::friend;
use freespeak_core::roster::{self, FriendRecord, Roster, SpaceRecord};
use freespeak_core::settings::HomeFeedKind;
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::{untrack, Memo, Signal};
use remedy_ui::widgets::{self as w, MenuItem};
use remedy_ui::{show, El, Ui};

use crate::fs::{Fs, Overlay};
use crate::lang::{self, t};
use crate::logic::{self, FirstStep};
use crate::model::{dirty, FirstRunState, HomeModal, Model, Screen};
use crate::tf;
use crate::views::{avatar, caption, narrow_dialog};

/// A card on Home, as the list compares it.
#[derive(Clone, Debug, PartialEq)]
enum Card {
    Friend(FriendRecord, bool),
    Space(SpaceRecord, bool, bool),
}

impl Card {
    fn key(&self) -> [u8; 16] {
        match self {
            Card::Friend(f, _) => f.id,
            Card::Space(s, _, _) => s.id,
        }
    }
}

/// Home.
pub fn screen(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let settings_rev = fs.revs.settings;
    let fs1 = fs.clone();
    let me = w::text(ui, move || {
        settings_rev.get();
        tf!("Signed in on this device as  {}", fs1.with(|m| m.settings.display_name.clone()))
    })
    .variant("muted");
    let title = w::column(ui).grow(1.0).gap(unit).child(w::heading(ui, 1, t("Home"))).child(me);
    let (f2, f3, f4) = (fs.clone(), fs.clone(), fs.clone());
    let customize = Signal::new(false);
    let actions = w::wrap(ui)
        .gap(unit * 2.0)
        .child(w::toggle_button(ui, t("Customize Home"), customize))
        .child(feed_views::picker(ui, fs))
        .child(w::button(ui, t("Add friend"), move || f2.act(Model::start_friend_offer)).variant("quiet"))
        .child(w::button(ui, t("Join with invite"), move || f3.act(|m| m.open_paste(false))).variant("quiet"))
        .child(w::button(ui, t("Host a hub"), move || f4.act(host_setup)).variant("primary"));
    let head = w::wrap(ui).fill_width().gap(unit * 3.0).align(Align::Center).child(title).child(actions);

    let (u, f) = (ui.clone(), fs.clone());
    let options = show(ui, customize, move || {
        w::column(&u).fill_width().gap(unit * 3.0).child(feed_editor(&u, &f)).child(customization(&u, &f))
    }).el();
    let body = feed(ui, fs);
    let page = w::column(ui)
        .fill_width()
        .gap(unit * 4.0)
        .padding(Insets::symmetric(unit * 5.0, unit * 6.0))
        .layout(|l| {
            l.max_width = Length::Px(720.0 + 2.0 * 24.0);
            l.min_width = Length::Px(0.0);
        })
        .child(head)
        .child(options)
        .child(body);

    // Home shrinks to the window beside the rail (a phone's width included); what does not
    // fit scrolls rather than running past the window's edge.
    let zero = |l: &mut remedy_ui::layout::LayoutStyle| {
        l.min_width = Length::Px(0.0);
        l.min_height = Length::Px(0.0);
    };
    let f = fs.clone();
    let wallpaper = Memo::new(move || {
        settings_rev.get();
        f.with(|m| {
            if m.settings.stronger_contrast {
                String::new()
            } else {
                m.settings.home_wallpaper.clone()
            }
        })
    });
    let layer = ui.el("home_wallpaper").pass_through().layout(|l| {
        l.position = remedy_ui::layout::Position::Absolute;
        l.inset = Insets::all(0.0);
    });
    let (el, u) = (layer.clone(), ui.clone());
    let layer = layer.bind(move || {
        let path = wallpaper.get();
        el.clear();
        if !path.is_empty() {
            let image = remedy_ui::image::image(&u, remedy_ui::image::Source::File(path.into()), "", remedy_ui::image::Fit::Cover);
            let _ = el.clone().child(image.fill_width().grow(1.0).pass_through()
                .style(remedy_ui::style::StylePatch::new().opacity(0.24)));
        }
    });
    let f = fs.clone();
    let music = Memo::new(move || {
        settings_rev.get();
        f.with(|m| (m.settings.home_music && m.settings.sounds && m.settings.sound_volume > 0)
            .then(|| (m.settings.speaker_device.clone(), m.settings.sound_volume)))
    });
    let layer = layer.bind(move || {
        if let Some((speaker, volume)) = music.get() {
            let stop = crate::sounds::home_music(speaker, volume);
            remedy_ui::reactive::on_cleanup(move || stop.store(true, std::sync::atomic::Ordering::Relaxed));
        }
    });
    w::column(ui).grow(1.0).fill_width().layout(zero)
        .layout(|l| l.position = remedy_ui::layout::Position::Relative)
        .child(layer).child(w::scroll(ui).grow(1.0).fill_width().layout(zero).child(page))
}

fn customization(ui: &Ui, fs: &Fs) -> El {
    let (choose, clear, drop_target) = (fs.clone(), fs.clone(), fs.clone());
    let pick = w::button(ui, t("Choose background image"), move || {
        let mut dialog = remedy_ui::host::FileDialog::default();
        dialog.title = t("Choose background image").into();
        dialog.filters = vec![(t("Picture").into(), ["png", "jpg", "jpeg", "webp"].map(String::from).to_vec())];
        super::path_prompt::ask_path(&choose, dialog, set_wallpaper, |_| {});
    });
    let rev = fs.revs.settings;
    let f = fs.clone();
    let reset = w::button(ui, t("Remove background image"), move || clear.act(|m| m.change_settings(|s| s.home_wallpaper.clear())))
        .disabled(move || { rev.get(); f.with(|m| m.settings.home_wallpaper.is_empty()) });
    let music = crate::settings::setting(fs, |s| s.home_music, |s, v| s.home_music = v);
    w::card(ui).fill_width().padding(Insets::all(ui.theme().spacing.unit * 3.0))
        .child(w::wrap(ui).gap(ui.theme().spacing.unit * 2.0).child(pick).child(reset))
        .child(w::switch(ui, t("Play theme music on Home"), music))
        .child(w::text(ui, t("Drop a picture here to use it as your background.")).variant("muted"))
        .on_drop(|d, _| if d.data.files.len() == 1 { remedy_ui::host::DropEffect::Copy } else { remedy_ui::host::DropEffect::None },
            move |d, _, _| { if let [path] = d.data.files.as_slice() { set_wallpaper(&drop_target, path.clone()); } })
}

fn set_wallpaper(fs: &Fs, path: std::path::PathBuf) {
    let supported = path.extension().and_then(|ext| ext.to_str())
        .is_some_and(|ext| ["png", "jpg", "jpeg", "webp"].iter().any(|kind| ext.eq_ignore_ascii_case(kind)));
    fs.act(move |m| {
        if supported && path.is_file() {
            m.change_settings(|s| s.home_wallpaper = path.to_string_lossy().into_owned());
        } else {
            m.error = Some(t("Choose a PNG, JPEG or WebP image.").into());
        }
    });
}

/// Host a space: the first run's host step, with the listen address.
fn host_setup(m: &mut Model) {
    if m.editing_host_dir != m.data_dir {
        if let Err(e) = m.load_host_settings(m.data_dir.clone()) { m.error = Some(crate::lang::error(&e)); return; }
    }
    m.screen = Screen::FirstRun(FirstRunState {
        step: FirstStep::Host,
        name_draft: m.settings.display_name.clone(),
        invite_draft: String::new(),
        bind: if m.host_settings.bind.trim().is_empty() { logic::bind_default() } else { m.host_settings.bind.clone() },
        friends: m.host_settings.relay_here,
    });
}

fn feed_name(kind: HomeFeedKind) -> &'static str {
    match kind {
        HomeFeedKind::Online => t("Online now"),
        HomeFeedKind::Friends => t("Friends"),
        HomeFeedKind::Hosted => t("Hubs you host"),
        HomeFeedKind::Joined => t("Hubs you've joined"),
        HomeFeedKind::Favorites => t("Favorites"),
        HomeFeedKind::Unread => t("Unread conversations"),
        HomeFeedKind::Collections => t("Collections"),
    }
}

fn feed(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let (f, rev) = (fs.clone(), fs.revs.home);
    let data = Memo::new(move || {
        rev.get();
        f.with(|m| {
            let friends: Vec<_> = m.roster.visible_friends().into_iter().map(|f| {
                Card::Friend(f.clone(), !f.blocked && m.online.get(&f.id).copied().unwrap_or(false))
            }).collect();
            let hosted: Vec<_> = m.roster.hosted().into_iter().map(|s| {
                Card::Space(s.clone(), true, m.bg_hosts.contains_key(&s.id) || m.online.get(&s.id).copied().unwrap_or(false))
            }).collect();
            let joined: Vec<_> = m.roster.joined().into_iter().map(|s| {
                Card::Space(s.clone(), false, m.online.get(&s.id).copied().unwrap_or(false))
            }).collect();
            let all = || friends.iter().chain(&hosted).chain(&joined);
            let online = all().filter(|c| matches!(c, Card::Friend(_, true) | Card::Space(_, _, true))).cloned().collect();
            let favorites = all().filter(|c| !matches!(c, Card::Friend(f, _) if f.blocked) && m.navigation.is_favorite(&c.key())).cloned().collect();
            let unread = all().filter(|c| match c {
                Card::Friend(f, _) => !f.blocked && f.unread > 0,
                Card::Space(s, _, _) => m.navigation.has_unread_hub(&s.id),
            }).cloned().collect();
            [online, friends, hosted, joined, favorites, unread]
        })
    });
    let enabled: Signal<Vec<HomeFeedKind>> = Signal::new(Vec::new());
    let (f, settings) = (fs.clone(), fs.revs.settings);
    let _ = remedy_ui::reactive::Effect::new(move || {
        settings.get();
        enabled.set_if_changed(f.with(|m| m.settings.home_feed.iter().filter(|s| s.visible).map(|s| s.kind).collect()));
    });
    let order = w::column(ui).fill_width().gap(unit * 4.0);
    let (u, f) = (ui.clone(), fs.clone());
    w::for_each(&order, enabled, |kind| *kind, move |kind| feed_section(&u, &f, *kind, data));
    let u = ui.clone();
    let empty = show(ui, move || enabled.with(Vec::is_empty), move || {
        w::text(&u, t("Use Customize Home to show feed sections.")).variant("muted")
    }).el();
    w::column(ui).fill_width().gap(unit * 3.0).child(order).child(empty)
}

fn feed_section(ui: &Ui, fs: &Fs, kind: HomeFeedKind, data: Memo<[Vec<Card>; 6]>) -> El {
    let index = match kind {
        HomeFeedKind::Online => 0,
        HomeFeedKind::Friends => 1,
        HomeFeedKind::Hosted => 2,
        HomeFeedKind::Joined => 3,
        HomeFeedKind::Favorites => 4,
        HomeFeedKind::Unread => 5,
        HomeFeedKind::Collections => return collections::section(ui, fs, data),
    };
    let unit = ui.theme().spacing.unit;
    let cards = Memo::new(move || data.with(|v| v[index].clone()));
    let name = feed_name(kind);
    let mut header = w::row(ui).fill_width().align(Align::Center).child(caption(ui, name).grow(1.0));
    if kind == HomeFeedKind::Friends {
        let (u, f) = (ui.clone(), fs.clone());
        header = header.child(show(ui, move || !cards.with(Vec::is_empty), move || {
            let f = f.clone();
            w::link(&u, t("Have a friend invite?"), move || f.act(|m| m.open_paste(true)))
        }).el());
    }
    let list = w::column(ui).fill_width().gap(unit * 2.0);
    let (u, f, out) = (ui.clone(), fs.clone(), list.clone());
    let list = list.bind(move || {
        let cards = cards.get();
        untrack(|| {
            out.clear();
            for entry in &cards {
                let _ = out.clone().child(card(&u, &f, entry));
            }
            if cards.is_empty() {
                let empty = match kind {
                    HomeFeedKind::Friends => empty_card(&u, &f, 0,
                        t("No friends yet. Add a friend to start a private conversation."),
                        t("Private 1:1 messages, paired with a one-time invite. No account, no directory.")),
                    HomeFeedKind::Hosted => empty_card(&u, &f, 1, t("You are not hosting a hub yet."),
                        t("Hubs that run on this computer. People join with an invite you share.")),
                    HomeFeedKind::Joined => empty_card(&u, &f, 2, t("You have not joined a hub yet."),
                        t("Hubs someone else invited you to. Rejoin with one click.")),
                    HomeFeedKind::Online => w::text(&u, t("Nobody is online right now.")).variant("muted"),
                    HomeFeedKind::Favorites => w::text(&u, t("No favorites yet.")).variant("muted"),
                    HomeFeedKind::Unread => w::text(&u, t("You are caught up.")).variant("muted"),
                    HomeFeedKind::Collections => return,
                };
                let _ = out.clone().child(empty);
            }
        });
    });
    w::column(ui).fill_width().gap(unit * 2.0).child(header).child(list)
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(name))
}

#[derive(Clone, Copy)]
struct FeedDrag(HomeFeedKind);

fn move_feed(fs: &Fs, source: HomeFeedKind, index: usize) {
    fs.act_on(0, |m| m.change_settings(|s| {
        if let Some(from) = s.home_feed.iter().position(|section| section.kind == source) {
            let section = s.home_feed.remove(from);
            s.home_feed.insert(index.min(s.home_feed.len()), section);
        }
    }));
}

fn feed_editor(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let (f, rev) = (fs.clone(), fs.revs.settings);
    let order = Memo::new(move || {
        rev.get();
        f.with(|m| m.settings.home_feed.iter().map(|s| s.kind).collect::<Vec<_>>())
    });
    let rows = w::column(ui).fill_width().gap(unit);
    let (u, f, out) = (ui.clone(), fs.clone(), rows.clone());
    let rows = rows.bind(move || {
        let order = order.get();
        untrack(|| {
            out.clear();
            for (index, &kind) in order.iter().enumerate() {
                let name = feed_name(kind);
                let visible = crate::settings::setting(&f,
                    move |s| s.home_feed.iter().any(|section| section.kind == kind && section.visible),
                    move |s, value| {
                        if let Some(section) = s.home_feed.iter_mut().find(|section| section.kind == kind) {
                            section.visible = value;
                        }
                    });
                let (up, down, drop) = (f.clone(), f.clone(), f.clone());
                let grip = w::icon(&u, w::Icon::Menu, 16.0)
                    .cursor(remedy_ui::input::Cursor::Grab);
                w::tooltip(&grip, t("Move section"));
                let row = w::wrap(&u).fill_width().align(Align::Center).gap(unit)
                    .child(grip)
                    .child(w::switch(&u, name, visible).grow(1.0))
                    .child(w::icon_button(&u, w::Icon::ChevronUp, tf!("Move {} up", name), move || move_feed(&up, kind, index.saturating_sub(1)))
                        .disabled(index == 0).variant("quiet"))
                    .child(w::icon_button(&u, w::Icon::ChevronDown, tf!("Move {} down", name), move || move_feed(&down, kind, index + 1))
                        .disabled(index + 1 == order.len()).variant("quiet"))
                    .draggable(move || Some(remedy_ui::view::Drag::new(Default::default()).with_local(FeedDrag(kind))
                        .allow(&[remedy_ui::host::DropEffect::Move])), |_| {})
                    .keyboard_alternative(|| format!("{} / {}", t("Move up"), t("Move down")))
                    .on_drop(move |drag, _| {
                        if drag.local::<FeedDrag>().is_some_and(|source| source.0 != kind) {
                            remedy_ui::host::DropEffect::Move
                        } else {
                            remedy_ui::host::DropEffect::None
                        }
                    }, move |drag, _, _| {
                        if let Some(source) = drag.local::<FeedDrag>().filter(|source| source.0 != kind) {
                            move_feed(&drop, source.0, index);
                        }
                    });
                let _ = out.clone().child(row);
            }
        });
    });
    let reset = fs.clone();
    w::card(ui).fill_width().gap(unit * 2.0).padding(Insets::all(unit * 3.0))
        .child(w::heading(ui, 2, t("Feed sections")))
        .child(collections::create_button(ui, fs))
        .child(rows)
        .child(w::button(ui, t("Restore default feed"), move || {
            reset.act_on(0, |m| m.change_settings(|s| s.home_feed = HomeFeedKind::default_feed()));
        }).variant("quiet"))
}

/// The card shown when a group is empty, with the button that fills it.
fn empty_card(ui: &Ui, fs: &Fs, group: usize, title: &'static str, hint: &'static str) -> El {
    let unit = ui.theme().spacing.unit;
    let (f1, f2) = (fs.clone(), fs.clone());
    let buttons = match group {
        0 => w::wrap(ui)
            .gap(unit * 2.0)
            .child(w::button(ui, t("Add friend"), move || f1.act(Model::start_friend_offer)).variant("quiet"))
            .child(w::button(ui, t("Have a friend invite?"), move || f2.act(|m| m.open_paste(true))).variant("quiet")),
        1 => w::wrap(ui).child(w::button(ui, t("Host a hub"), move || f1.act(host_setup)).variant("quiet")),
        _ => w::wrap(ui).child(w::button(ui, t("Join with invite"), move || f1.act(|m| m.open_paste(false))).variant("quiet")),
    };
    w::card(ui)
        .fill_width()
        .gap(unit)
        .padding(Insets::symmetric(unit * 3.0, unit * 4.0))
        .variant("empty")
        .child(w::text(ui, title).variant("strong"))
        .child(w::text(ui, hint).variant("muted"))
        .child(buttons)
}

/// A friend's or a space's card.
fn card(ui: &Ui, fs: &Fs, c: &Card) -> El {
    let unit = ui.theme().spacing.unit;
    let (name, fp, online, line2, open_label, can_open) = match c {
        Card::Friend(f, online) => {
            let state = if f.blocked {
                t("Blocked")
            } else if *online {
                t("Online")
            } else {
                t("Offline")
            };
            let fp = if f.peer_fingerprint.is_empty() { "pending".to_owned() } else { f.peer_fingerprint.clone() };
            (
                f.name.clone(),
                fp,
                *online,
                {
                    let activity = format!("{state}  {}", activity(f.last_activity));
                    if !f.blocked && f.unread > 0 { format!("{activity} · {}", tf!("{} unread", f.unread)) } else { activity }
                },
                t("Message"),
                !f.blocked && !f.peer_fingerprint.is_empty(),
            )
        }
        Card::Space(s, hosted, online) => {
            let fp = if s.fingerprint.is_empty() { "space".to_owned() } else { s.fingerprint.clone() };
            let state = if *online { t("Online") } else { t("Offline") };
            (
                s.name.clone(),
                fp,
                *online,
                format!(
                    "{state}  {}  \u{00b7}  {}",
                    lang::tn(u64::from(s.member_count), "{} member", "{} members"),
                    activity(s.last_activity)
                ),
                if *hosted { t("Open") } else { t("Rejoin") },
                true,
            )
        }
    };
    let pic = avatar(ui, fs, &fp, &name, 40.0).variant(if online { "avatar-online" } else { "avatar" });
    let mut title = w::row(ui).gap(unit * 2.0).align(Align::Center).child(w::text(ui, name.clone()).variant("strong"));
    if let Card::Friend(f, _) = c {
        if f.unread > 0 {
            title = title.child(w::badge(ui, f.unread.to_string()));
        }
        if f.blocked {
            title = title.child(w::text(ui, t("Blocked")).variant("error"));
        }
    }
    // The dot keeps its size beside a status that wraps.
    let dot = ui.el("presence").width(8.0).height(8.0).layout(|l| l.shrink = 0.0).variant(if online { "online" } else { "offline" });
    let status = w::row(ui).gap(unit * 2.0).align(Align::Center).child(dot).child(w::text(ui, line2).variant("muted"));
    let words = w::column(ui).grow(1.0).gap(unit).child(title).child(status);
    let f1 = fs.clone();
    let c1 = c.clone();
    let open = w::button(ui, open_label, move || {
        let c1 = c1.clone();
        f1.act(move |m| match c1 {
            Card::Friend(f, _) => m.open_friend_dm(f.id),
            Card::Space(s, _, _) => m.open_space(s.id),
        });
    })
    .variant("primary")
    .disabled(!can_open);
    let menu = w::menu_button(ui, t("More"), menu_items(fs, c));
    w::tooltip(&menu, t("More"));
    // Who or what, and its buttons; on a narrow window the buttons go below rather than
    // squeezing the name and status into a sliver.
    let who = w::row(ui)
        .gap(unit * 3.0)
        .align(Align::Center)
        .grow(1.0)
        .layout(|l| l.min_width = remedy_ui::layout::Length::Px(unit * 50.0))
        .child(pic.layout(|l| l.shrink = 0.0))
        .child(words);
    let buttons = w::row(ui).gap(unit * 2.0).align(Align::Center).child(open).child(menu);
    let card = w::card(ui)
        .fill_width()
        .padding(Insets::symmetric(unit * 3.0, unit * 4.0))
        .child(w::wrap(ui).fill_width().gap(unit * 3.0).align(Align::Center).child(who).child(buttons));
    let (f, c) = (fs.clone(), c.clone());
    w::context_menu(&card, move || place_menu(&f, &c))
}

pub(super) fn friend_menu(fs: &Fs, id: [u8; 16]) -> Vec<MenuItem> {
    fs.with(|m| m.roster.friend(&id).cloned())
        .map(|friend| place_menu(fs, &Card::Friend(friend, false)))
        .unwrap_or_default()
}

pub(super) fn hub_menu(fs: &Fs, id: [u8; 16]) -> Vec<MenuItem> {
    let Some(space) = fs.with(|m| m.roster.space(&id).cloned()) else { return Vec::new() };
    let hosted = space.role == roster::SpaceRole::Host;
    place_menu(fs, &Card::Space(space, hosted, false))
}

fn place_menu(fs: &Fs, card: &Card) -> Vec<MenuItem> {
    let mut items = menu_items(fs, card);
    let name = match card {
        Card::Space(space, _, _) => &space.name,
        Card::Friend(friend, _) if !friend.blocked => &friend.name,
        _ => return items,
    };
    items.insert(0, super::navigation::favorite_menu_item(fs, card.key(), name));
    items
}

/// The card menu: rename, safety number, block, remove for a friend; rename, host
/// settings, stop hosting or leave for a space.
fn menu_items(fs: &Fs, c: &Card) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if !matches!(c, Card::Friend(friend, _) if friend.blocked) {
        items.push(collections::place_item(fs, c.key()));
    }
    match c {
        Card::Friend(f, _) => {
            let (id, name) = (f.id, f.name.clone());
            let f1 = fs.clone();
            items.push(MenuItem::new(t("Rename"), move || {
                let name = name.clone();
                f1.act(move |m| m.home_modal = HomeModal::Rename { id, is_friend: true, draft: name });
            }));
            let f2 = fs.clone();
            items.push(MenuItem::new(t("Safety number"), move || f2.act(move |m| m.home_modal = HomeModal::FriendSafety { id })));
            let f3 = fs.clone();
            if f.blocked {
                items.push(MenuItem::new(t("Unblock"), move || {
                    f3.act(move |m| {
                        let _ = friend::unblock(&m.data_dir, &id);
                        if let Ok(r) = Roster::load(&m.data_dir) {
                            m.roster = r;
                        }
                    });
                }));
            } else {
                items.push(MenuItem::new(t("Block"), move || {
                    f3.act(move |m| {
                        let _ = friend::block(&m.data_dir, &id);
                        if let Some(h) = m.bg_hosts.remove(&id) {
                            h.shutdown();
                        }
                        if let Ok(r) = Roster::load(&m.data_dir) {
                            m.roster = r;
                        }
                    });
                }));
            }
            let f4 = fs.clone();
            items.push(
                MenuItem::new(t("Remove"), move || {
                    f4.act(move |m| m.home_modal = HomeModal::ConfirmRemove { id, is_friend: true, is_hosted: false });
                })
                .danger(),
            );
        }
        Card::Space(s, hosted, _) => {
            let (id, name, hosted) = (s.id, s.name.clone(), *hosted);
            let f1 = fs.clone();
            items.push(MenuItem::new(t("Rename"), move || {
                let name = name.clone();
                f1.act(move |m| m.home_modal = HomeModal::Rename { id, is_friend: false, draft: name });
            }));
            if fs.with(|m| m.session_ref().is_some_and(|s| s.roster_id == Some(id) && !s.is_dm)
                && super::session::side_view(m).is_some_and(|v| v.can_create)) {
                let f = fs.clone();
                items.push(MenuItem::new(t("Add a node"), move || f.act(|m| m.home_modal = HomeModal::CreateNode { id })));
            }
            if fs.with(|m| crate::themes::personal_theme_hub(m).is_some_and(|(hub, _)| hub == id)) {
                let f = fs.clone();
                items.push(MenuItem::new(t("Theme for this hub"), move || {
                    if f.with(|m| crate::themes::personal_theme_hub(m).is_some_and(|(hub, _)| hub == id)) {
                        crate::stage::open_theme_picker(&f);
                    }
                }));
            }
            let f = fs.clone();
            items.push(MenuItem::new(t("Hub settings"), move || f.overlay.set(Overlay::HubSettings(id))));
            let f3 = fs.clone();
            items.push(
                MenuItem::new(if hosted { t("Stop hosting") } else { t("Leave") }, move || {
                    f3.act(move |m| m.home_modal = HomeModal::ConfirmRemove { id, is_friend: false, is_hosted: hosted });
                })
                .danger(),
            );
        }
    }
    items
}

/// The dialog over Home, as the model says.
pub fn modals(ui: &Ui, fs: &Fs) -> El {
    let rev = fs.revs.home;
    let screen_rev = fs.revs.screen;
    let fs1 = fs.clone();
    let which = Memo::new(move || {
        rev.get();
        screen_rev.get();
        fs1.with(|m| m.home_modal.clone())
    });
    let holder = ui.el("home_modals");
    let (u, f) = (ui.clone(), fs.clone());
    holder.bind(move || {
        let modal = which.get();
        // The dialog is on the window's overlay, not inside Home: it closes when the model
        // changes it and also when Home goes away (joining a space replaces Home before the
        // model's next change reaches this), or it would stay over the space.
        if let Some(shown) = remedy_ui::reactive::untrack(|| open_modal(&u, &f, &modal)) {
            remedy_ui::reactive::on_cleanup(move || shown.close());
        }
    })
}

/// "Share invite": the system's share sheet (mail, messages, another app) with the invite
/// and a line on where to paste it. A friend invite when `friend`, a hub invite otherwise.
pub fn share_invite_button(ui: &Ui, fs: &Fs, token: &str, friend: bool) -> El {
    let (fs, token) = (fs.clone(), token.to_owned());
    w::button(ui, t("Share invite"), move || share_invite(&fs, &token, friend)).variant("quiet")
}

pub(super) fn share_invite(fs: &Fs, token: &str, friend: bool) {
    let Some(app) = fs.app() else { return };
    let how = if friend {
        t("Add me as a friend on FreeSpeak: open FreeSpeak, press Have a friend invite? and paste this whole invite.")
    } else {
        t("Join my hub on FreeSpeak: open FreeSpeak, press Join with invite and paste this whole invite.")
    };
    let options = remedy_ui::host::ShareOptions::new().title(t("FreeSpeak invite")).text(format!("{how}\n\n{token}"));
    let f = fs.clone();
    app.share(None, options, move |outcome| {
        if let remedy_ui::host::ShareOutcome::Unsupported(why) = outcome {
            f.act(move |m| m.error = Some(crate::tf!("Sharing is not available here: {}", why)));
        }
    });
}

fn close(fs: &Fs) {
    fs.act(|m| m.home_modal = HomeModal::None);
}

fn open_modal(ui: &Ui, fs: &Fs, modal: &HomeModal) -> Option<w::Modal> {
    let unit = ui.theme().spacing.unit;
    let buttons = |primary: El, cancel: El| w::row(ui).gap(unit * 2.0).child(primary).child(cancel);
    let (title, content): (String, El) = match modal.clone() {
        HomeModal::None => return None,
        HomeModal::CreateNode { id } => {
            let (f, rooms, screen) = (fs.clone(), fs.revs.rooms, fs.revs.screen);
            let view = Memo::new(move || {
                rooms.get();
                screen.get();
                f.with(|m| super::session::side_view(m).filter(|v| v.can_create && m.session_ref().is_some_and(|s| s.roster_id == Some(id))))
            });
            let cancel = fs.clone();
            let body = w::column(ui).width(320.0).layout(narrow_dialog)
                .child(super::session::add_room(ui, fs, view))
                .child(w::button(ui, t("Cancel"), move || close(&cancel)));
            let f = fs.clone();
            let body = body.bind(move || {
                if view.get().is_none() {
                    remedy_ui::reactive::untrack(|| close(&f));
                }
            });
            (t("Add a node").into(), body)
        }
        HomeModal::Join | HomeModal::PasteFriend => {
            let space = *modal == HomeModal::Join;
            let field = w::text_area(ui, if space { t("Paste a hub invite.") } else { t("Paste a freespeak-friend: invite.") });
            field.set_value(&fs.with(|m| m.home_draft.clone()));
            let field = field.placeholder(if space { "freespeak-invite:…" } else { "freespeak-friend:…" });
            let (f1, f2, fld) = (fs.clone(), fs.clone(), field.clone());
            let go = w::button(ui, if space { t("Join") } else { t("Add friend") }, move || {
                let token = fld.value();
                f1.act(move |m| {
                    m.home_modal = HomeModal::None;
                    m.home_draft = token.clone();
                    if space {
                        m.start_join();
                    } else {
                        m.accept_friend_token(token);
                    }
                });
            })
            .variant("primary");
            let cancel = w::button(ui, t("Cancel"), move || {
                f2.act(|m| {
                    m.home_draft.clear();
                    m.home_modal = HomeModal::None;
                });
            })
            .variant("quiet");
            let body = w::column(ui)
                .gap(unit * 2.0)
                .width(420.0).layout(narrow_dialog)
                .child(w::text(ui, if space { t("Paste a hub invite.") } else { t("Paste a freespeak-friend: invite.") }).variant("muted"))
                .child(field.el().fill_width().height(96.0))
                .child(w::text(ui, t("Or type the ten words another device shows, on the same Wi-Fi.")).variant("muted"))
                .child(buttons(go, cancel));
            (if space { t("Join a hub") } else { t("Add a friend") }.to_owned(), body)
        }
        HomeModal::FriendInvite { token, .. } => {
            let (f1, f2, tok) = (fs.clone(), fs.clone(), token.clone());
            let copy = w::button(ui, t("Copy invite"), move || {
                let tok = tok.clone();
                f1.act(move |m| {
                    m.copy_text = Some(tok);
                    m.status = Some(t("Friend invite copied.").into());
                });
            })
            .variant("primary");
            let done = w::button(ui, t("Done"), move || close(&f2)).variant("quiet");
            let send = share_invite_button(ui, fs, &token, true);
            let share = crate::views::pair::share(ui, fs, &token);
            let shown = w::text(ui, token).variant("code").selectable(true);
            let body = w::column(ui)
                .gap(unit * 3.0)
                .width(420.0).layout(narrow_dialog)
                .child(w::text(ui, t("Share this one-time invite in person, as a link, or as the text of a QR code. It exchanges identity keys. It never contains conversation keys.")).variant("muted"))
                .child(share)
                .child(shown)
                .child(w::row(ui).gap(unit * 2.0).child(copy).child(send).child(done));
            (t("Friend invite").to_owned(), body)
        }
        HomeModal::Rename { id, is_friend, draft } => {
            let field = w::text_input(ui, t("Name"));
            field.set_value(&draft);
            let (f1, f2, fld) = (fs.clone(), fs.clone(), field.clone());
            let save = move || {
                let name = fld.value();
                f1.act(move |m| {
                    if is_friend {
                        let _ = friend::rename(&m.data_dir, &id, &name);
                    } else if m.roster.rename_space(&id, &name).is_ok() {
                        let _ = m.roster.save(&m.data_dir);
                    }
                    if let Ok(r) = Roster::load(&m.data_dir) {
                        m.roster = r;
                    }
                    m.home_modal = HomeModal::None;
                });
            };
            let save = std::rc::Rc::new(save);
            let s2 = save.clone();
            let field = field.on_submit(move || s2());
            let ok = w::button(ui, t("Save"), move || save()).variant("primary");
            let cancel = w::button(ui, t("Cancel"), move || close(&f2)).variant("quiet");
            let body = w::column(ui)
                .gap(unit * 2.0)
                .width(320.0).layout(narrow_dialog)
                .child(w::text(ui, t("This name stays on this device.")).variant("muted"))
                .child(field.el().fill_width())
                .child(buttons(ok, cancel));
            (t("Rename").to_owned(), body)
        }
        HomeModal::ConfirmRemove { id, is_friend, is_hosted } => {
            let title = if is_friend {
                t("Remove this friend?")
            } else if is_hosted {
                t("Stop hosting this hub?")
            } else {
                t("Leave this hub?")
            };
            let (f1, f2) = (fs.clone(), fs.clone());
            let yes = w::button(ui, t("Remove"), move || {
                f1.act(move |m| {
                    if m.session_ref().is_some_and(|s| s.roster_id == Some(id)) {
                        m.leave_session();
                    }
                    if let Some(h) = m.bg_hosts.remove(&id) {
                        h.shutdown();
                    }
                    if is_friend {
                        let _ = friend::remove(&m.data_dir, &id);
                    } else if let Some(rec) = m.roster.remove_space(&id) {
                        let _ = m.roster.save(&m.data_dir);
                        let _ = roster::remove_data_dir(&m.data_dir, &rec.dir(&m.data_dir));
                    }
                    if let Ok(r) = Roster::load(&m.data_dir) {
                        m.roster = r;
                    }
                    m.home_modal = HomeModal::None;
                });
            })
            .variant("danger");
            let no = w::button(ui, t("Cancel"), move || close(&f2)).variant("quiet");
            let body = w::column(ui)
                .gap(unit * 3.0)
                .width(360.0).layout(narrow_dialog)
                .child(w::text(ui, t("This only changes what is stored on this device. It does not notify a server — there is no server.")).variant("muted"))
                .child(buttons(yes, no));
            (title.to_owned(), body)
        }
        HomeModal::EraseHistory { id } => {
            let (f1, f2) = (fs.clone(), fs.clone());
            let yes = w::button(ui, t("Erase and start"), move || f1.act(move |m| m.erase_history_and_start(id))).variant("danger");
            let no = w::button(ui, t("Not now"), move || close(&f2)).variant("quiet");
            let body = w::column(ui)
                .gap(unit * 3.0)
                .width(360.0)
                .layout(narrow_dialog)
                .child(w::text(ui, t("This version of FreeSpeak encrypts chat end to end. Before your hub can start, the chat history it kept from before must be erased from this PC. This cannot be undone. Copies already on members' devices stay there.")).variant("muted"))
                .child(buttons(yes, no));
            (t("Erase the old chat history?").to_owned(), body)
        }
        HomeModal::FriendSafety { id } => {
            let rec = fs.with(|m| m.roster.friend(&id).cloned());
            let mut body = w::column(ui).gap(unit * 2.0).width(440.0).layout(narrow_dialog).child(w::text(ui, t("Compare this out of band with your friend.")).variant("muted"));
            if let Some(r) = rec {
                let f1 = fs.clone();
                let number = r.safety_number.clone();
                body = body
                    .child(caption(ui, t("Peer fingerprint")))
                    .child(w::text(ui, r.peer_fingerprint.clone()).variant("code").selectable(true))
                    .child(caption(ui, t("Safety number")))
                    .child(w::text(ui, r.safety_number.clone()).variant("code").selectable(true))
                    .child(
                        w::button(ui, t("Copy safety number"), move || {
                            let n = number.clone();
                            f1.act(move |m| m.copy_text = Some(n));
                        })
                        .variant("quiet"),
                    );
            }
            let f2 = fs.clone();
            body = body.child(w::button(ui, t("Close"), move || close(&f2)).variant("quiet"));
            (t("Safety number").to_owned(), body)
        }
    };
    let f = fs.clone();
    // The modal names itself to screen readers only: its title is shown here, as the egui
    // window's title bar showed it.
    let content = w::column(ui).gap(unit * 2.0).child(w::heading(ui, 2, title.clone())).child(content);
    let m = w::modal(ui, title, content, true);
    let _ = m.body().on_removed(move || {
        // Escape closed it: the model forgets it too.
        let open = f.with(|m| m.home_modal != HomeModal::None);
        if open {
            f.act_on(dirty::HOME, |m| m.home_modal = HomeModal::None);
        }
    });
    Some(m)
}

/// When a friend or hub was last active, as a card says it.
fn activity(ts: u64) -> String {
    if ts == 0 {
        return t("No activity yet").to_owned();
    }
    let ago = roster::now_secs().saturating_sub(ts);
    if ago < 45 {
        t("Just now").to_owned()
    } else if ago < 90 {
        t("A minute ago").to_owned()
    } else if ago < 3600 {
        lang::tn(ago / 60, "{} minute ago", "{} minutes ago")
    } else if ago < 36 * 3600 {
        lang::tn(ago / 3600, "{} hour ago", "{} hours ago")
    } else {
        lang::tn(ago / 86400, "{} day ago", "{} days ago")
    }
}
