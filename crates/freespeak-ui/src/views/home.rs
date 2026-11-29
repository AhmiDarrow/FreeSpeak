//! Home: who you are on this device, your friends, the spaces you host and the ones you
//! joined, each as a card with Open (or Rejoin) and a menu; and the dialogs for joining,
//! adding a friend, renaming, removing, the friend invite and a friend's safety number.

use freespeak_core::friend;
use freespeak_core::host_settings::HostSettings;
use freespeak_core::roster::{self, FriendRecord, Roster, SpaceRecord};
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::{Memo, Signal};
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
    let rev = fs.revs.home;
    let settings_rev = fs.revs.settings;
    let fs1 = fs.clone();
    let me = w::text(ui, move || {
        settings_rev.get();
        tf!("Signed in on this device as  {}", fs1.with(|m| m.settings.display_name.clone()))
    })
    .variant("muted");
    let title = w::column(ui).grow(1.0).gap(unit).child(w::heading(ui, 1, t("Home"))).child(me);
    let (f2, f3, f4) = (fs.clone(), fs.clone(), fs.clone());
    let actions = w::wrap(ui)
        .gap(unit * 2.0)
        .child(w::button(ui, t("Add friend"), move || f2.act(Model::start_friend_offer)).variant("quiet"))
        .child(w::button(ui, t("Join with invite"), move || f3.act(|m| m.open_paste(false))).variant("quiet"))
        .child(w::button(ui, t("Host a hub"), move || f4.act(host_setup)).variant("primary"));
    let head = w::wrap(ui).fill_width().gap(unit * 3.0).align(Align::Center).child(title).child(actions);

    let fs5 = fs.clone();
    let lists = Memo::new(move || {
        rev.get();
        fs5.with(|m| {
            let friends: Vec<Card> = m
                .roster
                .visible_friends()
                .into_iter()
                .map(|f| Card::Friend(f.clone(), !f.blocked && *m.online.get(&f.id).unwrap_or(&false)))
                .collect();
            let hosted: Vec<Card> = m
                .roster
                .hosted()
                .into_iter()
                .map(|s| Card::Space(s.clone(), true, m.bg_hosts.contains_key(&s.id) || *m.online.get(&s.id).unwrap_or(&false)))
                .collect();
            let joined: Vec<Card> = m
                .roster
                .joined()
                .into_iter()
                .map(|s| Card::Space(s.clone(), false, *m.online.get(&s.id).unwrap_or(&false)))
                .collect();
            [friends, hosted, joined]
        })
    });
    let body = w::column(ui).fill_width().gap(unit * 2.0).layout(|l| l.max_width = Length::Px(720.0));
    for i in 0..3 {
        let (name, empty, hint) = group_words(i);
        let cards: Signal<Vec<Card>> = Signal::new(Vec::new());
        let _ = remedy_ui::reactive::Effect::new(move || cards.set(lists.with(|l| l[i].clone())));
        let mut header = w::row(ui).fill_width().align(Align::Center).child(caption(ui, name).grow(1.0));
        w::tooltip(&header, hint);
        if i == 0 {
            let f = fs.clone();
            let u = ui.clone();
            let link = show(ui, move || !cards.with(Vec::is_empty), move || {
                let f = f.clone();
                w::link(&u, t("Have a friend invite?"), move || f.act(|m| m.open_paste(true)))
            })
            .el();
            header = header.child(link);
        }
        let (u, f) = (ui.clone(), fs.clone());
        let none = show(ui, move || cards.with(Vec::is_empty), move || empty_card(&u, &f, i, empty, hint)).el();
        let list = w::column(ui).fill_width().gap(unit * 2.0);
        let (u, f) = (ui.clone(), fs.clone());
        let _ = w::for_each(&list, cards, Card::key, move |c| card(&u, &f, c));
        let _ = body.clone().child(header.padding(crate::views::ins(unit * 4.0, 0.0, 0.0, 0.0))).child(none).child(list);
    }
    let page = w::column(ui)
        .fill_width()
        .gap(unit * 4.0)
        .padding(Insets::symmetric(unit * 5.0, unit * 6.0))
        .layout(|l| {
            l.max_width = Length::Px(720.0 + 2.0 * 24.0);
            l.min_width = Length::Px(0.0);
        })
        .child(head)
        .child(body);
    let modal = modals(ui, fs);
    // Home shrinks to the window beside the rail (a phone's width included); what does not
    // fit scrolls rather than running past the window's edge.
    let zero = |l: &mut remedy_ui::layout::LayoutStyle| {
        l.min_width = Length::Px(0.0);
        l.min_height = Length::Px(0.0);
    };
    w::column(ui).grow(1.0).fill_width().layout(zero).child(w::scroll(ui).grow(1.0).fill_width().layout(zero).child(page)).child(modal)
}

