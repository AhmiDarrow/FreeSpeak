//! A session (a space or a friend's conversation): the strip on top (encryption, safety
//! number, connection, invite, voice stats), the rooms and members on the left with the
//! room form under them, the ring or the share stage, the chat, and the voice bar.

use std::collections::HashSet;
use std::time::Duration;

use freespeak_core::roles::{
    can_manage_role, can_moderate_target, ModOp, PERM_ASSIGN_ROLES, PERM_BAN, PERM_CREATE_ROOMS, PERM_KICK, PERM_MOVE,
    PERM_MUTE, PERM_VIEW,
};
use freespeak_core::rooms::{RoomKind, RoomOp, SpaceRoom as Room};
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::Insets;
use remedy_ui::host::DropEffect;
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::style::States;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::{self, Live, Model, ModCtx, Screen, SessionState};
use crate::tf;
use crate::views::{avatar, caption};

/// Runs `f` on the session, if there is one.
pub fn with_session<T: Default>(m: &Model, f: impl FnOnce(&SessionState) -> T) -> T {
    match &m.screen {
        Screen::Session(s) => f(s),
        _ => T::default(),
    }
}

/// Runs `f` on the session to change it, if there is one.
pub fn on_session(m: &mut Model, f: impl FnOnce(&mut SessionState, &mut Option<String>)) {
    if let Screen::Session(s) = &mut m.screen {
        let mut err = None;
        f(s, &mut err);
        if err.is_some() {
            m.error = err;
        }
    }
}

/// The session's screen.
pub fn screen(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let unit = ui.theme().spacing.unit;
    // Wide windows show the rooms and members beside the room; narrow ones (a phone) keep
    // them in a drawer the strip's Rooms button opens.
    let width = fs.width;
    let detached = fs.nodes_detached;
    let wide = move || width.get() >= 720.0;
    let collapsed = super::Sidebar::Nodes.collapsed(fs);
    let rail_width = super::rail::width(fs);
    let (u1, f1) = (ui.clone(), fs.clone());
    let side = show(ui, move || wide() && !detached.get() && !collapsed.get(), move || {
        // Home: its entry over the rooms (views/home_board.rs).
        let side = node_panel(&u1, &f1).layout(|l| l.shrink = 0.0);
        // 240 px, or 208 when the room beside the rail is under 720 px, as before.
        let s2 = side.clone();
        let side = side.bind(move || {
            let narrow = width.get() - rail_width.get() < 720.0;
            let _ = s2.clone().width(if narrow { 208.0 } else { 248.0 });
        });
        w::row(&u1).align(Align::Stretch).layout(|l| {
            l.height = Length::Percent(1.0);
            l.shrink = 0.0;
        }).child(side)
    })
    .el();
    let rooms_open = fs.rooms_open;
    let (u2, f2) = (ui.clone(), fs.clone());
    let right = super::Sidebar::Nodes.at_end(fs);
    let drawer = |edge, at_end| {
        let (u, f) = (u2.clone(), f2.clone());
        show(ui, move || !wide() && !detached.get() && right.get() == at_end, move || {
            remedy_ui::nav::drawer(&u, t("Nodes and people"), edge, rooms_open, node_panel(&u, &f).width(280.0))
        }).el()
    };
    let start = drawer(remedy_ui::nav::Edge::Start, false);
    let end = drawer(remedy_ui::nav::Edge::End, true);
    let (u, f, window) = (ui.clone(), fs.clone(), win.clone());
    let share_stage = crate::panels::only_inline(ui, fs, crate::panels::Panel::Share, move || {
        w::column(&u).fill_width().child(crate::views::share::panel(&u, &f)).child(crate::views::share::stage(&u, &f, &window))
    }).layout(|l| l.shrink = 0.0);
    let center = w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_width = Length::Px(0.0))
        // Home scrolls inside the window rather than growing the screen past it.
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(conversation_header(ui, fs))
        .child(crate::views::voice::ring_area(ui, fs))
        .child(share_stage)
        // Home (docs/design/home.md): the space opens on it, in the room's place.
        .child(crate::stage::chat(ui, fs).grow(1.0))
        .child(w::column(ui).fill_width().variant("voice-dock").child(crate::views::voice::bar(ui, fs)));
    let center = if crate::themes::clean::on(fs) { center.gap(unit * 2.0) } else { center };
    // The ring and the stage take their part of this column's height.
    let room = fs.room_height;
    let center = center.on_resize(move |s| {
        if (room.get_untracked().unwrap_or(0.0) - s.height).abs() > 0.5 {
            room.set(s.height);
        }
    });
    let main = center;
    // Files dropped onto the window are sent to the room, as egui's window did.
    let f_drop = fs.clone();
    let screen = w::row(ui)
        .on_drop(
            |d, _| if d.data.files.is_empty() { DropEffect::None } else { DropEffect::Copy },
            move |d, _, _| {
                let files = d.data.files.clone();
                f_drop.act(move |m| {
                    for path in &files {
                        m.send_path(path);
                    }
                });
            },
        )
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .align(Align::Stretch)
        .gap(unit * 0.0)
        .child(side)
        .child(main)
        .child(start).child(end);
    // Clean's panes are separate slabs of glass with the black between them.
    let screen = if crate::themes::clean::on(fs) { screen.gap(unit * 2.0) } else { screen };
    super::Sidebar::Nodes.layout(fs, screen)
}

/// The same controls are used docked, in the mobile drawer, and in the node window.
pub(crate) fn node_panel(ui: &Ui, fs: &Fs) -> El {
    sidebar(ui, fs)
}

pub(crate) fn can_detach_nodes() -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
}

