//! Settings > Plugins, and a plugin's panel (`docs/design/plugins.md`).

use std::rc::Rc;

use freespeak_core::plugins::installed::Installed;
use freespeak_core::widget::Action as WAction;
use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::core::Insets;
use remedy_ui::layout::Align;
use remedy_ui::reactive::{untrack, Signal};
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use crate::fs::{Fs, Overlay};
use crate::lang::t;
use crate::settings::{help, section, Keep};
use crate::tf;

pub fn tab(ui: &Ui, fs: &Fs, _keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    fs.act_on(0, |m| m.plugins_ready());
    let col = w::column(ui).fill_width().gap(unit * 6.0);
    col.child(installed_list(ui, fs)).child(add(ui, fs))
}

/// Rebuilt when what `key` reads of the plugins changes: a panel's view updating must not
/// rebuild the cards (and drop a setting being typed or an open Remove).
fn live<K: PartialEq + Clone + 'static>(ui: &Ui, fs: &Fs, key: impl Fn(&crate::model::Model) -> K + 'static, build: impl Fn(&Ui, &Fs) -> Vec<El> + 'static) -> El {
    let unit = ui.theme().spacing.unit;
    let col = w::column(ui).fill_width().gap(unit * 3.0);
    let (c2, u, f, rev) = (col.clone(), ui.clone(), fs.clone(), fs.revs.plugins);
    let f0 = fs.clone();
    let shown = remedy_ui::reactive::Memo::new(move || {
        rev.get();
        f0.with(&key)
    });
    col.bind(move || {
        shown.with(|_| ());
        untrack(|| {
            c2.clear();
            for el in build(&u, &f) {
                let _ = c2.clone().child(el);
            }
        });
    })
}

fn installed_list(ui: &Ui, fs: &Fs) -> El {
    let body = live(ui, fs, |m| (m.plugins.list.clone(), m.plugins.problems.clone(), m.plugins.errors.clone()), |u, f| {
        let list = f.with(|m| m.plugins.list.clone());
        let mut out = Vec::new();
        if list.is_empty() {
            out.push(help(u, t("No plugins yet. A plugin is a Lua file that adds commands, a panel or notifications to your own FreeSpeak.")));
        }
        for p in list {
            out.push(card(u, f, &p));
        }
        for why in f.with(|m| m.plugins.problems.clone()) {
            out.push(w::text(u, tf!("Could not read a plugin: {}", why)).variant("small"));
        }
        out
    });
    section(ui, t("Your plugins")).opened().child(body).into()
}

