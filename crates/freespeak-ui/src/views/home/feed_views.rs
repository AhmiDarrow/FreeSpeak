use freespeak_core::settings::{HomeView, MAX_HOME_VIEWS};
use remedy_ui::reactive::{untrack, Memo};
use remedy_ui::widgets::{self as w, MenuItem};
use remedy_ui::{El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::tf;

pub(super) fn picker(ui: &Ui, fs: &Fs) -> El {
    let (f, revision) = (fs.clone(), fs.revs.settings);
    let views = Memo::new(move || {
        revision.get();
        f.with(|m| m.settings.home_views.clone())
    });
    let holder = w::row(ui);
    let (out, u, f) = (holder.clone(), ui.clone(), fs.clone());
    holder.bind(move || {
        let saved = views.get();
        untrack(|| {
            out.clear();
            let mut items = Vec::new();
            for view in &saved {
                let (f, name) = (f.clone(), view.name.clone());
                let (current, selected) = (f.clone(), name.clone());
                items.push(MenuItem::radio(name.clone(), move || {
                    revision.get();
                    current.with(|m| m.settings.home_views.iter().find(|entry| entry.feed == m.settings.home_feed)
                        .is_some_and(|entry| entry.name == selected))
                }, move || {
                    f.act_on(0, |m| m.change_settings(|s| {
                        if let Some(view) = s.home_views.iter().find(|view| view.name == name) {
                            s.home_feed = view.feed.clone();
                        }
                    }));
                }));
            }
            if !saved.is_empty() {
                items.push(MenuItem::separator());
                items.push(MenuItem::submenu(t("Manage Home views"), saved.iter().map(|view| {
                    MenuItem::submenu(view.name.clone(), manage(&u, &f, &view.name))
                }).collect()));
            }
            let (u2, f2) = (u.clone(), f.clone());
            items.push(MenuItem::new(t("Save current view"), move || name_dialog(&u2, &f2, None)));
            let _ = out.clone().child(w::menu_button(&u, t("Home views"), items).variant("quiet"));
        });
    })
}

fn manage(ui: &Ui, fs: &Fs, name: &str) -> Vec<MenuItem> {
    let (u, f, target) = (ui.clone(), fs.clone(), name.to_owned());
    let rename = MenuItem::new(t("Rename"), move || name_dialog(&u, &f, Some(target.clone())));
    let (f, target) = (fs.clone(), name.to_owned());
    let update = MenuItem::new(t("Update from current feed"), move || {
        f.act_on(0, |m| m.change_settings(|s| {
            if let Some(view) = s.home_views.iter_mut().find(|view| view.name == target) {
                view.feed.clone_from(&s.home_feed);
            }
        }));
    });
    let (u, f, target) = (ui.clone(), fs.clone(), name.to_owned());
    let remove = MenuItem::new(t("Remove"), move || {
        let (f, name) = (f.clone(), target.clone());
        w::dialog(&u, tf!("Remove {}?", target), "", vec![
            w::DialogButton::new(t("Cancel"), "quiet", || {}),
            w::DialogButton::new(t("Remove"), "danger", move || f.act_on(0, |m| {
                m.change_settings(|s| s.home_views.retain(|view| view.name != name));
            })),
        ]);
    }).danger();
    vec![rename, update, remove]
}

fn name_dialog(ui: &Ui, fs: &Fs, existing: Option<String>) {
    let title = if existing.is_some() { t("Rename Home view") } else { t("Save current view") };
    let f = fs.clone();
    super::name_dialog::open(ui, title, existing.clone(), move |name| {
        f.act_on(0, |m| {
            let views = &m.settings.home_views;
            if views.iter().any(|view| view.name == name && existing.as_ref() != Some(&view.name)) {
                return Err(t("A Home view already has that name.").to_owned());
            }
            if existing.is_none() && views.len() >= MAX_HOME_VIEWS {
                return Err(tf!("You can save up to {} Home views.", MAX_HOME_VIEWS));
            }
            m.change_settings(|s| {
                if let Some(previous) = &existing {
                    if let Some(view) = s.home_views.iter_mut().find(|view| view.name == *previous) {
                        view.name = name.to_owned();
                    }
                } else {
                    s.home_views.push(HomeView { name: name.to_owned(), feed: s.home_feed.clone() });
                }
            });
            Ok(())
        })
    });
}