/// The active destination and the two actions used while navigating conversations.
fn conversation_header(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let (f, rooms, home) = (fs.clone(), fs.revs.rooms, fs.revs.home);
    let title = Memo::new(move || {
        rooms.get();
        home.get();
        f.with(|m| {
            let Some(s) = m.session_ref() else { return String::new() };
            if s.is_dm { return side_view(m).map(|v| v.title).unwrap_or_default(); }
            if crate::home::shown(m) { return t("Home").to_owned(); }
            s.rooms.rooms.iter().find(|r| r.id == s.current_text_room).map(|r| r.name.clone()).unwrap_or_else(|| t("Conversation").into())
        })
    });
    let (f, width) = (fs.clone(), fs.width);
    let detached = fs.nodes_detached;
    let collapsed = super::Sidebar::Nodes.collapsed(fs);
    let open_nodes = w::icon_button(ui, w::Icon::Menu, move || {
        if width.get() < 720.0 { t("Nodes") } else { t("Expand node sidebar") }.to_owned()
    }, move || {
        if width.get() < 720.0 {
            f.rooms_open.update(|v| *v = !*v);
        } else {
            f.act(|m| m.change_settings(|s| s.nodes_collapsed = false));
        }
    }).variant("quiet");
    let drawer = crate::settings::hide_when(open_nodes, move || {
        detached.get() || (width.get() >= 720.0 && !collapsed.get())
    });
    let f = fs.clone();
    let find = w::icon_button(ui, w::Icon::Search, t("Find messages"), move || f.overlay.set(crate::fs::Overlay::Find)).variant("quiet");
    // On a phone it is in the hub menu only.
    let find = crate::settings::hide_when(find, move || width.get() < 720.0);
    let unread_fs = fs.clone();
    let chat = fs.revs.chat;
    let ready = Memo::new(move || {
        rooms.get();
        home.get();
        chat.get();
        unread_fs.with(|m| m.session_ref().and_then(crate::text_workspace::next_unread).is_some())
    });
    let f = fs.clone();
    let unread = w::icon_button(ui, w::Icon::ChevronDown, t("Next unread text node"), move || {
        crate::text_workspace::run(&f, crate::text_workspace::TextAction::NextUnread);
    }).variant("quiet");
    let unread = crate::settings::hide_when(unread, move || !ready.get() || width.get() < 720.0);
    let trust = trust(ui, fs, Signal::new(false), true);
    let title = w::column(ui).grow(1.0).gap(0.0).layout(|l| l.min_width = Length::Px(0.0))
        .child(w::heading(ui, 2, move || title.get()).nowrap().truncate())
        .child(w::wrap(ui).gap(unit * 2.0).align(Align::Center).child(trust.conn).child(trust.readers)
            // On a phone what is wrong with the call is here, not beside the buttons.
            .child(crate::settings::hide_when(crate::views::voice::health(ui, fs), move || width.get() >= 720.0)));
    let row = w::row(ui).fill_width().align(Align::Center).gap(unit).variant("conversation-header")
        .padding(Insets::symmetric(unit * 2.0, unit * 4.0))
        .child(drawer)
        .child(super::node_style::stripe(ui, fs, |m| {
            let s = m.session_ref()?;
            (!s.is_dm && !crate::home::shown(m)).then_some(s.current_text_room)
        }))
        .child(title)
        .child(crate::settings::hide_when(trust.health.layout(|l| l.shrink = 0.0), move || width.get() < 720.0))
        .child(trust.lock)
        .child(trust.actions)
        .child(unread)
        .child(find)
        .child(trust.menu);
    w::column(ui).fill_width().layout(|l| l.shrink = 0.0).child(row).child(trust.panels)
}

/// What FreeSpeak says about a room whatever the theme, in pieces.
struct Trust {
    /// Encrypted, and the safety numbers on a press.
    lock: El,
    /// The connection after a drop.
    conn: El,
    /// Who besides the members reads the room.
    readers: El,
    /// What is wrong with the call.
    health: El,
    /// Show the ring again, leave voice.
    actions: El,
    menu: El,
    /// The safety numbers and the invite, when open.
    panels: El,
}

/// The strip over a themed room, its safety numbers opened by `show_safety`; without `lock`
/// the theme shows that in its picture.
pub fn strip_with(ui: &Ui, fs: &Fs, show_safety: Signal<bool>, lock: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let trust = trust(ui, fs, show_safety, false);
    let mut bar = w::wrap(ui)
        .fill_width()
        .gap(unit * 1.5)
        .align(Align::Center)
        .padding(Insets::symmetric(unit, unit * 3.0))
        .child(crate::views::home_board::switch(ui, fs));
    if lock {
        bar = bar.child(trust.lock);
    }
    let bar = bar.child(trust.conn).child(trust.readers).child(trust.health)
        .child(ui.el("strip_gap").grow(1.0)).child(trust.actions.gap(unit * 1.5).child(trust.menu));
    w::column(ui).fill_width().child(bar).child(trust.panels)
}