fn card(ui: &Ui, fs: &Fs, p: &Installed) -> El {
    let unit = ui.theme().spacing.unit;
    let id = p.manifest.id.clone();
    let state = match (&p.paused, p.enabled) {
        (Some(why), _) => tf!("Paused: {}", why),
        (None, true) => t("On").to_owned(),
        (None, false) => t("Off").to_owned(),
    };
    let on = Signal::new(p.enabled && p.paused.is_none());
    let (f1, id1) = (fs.clone(), id.clone());
    let switch = w::switch(ui, tf!("Turn {} on", p.manifest.name), on).bind(move || {
        let v = on.get();
        let (f, id) = (f1.clone(), id1.clone());
        untrack(move || {
            let was = f.with(|m| m.plugins.list.iter().find(|x| x.manifest.id == id).map(|x| x.enabled && x.paused.is_none()));
            if was.is_some_and(|w| w != v) {
                f.act_on(0, move |m| m.plugin_enable(&id, v));
            }
        });
    });
    let title = w::row(ui)
        .fill_width()
        .gap(unit * 2.0)
        .align(Align::Center)
        .child(w::heading(ui, 3, p.manifest.name.clone()).grow(1.0))
        .child(w::badge(ui, state))
        .child(w::text(ui, tf!("Version {}", p.manifest.version)).variant("small"));
    let mut col = w::column(ui).fill_width().gap(unit * 2.0).child(title);
    if !p.manifest.about.is_empty() {
        col = col.child(w::text(ui, p.manifest.about.clone()));
    }
    col = col.child(switch);
    let asks = crate::plugins::granted(&p.grant);
    col = col.child(w::text(ui, if asks.is_empty() { t("It may only use its own commands and panel.").to_owned() } else { tf!("It may: {}", asks.join("; ")) }).variant("small"));
    if !p.manifest.commands.is_empty() {
        let cmds: Vec<String> = p.manifest.commands.iter().map(|c| if c.about.is_empty() { format!("/{}", c.name) } else { format!("/{} ({})", c.name, c.about) }).collect();
        col = col.child(w::text(ui, tf!("Commands: {}", cmds.join(", "))).variant("small"));
    }
    if let Some(e) = fs.with(|m| m.plugins.errors.get(&id).cloned()) {
        col = col.child(w::text(ui, tf!("Last problem: {}", e)).variant("small"));
    }
    for field in &p.manifest.settings {
        let value = p.settings.iter().find(|(k, _)| *k == field.key).map_or_else(|| field.default.clone(), |(_, v)| v.clone());
        let input = w::text_input(ui, field.label.clone());
        input.set_value(&value);
        let (f, id2, key, i2) = (fs.clone(), id.clone(), field.key.clone(), input.clone());
        let input = input.on_submit(move || {
            let (id, key, v) = (id2.clone(), key.clone(), i2.value());
            f.act_on(0, move |m| m.plugin_setting(&id, &key, v));
        });
        let (f, id2, key, i2) = (fs.clone(), id.clone(), field.key.clone(), input.clone());
        let el = input.el().on_focus_change(move |focused| {
            if !focused {
                let (id, key, v) = (id2.clone(), key.clone(), i2.value());
                let same = f.with(|m| m.plugins.list.iter().find(|x| x.manifest.id == id).and_then(|x| x.settings.iter().find(|(k, _)| *k == key).map(|(_, s)| s.clone())));
                if same.as_deref() != Some(v.as_str()) {
                    f.act_on(0, move |m| m.plugin_setting(&id, &key, v));
                }
            }
        });
        col = col.child(w::field(ui, &field.label, el));
    }
    let code = Signal::new(false);
    let source = p.source.clone();
    let code_box = crate::settings::when(
        ui,
        move || code.get(),
        {
            let u = ui.clone();
            move || w::card(&u).fill_width().padding(Insets::all(u.theme().spacing.unit * 3.0)).child(w::text(&u, source.clone()).variant("code").selectable(true))
        },
    );
    let sure = Signal::new(false);
    let see = w::button(ui, t("See the code"), move || code.update(|v| *v = !*v)).variant("quiet");
    let remove = w::button(ui, t("Remove"), move || sure.set(true)).variant("quiet");
    let (f, id3, name) = (fs.clone(), id.clone(), p.manifest.name.clone());
    let confirm = crate::settings::when(ui, move || sure.get(), {
        let u = ui.clone();
        move || {
            let (f, id) = (f.clone(), id3.clone());
            w::wrap(&u)
                .gap(u.theme().spacing.unit * 2.0)
                .align(Align::Center)
                .child(w::text(&u, tf!("Remove {}? What it saved goes too.", name)))
                .child(w::button(&u, t("Remove"), move || {
                    let id = id.clone();
                    f.act_on(0, move |m| m.plugin_remove(&id));
                }).variant("danger"))
                .child(w::button(&u, t("Cancel"), move || sure.set(false)).variant("quiet"))
        }
    });
    let actions = w::wrap(ui).gap(unit * 2.0).child(see).child(remove);
    col = col.child(actions).child(confirm).child(code_box);
    w::card(ui).fill_width().padding(Insets::all(unit * 4.0)).semantics(Semantics::new(Role::Group).label(p.manifest.name.clone())).child(col)
}