/// Host a space: the first run's host step, with the listen address.
fn host_setup(m: &mut Model) {
    m.screen = Screen::FirstRun(FirstRunState {
        step: FirstStep::Host,
        name_draft: m.settings.display_name.clone(),
        invite_draft: String::new(),
        bind: if m.host_settings.bind.trim().is_empty() { logic::bind_default() } else { m.host_settings.bind.clone() },
        friends: false,
    });
}

/// The caption, the empty-state text and the hint of a group on Home, in the language in use.
fn group_words(group: usize) -> (&'static str, &'static str, &'static str) {
    match group {
        0 => (
            t("Friends"),
            t("No friends yet. Add a friend to start a private conversation."),
            t("Private 1:1 messages, paired with a one-time invite. No account, no directory."),
        ),
        1 => (
            t("Hubs you host"),
            t("You are not hosting a hub yet."),
            t("Hubs that run on this computer. People join with an invite you share."),
        ),
        _ => (
            t("Hubs you've joined"),
            t("You have not joined a hub yet."),
            t("Hubs someone else invited you to. Rejoin with one click."),
        ),
    }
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
                format!("{state}  {}", roster::format_activity(f.last_activity)),
                t("Open"),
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
                    roster::format_activity(s.last_activity)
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
    let id = c.key();
    let f1 = fs.clone();
    let c1 = c.clone();
    let open = w::button(ui, open_label, move || {
        let c1 = c1.clone();
        f1.act(move |m| match c1 {
            Card::Friend(f, _) => m.open_friend_dm(f.id),
            Card::Space(s, _, _) => m.open_space(s.id),
        });
    })
    .variant("quiet")
    .disabled(!can_open);
    let menu = w::menu_button(ui, "\u{00b7}\u{00b7}\u{00b7}", menu_items(fs, c));
    w::tooltip(&menu, t("More"));
    let _ = id;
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
    w::card(ui)
        .fill_width()
        .padding(Insets::symmetric(unit * 3.0, unit * 4.0))
        .child(w::wrap(ui).fill_width().gap(unit * 3.0).align(Align::Center).child(who).child(buttons))
}

/// The card menu: rename, safety number, block, remove for a friend; rename, host
/// settings, stop hosting or leave for a space.
fn menu_items(fs: &Fs, c: &Card) -> Vec<MenuItem> {
    let mut items = Vec::new();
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
            if hosted {
                let f2 = fs.clone();
                items.push(MenuItem::new(t("Host settings"), move || {
                    f2.act(move |m| {
                        if let Some(s) = m.roster.space(&id).cloned() {
                            if m.load_host_settings(s.dir(&m.data_dir)).is_err() {
                                m.editing_host_dir = s.dir(&m.data_dir);
                                m.host_settings = HostSettings::default();
                                m.host_settings_base = HostSettings::default();
                            }
                            m.settings_tab = Some(logic::SettingsTab::Host);
                        }
                    });
                    f2.overlay.set(Overlay::Settings);
                }));
            }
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
fn modals(ui: &Ui, fs: &Fs) -> El {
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