/// `ring`: the strip sits over Traditional's ring and can bring it back.
fn trust(ui: &Ui, fs: &Fs, show_safety: Signal<bool>, ring: bool) -> Trust {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.voice;
    let rooms = fs.revs.rooms;
    let f1 = fs.clone();
    let safety_text = fs.with(|m| with_session(m, |s| s.safety.clone()));
    // The connection after a drop: a warning chip while it tries again, an ok one once back.
    let f2 = fs.clone();
    let conn_state = Memo::new(move || {
        rooms.get();
        f2.with(|m| {
            with_session(m, |s| match &s.conn {
                Some(freespeak_core::ConnectionStatus::Reconnecting { attempt, wait_ms }) => {
                    if *wait_ms == 0 {
                        Some((tf!("Reconnecting, try {}", attempt), false))
                    } else {
                        Some((tf!("Reconnecting, try {}, next in {}s", attempt, wait_ms.div_ceil(1000)), false))
                    }
                }
                Some(freespeak_core::ConnectionStatus::Reconnected) => Some((t("Reconnected").to_owned(), true)),
                Some(freespeak_core::ConnectionStatus::Ended(_)) => Some((t("Disconnected").to_owned(), false)),
                _ => None,
            })
        })
    });
    let u_conn = ui.clone();
    let conn = show(ui, move || conn_state.with(Option::is_some), move || {
        w::chip(&u_conn, move || conn_state.with(|c| c.as_ref().map(|c| c.0.clone()).unwrap_or_default()), Signal::new(false))
            .variant(move || if conn_state.with(|c| c.as_ref().is_some_and(|c| c.1)) { "ok" } else { "warn" })
    })
    .el();
    let (is_host, is_dm) = fs.with(|m| with_session(m, |s| (s.is_host, s.is_dm)));
    let (settings, f4, u) = (fs.revs.settings, fs.clone(), ui.clone());
    let show_ring = show(ui, move || {
        settings.get();
        rev.get();
        ring && f4.with(|m| m.settings.ring_hidden && m.in_voice())
    }, {
        let f = fs.clone();
        move || {
            let f = f.clone();
            w::icon_button(&u, w::Icon::Eye, t("Show ring"), move || f.act(|m| m.change_settings(|s| s.ring_hidden = false))).variant("quiet")
        }
    })
    .el();
    let (in_voice, u_voice, f_voice) = (fs.clone(), ui.clone(), fs.clone());
    let leave_voice = show(ui, move || {
        rooms.get();
        in_voice.with(Model::in_voice)
    }, move || {
        let f = f_voice.clone();
        w::icon_button(&u_voice, w::Icon::External, t("Leave voice"), move || {
            f.act(|m| switch_voice(m, freespeak_core::rooms::NO_VOICE_ROOM_ID));
        }).variant("quiet")
    }).el();
    let actions = w::row(ui).align(Align::Center).layout(|l| l.shrink = 0.0).child(show_ring).child(leave_voice);
    let menu = hub_menu(ui, fs, is_host && !is_dm, !ring);
    // One lock: encrypted, and the safety numbers on a press. Its name keeps both facts for
    // screen readers and the theme checks.
    let name = format!("{} · {}", t("End-to-end encrypted"), tf!("Safety number {}", model::short_safety(&safety_text)));
    let lock = w::icon_button(ui, w::Icon::Lock, name, move || show_safety.update(|v| *v = !*v)).variant("quiet");
    // Who besides the members reads this room: the host of a hub run from the desktop app,
    // and bots it is opened to (protocol 3). Shown in every theme: it is a safety fact, not
    // decoration, and empty when only the members do.
    let (f9, chat) = (fs.clone(), fs.revs.chat);
    let readers = w::text(ui, move || {
        rooms.get();
        chat.get();
        f9.with(|m| with_session(m, |s| model::readers_line(s, s.current_text_room)))
    })
    .variant("small");
    let (u1, u2) = (ui.clone(), ui.clone());
    let (f6, f7, f8) = (fs.clone(), f1.clone(), fs.clone());
    let safety_panel = show(ui, show_safety, move || {
        let (number, host_fp) = f6.with(|m| with_session(m, |s| (s.safety.clone(), s.host_fp.clone())));
        // Small and folded by the Hide button or the chip: the large view on a first join is
        // views::safety_intro.
        let line = |label: &str, value: String| {
            w::wrap(&u1)
                .fill_width()
                .gap(unit * 2.0)
                .align(Align::Center)
                .child(caption(&u1, label))
                .child(w::text(&u1, value).variant("code").selectable(true))
        };
        let top = w::wrap(&u1)
            .fill_width()
            .gap(unit * 2.0)
            .align(Align::Center)
            .child(w::text(&u1, t("Compare these out of band.")).variant("muted"))
            .child(u1.el("strip_gap").grow(1.0))
            .child(
                w::button(&u1, t("Copy safety number"), {
                    let (f8, n) = (f8.clone(), number.clone());
                    move || {
                        let n = n.clone();
                        f8.act(move |m| m.copy_text = Some(n));
                    }
                })
                .variant("quiet"),
            )
            // The safety number chip opens it again.
            .child(w::button(&u1, t("Hide"), move || show_safety.set(false)).variant("quiet"));
        w::card(&u1)
            .fill_width()
            .gap(unit)
            .padding(Insets::symmetric(unit * 1.5, unit * 3.0))
            .child(top)
            .child(line(t("Host fingerprint"), host_fp))
            .child(line(t("Group safety number"), number))
    })
    .el();
    let f7b = f7.clone();
    let invite_open = move || {
        rev.get();
        is_host && !is_dm && f7b.with(|m| with_session(m, |s| s.show_invite))
    };
    let invite_panel = show(ui, invite_open, move || invite_card(&u2, &f7)).el();
    // The safety numbers and the invite wrap onto many lines on a phone: they scroll in what
    // room the window has rather than pushing the voice bar out of it. Up to 55% of the
    // window, and they give way to the room below only down to 160 px (or what they hold, if
    // less): left to the column around the strip, the ring and the chat kept their height and
    // squeezed the invite into a sliver too thin to scroll.
    let (height, held) = (fs.height, Signal::new(0.0f32));
    let content = w::column(ui)
        .fill_width()
        .child(safety_panel.padding(Insets::symmetric(0.0, unit * 4.0)))
        .child(invite_panel.padding(Insets::symmetric(0.0, unit * 4.0)))
        .on_resize(move |s| {
            if (held.get_untracked().unwrap_or(0.0) - s.height).abs() > 0.5 {
                held.set(s.height);
            }
        });
    let shown = fs.strip_panels;
    let panels = w::column(ui).fill_width().scroll().child(content).on_resize(move |s| {
        if (shown.get_untracked().unwrap_or(0.0) - s.height).abs() > 0.5 {
            shown.set(s.height);
        }
    });
    let panels = panels.on_removed(move || {
        let _ = shown.try_set(0.0);
    });
    let p2 = panels.clone();
    let panels = panels.bind(move || {
        let (cap, held) = ((height.get() * 0.55).max(160.0), held.get());
        let _ = p2.clone().layout(move |l| {
            l.min_height = Length::Px(held.min(160.0).min(cap));
            l.max_height = Length::Px(cap);
        });
    });
    Trust { lock, conn, readers, health: crate::views::voice::health(ui, fs), actions, menu, panels }
}

/// The hub's one menu: bringing people in and finding things, its nodes, how it looks and is
/// laid out, then Settings and leaving. `themed`: the theme draws the nodes, so the open text
/// node's own menu is here too (Traditional has it on the node's row).
fn hub_menu(ui: &Ui, fs: &Fs, invite: bool, themed: bool) -> El {
    let (f, u) = (fs.clone(), ui.clone());
    let anchor = ui.el("hub_menu").layout(|l| l.shrink = 0.0);
    let a2 = anchor.clone();
    let button = w::icon_button(ui, w::Icon::Menu, t("Hub menu"), move || {
        let (dm, hub, node) = f.with(|m| m.session_ref().map_or((true, None, None), |s| {
            (s.is_dm, s.roster_id, (!s.is_dm && !crate::home::shown(m) && s.can_open_text(s.current_text_room)).then_some(s.current_text_room))
        }));
        let mut items = Vec::new();
        if invite {
            let g = f.clone();
            items.push(w::MenuItem::new(t("Invite"), move || g.act(Model::toggle_invite)).icon(w::Icon::Link));
        }
        let g = f.clone();
        items.push(w::MenuItem::new(t("Find messages"), move || g.overlay.set(crate::fs::Overlay::Find)).icon(w::Icon::Search).shortcut("Ctrl+F"));
        if let Some(id) = node.filter(|_| themed) {
            let name = f.with(|m| m.session_ref().and_then(|s| s.rooms.room(id)).map(|r| r.name.clone()).unwrap_or_default());
            items.push(w::MenuItem::submenu(tf!("# {}", name), crate::stage::node_menu(&u, &f, id)).icon(w::Icon::Note));
        }
        items.push(crate::text_workspace::menu(&f).icon(w::Icon::ListBullet));
        if let Some(id) = hub.filter(|_| !dm) {
            items.push(w::MenuItem::submenu(t("Hub"), super::home::hub_menu(&f, id)).icon(w::Icon::Users));
        }
        items.push(w::MenuItem::separator());
        // Hidden under a Required hub theme (docs/design/themes.md).
        if f.with(|m| crate::themes::current(m).can_switch) {
            let g = f.clone();
            items.push(w::MenuItem::new(t("Theme"), move || crate::stage::open_theme_picker(&g)).icon(w::Icon::Image));
        }
        items.push(w::MenuItem::submenu(t("Chat panel options"), crate::panels::items(&f, crate::panels::Panel::Chat)).icon(w::Icon::Theater));
        if freespeak_video::sharing_supported() {
            items.push(w::MenuItem::submenu(t("Screen sharing panel options"), crate::panels::items(&f, crate::panels::Panel::Share)).icon(w::Icon::Monitor));
        }
        items.push(w::MenuItem::submenu(t("Node sidebar options"), sidebar_items(&f, !themed)).icon(w::Icon::ListNumber));
        items.push(w::MenuItem::separator());
        let g = f.clone();
        items.push(w::MenuItem::new(t("Settings"), move || crate::stage::open_settings(&g)).icon(w::Icon::Settings));
        let g = f.clone();
        items.push(w::MenuItem::new(t("Leave hub"), move || crate::stage::leave(&g)).icon(w::Icon::External).danger());
        if let Some(line) = f.with(crate::views::voice::health_line) {
            items.push(w::MenuItem::separator());
            items.push(w::MenuItem::new(line, || {}).icon(w::Icon::Volume).disabled(true));
        }
        let _ = w::menu(&u, &a2, items);
    }).variant("quiet");
    anchor.child(button)
}

