use freespeak_core::settings::{HomeCollection, HomeFeedKind, MAX_HOME_COLLECTIONS};
use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::layout::Align;
use remedy_ui::reactive::{untrack, Memo};
use remedy_ui::widgets::{self as w, MenuItem};
use remedy_ui::{El, Ui};

use super::Card;
use crate::{fs::Fs, lang::t, tf};

pub(super) fn create_button(ui: &Ui, fs: &Fs) -> El {
    let (u, f) = (ui.clone(), fs.clone());
    w::button(ui, t("New collection"), move || edit_name(&u, &f, None)).variant("quiet")
}

pub(super) fn place_item(fs: &Fs, id: [u8; 16]) -> MenuItem {
    let f = fs.clone();
    MenuItem::submenu_with(t("Collections"), move || {
        let collections = f.with(|m| m.settings.home_collections.clone());
        if collections.is_empty() {
            return vec![MenuItem::new(t("Create a collection in Customize Home."), || {}).disabled(true)];
        }
        collections.into_iter().map(|collection| {
            let (f, name) = (f.clone(), collection.name);
            MenuItem::check(name.clone(), collection.places.contains(&id), move |add| {
                f.act_on(0, |m| {
                    if m.roster.space(&id).is_none() && m.roster.friend(&id).is_none_or(|friend| friend.blocked) {
                        return;
                    }
                    m.change_settings(|s| {
                        if let Some(collection) = s.home_collections.iter_mut().find(|item| item.name == name) {
                            if add {
                                collection.places.insert(id);
                            } else {
                                collection.places.remove(&id);
                            }
                        }
                    });
                });
            })
        }).collect()
    })
}

pub(super) fn section(ui: &Ui, fs: &Fs, data: Memo<[Vec<Card>; 6]>) -> El {
    let unit = ui.theme().spacing.unit;
    let (f, revision) = (fs.clone(), fs.revs.settings);
    let visible = Memo::new(move || {
        revision.get();
        data.with(|data| f.with(|m| m.settings.home_collections.iter().map(|collection| {
            let cards = data[1..=3].iter().flatten().filter(|entry| {
                !matches!(entry, Card::Friend(friend, _) if friend.blocked) && collection.places.contains(&entry.key())
            }).cloned().collect::<Vec<_>>();
            (collection.name.clone(), cards)
        }).collect::<Vec<_>>()))
    });
    let list = w::column(ui).fill_width().gap(unit * 3.0);
    let (out, u, f) = (list.clone(), ui.clone(), fs.clone());
    let list = list.bind(move || {
        let collections = visible.get();
        untrack(|| {
            out.clear();
            if collections.is_empty() {
                let _ = out.clone().child(w::text(&u, t("No collections yet.")).variant("muted"));
            }
            let count = collections.len();
            for (index, (name, cards)) in collections.into_iter().enumerate() {
                let label = tf!("Collection options for {}", name);
                let options = w::menu_button(&u, label.clone(), options(&u, &f, &name, index, count)).variant("quiet");
                for child in options.child_elements() {
                    if child.info().is_some_and(|i| i.widget == "button_label") {
                        let _ = child.hidden(true);
                    }
                }
                w::tooltip(&options, label);
                let header = w::row(&u).fill_width().align(Align::Center).gap(unit)
                    .child(w::heading(&u, 3, name.clone()).grow(1.0)).child(options);
                let mut group = w::column(&u).fill_width().gap(unit * 2.0).child(header)
                    .semantics(Semantics::new(Role::Group).label(name));
                if cards.is_empty() {
                    group = group.child(w::text(&u, t("Use a friend or hub menu to add it to this collection.")).variant("muted"));
                }
                for entry in &cards {
                    group = group.child(super::card(&u, &f, entry));
                }
                let _ = out.clone().child(group);
            }
        });
    });
    let name = t("Collections");
    let header = w::wrap(ui).fill_width().gap(unit).align(Align::Center)
        .child(super::caption(ui, name).grow(1.0)).child(create_button(ui, fs));
    w::column(ui).fill_width().gap(unit * 2.0).child(header).child(list)
        .semantics(Semantics::new(Role::Group).label(name))
}

fn options(ui: &Ui, fs: &Fs, name: &str, index: usize, count: usize) -> Vec<MenuItem> {
    let (u, f, target) = (ui.clone(), fs.clone(), name.to_owned());
    let rename = MenuItem::new(t("Rename"), move || edit_name(&u, &f, Some(target.clone())));
    let move_item = |label, offset, disabled| {
        let (f, target) = (fs.clone(), name.to_owned());
        MenuItem::new(label, move || f.act_on(0, |m| m.change_settings(|s| {
            let entries = &mut s.home_collections;
            if let Some(index) = entries.iter().position(|entry| entry.name == target) {
                if let Some(next) = index.checked_add_signed(offset).filter(|next| *next < entries.len()) {
                    entries.swap(index, next);
                }
            }
        }))).disabled(disabled)
    };
    let (u, f, target) = (ui.clone(), fs.clone(), name.to_owned());
    let remove = MenuItem::new(t("Remove"), move || {
        let (f, name) = (f.clone(), target.clone());
        w::dialog(&u, tf!("Remove {}?", target), "", vec![
            w::DialogButton::new(t("Cancel"), "quiet", || {}),
            w::DialogButton::new(t("Remove"), "danger", move || f.act_on(0, |m| {
                m.change_settings(|s| s.home_collections.retain(|item| item.name != name));
            })),
        ]);
    }).danger();
    vec![rename, move_item(t("Move up"), -1, index == 0), move_item(t("Move down"), 1, index + 1 == count), remove]
}

fn edit_name(ui: &Ui, fs: &Fs, existing: Option<String>) {
    let title = if existing.is_some() { t("Rename collection") } else { t("New collection") };
    let f = fs.clone();
    super::name_dialog::open(ui, title, existing.clone(), move |name| f.act_on(0, |m| {
        let entries = &m.settings.home_collections;
        if entries.iter().any(|item| item.name == name && existing.as_ref() != Some(&item.name)) {
            return Err(t("A collection already has that name.").to_owned());
        }
        if existing.is_none() && entries.len() >= MAX_HOME_COLLECTIONS {
            return Err(tf!("You can save up to {} collections.", MAX_HOME_COLLECTIONS));
        }
        m.change_settings(|s| {
            if let Some(previous) = &existing {
                if let Some(item) = s.home_collections.iter_mut().find(|item| item.name == *previous) {
                    item.name = name.to_owned();
                }
            } else {
                s.home_collections.push(HomeCollection { name: name.to_owned(), places: Default::default() });
                if let Some(section) = s.home_feed.iter_mut().find(|section| section.kind == HomeFeedKind::Collections) {
                    section.visible = true;
                }
            }
        });
        Ok(())
    }));
}