fn add(ui: &Ui, fs: &Fs) -> El {
    let f1 = fs.clone();
    let pick = w::button(ui, t("Add a plugin…"), move || {
        crate::views::chat::open_file(&f1, t("Add a plugin"), vec![(t("Plugin").to_owned(), vec!["lua".to_owned()])], |f, p| f.act(move |m| m.plugin_open_file(&p)));
    });
    let pending = live(ui, fs, |m| (m.plugins.pending.as_ref().map(|p| p.0.clone()), m.plugins.list.clone()), |u, f| {
        let unit = u.theme().spacing.unit;
        let Some((_, m)) = f.with(|m| m.plugins.pending.clone()) else { return Vec::new() };
        let old = f.with(|x| x.plugins.list.iter().find(|p| p.manifest.id == m.id).map(|p| p.manifest.version.clone()));
        let mut col = w::column(u).fill_width().gap(unit * 2.0).child(w::heading(u, 3, m.name.clone()));
        if let Some(old) = old {
            col = col.child(w::text(u, tf!("This updates it from version {} to {}.", old, m.version)));
        } else {
            col = col.child(w::text(u, tf!("Version {}", m.version)).variant("small"));
        }
        if !m.about.is_empty() {
            col = col.child(w::text(u, m.about.clone()));
        }
        let asks = crate::plugins::asks(&m);
        if asks.is_empty() {
            col = col.child(w::text(u, t("It asks for nothing beyond its own commands and panel.")));
        } else {
            col = col.child(w::text(u, t("It asks to:")).variant("strong"));
            for a in asks {
                col = col.child(w::text(u, format!("• {a}")));
            }
        }
        if m.host.is_some() {
            col = col.child(help(u, t("It also has a host part, which someone who manages a hub's bots can add there as a host bot.")));
        }
        col = col.child(help(u, t("Plugins run on this device, in a sandbox, and can only do what you allow here. Add plugins only from people you trust.")));
        let (fa, fc) = (f.clone(), f.clone());
        let buttons = w::wrap(u)
            .gap(unit * 2.0)
            .child(w::button(u, tf!("Add {}", m.name), move || fa.act(|m| m.plugin_approve())).variant("primary"))
            .child(w::button(u, t("Cancel"), move || fc.act(|m| m.plugin_cancel())).variant("quiet"));
        vec![w::card(u).fill_width().padding(Insets::all(unit * 4.0)).semantics(Semantics::new(Role::Group).label(t("Add a plugin"))).child(col.child(buttons))]
    });
    section(ui, t("Add a plugin")).opened().child(help(ui, t("A plugin is one .lua file. You see what it asks for before it is added."))).child(pick).child(pending).into()
}

/// The open plugin's panel, over the session.
pub fn panel(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let f1 = fs.clone();
    let done = w::button(ui, t("Done"), move || f1.overlay.set(Overlay::None)).variant("quiet");
    let title = {
        let (f, rev) = (fs.clone(), fs.revs.plugins);
        w::heading(ui, 1, move || {
            rev.get();
            f.with(|m| m.plugins.open.as_ref().and_then(|id| m.plugins.panels().into_iter().find(|(p, _)| p == id).map(|(_, t)| t)).unwrap_or_default())
        })
        .grow(1.0)
    };
    let head = w::wrap(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(title).child(done);
    let body = live(ui, fs, |m| m.plugins.open.clone().map(|id| (m.plugins.views.get(&id).cloned(), id)), |u, f| {
        let Some(id) = f.with(|m| m.plugins.open.clone()) else { return Vec::new() };
        let Some(view) = f.with(|m| m.plugins.views.get(&id).cloned()) else {
            return vec![w::text(u, t("This plugin's panel is not ready, or the plugin is off or paused.")).variant("small")];
        };
        let f2 = f.clone();
        let on: crate::views::home_board::OnPress = Rc::new(move |button: &str, a: &WAction| {
            if matches!(a, WAction::Click) {
                let (id, b) = (id.clone(), button.to_owned());
                f2.act_on(0, move |m| m.plugin_button(&id, &b));
            }
        });
        vec![crate::views::home_board::element_el(u, &view, &on)]
    });
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .gap(unit * 4.0)
        .padding(Insets::symmetric(unit * 5.0, unit * 6.0))
        .semantics(Semantics::new(Role::Group).label(t("Plugin panel")))
        .child(head)
        .child(w::scroll(ui).fill_width().child(body))
}