fn invite_card(ui: &Ui, fs: &Fs) -> El {
    use crate::model::InviteLinkExpiry::{After, HubDefault, Never};

    let unit = ui.theme().spacing.unit;
    let choices = [
        (t("Use hub default"), HubDefault),
        (t("1 hour"), After(3600)),
        (t("1 day"), After(86_400)),
        (t("7 days"), After(7 * 86_400)),
        (t("30 days"), After(30 * 86_400)),
        (t("Never"), Never),
    ];
    let selected = Signal::new(0usize);
    let names = choices.iter().map(|(name, _)| (*name).to_owned()).collect();
    let expires = w::select(ui, t("Invite link expiration"), names, selected).width(184.0);
    let expiry = move || choices.get(selected.get()).map_or(HubDefault, |(_, expiry)| *expiry);
    let copy = {
        let f = fs.clone();
        w::button(ui, t("Copy invite link"), move || f.act(|m| m.copy_invite_link(expiry()))).variant("primary")
    };
    let share = {
        let f = fs.clone();
        w::button(ui, t("Share invite link"), move || {
            if let Some(link) = f.act(|m| m.create_invite_link(expiry())) {
                crate::views::home::share_invite(&f, &link, false);
            }
        }).variant("quiet")
    };
    let code = {
        let (u, f, rev) = (ui.clone(), fs.clone(), fs.revs.voice);
        let f1 = f.clone();
        let token = Memo::new(move || {
            rev.get();
            f1.with(|m| with_session(m, |s| s.invite.clone()))
        });
        show(ui, move || token.with(|value| value.is_some()), move || {
            let Some(value) = token.get() else { return u.el("empty_invite_code") };
            let qr = crate::views::pair::share(&u, &f, &value);
            let f = f.clone();
            let copy = {
                let value = value.clone();
                w::button(&u, t("Copy invite code"), move || {
                    let copy = value.clone();
                    f.act(move |m| {
                        m.copy_text = Some(copy);
                        m.status = Some(t("Invite copied.").into());
                    });
                }).variant("quiet")
            };
            w::column(&u).fill_width().gap(unit * 2.0)
                .child(w::text(&u, t("The invite code and QR use the hub defaults.")).variant("muted"))
                .child(qr)
                .child(w::text(&u, value).variant("code").selectable(true).fill_width())
                .child(copy)
        }).el()
    };
    let (f, f_close) = (fs.clone(), fs.clone());
    w::card(ui).fill_width().gap(unit * 2.0)
        .padding(Insets::all(unit * 3.0))
        .child(w::row(ui).fill_width().align(Align::Center).gap(unit * 2.0)
            .child(w::heading(ui, 3, t("Invite")).grow(1.0))
            .child(w::icon_button(ui, w::Icon::Close, t("Close"), move || f_close.act(Model::toggle_invite)).variant("quiet")))
        .child(w::text(ui, t("Anyone with the link can use it until it expires, runs out of uses, or is revoked.")).variant("muted"))
        .child(w::wrap(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(expires).child(copy).child(share))
        .child(code)
        .child(w::button(ui, t("Revoke all invites"), move || f.act(Model::revoke_invites)).variant("quiet"))
}

/// What the sidebar shows, compared as a whole.
#[derive(Clone, Debug, PartialEq)]
pub struct SideView {
    pub title: String,
    pub sub: String,
    pub can_create: bool,
    pub allows_chat: bool,
    pub allows_voice: bool,
    pub voice: Vec<VoiceRoomView>,
    pub text: Vec<TextRoomView>,
    pub idle: Vec<MemberView>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoiceRoomView {
    pub room: Room,
    pub here: bool,
    pub count: String,
    pub people: Vec<MemberView>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRoomView {
    pub room: Room,
    pub here: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemberView {
    pub leaf: u32,
    pub fp: String,
    pub name: String,
    pub you: bool,
    pub room: Option<u32>,
    pub actionable: bool,
}

pub fn side_view(m: &Model) -> Option<SideView> {
    let Screen::Session(s) = &m.screen else { return None };
    let labels = model::space_view_labels(&s.members);
    let own = s.own_leaf;
    let policy = s.space_policy.clone();
    let rs = &s.role_state;
    let own_fp = s.own_fp.clone();
    let can_create = !s.is_dm && (s.is_host
        || rs.has(&own_fp, None, PERM_CREATE_ROOMS)
        || policy.as_ref().is_some_and(|p| p.members_can_create_rooms));
    let rooms: Vec<Room> = s.rooms.rooms.iter().filter(|r| s.is_host || rs.has(&own_fp, Some(r.id), PERM_VIEW)).cloned().collect();
    let bots = rs.bots().to_vec();
    let mc = mod_ctx(s);
    let name_of = |leaf: u32, room: Option<u32>| -> Option<MemberView> {
        let mem = s.members.iter().find(|x| x.leaf == leaf)?;
        let mut name = labels.get(&mem.fingerprint).cloned().unwrap_or_else(|| mem.name.clone());
        if bots.iter().any(|f| f == &mem.fingerprint) {
            name.push_str(t(" (bot)"));
        }
        Some(MemberView {
            leaf,
            fp: mem.fingerprint.clone(),
            name,
            you: leaf == own,
            room,
            actionable: leaf != own && mc.any_for(&mem.fingerprint),
        })
    };
    let my_voice = s.voice_room();
    let voice = rooms
        .iter()
        .filter(|r| r.kind == RoomKind::Voice)
        .map(|r| {
            let leaves: Vec<u32> = s.rooms.occupancy.iter().filter(|(leaf, id)| *id == r.id && (*leaf != own || my_voice.is_some())).map(|(l, _)| *l).collect();
            let count = if r.max_users > 0 {
                format!("{}/{}", leaves.len(), r.max_users)
            } else if leaves.is_empty() {
                String::new()
            } else {
                leaves.len().to_string()
            };
            VoiceRoomView {
                room: r.clone(),
                here: my_voice == Some(r.id),
                count,
                people: leaves.iter().filter_map(|l| name_of(*l, Some(r.id))).collect(),
            }
        })
        .collect();
    let text = crate::text_workspace::ordered_nodes(s)
        .into_iter()
        .map(|r| TextRoomView { room: r.clone(), here: r.id == s.current_text_room })
        .collect();
    let voice_ids: HashSet<u32> = s.rooms.rooms.iter().filter(|r| r.kind == RoomKind::Voice).map(|r| r.id).collect();
    let in_voice: HashSet<u32> = s.rooms.occupancy.iter()
        .filter(|(leaf, id)| voice_ids.contains(id) && (*leaf != own || my_voice.is_some()))
        .map(|(leaf, _)| *leaf)
        .collect();
    let idle = s.members.iter().filter(|x| !in_voice.contains(&x.leaf)).filter_map(|x| name_of(x.leaf, None)).collect();
    let title = s
        .roster_id
        .and_then(|id| {
            if s.is_dm {
                m.roster.friends.iter().find(|f| f.id == id).map(|f| f.name.clone())
            } else {
                m.roster.space(&id).map(|r| r.name.clone())
            }
        })
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| if s.is_dm { t("Direct call").into() } else { t("Hub").into() });
    let sub = if s.is_dm {
        t("just the two of you")
    } else if s.is_host {
        t("hosted on this device")
    } else {
        t("you joined this hub")
    };
    Some(SideView {
        title,
        sub: sub.to_owned(),
        can_create,
        allows_chat: policy.as_ref().is_none_or(|p| p.node.allows_chat()),
        allows_voice: policy.as_ref().map_or(s.is_host, |p| p.node.allows_voice()),
        voice,
        text,
        idle,
    })
}

/// Who may do what to whom in this session.
pub fn mod_ctx(s: &SessionState) -> ModCtx {
    ModCtx {
        roles: s.role_state.clone(),
        me: s.own_fp.clone(),
        voice_rooms: s.rooms.rooms.iter().filter(|r| r.kind == RoomKind::Voice).map(|r| (r.id, r.name.clone())).collect(),
    }
}

/// The rooms and members.
pub(crate) fn sidebar(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let (rooms_rev, members_rev, home_rev) = (fs.revs.rooms, fs.revs.members, fs.revs.home);
    let f1 = fs.clone();
    let view = Memo::new(move || {
        rooms_rev.get();
        members_rev.get();
        home_rev.get();
        f1.with(side_view)
    });
    let hub_name = move || view.with(|v| v.as_ref().map(|v| v.title.clone()).unwrap_or_default());
    let title = w::heading(ui, 2, hub_name).nowrap().truncate();
    w::tooltip(&title, hub_name);
    let f = fs.clone();
    let title = w::context_menu(&title, move || f.with(|m| m.session_ref().filter(|s| !s.is_dm).and_then(|s| s.roster_id))
        .map(|id| super::home::hub_menu(&f, id)).unwrap_or_default());
    let list = w::column(ui).fill_width().gap(unit);
    let holder = list.clone();
    let (u, f) = (ui.clone(), fs.clone());
    // The lists are small (rooms and the people in them); they are drawn again when
    // they change.
    let _ = list.clone().bind(move || {
        let v = view.get();
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            if let Some(v) = v {
                for part in rooms_list(&u, &f, &v) {
                    let _ = holder.clone().child(part);
                }
            }
        });
    });
    let scroller = w::scroll(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(list);
    let add_open = Signal::new(false);
    let (u2, f2) = (ui.clone(), fs.clone());
    let add = show(ui, move || view.with(|v| v.as_ref().is_some_and(|v| v.can_create)), move || {
        let ui = u2.clone();
        let button = w::icon_button(&ui, w::Icon::Plus, t("Add a node"), move || add_open.update(|open| *open = !*open))
            .variant("quiet")
            .semantics(move || Semantics::new(Role::Button).label(t("Add a node")).expanded(add_open.get()).action(Action::Click));
        let (form_ui, form_fs) = (ui.clone(), f2.clone());
        let form = show(&ui, add_open, move || add_room(&form_ui, &form_fs, view)).el();
        w::column(&ui).fill_width().gap(unit)
            .child(w::row(&ui).fill_width().justify(remedy_ui::layout::Justify::End).child(button))
            .child(form)
    }).el();
    w::column(ui)
        .padding(Insets::symmetric(unit * 3.0, unit * 3.0))
        .gap(unit * 2.0)
        .variant("sidebar")
        // The list scrolls rather than pushing "Add a node" past the window's bottom edge.
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(w::row(ui).fill_width().align(Align::Center).gap(unit * 2.0)
            .child(if fs.with(|m| with_session(m, |s| s.is_dm)) { ui.el("no_home").hidden(true) } else { crate::views::home_board::entry(ui, fs) })
            .child(title.grow(1.0).layout(|l| l.min_width = Length::Px(0.0)))
            .child({
                // The hub's menu is over the conversation; here, only putting this away.
                let (f, detached) = (fs.clone(), fs.nodes_detached);
                crate::settings::hide_when(w::icon_button(ui, w::Icon::Close, t("Collapse node sidebar"), move || collapse_sidebar(&f)).variant("quiet"), move || detached.get())
            }))
        .child(scroller)
        .child(add)
}

/// Where the node sidebar is. `folds`: it is Traditional's, which collapses.
fn sidebar_items(fs: &Fs, folds: bool) -> Vec<w::MenuItem> {
    let mut items = vec![super::Sidebar::Nodes.move_item(fs)];
    let (detached, drawer) = (fs.nodes_detached, fs.rooms_open);
    let out = detached.get_untracked().unwrap_or(false);
    if can_detach_nodes() && fs.with(|m| m.session_ref().is_some_and(|s| !s.is_dm)) {
        items.push(w::MenuItem::new(if out { t("Dock node sidebar") } else { t("Pop out node sidebar") }, move || {
            drawer.set_if_changed(false);
            detached.update(|v| *v = !*v);
        }).icon(w::Icon::PictureInPicture));
    }
    if folds && !out {
        let f = fs.clone();
        items.push(w::MenuItem::new(t("Collapse node sidebar"), move || collapse_sidebar(&f)).icon(w::Icon::Close));
    }
    items
}

fn collapse_sidebar(fs: &Fs) {
    fs.rooms_open.set(false);
    if fs.width.get_untracked().unwrap_or(0.0) >= 720.0 {
        fs.act(|m| m.change_settings(|s| s.nodes_collapsed = true));
    }
}

fn rooms_list(ui: &Ui, fs: &Fs, v: &SideView) -> Vec<El> {
    let unit = ui.theme().spacing.unit;
    // The rows' icons say voice or text: space between the groups, not captions.
    let gap = || ui.el("group_gap").height(unit * 3.0);
    let mut out = Vec::new();
    if !v.voice.is_empty() {
        for r in &v.voice {
            let title = if r.room.private { tf!("{}, private", r.room.name) } else { r.room.name.clone() };
            let id = r.room.id;
            let f = fs.clone();
            let here = r.here;
            // How many are in it shows under it; the count only when it is full.
            let count = r.count.split_once('/').is_some_and(|(n, max)| n.trim() == max.trim()).then(|| (Badge::Fixed(r.count.clone()), false));
            let row = room_row(ui, fs, &title, here, true, count, id, move || {
                if !here {
                    f.act(move |m| switch_voice(m, id));
                }
                f.rooms_open.set(false);
            });
            let mut block = w::column(ui).fill_width().gap(unit * 0.5).variant(if here { "voice-here" } else { "voice-room" }).child(row);
            for p in &r.people {
                block = block.child(member_row(ui, fs, p));
            }
            out.push(block);
        }
    }
    if !v.text.is_empty() {
        out.push(gap());
        for r in &v.text {
            let title = if r.room.private { tf!("{}, private", r.room.name) } else { r.room.name.clone() };
            let id = r.room.id;
            let f = fs.clone();
            // The unread count follows on its own: a message elsewhere does not redraw the
            // list (which would close a member's open menu).
            let (rooms, f_u) = (fs.revs.rooms, fs.clone());
            let unread = Memo::new(move || {
                rooms.get();
                f_u.with(|m| with_session(m, |s| s.unread.get(&id).copied().unwrap_or(0)))
            });
            out.push(room_row(ui, fs, &title, r.here, false, Some((Badge::Unread(unread), true)), id, move || {
                crate::stage::open_text(&f, id);
                f.rooms_open.set(false);
            }));
        }
    }
    if !v.idle.is_empty() {
        out.push(gap());
        for p in &v.idle {
            out.push(member_row(ui, fs, p));
        }
    }
    out
}

/// Joins voice room `id`.
pub fn switch_voice(m: &mut Model, id: u32) {
    let leaving = id == freespeak_core::rooms::NO_VOICE_ROOM_ID;
    on_session(m, |s, err| {
        if !leaving && !s.rooms.room(id).is_some_and(|room| room.kind == RoomKind::Voice) {
            return;
        }
        let res = match &s.live {
            Live::Host(h) => h.join_room(id),
            Live::Client(c) => c.join_room(id).map(|_| ()),
        };
        match res {
            Ok(()) => s.voice_requested = !leaving,
            Err(e) => *err = Some(crate::lang::error(&e)),
        }
    });
    m.sync_voice();
}

/// Applies a change to a node through the host or client.
pub fn room_op(m: &mut Model, op: RoomOp) -> bool {
    let mut ok = false;
    on_session(m, |s, err| {
        let res = match &s.live {
            Live::Host(h) => h.apply_room_op(op),
            Live::Client(c) => c.apply_room_op(op).map(|_| ()),
        };
        match res {
            Ok(()) => ok = true,
            Err(e) => *err = Some(crate::lang::error(&e)),
        }
    });
    ok
}

/// Applies a moderation step to `who` and says how it went.
/// `who` is the member's name and fingerprint. A menu can stay open while they leave and
/// their leaf goes to someone else: the step goes to whatever leaf that fingerprint has
/// now, or to no one.
pub fn mod_op(m: &mut Model, mut op: ModOp, who: &(String, String)) {
    let (who, fp) = (who.0.as_str(), who.1.as_str());
    let Screen::Session(s) = &m.screen else { return };
    let Some(now) = s.members.iter().find(|r| r.fingerprint == fp).map(|r| r.leaf) else {
        m.status = Some(tf!("{} already left.", who));
        return;
    };
    if let ModOp::Kick { leaf } | ModOp::Ban { leaf } | ModOp::ServerMute { leaf, .. } | ModOp::Move { leaf, .. } | ModOp::SetRole { leaf, .. } = &mut op {
        *leaf = now;
    }
    let done = match &op {
        ModOp::Kick { .. } => tf!("{} was removed from the hub.", who),
        ModOp::Ban { .. } => tf!("{} was banned.", who),
        ModOp::ServerMute { muted: true, .. } => tf!("{} is muted for everyone.", who),
        ModOp::ServerMute { muted: false, .. } => tf!("{} can speak again.", who),
        ModOp::Move { .. } => tf!("{} was moved.", who),
        ModOp::SetRole { .. } => tf!("{} has a new role.", who),
        _ => t("Done.").to_owned(),
    };
    let res = match &m.screen {
        Screen::Session(s) => match &s.live {
            Live::Host(h) => h.apply_mod_op(op),
            Live::Client(c) => c.apply_mod_op(op).map(|_| ()),
        },
        _ => return,
    };
    match res {
        Ok(()) => m.status = Some(done),
        Err(e) => m.error = Some(crate::lang::error(&e)),
    }
}

/// What a room row says at its end: a fixed count of people, or the unread messages.
enum Badge {
    Fixed(String),
    Unread(Memo<u32>),
}

#[allow(clippy::too_many_arguments)]
fn room_row(
    ui: &Ui,
    fs: &Fs,
    name: &str,
    selected: bool,
    voice: bool,
    badge: Option<(Badge, bool)>,
    id: u32,
    on_press: impl Fn() + 'static,
) -> El {
    let unit = ui.theme().spacing.unit;
    let mut row = ui
        .el("room_row")
        .row()
        .fill_width()
        .gap(unit * 2.0)
        .align(Align::Center)
        .padding(Insets::symmetric(unit * 1.5, unit * 2.5))
        .cursor(remedy_ui::input::Cursor::Pointer)
        .focusable(true)
        .on_click(on_press);
    row = row.child(super::node_style::stripe(ui, fs, move |_| Some(id)))
        .child(w::icon(ui, if voice { w::Icon::Volume } else { w::Icon::Note }, 16.0));
    let lit = match &badge {
        Some((Badge::Unread(n), _)) => Some(*n),
        _ => None,
    };
    row = row.child(w::text(ui, name.to_owned()).nowrap().grow(1.0).variant(move || {
        if selected || lit.is_some_and(|n| n.get() > 0) { "strong" } else { "muted" }
    }));
    match badge {
        Some((Badge::Fixed(text), _)) => row = row.child(w::text(ui, text).variant("small")),
        Some((Badge::Unread(n), _)) => {
            row = row.child(crate::settings::hide_when(w::badge(ui, move || n.get().to_string()), move || n.get() == 0));
        }
        None => {}
    }
    let r2 = row.clone();
    let row = row.bind(move || r2.state(States::SELECTED, selected))
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::ListItem).action(remedy_ui::a11y::Action::Click).label(name.to_owned()).selected(selected));
    if fs.with(|m| with_session(m, |s| s.is_dm)) { return row; }
    let f = fs.clone();
    let row = crate::stage::node_context(&f, row, id);
    let (u, f, anchor) = (ui.clone(), fs.clone(), row.clone());
    let label = if voice { tf!("Options for voice node {}", name) } else { tf!("Options for text node {}", name) };
    let options = w::icon_button(ui, w::Icon::Menu, label, move || {
        let _ = w::menu(&u, &anchor, crate::stage::node_menu(&u, &f, id));
    }).variant("quiet");
    // Bright beside the node you are in, and beside another while the pointer or the keyboard is
    // on it; otherwise faint, not gone: a finger has neither.
    let (hover, focus, width, button) = (Signal::new(false), Signal::new(false), fs.width, options.clone());
    let options = options.on_focus_change(move |on| focus.set_if_changed(on)).bind(move || {
        let seen = selected || hover.get() || focus.get() || width.get() < 720.0;
        let _ = button.clone().style(remedy_ui::style::StylePatch::new().opacity(if seen { 1.0 } else { 0.3 }));
    });
    w::row(ui).fill_width().align(Align::Center).on_hover(move |on| hover.set_if_changed(on))
        .child(row.grow(1.0).layout(|l| l.min_width = Length::Px(0.0))).child(options)
}

