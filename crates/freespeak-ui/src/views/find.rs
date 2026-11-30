//! Finding messages (Ctrl+F, or the rail's search tile in a hub): pick a text node, type
//! words, and the messages holding every word show, newest first. What this device holds is
//! searched as you type, on this device. Where the host keeps the node's history, "Search
//! older messages too" fetches its older pages, opens them here and keeps them for search.

use std::rc::Rc;
use std::time::Duration;

use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::input::Key;
use remedy_ui::layout::Align;
use remedy_ui::reactive::{untrack, Signal};
use remedy_ui::widgets as w;
use remedy_ui::core::Insets;
use remedy_ui::{El, Ui};

use crate::fs::{Fs, Overlay};
use crate::lang::t;
use crate::model::format_clock;
use crate::stage::{self, Searchable};

pub fn screen(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rooms: Vec<Searchable> = fs.with(stage::searchable_rooms);
    let f1 = fs.clone();
    let done = w::icon_button(ui, w::Icon::Close, t("Done"), move || f1.overlay.set(Overlay::None)).variant("quiet");
    let head = w::wrap(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(w::heading(ui, 1, t("Find messages")).grow(1.0)).child(done);
    if rooms.is_empty() {
        let body = w::text(ui, t("Open a hub to search its messages.")).variant("small");
        return page(ui, head, body);
    }
    let picked = Signal::new(0usize);
    let query = Signal::new(String::new());
    let names: Vec<String> = rooms.iter().map(|r| r.name.clone()).collect();
    let node = w::select(ui, t("Node"), names, picked);
    let field = ui.text_field("text_input", remedy_ui::view::FieldKind::Single).purpose(remedy_ui::view::InputPurpose::Search).label(t("Words to find")).placeholder(t("Words to find"));
    w::text_edit_menu(&field);
    let rooms = Rc::new(rooms);
    let f2 = field.clone();
    let field = field.on_change(move || query.set(f2.value()));
    let f3 = field.clone();
    let field_el = field.el().grow(1.0).on_key(move |e| {
        if !e.pressed {
            return false;
        }
        match e.key {
            Key::Escape if !f3.is_empty() => {
                f3.set_value("");
                query.set(String::new());
                true
            }
            _ => false,
        }
    });
    let search = w::row(ui).fill_width().align(Align::Center).gap(unit * 1.5).child(w::icon(ui, w::Icon::Search, ui.theme().type_scale.body + 2.0)).child(field_el);
    let tools = w::wrap(ui).fill_width().gap(unit * 3.0).align(Align::Center).child(node.width(220.0)).child(search.grow(1.0));
    let sender = Signal::new(String::new());
    let date = Signal::new(String::new());
    let mode = Signal::new(0usize);
    let kinds = w::select(ui, t("Show"), vec![t("Messages").into(), t("Attachments").into(), t("Saved messages").into()], mode);
    let filters = w::wrap(ui).fill_width().gap(unit * 3.0).align(Align::Center)
        .child(kinds.width(180.0))
        .child(filter_field(ui, t("Sender"), sender))
        .child(filter_field(ui, t("From date (YYYY-MM-DD)"), date));
    let list = results(ui, fs, rooms.clone(), picked, query, sender, date, mode);
    let body = w::column(ui).fill_width().gap(unit * 3.0).child(tools).child(filters).child(list);
    let f = fs.clone();
    let menus = body.clone();
    let session = fs.with(|m| m.session_ref().map(|s| (s.roster_id, s.is_dm)));
    let body = body.bind(move || {
        f.revs.rooms.get();
        f.revs.screen.get();
        untrack(|| {
            let stale = f.with(|m| {
                let current = m.session_ref().map(|s| (s.roster_id, s.is_dm));
                current != session || {
                    // The picker owns its option labels for as long as it is mounted.
                    let visible = stage::searchable_rooms(m);
                    rooms.iter().any(|room| !visible.contains(room))
                }
            });
            if stale && f.overlay.get_untracked().ok() == Some(Overlay::Find) {
                w::close_menus_in(&menus);
                f.overlay.set(Overlay::None);
            }
        });
    });
    let fe = field.el();
    ui.after(Duration::ZERO, move || fe.focus());
    page(ui, head, body)
}

fn filter_field(ui: &Ui, label: &'static str, value: Signal<String>) -> El {
    let field = ui.text_field("text_input", remedy_ui::view::FieldKind::Single).label(label).placeholder(label);
    w::text_edit_menu(&field);
    let f = field.clone();
    field.on_change(move || value.set(f.value())).el().width(220.0)
}

/// The entered date starts at midnight UTC, like message history timestamps.
fn parse_date(value: &str) -> Option<u64> {
    let [year, month, day]: [&str; 3] = value.trim().split('-').collect::<Vec<_>>().try_into().ok()?;
    if (year.len(), month.len(), day.len()) != (4, 2, 2) || !value.trim().bytes().all(|x| x.is_ascii_digit() || x == b'-') {
        return None;
    }
    let (year, month, day) = (year.parse::<u64>().ok()?, month.parse::<usize>().ok()?, day.parse::<u64>().ok()?);
    let leap = |y| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let month_days = [31, if leap(year) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if year < 1970 || !(1..=12).contains(&month) || day == 0 || day > month_days[month - 1] {
        return None;
    }
    let leaps_through = |y| y / 4 - y / 100 + y / 400;
    let days = (year - 1970) * 365 + leaps_through(year - 1) - leaps_through(1969)
        + month_days[..month - 1].iter().sum::<u64>() + day - 1;
    Some(days * 86_400)
}


fn page(ui: &Ui, head: El, body: El) -> El {
    let unit = ui.theme().spacing.unit;
    let scroll = w::scroll(ui).fill_width().child(body.padding(Insets { top: 0.0, end: unit * 4.0, bottom: unit * 8.0, start: 0.0 }));
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .gap(unit * 4.0)
        .padding(Insets::symmetric(unit * 5.0, unit * 6.0))
        .semantics(Semantics::new(Role::Group).label(t("Find messages")))
        .child(head)
        .child(scroll)
}

/// The messages found on this device, newest first, each once; for a node whose history is
/// kept, the way to fetch and search its older pages too.
#[allow(clippy::too_many_arguments)]
fn results(ui: &Ui, fs: &Fs, rooms: Rc<Vec<Searchable>>, picked: Signal<usize>, query: Signal<String>, sender: Signal<String>, date: Signal<String>, mode: Signal<usize>) -> El {
    let unit = ui.theme().spacing.unit;
    let list = w::column(ui).fill_width().gap(unit * 3.0);
    let (l2, u, f) = (list.clone(), ui.clone(), fs.clone());
    let chat = fs.revs.chat;
    list.bind(move || {
        chat.get();
        let (q, i, sender, date, kind) = (query.get(), picked.get(), sender.get(), date.get(), mode.get());
        untrack(|| {
            l2.clear();
            let Some(room) = rooms.get(i).cloned() else { return };
            let q = q.trim().to_owned();
            if !f.with(|m| m.session_ref().is_some_and(|s| s.can_open_text(room.id))) {
                return;
            }
            if kind == 0 && room.kept {
                let _ = l2.clone().child(older_row(&u, &f, room.id));
            }
            let starting = if date.trim().is_empty() {
                None
            } else if let Some(start) = parse_date(&date) {
                Some(start)
            } else {
                let _ = l2.clone().child(w::text(&u, t("Enter a date as YYYY-MM-DD (UTC).")).variant("small"));
                return;
            };
            if kind == 0 && sender.trim().is_empty() && starting.is_none() && freespeak_core::search::words(&q).is_empty() {
                let hint = if room.kept { t("Type words to find. Every word must be in the message.") } else { t("Type words to find in the messages this device holds. Every word must be in the message.") };
                let _ = l2.clone().child(w::text(&u, hint).variant("small"));
                return;
            }
            let filtered = !sender.trim().is_empty() || starting.is_some();
            let all = f.with(|m| match kind {
                2 => {
                    let sender = sender.trim().to_lowercase();
                    stage::saved_here(m, room.id).into_iter().filter(|(msg, at, _)| {
                        (sender.is_empty() || msg.pseudonym.to_lowercase().contains(&sender))
                            && starting.is_none_or(|since| at.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() >= since)
                            && (q.is_empty() || freespeak_core::search::matches(&msg.text, &q))
                    }).collect()
                },
                1 => stage::find_filtered(m, room.id, &q, &sender, starting, true),
                _ if filtered => stage::find_filtered(m, room.id, &q, &sender, starting, false),
                _ => stage::find_here(m, room.id, &q),
            });
            let (f2, id) = (f.clone(), room.id);
            let open = w::button(&u, crate::tf!("Open {}", room.name), move || {
                stage::open_text(&f2, id);
                f2.overlay.set(Overlay::None);
            })
            .variant("quiet");
            let count = match all.len() {
                0 if kind == 2 => t("No saved messages here.").to_owned(),
                0 if kind == 1 || filtered => t("Nothing matches these filters.").to_owned(),
                0 => t("No message holds every word.").to_owned(),
                n => crate::lang::tn(n as u64, "{} message", "{} messages"),
            };
            let top = w::row(&u).fill_width().align(Align::Center).gap(unit * 3.0).child(w::text(&u, count).variant("small").grow(1.0)).child(open);
            let _ = l2.clone().child(top);
            for (msg, at, old) in all {
                let who = w::text(&u, msg.pseudonym.clone()).variant("strong");
                let when = w::text(&u, format_clock(at)).variant("small");
                let mut line = w::row(&u).gap(unit * 2.0).align(Align::Center).child(who).child(when);
                if old {
                    line = line.child(w::text(&u, t("From before end-to-end encryption")).variant("small"));
                }
                let item = w::column(&u)
                    .fill_width()
                    .gap(unit)
                    .semantics(Semantics::new(Role::ListItem).label(format!("{}, {}: {}", msg.pseudonym, format_clock(at), msg.text)))
                    .child(line)
                    .child(w::text(&u, msg.text.clone()));
                let mut item = item;
                if kind == 2 {
                    let (forget, room_id, id) = (f.clone(), room.id, msg.msg_id);
                    let remove = w::button(&u, t("Remove saved message"), move || {
                        forget.act(move |m| {
                            if let crate::model::Screen::Session(s) = &mut m.screen {
                                if s.can_open_text(room_id) {
                                    s.local_chat.forget(room_id, &id);
                                }
                            }
                        });
                    }).variant("quiet");
                    item = item.child(remove);
                }
                let _ = l2.clone().child(item);
            }
        });
    })
}

/// "Search older messages too", or how far it has got, with a way to stop it.
fn older_row(ui: &Ui, fs: &Fs, room: u32) -> El {
    let unit = ui.theme().spacing.unit;
    let row = w::row(ui).fill_width().align(Align::Center).gap(unit * 3.0);
    let f = fs.clone();
    match fs.with(|m| stage::older_progress(m, room)) {
        Some(o) if o.running => {
            let text = crate::lang::tn(o.messages, "{} older message fetched so far…", "{} older messages fetched so far…");
            row.child(w::text(ui, text).variant("small").grow(1.0)).child(w::button(ui, t("Stop"), move || stage::search_older(&f, room, false)).variant("quiet"))
        }
        o => {
            // Again after it is done: a key that came late opens more.
            let again = w::button(ui, t("Search older messages too"), move || stage::search_older(&f, room, true)).variant("quiet");
            match o {
                Some(o) if o.done => {
                    let text = if o.whole { t("Searched every older message the hub keeps that this device can open.") } else { t("Searched the newest 64 MiB of older messages.") };
                    row.child(w::text(ui, text).variant("small").grow(1.0)).child(again)
                }
                _ => row.child(again),
            }
        }
    }
}
