//! Local notification choices shared by all text-node menus.
use freespeak_core::frame::unix_millis;
use freespeak_core::settings::{NodeAlertMode, NodeNotifications};
use remedy_ui::widgets::MenuItem;

use crate::fs::Fs;
use crate::lang::t;

const HOUR_MS: u64 = 60 * 60 * 1_000;

fn available(m: &crate::model::Model, hub: [u8; 16], node: u32) -> bool {
    m.session_ref().is_some_and(|s| !s.is_dm && s.roster_id == Some(hub) && s.can_open_text(node))
}

fn change(fs: &Fs, hub: [u8; 16], node: u32, edit: impl FnOnce(&mut NodeNotifications)) {
    fs.act_on(0, |m| {
        if available(m, hub, node) {
            m.change_settings(|settings| {
                let mut prefs = settings.node_notifications(hub, node);
                edit(&mut prefs);
                settings.set_node_notifications(hub, node, prefs);
            });
        }
    });
}

pub(crate) fn menu(fs: &Fs, hub: [u8; 16], node: u32) -> Option<MenuItem> {
    if !fs.with(|m| available(m, hub, node)) {
        return None;
    }
    let f = fs.clone();
    Some(MenuItem::submenu_with(t("Notifications"), move || {
        let prefs = f.with(|m| available(m, hub, node).then(|| m.settings.node_notifications(hub, node)));
        let Some(prefs) = prefs else { return Vec::new() };
        let choices = [
            (t("Follow notification settings"), NodeAlertMode::Follow),
            (t("Mentions and replies only"), NodeAlertMode::Directed),
            (t("Quiet"), NodeAlertMode::Quiet),
        ];
        let mut items: Vec<_> = choices.into_iter().map(|(label, mode)| {
            let f = f.clone();
            MenuItem::radio(label, prefs.mode == mode, move || {
                change(&f, hub, node, |prefs| {
                    prefs.mode = mode;
                    prefs.snooze_until = 0;
                });
            })
        }).collect();
        items.push(MenuItem::separator());
        let clock = f.clone();
        items.push(MenuItem::new(t("Snooze for 1 hour"), move || {
            change(&clock, hub, node, |prefs| prefs.snooze_until = unix_millis().saturating_add(HOUR_MS));
        }).disabled(prefs.mode == NodeAlertMode::Quiet));
        if prefs.is_snoozed(unix_millis()) {
            let f = f.clone();
            items.push(MenuItem::new(t("Resume notifications"), move || {
                change(&f, hub, node, |prefs| prefs.snooze_until = 0);
            }));
        }
        items
    }))
}