/// A member under a voice room or in "Not in voice": avatar (lit while they speak), name,
/// and a popover with their volume and what you may do to them.
pub(super) fn member_row(ui: &Ui, fs: &Fs, p: &MemberView) -> El {
    let unit = ui.theme().spacing.unit;
    let voice = fs.revs.voice;
    let f1 = fs.clone();
    let leaf = p.leaf;
    let speaking = Memo::new(move || {
        voice.get();
        f1.with(|m| with_session(m, |s| s.last_spoke.get(&leaf).is_some_and(|t| t.elapsed() < Duration::from_millis(400))))
    });
    let pic = avatar(ui, fs, &p.fp, &p.name, 18.0);
    let pic2 = pic.clone();
    let pic = pic.bind(move || pic2.state(States::CHECKED, speaking.get()));
    let label = if p.you { tf!("{} (you)", p.name) } else { p.name.clone() };
    let name = w::text(ui, label.clone()).variant("small").nowrap();
    let n2 = name.clone();
    let name = name.bind(move || n2.state(States::CHECKED, speaking.get()));
    let row = w::row(ui)
        .fill_width()
        .gap(unit * 2.0)
        .align(Align::Center)
        .padding(crate::views::ins(unit, 0.0, unit, if p.room.is_some() { unit * 5.0 } else { unit * 3.0 }))
        .child(pic)
        .child(name);
    if p.you {
        return row.semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::ListItem).label(label));
    }
    let (u, f, p) = (ui.clone(), fs.clone(), p.clone());
    profile_popover(ui, row, label, move |open| member_menu(&u, &f, &p, open)).fill_width()
}

