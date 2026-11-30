//! Manage and recall local panel layouts.
use std::rc::Rc;

use freespeak_core::settings::{WorkspaceLayout, WorkspacePreset, MAX_WORKSPACES};
use remedy_ui::a11y::{Live, Role, Semantics};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::reactive::{batch, untrack, Memo, Signal};
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::tf;

fn saved(fs: &Fs) -> Memo<Vec<WorkspacePreset>> {
    let (f, rev) = (fs.clone(), fs.revs.settings);
    Memo::new(move || {
        rev.get();
        f.with(|m| m.settings.workspaces.clone())
    })
}

fn apply(fs: &Fs, name: &str) {
    let layout = fs.with(|m| m.settings.workspaces.iter().find(|item| item.name == name).map(|item| item.layout));
    let Some(layout) = layout else { return };
    batch(|| {
        fs.act_on(0, |m| m.change_settings(|s| layout.apply(s)));
        fs.share_stage_percent.set_if_changed(f32::from(layout.share_stage_percent));
    });
}

pub(super) fn rail_button(ui: &Ui, fs: &Fs) -> El {
    let layouts = saved(fs);
    let holder = w::column(ui).align(Align::Center);
    let (out, u, f) = (holder.clone(), ui.clone(), fs.clone());
    let screen = fs.revs.screen;
    holder.bind(move || {
        screen.get();
        let layouts = layouts.get();
        let visible = !layouts.is_empty() && f.with(|m| !matches!(m.screen, crate::model::Screen::FirstRun(_)));
        untrack(|| {
            out.clear();
            let _ = out.clone().hidden(!visible);
            if !visible {
                return;
            }
            let menu = layouts.into_iter().map(|preset| {
                let f = f.clone();
                let name = preset.name;
                w::MenuItem::new(name.clone(), move || apply(&f, &name))
            }).collect();
            let button = w::menu_button(&u, t("Workspaces"), menu)
                .variant("quiet").width(44.0).height(44.0).justify(Justify::Center);
            for child in button.child_elements() {
                let _ = child.hidden(true);
            }
            let button = button.child(w::icon(&u, w::Icon::Theater, 20.0));
            w::tooltip(&button, t("Workspaces"));
            let _ = out.clone().child(button);
        });
    })
}

pub(super) fn settings(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let layouts = saved(fs);
    let list = w::column(ui).fill_width().gap(unit);
    let (out, u, f) = (list.clone(), ui.clone(), fs.clone());
    let list = list.bind(move || {
        let layouts = layouts.get();
        untrack(|| {
            out.clear();
            for preset in layouts {
                let (f, name) = (f.clone(), preset.name);
                let switch = w::button(&u, name.clone(), {
                    let (f, name) = (f.clone(), name.clone());
                    move || apply(&f, &name)
                }).variant("quiet").grow(1.0).layout(|l| l.min_width = Length::Px(0.0)).clip();
                w::tooltip(&switch, name.clone());
                let rename = {
                    let (u, f, name) = (u.clone(), f.clone(), name.clone());
                    w::MenuItem::new(t("Rename"), move || name_dialog(&u, &f, Some(name.clone())))
                };
                let update = {
                    let (f, name) = (f.clone(), name.clone());
                    w::MenuItem::new(t("Update from current layout"), move || {
                        f.act_on(0, |m| m.change_settings(|s| {
                            let layout = WorkspaceLayout::capture(s);
                            if let Some(item) = s.workspaces.iter_mut().find(|item| item.name == name) {
                                item.layout = layout;
                            }
                        }));
                    })
                };
                let remove = {
                    let (u, f, name) = (u.clone(), f.clone(), name.clone());
                    w::MenuItem::new(t("Remove"), move || {
                        let (f, target) = (f.clone(), name.clone());
                        w::dialog(&u, tf!("Remove {}?", name), "", vec![
                            w::DialogButton::new(t("Cancel"), "quiet", || {}),
                            w::DialogButton::new(t("Remove"), "danger", move || f.act_on(0, |m| {
                                m.change_settings(|s| s.workspaces.retain(|item| item.name != target));
                            })),
                        ]);
                    }).danger()
                };
                let label = tf!("Workspace options for {}", name);
                let menu = w::menu_button(&u, label.clone(), vec![rename, update, remove]).variant("quiet");
                for child in menu.child_elements() {
                    if child.info().is_some_and(|i| i.widget == "button_label") {
                        let _ = child.hidden(true);
                    }
                }
                w::tooltip(&menu, label);
                let _ = out.clone().child(w::row(&u).fill_width().align(Align::Center).gap(unit)
                    .child(switch).child(menu));
            }
        });
    });
    let (u, f) = (ui.clone(), fs.clone());
    let save = w::button(ui, t("Save current layout"), move || name_dialog(&u, &f, None))
        .variant("primary").disabled(move || layouts.with(|items| items.len() >= MAX_WORKSPACES));
    w::column(ui).fill_width().gap(unit * 2.0)
        .child(w::heading(ui, 3, t("Workspaces")))
        .child(list)
        .child(w::row(ui).child(save))
}

fn name_dialog(ui: &Ui, fs: &Fs, existing: Option<String>) {
    let title = if existing.is_some() { t("Rename workspace") } else { t("Save workspace") };
    let unit = ui.theme().spacing.unit;
    let field = w::text_input(ui, t("Workspace name")).select_all_on_focus();
    if let Some(name) = &existing {
        field.set_value(name);
    }
    let close = Signal::new(false);
    let error = Signal::new(String::new());
    let (f, value) = (fs.clone(), field.clone());
    let save = Rc::new(move || {
        let name = value.value();
        let name = name.trim();
        if !WorkspacePreset::valid_name(name) {
            error.set(t("Enter a workspace name of 1 to 48 characters.").to_owned());
            return;
        }
        let result = f.act_on(0, |m| {
            let layouts = &m.settings.workspaces;
            if layouts.iter().any(|item| item.name == name && existing.as_ref() != Some(&item.name)) {
                return Err(t("A workspace already has that name.").to_owned());
            }
            if existing.is_none() && layouts.len() >= MAX_WORKSPACES {
                return Err(tf!("You can save up to {} workspaces.", MAX_WORKSPACES));
            }
            m.change_settings(|s| {
                if let Some(previous) = &existing {
                    if let Some(item) = s.workspaces.iter_mut().find(|item| item.name == *previous) {
                        item.name = name.to_owned();
                    }
                } else {
                    s.workspaces.push(WorkspacePreset { name: name.to_owned(), layout: WorkspaceLayout::capture(s) });
                }
            });
            Ok(())
        });
        match result {
            Ok(()) => close.set(true),
            Err(why) => error.set(why),
        }
    });
    let submit = save.clone();
    let field = field.on_submit(move || submit());
    let content = w::column(ui).width(320.0).layout(super::narrow_dialog).gap(unit * 2.0)
        .child(w::field(ui, t("Workspace name"), field.el()))
        .child(w::text(ui, move || error.get()).variant("error")
            .semantics(move || Semantics::new(Role::Alert).label(error.get()).live(Live::Assertive)))
        .child(w::wrap(ui).gap(unit * 2.0)
            .child(w::button(ui, t("Save"), move || save()).variant("primary"))
            .child(w::button(ui, t("Cancel"), move || close.set(true))));
    let dialog = w::modal(ui, title, content, true);
    let _ = dialog.body().bind(move || {
        if close.get() {
            dialog.close();
        }
    });
}
