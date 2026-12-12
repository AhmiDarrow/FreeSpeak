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
    for &permission in &p.manifest.permissions {
        let granted = p.grant.has(permission);
        let on = Signal::new(granted);
        let (f, id) = (fs.clone(), id.clone());
        let control = w::check(ui, t(permission.describe()), on).bind(move || {
            let value = on.get();
            if value != granted { untrack(|| f.act_on(0, |m| m.plugin_permission(&id, permission, value))); }
        });
        col = col.child(control);
    }
    for host in &p.manifest.web {
        let granted = p.grant.web.contains(host);
        let on = Signal::new(granted);
        let (f, id, host) = (fs.clone(), id.clone(), host.clone());
        let control = w::check(ui, tf!("Reach {} on the web", host), on).bind(move || {
            let value = on.get();
            if value != granted { untrack(|| f.act_on(0, |m| m.plugin_web_permission(&id, &host, value))); }
        });
        col = col.child(control);
    }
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
        let old = f.with(|x| x.plugins.list.iter().find(|p| p.manifest.id == m.id).map(|p| p.manifest.clone()));
        let mut col = w::column(u).fill_width().gap(unit * 2.0).child(w::heading(u, 3, m.name.clone()));
        if let Some(old) = &old {
            col = col.child(w::text(u, tf!("This updates it from version {} to {}.", old.version, m.version)));
        } else {
            col = col.child(w::text(u, tf!("Version {}", m.version)).variant("small"));
        }
        if !m.about.is_empty() {
            col = col.child(w::text(u, m.about.clone()));
        }
        if let Some(old) = &old {
            // What `installed::approved_for` adds: only what the earlier version did not ask for.
            let new = crate::plugins::granted(&m.more_than(&old.grant_all()));
            if new.is_empty() {
                col = col.child(w::text(u, t("It asks for nothing new.")));
            } else {
                col = col.child(w::text(u, t("It also asks to:")).variant("strong"));
                for a in new {
                    col = col.child(w::text(u, format!("• {a}")));
                }
            }
            col = col.child(help(u, t("Its settings and saved data carry over, and what you switched off stays off.")));
        } else {
            let asks = crate::plugins::asks(&m);
            if asks.is_empty() {
                col = col.child(w::text(u, t("It asks for nothing beyond its own commands and panel.")));
            } else {
                col = col.child(w::text(u, t("It asks to:")).variant("strong"));
                for a in asks {
                    col = col.child(w::text(u, format!("• {a}")));
                }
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
pub fn panel(ui: &Ui, fs: &Fs, win: &remedy_ui::Window) -> El {
    let win = win.clone();
    let unit = ui.theme().spacing.unit;
    let f1 = fs.clone();
    let done = w::icon_button(ui, w::Icon::Close, t("Done"), move || f1.overlay.set(Overlay::None)).variant("quiet");
    let title = {
        let (f, rev) = (fs.clone(), fs.revs.plugins);
        w::heading(ui, 1, move || {
            rev.get();
            f.with(|m| m.plugins.open.as_ref().and_then(|id| m.plugins.panels().into_iter().find(|(p, _)| p == id).map(|(_, t)| t)).unwrap_or_default())
        })
        .grow(1.0)
    };
    let head = w::wrap(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(title).child(done);
    let body = live(ui, fs, |m| m.plugins.open.clone().map(|id| (m.plugins.views.get(&id).cloned(), m.plugins.list.iter().find(|p| p.manifest.id == id && p.enabled && p.paused.is_none()).map(|p| p.grant.clone()), id)), move |u, f| {
        let Some(id) = f.with(|m| m.plugins.open.clone()) else { return Vec::new() };
        let Some(view) = f.with(|m| m.plugins.views.get(&id).cloned()) else {
            let why = f.with(|m| m.plugins.errors.get(&id).cloned()).unwrap_or_else(|| t("This plugin's panel is not ready, or the plugin is off or paused.").into());
            return vec![w::text(u, why).variant("small")];
        };
        let grant = f.with(|m| m.plugins.list.iter().find(|p| p.manifest.id == id && p.enabled && p.paused.is_none()).map(|p| p.grant.clone()));
        let Some(grant) = grant else { return Vec::new() };
        let form_plugin = id.clone();
        let f2 = f.clone();
        let on: crate::views::home_board::OnPress = Rc::new(move |button: &str, a: &WAction| {
            if matches!(a, WAction::Click) {
                let (id, b) = (id.clone(), button.to_owned());
                f2.act_on(0, move |m| m.plugin_button(&id, &b));
            }
        });
        let entry = f.with(|m| m.custom_themes.find(crate::themes::current(m).id).cloned());
        let art = entry.as_ref().map(|e| e.art.get_or_init(|| Rc::new(crate::themes::custom::art::Art::new(e.pkg.clone()))).clone()).unwrap_or_default();
        let cx = crate::themes::custom::api::Cx::new(f, &win, entry, art);
        vec![crate::views::home_board::panel_element(u, &view, &on, &|control, props, children| {
            if !grant.allows_control(control) { return w::spacer(u); }
            match control {
                freespeak_core::widget::NativeControl::Hub => crate::views::session::sidebar(u, f),
                freespeak_core::widget::NativeControl::Markup => panel_markup(u, f, &form_plugin, props).unwrap_or_else(|why| w::text(u, why).variant("error")),
                freespeak_core::widget::NativeControl::Trust => crate::stage::trust_strip(u, f),
                _ => crate::themes::custom::api::build(u, &cx, control.name(), &PanelProps { props, press: &on }, children),
            }
        })]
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

/// RemedyUI checks element types and bindings before mounting a layout. The
/// scope belongs to this form alone. Commands deliver its values on a press.
fn panel_markup(ui: &Ui, fs: &Fs, plugin: &str, props: &freespeak_core::widget::ControlProps) -> Result<El, String> {
    use remedy_ui::markup::{self, spec, Binding, Markup, Scope, Widgets};
    let source = props.get("source").ok_or_else(|| t("ui.markup needs a layout").to_owned())?;
    let layout = Markup::parse("plugin panel", source).map_err(|e| e.to_string())?;
    let mut count = 0;
    let mut nodes = vec![&layout.root];
    while let Some(n) = nodes.pop() {
        count += 1;
        if count > 64 { return Err(t("A plugin form can contain up to 64 controls").into()); }
        nodes.extend(&n.children);
    }
    let uses = spec::check(&layout, &spec::built_in()).map_err(|e| e.to_string())?;
    if uses.signals.len() > 24 { return Err(t("A plugin form can have up to 24 bindings").into()); }
    let mut scope = Scope::new();
    let mut fields = Vec::new();
    let typed = TYPED.with(|all| {
        let mut all = all.borrow_mut();
        let form = all.entry(plugin.to_owned()).or_default();
        if form.0 != *source {
            *form = (source.clone(), Default::default());
        }
        form.1.clone()
    });
    for (name, kind) in uses.signals {
        let sent = props.get(&name).map(String::as_str).unwrap_or_default();
        // What was typed survives the panel being rebuilt, unless the plugin set a new value.
        let value = typed.get(&name).filter(|(was, _)| was == sent).map_or(sent, |(_, now)| now.as_str());
        let number = || value.parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or_default();
        let binding = match kind {
            spec::Kind::Text => Binding::Text(Signal::new(value.to_owned())),
            spec::Kind::Flag => Binding::Flag(Signal::new(value == "true")),
            spec::Kind::Number => Binding::Number(Signal::new(number())),
            spec::Kind::Choice => Binding::Choice(Signal::new(value.parse::<usize>().unwrap_or_default().min(127))),
            spec::Kind::Items => Binding::Items(Signal::new(value.lines().take(128).map(str::to_owned).collect())),
            spec::Kind::Level => Binding::Level(Signal::new(Some(number().clamp(0.0, 1.0) as f32))),
            _ => return Err(tf!("Unsupported binding {}", name)),
        };
        scope = scope.bind(&name, binding.clone());
        let (b, form, field, sent) = (binding.clone(), plugin.to_owned(), name.clone(), sent.to_owned());
        let _ = remedy_ui::reactive::Effect::new(move || {
            let Some(now) = form_value(&b) else { return };
            TYPED.with(|all| {
                if let Some(entry) = all.borrow_mut().get_mut(&form) {
                    entry.1.insert(field.clone(), (sent.clone(), now));
                }
            });
        });
        fields.push((name, binding));
    }
    let fields = Rc::new(fields);
    for name in uses.commands {
        let (fields, f, id, action) = (fields.clone(), fs.clone(), plugin.to_owned(), name.clone());
        scope = scope.command(&name, move || {
            let mut values = freespeak_core::widget::ControlProps::new();
            for (key, binding) in fields.iter() {
                if let Some(value) = form_value(binding) {
                    values.insert(key.clone(), value);
                }
            }
            f.act_on(0, |m| m.plugin_form(&id, &action, values));
        });
    }
    markup::build_markup(ui, &layout, &scope, &Widgets::new()).map_err(|e| e.to_string())
}

/// A form field's value as a plugin is sent it; `None` for a kind it is not sent.
fn form_value(binding: &remedy_ui::markup::Binding) -> Option<String> {
    use remedy_ui::markup::Binding;
    Some(match binding {
        Binding::Text(s) => s.with(|v| v.chars().take(4096).collect()),
        Binding::Flag(s) => s.get().to_string(),
        Binding::Number(s) => s.get().to_string(),
        Binding::Choice(s) => s.get().to_string(),
        _ => return None,
    })
}

/// A field's value as last sent by the plugin and as typed since.
type Typed = std::collections::HashMap<String, (String, String)>;

thread_local! {
    /// Each plugin form's typed values, with the layout they belong to.
    static TYPED: std::cell::RefCell<std::collections::HashMap<String, (String, Typed)>> = Default::default();
}

/// Component arguments are values. A named button handler goes back to the
/// plugin just like an ordinary panel button when the user presses it.
struct PanelProps<'a> {
    props: &'a freespeak_core::widget::ControlProps,
    press: &'a crate::views::home_board::OnPress,
}

impl crate::themes::custom::api::Props for PanelProps<'_> {
    fn word(&self, k: &str) -> Option<String> { self.props.get(k).cloned() }
    fn num(&self, k: &str) -> Option<f64> { self.props.get(k)?.parse::<f64>().ok().filter(|n| n.is_finite()) }
    fn switch(&self, k: &str) -> Option<bool> { self.props.get(k)?.parse().ok() }
    fn text(&self, k: &str) -> Option<crate::themes::custom::api::Txt> { self.word(k).map(crate::themes::custom::api::Txt::Fixed) }
    fn flag(&self, k: &str) -> Option<Signal<bool>> { self.switch(k).map(Signal::new) }
    fn number(&self, k: &str) -> Option<Signal<f64>> { self.num(k).map(Signal::new) }
    fn range(&self, k: &str) -> Option<(f64, f64)> {
        let (lo, hi) = self.props.get(k)?.split_once(',')?;
        let (lo, hi) = (lo.trim().parse::<f64>().ok()?, hi.trim().parse::<f64>().ok()?);
        (lo.is_finite() && hi.is_finite() && lo < hi).then_some((lo, hi))
    }
    fn action(&self, k: &str) -> Option<Rc<dyn Fn(remedy_ui::script::serde_json::Value)>> {
        let id = self.word(k)?;
        let press = self.press.clone();
        Some(Rc::new(move |_| press(&id, &WAction::Click)))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn plugins_can_place_every_theme_component_offered_to_lua() {
        for part in crate::themes::custom::api::ELEMENTS.iter().filter(|e| e.lua) {
            assert!(freespeak_core::widget::NativeControl::parse(part.name).is_some(), "{}", part.name);
        }
    }
}