pub(super) fn author_name(ui: &Ui, fs: &Fs, name: &str, fp: &str) -> El {
    let label = w::text(ui, name.to_owned()).variant("strong").nowrap().truncate();
    if fp.is_empty() || fs.with(|m| m.session_ref().is_some_and(|s| s.own_fp == fp)) {
        return label;
    }
    let (u, f, who, fingerprint) = (ui.clone(), fs.clone(), name.to_owned(), fp.to_owned());
    let row = w::row(ui).gap(ui.theme().spacing.unit).align(Align::Center)
        .layout(|l| l.min_height = Length::Px(24.0))
        .child(label);
    profile_popover(ui, row, tf!("View profile: {}", name), move |open| profile_details(&u, &f, &who, &fingerprint, open))
}

fn profile_popover(ui: &Ui, row: El, label: String, content: impl Fn(Signal<bool>) -> El + 'static) -> El {
    let open = Signal::new(false);
    let row = row.cursor(remedy_ui::input::Cursor::Pointer).focusable(true).on_click(move || open.update(|o| *o = !*o)).semantics(
        remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Button).action(remedy_ui::a11y::Action::Click).label(label),
    );
    let (u, anchor) = (ui.clone(), row.clone());
    let holder = ui.el("member_popover");
    let current: std::rc::Rc<std::cell::RefCell<Option<El>>> = std::rc::Rc::default();
    let holder = holder.bind(move || {
        let on = open.get();
        if let Some(old) = current.borrow_mut().take() {
            old.remove();
        }
        if on {
            let content = remedy_ui::reactive::untrack(|| content(open));
            // Closed from outside (a press elsewhere, Escape): the row's state follows.
            let pop = w::popover(&u, &anchor, content).on_removed(move || {
                if open.get_untracked().unwrap_or(false) {
                    open.set(false);
                }
            });
            *current.borrow_mut() = Some(pop);
        }
    });
    w::column(ui).child(row).child(holder)
}

