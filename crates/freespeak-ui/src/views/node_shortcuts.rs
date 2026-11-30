//! Personal pins and labels for the current hub's visible nodes.
use std::rc::Rc;

use freespeak_core::roles::PERM_VIEW;
use freespeak_core::settings::NodeShortcut;
use remedy_ui::reactive::Signal;
use remedy_ui::widgets::{self as w, MenuItem};
use remedy_ui::Ui;

use crate::fs::Fs;
use crate::lang::t;

fn available(m: &crate::model::Model, hub: [u8; 16], node: u32) -> bool {
    m.session_ref().is_some_and(|s| !s.is_dm && s.roster_id == Some(hub) && s.rooms.room(node).is_some()
        && (s.is_host || s.role_state.has(&s.own_fp, Some(node), PERM_VIEW)))
}

fn change(fs: &Fs, hub: [u8; 16], node: u32, edit: impl FnOnce(&mut NodeShortcut)) {
    fs.act_on(0, |m| {
        if available(m, hub, node) {
            m.change_settings(|s| {
                let mut shortcut = s.node_shortcuts.get(&(hub, node)).cloned().unwrap_or_default();
                edit(&mut shortcut);
                s.set_node_shortcut(hub, node, shortcut);
            });
        }
    });
}

pub(crate) fn menu(ui: &Ui, fs: &Fs, hub: [u8; 16], node: u32) -> MenuItem {
    let entry = fs.with(|m| m.settings.node_shortcuts.get(&(hub, node)).cloned()).unwrap_or_default();
    let f = fs.clone();
    let pin = MenuItem::new(if entry.pinned { t("Unpin node") } else { t("Pin node") }, move || {
        change(&f, hub, node, |shortcut| shortcut.pinned = !entry.pinned);
    });
    let (u, f) = (ui.clone(), fs.clone());
    let label = MenuItem::new(t("Personal label"), move || edit_label(&u, &f, hub, node));
    MenuItem::submenu(t("Personal shortcuts"), vec![pin, label])
}

fn edit_label(ui: &Ui, fs: &Fs, hub: [u8; 16], node: u32) {
    let Some((name, label)) = fs.with(|m| {
        if !available(m, hub, node) {
            return None;
        }
        let name = m.session_ref()?.rooms.room(node)?.name.clone();
        let label = m.settings.node_shortcuts.get(&(hub, node)).map(|s| s.label.clone()).unwrap_or_default();
        Some((name, label))
    }) else { return };
    let unit = ui.theme().spacing.unit;
    let field = w::text_input(ui, t("Personal label")).placeholder(name).select_all_on_focus();
    field.set_value(&label);
    let close = Signal::new(false);
    let error = Signal::new(String::new());
    let (f, value) = (fs.clone(), field.clone());
    let save = Rc::new(move || {
        let text = value.value();
        let label = text.trim();
        if !NodeShortcut::valid_label(label) {
            error.set(t("Use at most 48 characters for a personal label.").to_owned());
            return;
        }
        change(&f, hub, node, |shortcut| shortcut.label = label.to_owned());
        close.set(true);
    });
    let submit = save.clone();
    let field = field.on_submit(move || submit());
    let content = w::column(ui).width(320.0).layout(super::narrow_dialog).gap(unit * 2.0)
        .child(w::field(ui, t("Personal label"), field.el()))
        .child(w::text(ui, t("Leave it blank to use the hub name for this node.")).variant("muted"))
        .child(w::text(ui, move || error.get()).variant("error"))
        .child(w::wrap(ui).gap(unit * 2.0)
            .child(w::button(ui, t("Save"), move || save()).variant("primary"))
            .child(w::button(ui, t("Cancel"), move || close.set(true))));
    let dialog = w::modal(ui, t("Personal label"), content, true);
    let _ = dialog.body().bind(move || { if close.get() { dialog.close(); } });
}