fn profile_details(ui: &Ui, fs: &Fs, name: &str, fingerprint: &str, open: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    let mut col = w::column(ui).gap(unit * 2.0).padding(Insets::all(unit * 3.0)).width(300.0).layout(crate::views::narrow_dialog);
    col = col.child(w::heading(ui, 3, name.to_owned()))
        .child(w::text(ui, fingerprint.to_owned()).variant("code").selectable(true));
    let friend = fs.with(|m| m.roster.friends.iter().find(|r| r.peer_fingerprint == fingerprint && !fingerprint.is_empty()).map(|r| (r.id, r.blocked)));
    if let Some((id, false)) = friend {
        let f = fs.clone();
        col = col.child(w::button(ui, t("Message"), move || {
            open.set(false);
            f.act(move |m| {
                if m.session_ref().is_some_and(|s| s.is_dm && s.roster_id == Some(id)) { return; }
                if m.roster.friends.iter().any(|r| r.id == id && !r.blocked) {
                    m.leave_session();
                    m.open_friend_dm(id);
                }
            });
        }).variant("primary"));
    } else if friend.is_none() {
        let f = fs.clone();
        col = col.child(w::button(ui, t("Create friend invite"), move || {
            open.set(false);
            f.act(Model::start_friend_offer);
        }));
    }
    col
}

fn member_menu(ui: &Ui, fs: &Fs, p: &MemberView, open: Signal<bool>) -> El {
    let mut col = profile_details(ui, fs, &p.name, &p.fp, open);
    if p.room.is_some() {
        let leaf = p.leaf;
        let one = crate::stage::people(fs);
        let me = Memo::new(move || one.with(|v| v.iter().find(|x| x.leaf == leaf).map(|x| (x.volume, x.muted_for_me))));
        let row = crate::views::voice::volume_row(ui, fs, leaf, t("Volume").to_owned(), move || me.with(|p| p.map_or(1.0, |p| p.0)), move || me.with(|p| p.is_some_and(|p| p.1)));
        col = col.child(w::text(ui, t("How loud they are for you")).variant("small")).child(row);
    }
    let Some((roles, offer, muted, voice_rooms)) = fs.with(|m| {
        with_session(m, |s| {
            let mc = mod_ctx(s);
            if !can_moderate_target(&mc.roles, &mc.me, &p.fp) {
                return None;
            }
            let offer: Vec<(u32, String)> = if mc.may(PERM_ASSIGN_ROLES, None) {
                mc.roles
                    .roles
                    .iter()
                    .filter(|r| can_manage_role(&mc.roles, &mc.me, Some(r.id), r.permissions))
                    .map(|r| (r.id, r.name.clone()))
                    .collect()
            } else {
                Vec::new()
            };
            let rooms: Vec<(u32, String)> = match p.room {
                Some(from) => mc.voice_rooms.iter().filter(|(id, _)| *id != from && mc.may(PERM_MOVE, Some(*id))).cloned().collect(),
                None => Vec::new(),
            };
            Some((mc.clone(), offer, mc.roles.is_muted(&p.fp), rooms))
        })
    }) else {
        return col;
    };
    // The heading only over at least one thing this member may do.
    let any = !offer.is_empty() || roles.may(PERM_MUTE, None) || !voice_rooms.is_empty() || roles.may(PERM_KICK, None) || roles.may(PERM_BAN, None);
    if !any {
        return col;
    }
    col = col.child(w::text(ui, t("Moderation")).variant("caption"));
    let leaf = p.leaf;
    let who = (p.name.clone(), p.fp.clone());
    if !offer.is_empty() {
        let current = roles.roles.role_id_of(&p.fp);
        let names: Vec<String> = offer.iter().map(|(_, n)| n.clone()).collect();
        let idx = Signal::new(offer.iter().position(|(id, _)| *id == current).unwrap_or(usize::MAX));
        let (f, ids, who2) = (fs.clone(), offer.iter().map(|(id, _)| *id).collect::<Vec<u32>>(), who.clone());
        // The role they hold now, so choosing it again (after another) sends it again.
        let held = std::rc::Rc::new(std::cell::Cell::new(current));
        let _ = remedy_ui::reactive::Effect::new(move || {
            let i = idx.get();
            if let Some(id) = ids.get(i).copied().filter(|id| *id != held.get()) {
                held.set(id);
                let who = who2.clone();
                remedy_ui::reactive::untrack(|| f.act(move |m| mod_op(m, ModOp::SetRole { leaf, role_id: id }, &who)));
            }
        });
        col = col.child(w::field(ui, t("Role"), w::select(ui, t("Role"), names, idx)));
    }
    if roles.may(PERM_MUTE, None) {
        let (f, who2) = (fs.clone(), who.clone());
        let b = w::button(ui, if muted { t("Let them speak again") } else { t("Mute for everyone") }, move || {
            let who = who2.clone();
            f.act(move |m| mod_op(m, ModOp::ServerMute { leaf, muted: !muted }, &who));
            open.set(false);
        })
        .variant("quiet");
        w::tooltip(&b, t("A hub-wide mute: their voice is not passed on to anyone until it is lifted."));
        col = col.child(b);
    }
    if !voice_rooms.is_empty() {
        let names: Vec<String> = voice_rooms.iter().map(|(_, n)| n.clone()).collect();
        let idx = Signal::new(usize::MAX);
        let (f, ids, who2) = (fs.clone(), voice_rooms.iter().map(|(id, _)| *id).collect::<Vec<u32>>(), who.clone());
        let _ = remedy_ui::reactive::Effect::new(move || {
            let i = idx.get();
            if let Some(id) = ids.get(i).copied() {
                let who = who2.clone();
                remedy_ui::reactive::untrack(|| f.act(move |m| mod_op(m, ModOp::Move { leaf, room_id: id }, &who)));
            }
        });
        col = col.child(w::field(ui, t("Move to"), w::select(ui, t("Move to"), names, idx)));
    }
    if roles.may(PERM_KICK, None) {
        let (f, who2) = (fs.clone(), who.clone());
        let b = w::button(ui, t("Remove from hub…"), move || {
            let f = f.clone();
            let who = who2.clone();
            if let Some(ui) = f.app().and_then(|a| a.windows().first().and_then(Window::ui)) {
                w::dialog(&ui, t("Remove from hub…"), t("They leave now and can come back with a new invite."), vec![
                    w::DialogButton::new(t("Remove"), "danger", move || {
                        let who = who.clone();
                        f.act(move |m| mod_op(m, ModOp::Kick { leaf }, &who));
                    }),
                    w::DialogButton::new(t("Cancel"), "quiet", || {}),
                ]);
            }
            open.set(false);
        })
        .variant("quiet");
        col = col.child(b);
    }
    if roles.may(PERM_BAN, None) {
        let (f, who2) = (fs.clone(), who.clone());
        let b = w::button(ui, t("Ban…"), move || {
            let f = f.clone();
            let who = who2.clone();
            if let Some(ui) = f.app().and_then(|a| a.windows().first().and_then(Window::ui)) {
                w::dialog(&ui, t("Ban…"), t("They leave now and cannot come back, even with an invite, until unbanned in Settings → Host."), vec![
                    w::DialogButton::new(t("Ban"), "danger", move || {
                        let who = who.clone();
                        f.act(move |m| mod_op(m, ModOp::Ban { leaf }, &who));
                    }),
                    w::DialogButton::new(t("Cancel"), "quiet", || {}),
                ]);
            }
            open.set(false);
        })
        .variant("danger");
        col = col.child(b);
    }
    col
}

/// The form under the rooms that makes a new one.
pub(super) fn add_room(ui: &Ui, fs: &Fs, view: Memo<Option<SideView>>) -> El {
    let unit = ui.theme().spacing.unit;
    let name = w::text_input(ui, t("Node name"));
    let name = name.placeholder(t("Node name"));
    let typed = Signal::new(String::new());
    let fld = name.clone();
    let name = name.on_change(move || typed.set(fld.value()));
    let make = |kind: RoomKind, label: &str| {
        let (f, fld) = (fs.clone(), name.clone());
        w::button(ui, label.to_owned(), move || {
            let n = fld.value().trim().to_owned();
            if n.is_empty() || !view.with(|v| v.as_ref().is_some_and(|v| v.can_create)) {
                return;
            }
            let done = f.act(move |m| {
                let ok = room_op(m, RoomOp::Create { name: n, kind, max_users: 0 });
                if ok && matches!(m.home_modal, model::HomeModal::CreateNode { .. }) {
                    m.home_modal = model::HomeModal::None;
                }
                ok
            });
            if done {
                fld.set_value("");
                typed.set(String::new());
            }
        })
        .variant("primary")
        .grow(1.0)
        .disabled(move || typed.with(|t| t.trim().is_empty()))
    };
    let chat_ok = move || view.with(|v| v.as_ref().is_some_and(|v| !v.text.is_empty() || v.allows_chat));
    let voice_ok = move || view.with(|v| v.as_ref().is_some_and(|v| !v.voice.is_empty() || v.allows_voice));
    let chat_b = crate::settings::hide_when(make(RoomKind::Text, t("Add chat")), move || !chat_ok());
    let voice_b = crate::settings::hide_when(make(RoomKind::Voice, t("Add voice")), move || !voice_ok());
    w::column(ui)
        .fill_width()
        .gap(unit * 2.0)
        .child(w::divider(ui, false))
        .child(caption(ui, t("Add a node")))
        .child(name.el().fill_width())
        .child(w::row(ui).fill_width().gap(unit * 2.0).child(chat_b).child(voice_b))
}

/// Members by leaf, for parts that show names.
pub fn member_names(m: &Model) -> Vec<(u32, String)> {
    with_session(m, |s| {
        let labels = model::space_view_labels(&s.members);
        s.members.iter().map(|x| (x.leaf, labels.get(&x.fingerprint).cloned().unwrap_or_else(|| x.name.clone()))).collect()
    })
}

