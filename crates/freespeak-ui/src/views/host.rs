//! Settings, Host: everything a host can change about a space. Edits go to the model's
//! `host_settings`, are saved to the space's `host_settings` file ([`Model::persist_host`]) and
//! applied to the running host at once.

use freespeak_core::host_settings::{HostSettings, ScanPolicy};
use freespeak_core::roles::{
    self, PERM_ASSIGN_ROLES, PERM_ATTACH, PERM_BAN, PERM_CREATE_ROOMS, PERM_INVITE, PERM_JOIN, PERM_KICK, PERM_MANAGE_BOTS, PERM_MANAGE_MESSAGES,
    PERM_MANAGE_ROLES, PERM_MANAGE_ROOMS, PERM_MOVE, PERM_MUTE, PERM_SEND, PERM_SPEAK, PERM_VIEW, ROLE_ADMIN, ROLE_OWNER,
};
use freespeak_core::rooms::{RoomKind, RoomOp};
use freespeak_core::{NodeKind, SCOPE_NAMES};
use remedy_ui::layout::Align;
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::style::StylePatch;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::{Model, Screen};
use crate::settings::{self as s, Keep};
use crate::tf;

// ---------------------------------------------------------------- model actions

impl Model {
    /// The running host, when a hosted space is open.
    pub(crate) fn live_host(&self) -> Option<&freespeak_core::HostHandle> {
        self.hosted().into_iter().find(|h| self.editing_host_dir != self.data_dir && h.data_dir == self.editing_host_dir)
    }

    /// Makes a room private (or not), in the settings and in the running host.
    pub fn set_room_private(&mut self, id: u32, private: bool) {
        if let Some(r) = self.host_settings.rooms.iter_mut().find(|r| r.id == id) {
            r.private = private;
        }
        if let Some(h) = self.live_host() {
            let _ = h.apply_room_op(RoomOp::SetPrivate { id, private });
        }
        self.persist_host();
    }

    /// Shows a text room's older messages and files to everyone who can open it (or not), in
    /// the settings and the running host.
    pub fn set_room_history(&mut self, id: u32, on: bool) {
        if let Some(r) = self.host_settings.rooms.iter_mut().find(|r| r.id == id) {
            r.history = on;
        }
        if let Some(h) = self.live_host() {
            let _ = h.apply_room_op(RoomOp::SetHistory { id, on });
        }
        self.persist_host();
    }

    /// Sets how many people a room holds (0 for no limit), in the settings and,
    /// once the slider rests, in the running host and the saved settings.
    pub fn set_room_limit_soon(&mut self, id: u32, max_users: u32) {
        if let Some(r) = self.host_settings.rooms.iter_mut().find(|r| r.id == id) {
            r.max_users = max_users;
        }
        // Another room's limit still waiting goes now, not lost under this one.
        if self.room_limit_soon.is_some_and(|(other, _)| other != id) {
            self.persist_host();
        }
        self.room_limit_soon = Some((id, max_users));
        self.persist_host_soon();
    }

    /// Makes an invite for a bot with the scopes ticked, to show for copying.
    pub fn add_bot_invite(&mut self) {
        let ttl = self.host_settings.invite_ttl_secs;
        let scopes = self.pending_bot_scopes;
        match self.live_host() {
            Some(h) => match h.issue_bot_invite_with_scopes(ttl, 1, scopes) {
                Ok(inv) => self.pending_bot_invite = Some(inv.to_string_token()),
                Err(e) => self.error = Some(crate::lang::error(&e)),
            },
            None if matches!(self.screen, Screen::Session(_)) => self.error = Some(t("Start hosting this hub to issue a bot invite.").into()),
            None => self.error = Some(t("Open the hub, then add a bot from Host settings.").into()),
        }
    }

    /// Stops a bot.
    pub fn stop_bot(&mut self, fp: &str) {
        let res = self.live_host().map(|h| h.stop_bot(fp));
        if let Some(Err(e)) = res {
            self.error = Some(crate::lang::error(&e));
        }
    }

    /// Changes what a bot may do, in the host and then in the settings.
    pub fn set_bot_scope(&mut self, fp: &str, bit: u32, on: bool) {
        let mut scopes = self.host_settings.roles.bot_scopes_of(fp);
        if on {
            scopes |= bit;
        } else {
            scopes &= !bit;
        }
        match self.live_host().map(|h| h.set_bot_scopes(fp, scopes)) {
            Some(Err(e)) => self.error = Some(crate::lang::error(&e)),
            Some(Ok(())) => self.host_settings.roles.set_bot_scopes(fp.to_owned(), scopes),
            None => {}
        }
    }

    /// The last bot actions this device saw, newest first.
    pub fn bot_audit_lines(&self) -> Vec<String> {
        let Some(h) = self.live_host() else { return Vec::new() };
        let Ok(entries) = h.bot_audit_recent(12) else { return Vec::new() };
        entries
            .iter()
            .rev()
            .map(|e| {
                let fp = if e.bot_fingerprint.len() > 8 { &e.bot_fingerprint[..8] } else { e.bot_fingerprint.as_str() };
                format!("{}  {}  {}", e.action.as_str(), fp, e.detail)
            })
            .collect()
    }

    /// Lifts a ban.
    pub fn unban_member(&mut self, fp: &str) {
        self.host_settings.roles.unban(fp);
        self.persist_host();
    }

    /// Lifts a mute for everyone.
    pub fn unmute_member(&mut self, fp: &str) {
        if let Err(e) = self.host_settings.roles.set_muted(fp.to_owned(), false) {
            self.error = Some(crate::lang::error(&e));
        }
        self.persist_host();
    }
}

/// Changes the host settings with `f`, then saves and applies them.
fn edit_host(fs: &Fs, f: impl FnOnce(&mut HostSettings)) {
    fs.act(|m| {
        f(&mut m.host_settings);
        m.persist_host();
    });
}

// ---------------------------------------------------------------- small pieces

fn host_toggle(ui: &Ui, fs: &Fs, label: &str, get: impl Fn(&HostSettings) -> bool + 'static, set: impl Fn(&mut HostSettings, bool) + 'static) -> El {
    let sig = s::host_value(fs, get, set);
    w::row(ui).fill_width().child(w::switch(ui, label.to_owned(), sig))
}

fn host_slider(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    range: (f64, f64, f64),
    get: impl Fn(&HostSettings) -> f64 + 'static,
    set: impl Fn(&mut HostSettings, f64) + 'static,
    shown: impl Fn(f64) -> String + 'static,
) -> El {
    let sig = s::host_value_soon(fs, get, set);
    s::value_slider(ui, label, sig, range.0, range.1, range.2, shown)
}

/// A slider over a log scale from `lo` to `hi` for a number of the host settings.
fn host_log_slider(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    (lo, hi): (f64, f64),
    get: impl Fn(&HostSettings) -> u32 + 'static,
    set: impl Fn(&mut HostSettings, u32) + 'static,
) -> El {
    let get = std::rc::Rc::new(get);
    let get_value = {
        let g = get.clone();
        move |hs: &HostSettings| g(hs)
    };
    let sig = s::host_value_soon(fs, move |hs| s::log_pos(f64::from(get(hs)), lo, hi), move |hs, p| set(hs, s::log_value(p, lo, hi) as u32));
    // The number written is the setting itself, not the nearest point on the slider.
    let shown = {
        let (rev, f, get) = (fs.revs.settings, fs.clone(), std::rc::Rc::new(get_value));
        move || {
            rev.get();
            sig.get();
            f.with(|m| get(&m.host_settings)).to_string()
        }
    };
    s::value_slider_words(ui, label, sig, 0.0, 1000.0, 1.0, shown)
}

/// A warning-colored line.
fn warn_text(ui: &Ui, text: String) -> El {
    w::text(ui, text).variant("small").style(StylePatch::default().foreground(ui.theme().colors.warn))
}

// ---------------------------------------------------------------- reaching this space

#[derive(Clone, PartialEq, Eq, Hash)]
enum Line {
    /// A quiet line.
    Plain(String),
    /// A lamp, lit or not, and what it says.
    Lamp(bool, String),
    /// The router's own words.
    Mono(String),
    /// A line that needs a look.
    Warn(String),
    /// A hub on this PC's relay and how many are connected to it through it, with a
    /// button that disconnects everyone in it.
    Hub([u8; 16], String),
}

/// What is true now about how people reach this space (shown while it is open).
fn reach_lines(m: &Model) -> Vec<Line> {
    use freespeak_core::portmap::Reach;
    let Some(h) = m.live_host() else { return vec![Line::Plain(t("Shown while this hub is open.").to_owned())] };
    let r = h.reachability();
    let hs = &m.host_settings;
    // What is open now, not only what the settings ask for: a mapping or a relay
    // can still be up a moment after it is turned off.
    let open_now = matches!(r.router, Reach::Open { .. })
        || r.relay_up
        || r.app_relay_up
        || matches!(r.ipv6, freespeak_core::portmap::Reach6::Open { .. });
    if !hs.relay_here && !hs.open_router_port && hs.relay.trim().is_empty() && !open_now {
        return vec![Line::Lamp(true, t("This hub works on this home network only. Nothing on this PC is open to the internet for it.").to_owned())];
    }
    let mut out = if hs.relay_here { app_relay_lines(m) } else { Vec::new() };
    if r.app_relay_up && !matches!(r.router, Reach::Open { .. }) {
        return out.into_iter().chain(v6_lines(&r.ipv6)).collect();
    }
    if !hs.open_router_port && !r.relay_up {
        return out.into_iter().chain(v6_lines(&r.ipv6)).collect();
    }
    let (good, line) = match (&r.router, r.relay_up) {
        (Reach::Open { public, via }, _) => (true, tf!("Anyone can join from anywhere: your router forwards {} ({}).", public, via)),
        (_, true) => (true, t("Anyone can join from anywhere, through the relay.").to_string()),
        (Reach::Shared { .. }, false) => (false, t("Your provider shares this connection's address with others, so nobody outside can reach it directly. Add a relay below.").to_string()),
        (Reach::Closed(_), false) => (false, t("Your router did not open the port. People on this network can join; for everyone else, add a relay below or forward port 7420 on your router.").to_string()),
        (Reach::Unknown, false) => (false, t("Checking how people outside can reach this hub…").to_string()),
    };
    out.push(Line::Lamp(good, line));
    if let Reach::Closed(why) = &r.router {
        out.push(Line::Mono(why.clone()));
    }
    out.extend(v6_lines(&r.ipv6));
    if r.relay.is_some() && !r.relay_up {
        out.push(Line::Warn(t("The relay is not reachable yet; this hub keeps trying.").to_owned()));
    }
    out
}

fn v6_lines(v6: &freespeak_core::portmap::Reach6) -> Vec<Line> {
    use freespeak_core::portmap::Reach6;
    match v6 {
        Reach6::Open { addr, how } => vec![Line::Lamp(true, tf!("People with IPv6 can join directly at {} ({}).", addr, how))],
        Reach6::Unconfirmed { addr, why } => vec![Line::Plain(tf!("Invites also carry this computer's IPv6 address, {}. It works where your router's firewall lets people in; that could not be confirmed ({}).", addr, why))],
        Reach6::NoAddress => vec![Line::Plain(t("This connection has no IPv6 address.").to_owned())],
        Reach6::Unknown => Vec::new(),
    }
}

/// How this PC's relay stands: whether people outside reach it, and the hubs on it.
fn app_relay_lines(m: &Model) -> Vec<Line> {
    use freespeak_core::portmap::Reach;
    let port = m.settings.relay_port;
    let Some(relay) = &m.app_relay else {
        return vec![match &m.app_relay_error {
            Some(why) => Line::Warn(tf!("This PC's relay could not start: {}", why)),
            None => Line::Plain(t("Starting this PC's relay…").to_owned()),
        }];
    };
    let public = !m.settings.relay_public.trim().is_empty();
    let mut out = vec![match relay.router() {
        Reach::Open { public, .. } => Line::Lamp(true, tf!("Friends anywhere can join: your router forwards this PC's relay at {}.", public)),
        _ if public => Line::Lamp(true, tf!("Friends anywhere can join through this PC's relay at {}, if port {} is forwarded to this PC.", m.settings.relay_public.trim(), relay.port())),
        Reach::Shared { .. } => Line::Lamp(false, t("People outside your network can't reach you: your provider shares this connection's address. Ask your provider for a public address, or use a relay someone else runs (below).").to_owned()),
        Reach::Closed(_) => Line::Lamp(false, tf!("People outside your network can't reach you: your router did not open port {}. Forward it to this PC on your router, or ask your provider.", relay.port())),
        Reach::Unknown if m.settings.relay_map_port => Line::Plain(tf!("Asking your router to open port {}…", relay.port())),
        Reach::Unknown => Line::Lamp(false, tf!("People outside your network can't reach you until port {} is forwarded to this PC on your router and its public address is set below.", port)),
    }];
    if let Reach::Closed(why) = relay.router() {
        out.push(Line::Mono(why));
    }
    let slots = relay.slots();
    let key = freespeak_core::identity::DeviceIdentity::load(&freespeak_core::paths::DataDir::new(m.data_dir.clone()).identity()).map(|i| i.public_key().to_vec()).unwrap_or_default();
    for (id, h) in m.hosted_by_id() {
        if !h.wants_app_relay() || (m.editing_host_dir != m.data_dir && h.data_dir != m.editing_host_dir) {
            continue;
        }
        let group = std::fs::read(freespeak_core::paths::DataDir::new(h.data_dir.clone()).group_id()).unwrap_or_default();
        let slot = freespeak_core::relay::slot_id(&key, Some(&group));
        let n = slots.iter().find(|(s, _)| *s == slot).map_or(0, |(_, n)| *n);
        let name = m.roster.space(&id).map(|s| s.name.clone()).or_else(|| m.roster.friend(&id).map(|f| f.name.clone())).unwrap_or_default();
        out.push(Line::Hub(id, tf!("{}: {} connected through this PC's relay", name, n)));
    }
    out
}

fn reach(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let body = w::column(ui).fill_width().gap(unit * 2.0);
    let tick = s::ticker(fs, &body, 1500);
    let rev = fs.revs.settings;
    let lines = Signal::new(fs.with(reach_lines));
    let f0 = fs.clone();
    let _ = Effect::new(move || {
        rev.get();
        tick.get();
        let now = f0.with(reach_lines);
        if untrack(|| lines.get()) != now {
            lines.set(now);
        }
    });
    let list = w::column(ui).fill_width().gap(unit);
    let (u, f1) = (ui.clone(), fs.clone());
    let _ = w::for_each(&list, lines, |l| l.clone(), move |l| match l {
        Line::Plain(text) => s::help(&u, text),
        Line::Lamp(on, text) => w::row(&u).gap(unit * 2.0).align(Align::Center).child(w::lamp(&u, text.clone(), Signal::new(*on)).layout(|l| l.shrink = 0.0)).child(s::help(&u, text)),
        Line::Mono(text) => w::text(&u, text.clone()).variant("code"),
        Line::Warn(text) => warn_text(&u, text.clone()),
        Line::Hub(id, text) => {
            let (f, id) = (f1.clone(), *id);
            let off = w::button(&u, t("Disconnect everyone"), move || {
                f.act(move |m| {
                    if let Some((_, h)) = m.hosted_by_id().into_iter().find(|(i, _)| *i == id) {
                        let _ = h.drop_clients();
                    }
                })
            })
            .variant("quiet");
            w::row(&u).gap(unit * 2.0).align(Align::Center).child(s::help(&u, text)).child(off)
        }
    });
    let relay = s::host_text(ui, fs, t("Relay (optional)"), "relay.example.org:7430", |hs| hs.relay.clone(), |hs, v| hs.relay = v, true);
    let on_relay = Memo::new({
        let f = fs.clone();
        move || {
            rev.get();
            f.with(|m| m.host_settings.relay_here && m.editing_host_dir == m.data_dir)
        }
    });
    let relay_settings = show(ui, move || on_relay.get(), {
        let (u, f) = (ui.clone(), fs.clone());
        move || {
            w::column(&u)
                .fill_width()
                .gap(unit * 2.0)
                .child(s::text_setting(&u, &f, t("This PC's relay port"), "7430", |st| st.relay_port.to_string(), |st, v| {
                    if let Ok(p) = v.trim().parse::<u16>() {
                        st.relay_port = p;
                    }
                }))
                .child(s::help(&u, t("On Windows, the installer lets FreeSpeak take connections for this relay on port 7430 on private networks. For another port, add a firewall rule for it, or Windows asks the first time someone connects.")))
                .child(s::toggle(&u, &f, t("Ask my router to open the relay's port (UPnP or NAT-PMP)"), |st| st.relay_map_port, |st, v| st.relay_map_port = v))
                .child(s::text_setting(&u, &f, t("Public address (only when you forward the port by hand)"), "203.0.113.7", |st| st.relay_public.clone(), |st, v| st.relay_public = v))
                .child(s::help(&u, t("One relay on this PC serves every hub you host for friends over the internet, on one port. It carries only your own hubs, and only encrypted traffic it cannot read. These apply to all of them, at once.")))
        }
    })
    .el();
    body.child(friends_switch(ui, fs))
        .child(list)
        .child(relay_settings)
        .child(host_toggle(ui, fs, t("Ask my router to open the port (UPnP or NAT-PMP)"), |hs| hs.open_router_port, |hs, v| hs.open_router_port = v))
        .child(relay)
        .child(s::help(ui, t("A relay someone else runs, for when people outside cannot reach this PC at all (no port can be opened, or your provider shares your address). It passes along this hub's encrypted traffic and cannot read anything or pose as this hub. Anyone can run one with `freespeak relay`. Changes apply the next time the hub opens.")))
}

/// "Friends over the internet": puts this hub on this PC's relay and lets its router open
/// its port; off, the hub is for this home network only. Turning it on the first time
/// shows what that opens, and the host chooses.
fn friends_switch(ui: &Ui, fs: &Fs) -> El {
    let get = |m: &Model| m.host_settings.relay_here;
    let sig = Signal::new(fs.with(get));
    let rev = fs.revs.settings;
    let f1 = fs.clone();
    let _ = Effect::new(move || {
        rev.get();
        let now = f1.with(get);
        if untrack(|| sig.get()) != now {
            sig.set(now);
        }
    });
    confirm_friends(
        fs,
        move || sig.get(),
        move || sig.set(false),
        get,
        |m, on| {
            m.host_settings.relay_here = on;
            m.host_settings.open_router_port = on;
            m.persist_host();
        },
        |m| m.live_host().map_or(freespeak_core::net::DEFAULT_PORT, |h| h.local_addr.port()),
    );
    w::column(ui)
        .fill_width()
        .gap(unit_of(ui) * 0.5)
        .child(w::row(ui).fill_width().child(w::switch(ui, t("Friends over the internet").to_owned(), sig)))
        .child(s::help(ui, t("On: friends on other networks can join with an invite, through this PC's relay. Off: this hub works on this home network only.")))
}

/// Applies a friends-over-the-internet choice (`on`, a switch or a radio) to the model with
/// `apply`, once it differs from `get`. Turning it on the first time shows what that opens;
/// "Only my home network" there calls `back_off`, which puts the control back.
pub fn confirm_friends(
    fs: &Fs,
    on: impl Fn() -> bool + 'static,
    back_off: impl Fn() + 'static,
    get: fn(&Model) -> bool,
    apply: fn(&mut Model, bool),
    hub_port: fn(&Model) -> u16,
) {
    let f2 = fs.clone();
    let back_off = std::rc::Rc::new(back_off);
    let _ = Effect::new(move || {
        let on = on();
        untrack(|| {
            if f2.with(get) == on {
                return;
            }
            let set = move |f: &Fs, on: bool| {
                f.act(move |m| {
                    apply(m, on);
                    if on && !m.settings.relay_warned {
                        m.change_settings(|s| s.relay_warned = true);
                    }
                })
            };
            if !on || f2.with(|m| m.settings.relay_warned) {
                return set(&f2, on);
            }
            let Some(ui) = f2.app().and_then(|a| a.windows().first().and_then(remedy_ui::Window::ui)) else { return };
            let (port, hub_port) = f2.with(|m| (m.settings.relay_port, hub_port(m)));
            let (fa, back) = (f2.clone(), back_off.clone());
            w::dialog(&ui, t("Let friends join over the internet?"), friends_warning(port, hub_port), vec![
                w::DialogButton::new(t("Allow friends over the internet"), "primary", move || set(&fa, true)),
                w::DialogButton::new(t("Only my home network"), "quiet", move || back()),
            ]);
        });
    });
}

fn unit_of(ui: &Ui) -> f32 {
    ui.theme().spacing.unit
}

/// What turning on friends over the internet opens, in plain words.
pub fn friends_warning(port: u16, hub_port: u16) -> String {
    [
        tf!("What opens: port {} on this PC (its relay, shared by every hub you host for friends) and port {} (this hub), reachable from the internet if your router forwards them. FreeSpeak asks it to.", port, hub_port),
        t("Who can connect: anyone can knock, but only someone with an invite to one of your hubs gets in.").to_owned(),
        t("What they see: everything is encrypted from each device to your PC. The relay and your network see only that encrypted traffic, and the addresses it comes from.").to_owned(),
        t("It may still not work: some routers refuse, and some providers share one address among many homes, so nothing from outside gets through. FreeSpeak tells you if so.").to_owned(),
        t("To turn it off, switch Friends over the internet off here. Nothing stays open.").to_owned(),
    ]
    .join("\n\n")
}

// ---------------------------------------------------------------- roles and permissions

/// The permissions a role can have, as (name, bit, only in Advanced).
fn permission_bits() -> Vec<(&'static str, u32, bool)> {
    vec![
        (t("View"), PERM_VIEW, false),
        (t("Join"), PERM_JOIN, false),
        (t("Speak"), PERM_SPEAK, false),
        (t("Send"), PERM_SEND, false),
        (t("Mention everyone"), roles::PERM_MENTION_EVERYONE, false),
        (t("Attach"), PERM_ATTACH, false),
        (t("Add nodes"), PERM_CREATE_ROOMS, false),
        (t("Edit nodes"), PERM_MANAGE_ROOMS, false),
        (t("Delete messages"), PERM_MANAGE_MESSAGES, false),
        (t("Kick"), PERM_KICK, false),
        (t("Ban"), PERM_BAN, false),
        (t("Mute"), PERM_MUTE, false),
        (t("Give roles"), PERM_ASSIGN_ROLES, true),
        (t("Edit roles"), PERM_MANAGE_ROLES, true),
        (t("Bots"), PERM_MANAGE_BOTS, false),
        (t("Move"), PERM_MOVE, true),
        (t("Invite"), PERM_INVITE, true),
    ]
}

fn role_ids(fs: &Fs) -> Vec<u32> {
    fs.with(|m| m.host_settings.roles.roles.iter().map(|r| r.id).collect())
}

/// One role: its name, and a check for each permission.
fn role_block(ui: &Ui, fs: &Fs, id: u32, adv: Signal<usize>) -> El {
    let unit = ui.theme().spacing.unit;
    let Some((name, builtin)) = fs.with(|m| m.host_settings.roles.role(id).map(|r| (r.name.clone(), r.builtin))) else { return ui.el("role") };
    let mut head = w::row(ui).gap(unit * 3.0).align(Align::Center).child(w::text(ui, name.clone()).variant("strong"));
    if builtin {
        head = head.child(w::text(ui, t("built-in")).variant("small"));
    } else {
        let f = fs.clone();
        let del = w::button(ui, t("Delete"), move || {
            edit_host(&f, |hs| {
                let _ = hs.roles.delete_role(id);
                hs.pull_member_shortcuts();
            })
        })
        .variant("quiet");
        head = head.child(s::hide_when(del, move || adv.get() == 0));
    }
    let block = w::column(ui).fill_width().gap(unit).child(head);
    if id == ROLE_OWNER {
        return block.child(s::help(ui, t("All permissions")));
    }
    let mut checks = w::wrap(ui).fill_width().gap(unit * 3.0);
    for (label, bit, only_advanced) in permission_bits() {
        let sig = s::host_value(
            fs,
            move |hs| hs.roles.role(id).is_some_and(|r| r.permissions & bit == bit),
            move |hs, on| {
                if let Some(r) = hs.roles.role_mut(id) {
                    if on {
                        r.permissions |= bit;
                    } else {
                        r.permissions &= !bit;
                    }
                }
                hs.pull_member_shortcuts();
            },
        );
        let mut check = w::check(ui, label, sig);
        if builtin && id == ROLE_ADMIN {
            check = check.disabled(true);
        }
        if only_advanced {
            check = s::hide_when(check, move || adv.get() == 0);
        }
        checks = checks.child(check);
    }
    block.child(checks)
}

fn roles_editor(ui: &Ui, fs: &Fs, keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    let adv = keep.host_advanced;
    let ids = Signal::new(role_ids(fs));
    let (rev, f0) = (fs.revs.settings, fs.clone());
    let _ = Effect::new(move || {
        rev.get();
        let now = role_ids(&f0);
        if untrack(|| ids.get()) != now {
            ids.set(now);
        }
    });
    let list = w::column(ui).fill_width().gap(unit * 3.0);
    let (u, f) = (ui.clone(), fs.clone());
    let _ = w::for_each(&list, ids, |id| *id, move |id| role_block(&u, &f, *id, adv));

    // A new role, by name (Advanced).
    let name = w::text_input(ui, t("New role")).placeholder(t("Name"));
    let (f1, fld) = (fs.clone(), name.clone());
    let add = std::rc::Rc::new(move || {
        let typed = fld.value();
        let (f2, fld2) = (f1.clone(), fld.clone());
        f2.act(move |m| {
            if m.host_settings.roles.add_custom_role(&typed, roles::MEMBER_PERMS).is_ok() {
                fld2.set_value("");
                m.persist_host();
            }
        });
    });
    let a2 = add.clone();
    let name = name.on_submit(move || a2());
    let new_role = w::row(ui)
        .fill_width()
        .gap(unit * 2.0)
        .align(Align::Center)
        .child(w::text(ui, t("New role")).layout(|l| l.shrink = 0.0))
        .child(name.el().grow(1.0))
        .child(w::button(ui, t("Add"), move || add()).variant("quiet"));
    let new_role = s::hide_when(new_role, move || adv.get() == 0);

    s::section(ui, t("Roles and permissions"))
        .child(s::help(ui, t("The owner always has every permission. Per-node overrides hide or open a node for a role.")))
        .child(list)
        .child(new_role).into()
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Choices {
    rooms: Vec<(u32, String)>,
    roles: Vec<(u32, String)>,
}

fn choices(m: &Model) -> Choices {
    Choices {
        rooms: m.host_settings.rooms.iter().map(|r| (r.id, r.name.clone())).collect(),
        roles: m.host_settings.roles.roles.iter().filter(|r| r.id != ROLE_OWNER).map(|r| (r.id, r.name.clone())).collect(),
    }
}

/// An index into `ids` that sets `current` to the id picked.
fn pick(ids: Vec<u32>, current: Signal<u32>) -> Signal<usize> {
    let start = ids.iter().position(|i| *i == untrack(|| current.get())).unwrap_or(0);
    if let Some(id) = ids.get(start) {
        untrack(|| current.set(*id));
    }
    let idx = Signal::new(start);
    let _ = Effect::new(move || {
        if let Some(id) = ids.get(idx.get()) {
            current.set(*id);
        }
    });
    idx
}

/// The override for the room and role the editor is on, if there is one.
fn current_override(hs: &HostSettings, room: u32, role: u32) -> Option<roles::RoomOverride> {
    hs.roles.overrides().iter().find(|o| o.room_id == room && o.role_id == role).cloned()
}

fn override_editor(ui: &Ui, fs: &Fs, keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    let items = Signal::new(vec![fs.with(choices)]);
    let (rev, f0) = (fs.revs.settings, fs.clone());
    let _ = Effect::new(move || {
        rev.get();
        let now = f0.with(choices);
        if untrack(|| items.get()) != vec![now.clone()] {
            items.set(vec![now]);
        }
    });
    let holder = w::column(ui).fill_width().gap(unit * 3.0);
    let (u, f) = (ui.clone(), fs.clone());
    let _ = w::for_each(&holder, items, |c| c.clone(), move |c| override_body(&u, &f, c, keep));
    s::section(ui, t("Node override"))
        .child(s::help(ui, t("Replace selected permissions for one role in one node. Clear to use the hub default.")))
        .child(holder).into()
}

fn override_body(ui: &Ui, fs: &Fs, c: &Choices, keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    let (room, role) = (keep.override_room, keep.override_role);
    let room_ids: Vec<u32> = c.rooms.iter().map(|r| r.0).collect();
    let role_ids: Vec<u32> = c.roles.iter().map(|r| r.0).collect();
    let room_idx = pick(room_ids, room);
    let role_idx = pick(role_ids, role);
    let room_names: Vec<String> = if c.rooms.is_empty() { vec![t("Node").to_owned()] } else { c.rooms.iter().map(|r| r.1.clone()).collect() };
    let role_names: Vec<String> = if c.roles.is_empty() { vec![t("Role").to_owned()] } else { c.roles.iter().map(|r| r.1.clone()).collect() };
    let pickers = w::wrap(ui)
        .gap(unit * 2.0)
        .child(w::select(ui, t("Node").to_owned(), room_names, room_idx))
        .child(w::select(ui, t("Role").to_owned(), role_names, role_idx));

    let mut checks = w::wrap(ui).fill_width().gap(unit * 3.0);
    let adv = keep.host_advanced;
    for (label, bit, only_advanced) in permission_bits() {
        let sig = s::host_value(
            fs,
            move |hs| {
                let cur = current_override(hs, room.get(), role.get());
                let base = hs.roles.role(role.get()).map_or(0, |r| r.permissions);
                if cur.as_ref().is_some_and(|o| o.mask & bit != 0) {
                    cur.is_some_and(|o| o.permissions & bit != 0)
                } else {
                    base & bit != 0
                }
            },
            move |hs, on| {
                let (room_id, role_id) = untrack(|| (room.get(), role.get()));
                let cur = current_override(hs, room_id, role_id);
                let base = hs.roles.role(role_id).map_or(0, |r| r.permissions);
                let mut perms = cur.as_ref().map_or(base, |o| o.permissions);
                let mask = cur.as_ref().map_or(0, |o| o.mask) | bit;
                if on {
                    perms |= bit;
                } else {
                    perms &= !bit;
                }
                let _ = hs.roles.set_override(roles::RoomOverride { room_id, role_id, permissions: perms, mask });
            },
        );
        // The same permissions as the role grid: the rarer ones only in Advanced.
        let mut check = w::check(ui, label, sig);
        if only_advanced {
            check = s::hide_when(check, move || adv.get() == 0);
        }
        checks = checks.child(check);
    }

    // The room itself: private, and how many people it holds.
    let private = s::model_value(
        fs,
        move |m| m.host_settings.rooms.iter().find(|r| r.id == room.get()).is_some_and(|r| r.private),
        move |m, on| {
            let id = untrack(|| room.get());
            m.set_room_private(id, on);
        },
    );
    let limit = s::model_value(
        fs,
        move |m| m.host_settings.rooms.iter().find(|r| r.id == room.get()).map_or(0.0, |r| f64::from(r.max_users)),
        move |m, v| {
            let id = untrack(|| room.get());
            m.set_room_limit_soon(id, v.round() as u32);
        },
    );
    let has_room = Memo::new({
        let (rev, f) = (fs.revs.settings, fs.clone());
        move || {
            rev.get();
            let id = room.get();
            f.with(|m| m.host_settings.rooms.iter().any(|r| r.id == id))
        }
    });
    let room_part = s::when(ui, move || has_room.get(), {
        let u = ui.clone();
        move || {
            let sl = s::value_slider(&u, t("User limit (0 = none)"), limit, 0.0, 64.0, 1.0, |v| format!("{v:.0}"));
            w::column(&u).fill_width().gap(unit * 2.0).child(w::check(&u, t("Private node"), private)).child(sl)
        }
    });
    let summary = w::text(ui, {
        let (f, rev) = (fs.clone(), fs.revs.settings);
        move || {
            rev.get();
            let (room_id, role_id) = (room.get(), role.get());
            f.with(|m| {
                let hs = &m.host_settings;
                let Some(node) = hs.room(room_id) else { return String::new() };
                let perms = hs.roles.effective_for_role(role_id, Some(room_id));
                let reason = if current_override(hs, room_id, role_id).is_some() {
                    t("This role has a node override.")
                } else {
                    t("This node uses the hub's role permissions.")
                };
                let access = if perms & PERM_VIEW == 0 {
                    t("This role cannot see the node.")
                } else {
                    match node.kind {
                        RoomKind::Text if perms & PERM_SEND != 0 => t("This role can read and send messages here."),
                        RoomKind::Text => t("This role can read here."),
                        RoomKind::Voice if perms & PERM_JOIN == 0 => t("This role can see this voice node."),
                        RoomKind::Voice if perms & PERM_SPEAK != 0 => t("This role can join and speak here."),
                        RoomKind::Voice => t("This role can join and listen here."),
                    }
                };
                format!("{access} {reason}")
            })
        }
    }).variant("muted");
    let audience = w::text(ui, {
        let (f, rev) = (fs.clone(), fs.revs.settings);
        move || {
            rev.get();
            let room_id = room.get();
            f.with(|m| {
                let hs = &m.host_settings;
                let Some(node) = hs.room(room_id) else { return String::new() };
                let required = match node.kind {
                    RoomKind::Text => PERM_VIEW,
                    RoomKind::Voice => PERM_VIEW | PERM_JOIN,
                };
                let names = hs.roles.roles.iter()
                    .filter(|role| hs.roles.effective_for_role(role.id, Some(room_id)) & required == required)
                    .map(|role| role.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                match node.kind {
                    RoomKind::Text => tf!("Roles that may read: {}", names),
                    RoomKind::Voice => tf!("Roles that may join: {}", names),
                }
            })
        }
    }).variant("muted");
    let access = s::hide_when(w::column(ui).fill_width().child(audience).child(summary)
        .child(s::help(ui, t("Individual node guest access is separate."))), move || !has_room.get());
    let has_override = Memo::new({
        let (rev, f) = (fs.revs.settings, fs.clone());
        move || {
            rev.get();
            let (a, b) = (room.get(), role.get());
            f.with(|m| current_override(&m.host_settings, a, b).is_some())
        }
    });
    let clear = s::when(ui, move || has_override.get(), {
        let (u, f) = (ui.clone(), fs.clone());
        move || {
            let f = f.clone();
            w::button(&u, t("Clear override"), move || {
                let (a, b) = untrack(|| (room.get(), role.get()));
                edit_host(&f, |hs| hs.roles.clear_override(a, b));
            })
            .variant("quiet")
        }
    });
    w::column(ui).fill_width().gap(unit * 3.0).child(pickers).child(access).child(checks).child(room_part).child(clear)
}

// ---------------------------------------------------------------- bots

fn scope_text(name: &str, label: &str) -> String {
    format!("{name}  —  {label}")
}

fn bot_block(ui: &Ui, fs: &Fs, fp: &str) -> El {
    let unit = ui.theme().spacing.unit;
    let (f, fp1) = (fs.clone(), fp.to_owned());
    let stop = w::button(ui, t("Stop"), move || {
        let fp = fp1.clone();
        f.act(move |m| m.stop_bot(&fp));
    })
    .variant("quiet");
    let head = w::row(ui).gap(unit * 3.0).align(Align::Center).child(w::text(ui, tf!("bot  {}", fp))).child(stop);
    let mut col = w::column(ui).fill_width().gap(unit).child(head);
    for (name, bit, label) in SCOPE_NAMES {
        let (bit, fp2, fp3) = (*bit, fp.to_owned(), fp.to_owned());
        let sig = s::model_value(fs, move |m| m.host_settings.roles.bot_has_scope(&fp2, bit), move |m, on| m.set_bot_scope(&fp3, bit, on));
        col = col.child(w::check(ui, scope_text(name, label), sig));
    }
    col
}

/// Resolve the target for each click. A joined hub still checks every
/// request on its host, including the role and scopes being assigned.
enum PluginHost<'a> {
    Local(&'a freespeak_core::HostHandle),
    Joined(&'a freespeak_core::client::ClientHandle, bool),
}

fn plugin_host(m: &Model, hub: [u8; 16]) -> Option<PluginHost<'_>> {
    if m.roster.space(&hub)?.role == freespeak_core::roster::SpaceRole::Host {
        return m.hosted_by_id().into_iter().find(|(id, _)| *id == hub).map(|(_, h)| PluginHost::Local(h));
    }
    let s = m.session_ref().filter(|s| s.roster_id == Some(hub) && !s.is_dm)?;
    if !s.role_state.has(&s.own_fp, None, PERM_MANAGE_BOTS) { return None; }
    let crate::model::Live::Client(c) = &s.live else { return None };
    Some(PluginHost::Joined(c, s.role_state.has(&s.own_fp, None, roles::PERM_WRITE_BOT_SCRIPTS)))
}

pub(crate) fn can_manage_plugins(m: &Model, hub: [u8; 16]) -> bool { plugin_host(m, hub).is_some() }

/// Install a plugin's host part into this hub's native, scoped bot runtime.
pub fn hub_plugins(ui: &Ui, fs: &Fs, hub: [u8; 16]) -> El {
    fs.act_on(0, |m| m.plugins_ready());
    let revision = Signal::new(0u32);
    let scopes = Signal::new(0u32);
    let mut col = w::column(ui).fill_width().gap(ui.theme().spacing.unit * 2.0)
        .child(w::heading(ui, 2, t("Hub plugins")));
    if !fs.with(|m| can_manage_plugins(m, hub)) {
        return col.child(s::help(ui, t("Open this hub to manage its plugins.")));
    }
    let can_install = fs.with(|m| match plugin_host(m, hub) {
        Some(PluginHost::Joined(c, scripts)) => { let _ = c.request_bots(); scripts }
        Some(PluginHost::Local(_)) => true,
        None => false,
    });
    if can_install {
        let candidates = Signal::new(fs.with(|m| m.plugins.list.iter().filter_map(|p| p.manifest.host.clone()).collect::<Vec<_>>()));
        let picker = fs.clone();
        col = col.child(w::button(ui, t("Choose plugin file…"), move || {
            crate::views::chat::open_file(&picker, t("Add a plugin"), vec![(t("Plugin").into(), vec!["lua".into()])], move |f, path| {
                if f.overlay.get_untracked().ok() != Some(crate::fs::Overlay::HubSettings(hub)) { return; }
                let result = crate::plugins::read_plugin(&path).and_then(|(_, manifest)| manifest.host.ok_or_else(|| t("This plugin has no host part.").to_owned()));
                match result {
                    Ok(part) => candidates.update(|parts| {
                        parts.retain(|old| old.name != part.name);
                        parts.push(part);
                    }),
                    Err(why) => f.act(|m| m.error = Some(why)),
                }
            });
        }));
        col = col.child(s::help(ui, t("Choose what the plugin can do in this hub. It joins with the Member role.")));
        for (name, bit, label) in SCOPE_NAMES {
            let bit = *bit;
            let on = Signal::new(false);
            let _ = Effect::new(move || {
                let enabled = on.get();
                scopes.update(|v| if enabled { *v |= bit } else { *v &= !bit });
            });
            col = col.child(w::check(ui, scope_text(name, label), on));
        }
        let choices = w::column(ui).fill_width();
        let (f, u) = (fs.clone(), ui.clone());
        let _ = w::for_each(&choices, candidates, |part| (part.name.clone(), part.script.clone(), part.web.clone()), move |part| {
            let part = part.clone();
            let f = f.clone();
            let mut row = w::column(&u).fill_width();
            if !part.web.is_empty() {
                row = row.child(s::help(&u, &tf!("{} can contact {}", part.name, part.web.join(", "))));
            }
            row.child(w::button(&u, tf!("Install {} in this hub", part.name), move || {
                f.act(|m| {
                    let config = part.bot_config();
                    let result = match plugin_host(m, hub) {
                        Some(PluginHost::Local(h)) => h.put_host_bot(config, scopes.get(), roles::ROLE_MEMBER).map(|_| ()),
                        Some(PluginHost::Joined(c, true)) => c.put_bot(0, &config, scopes.get(), roles::ROLE_MEMBER).map(|_| ()),
                        _ => return,
                    };
                    match result {
                        Ok(()) => revision.update(|v| *v += 1),
                        Err(e) => m.error = Some(crate::lang::error(&e)),
                    }
                });
            }))
        });
        col = col.child(choices);
    }
    let list = w::column(ui).fill_width();
    let (slot, u, f) = (list.clone(), ui.clone(), fs.clone());
    let remote = fs.with(|m| matches!(plugin_host(m, hub), Some(PluginHost::Joined(..))));
    let updates = fs.revs.plugins;
    let list = list.bind(move || {
        revision.get();
        if remote { updates.get(); }
        untrack(|| {
            slot.clear();
            let result = f.with(|m| match plugin_host(m, hub) {
                Some(PluginHost::Local(h)) => Some(h.host_bots().map(|bots| bots.into_iter().map(|b| (b.config, true)).collect::<Vec<_>>())),
                Some(PluginHost::Joined(_, scripts)) => m.plugins.hub_bots.as_ref().filter(|(id, _)| *id == hub)
                    .map(|(_, bots)| Ok(bots.iter().map(|b| (b.clone(), scripts || !b.is_script())).collect())),
                None => None,
            });
            match result {
                Some(Ok(bots)) => for (bot, editable) in bots {
                    let (id, enabled) = (bot.id, bot.enabled);
                    let f = f.clone();
                    let (remove_fs, dialog_ui) = (f.clone(), u.clone());
                    let name = bot.name.clone();
                    let remove = w::button(&u, tf!("Remove {}", name), move || {
                        let f = remove_fs.clone();
                        w::dialog(&dialog_ui, tf!("Remove {}?", name), t("This removes the plugin from this hub."), vec![
                            w::DialogButton::new(t("Remove"), "danger", move || {
                                f.act(|m| {
                                    let res = match plugin_host(m, hub) {
                                        Some(PluginHost::Local(h)) => h.remove_host_bot(id),
                                        Some(PluginHost::Joined(c, _)) => c.remove_bot(id).map(|_| ()),
                                        None => return,
                                    };
                                    match res {
                                        Ok(()) => revision.update(|v| *v += 1),
                                        Err(e) => m.error = Some(crate::lang::error(&e)),
                                    }
                                });
                            }),
                            w::DialogButton::new(t("Cancel"), "quiet", || {}),
                        ]);
                    }).variant("quiet").disabled(!editable);
                    let label = if enabled { tf!("Disable {}", bot.name) } else { tf!("Enable {}", bot.name) };
                    let toggle = w::button(&u, label, move || {
                        f.act(|m| {
                            let res = match plugin_host(m, hub) {
                                Some(PluginHost::Local(h)) => h.enable_host_bot(id, !enabled),
                                Some(PluginHost::Joined(c, _)) => c.enable_bot(id, !enabled).map(|_| ()),
                                None => return,
                            };
                            match res {
                                Ok(()) => revision.update(|v| *v += 1),
                                Err(e) => m.error = Some(crate::lang::error(&e)),
                            }
                        });
                    }).disabled(!editable);
                    let _ = slot.clone().child(w::wrap(&u).child(toggle).child(remove));
                },
                Some(Err(e)) => { let _ = slot.clone().child(w::text(&u, crate::lang::error(&e)).variant("error")); }
                None => {}
            }
        });
    });
    let col = col.child(list);
    if remote { col } else { col.child(bots(ui, fs)) }
}

pub fn bots(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    // The scopes the next invite will carry.
    let mut scopes = w::column(ui).fill_width().gap(unit);
    for (name, bit, label) in SCOPE_NAMES {
        let bit = *bit;
        let sig = s::model_value(
            fs,
            move |m| m.pending_bot_scopes & bit != 0,
            move |m, on| {
                if on {
                    m.pending_bot_scopes |= bit;
                } else {
                    m.pending_bot_scopes &= !bit;
                }
            },
        );
        scopes = scopes.child(w::check(ui, scope_text(name, label), sig));
    }
    let f1 = fs.clone();
    let add = w::button(ui, t("Add bot"), move || f1.act(Model::add_bot_invite)).variant("quiet");
    // The invite just made.
    let (rev, f2) = (fs.revs.settings, fs.clone());
    let invite = Memo::new(move || {
        rev.get();
        f2.with(|m| m.pending_bot_invite.clone())
    });
    let invite_part = s::when(ui, move || invite.with(|i| i.is_some()), {
        let (u, f) = (ui.clone(), fs.clone());
        move || {
            let f = f.clone();
            let copy = w::button(&u, t("Copy invite"), move || {
                f.act(|m| {
                    if let Some(tok) = m.pending_bot_invite.clone() {
                        m.copy_text = Some(tok);
                    }
                })
            })
            .variant("quiet");
            w::column(&u)
                .fill_width()
                .gap(unit * 2.0)
                .child(s::help(&u, t("Give this invite to the bot process (one use):")))
                .child(w::text(&u, move || invite.get().unwrap_or_default()).variant("code").selectable(true))
                .child(copy)
        }
    });
    // The bots in this space.
    let fps = Signal::new(fs.with(|m| m.host_settings.roles.bots().to_vec()));
    let (rev, f3) = (fs.revs.settings, fs.clone());
    let _ = Effect::new(move || {
        rev.get();
        let now = f3.with(|m| m.host_settings.roles.bots().to_vec());
        if untrack(|| fps.get()) != now {
            fps.set(now);
        }
    });
    let list = w::column(ui).fill_width().gap(unit * 3.0);
    let (u, f4) = (ui.clone(), fs.clone());
    let _ = w::for_each(&list, fps, |fp| fp.clone(), move |fp| bot_block(&u, &f4, fp));
    let any = Memo::new(move || fps.with(|l| !l.is_empty()));
    let list_part = s::when(ui, move || any.get(), {
        let (u, list) = (ui.clone(), list.clone());
        move || s::section(&u, t("Bots in this hub")).child(list.clone()).into()
    });
    // What bots did lately, while this space is open.
    let audit = w::column(ui).fill_width().gap(unit * 0.5);
    let tick = s::ticker(fs, &audit, 2000);
    let lines = Signal::new(fs.with(|m| m.bot_audit_lines()));
    let (rev, f5) = (fs.revs.settings, fs.clone());
    let _ = Effect::new(move || {
        rev.get();
        tick.get();
        let now = f5.with(|m| m.bot_audit_lines());
        if untrack(|| lines.get()) != now {
            lines.set(now);
        }
    });
    let u = ui.clone();
    let _ = w::for_each(&audit, lines, |l| l.clone(), move |l| w::text(&u, l.clone()).variant("small"));
    let audit_any = Memo::new(move || lines.with(|l| !l.is_empty()));
    let audit_part = s::when(ui, move || audit_any.get(), {
        let (u, audit) = (ui.clone(), audit.clone());
        move || w::column(&u).fill_width().gap(unit).child(crate::views::caption(&u, t("Recent bot actions (this device)"))).child(audit.clone())
    });
    s::section(ui, t("Bots"))
        .child(s::help(ui, t("A bot joins with a host-issued invite and is an MLS member, like a person. Every scope starts off — tick only what you want this bot to do. You can mute or remove it instantly.")))
        .child(s::section(ui, t("Scopes for the next invite")).child(scopes))
        .child(add)
        .child(invite_part)
        .child(list_part)
        .child(audit_part).into()
}

// ---------------------------------------------------------------- bans

fn bans(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let entries = |m: &Model| -> Vec<(String, bool)> {
        m.host_settings.roles.banned().iter().map(|f| (f.clone(), true)).chain(m.host_settings.roles.muted().iter().map(|f| (f.clone(), false))).collect()
    };
    let list = Signal::new(fs.with(entries));
    let (rev, f0) = (fs.revs.settings, fs.clone());
    let _ = Effect::new(move || {
        rev.get();
        let now = f0.with(entries);
        if untrack(|| list.get()) != now {
            list.set(now);
        }
    });
    let rows = w::column(ui).fill_width().gap(unit * 2.0);
    let (u, f) = (ui.clone(), fs.clone());
    let _ = w::for_each(&rows, list, |e| e.clone(), move |(fp, is_ban)| {
        let who = f.with(|m| match &m.screen {
            Screen::Session(s) if s.session_dir == m.editing_host_dir => s.members.iter().find(|x| x.fingerprint == *fp).map(|x| x.name.clone()),
            _ => None,
        })
        .unwrap_or_default();
        let tag = if *is_ban { t("banned") } else { t("muted for everyone") };
        let label = if who.is_empty() { format!("{tag}  ·  {fp}") } else { format!("{who}  ·  {tag}  ·  {fp}") };
        let (text, tip) = if *is_ban { (t("Unban"), t("They can join again with an invite.")) } else { (t("Unmute"), t("Their voice is passed on again.")) };
        let (f2, fp2, ban) = (f.clone(), fp.clone(), *is_ban);
        let button = w::button(&u, text, move || {
            let fp = fp2.clone();
            f2.act(move |m| if ban { m.unban_member(&fp) } else { m.unmute_member(&fp) });
        })
        .variant("quiet");
        w::tooltip(&button, tip);
        w::row(&u)
            .fill_width()
            .gap(unit * 3.0)
            .align(Align::Center)
            .child(w::text(&u, label).variant("code").grow(1.0).selectable(true))
            .child(button.layout(|l| l.shrink = 0.0))
    });
    let any = Memo::new(move || list.with(|l| !l.is_empty()));
    let none = s::when(ui, move || !any.get(), {
        let u = ui.clone();
        move || s::help(&u, t("Nobody is banned or muted for everyone. Moderators do that from a member's name in the node list."))
    });
    s::section(ui, t("Banned and muted")).child(rows).child(none).into()
}

// ---------------------------------------------------------------- the tab

fn simple_rest(ui: &Ui, fs: &Fs) -> El {
    s::section(ui, t("Invite defaults")).child(host_slider(
        ui,
        fs,
        t("TTL (days)"),
        (1.0, 90.0, 1.0),
        |hs| (hs.invite_ttl_secs / 86400) as f64,
        |hs, v| hs.invite_ttl_secs = v.round() as u64 * 86400,
        |v| format!("{v:.0}"),
    )).into()
}

fn advanced_rest(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::host_settings::{MAX_MAX_CONNECTIONS, MIN_MAX_CONNECTIONS};
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let f = fs.clone();
    let share_off = move || {
        rev.get();
        !f.with(|m| m.host_settings.screenshare_enabled)
    };
    let invites = s::section(ui, t("Invites, limits, retention"))
        .child(host_slider(ui, fs, t("Max uses for new invite codes and expiring links (0 = unlimited)"), (0.0, 1000.0, 1.0), |hs| f64::from(hs.invite_max_uses), |hs, v| hs.invite_max_uses = v.round() as u32, |v| format!("{v:.0}")))
        .child(host_log_slider(ui, fs, t("Max members (0 = unlimited)"), (0.0, 1_000_000.0), |hs| hs.max_members, |hs, v| hs.max_members = v))
        .child(host_log_slider(
            ui,
            fs,
            t("Most people connected at once"),
            (f64::from(MIN_MAX_CONNECTIONS), f64::from(MAX_MAX_CONNECTIONS)),
            |hs| hs.max_connections,
            |hs, v| hs.max_connections = v,
        ))
        .child(s::help(ui, t("Members online and people joining, together. Each connection costs the host a little memory and upload; past this, new connections are turned away until someone leaves.")))
        .child(host_slider(ui, fs, t("Chat retention (days, 0 = keep all)"), (0.0, 3650.0, 1.0), |hs| f64::from(hs.retention_days), |hs, v| hs.retention_days = v.round() as u32, |v| format!("{v:.0}")))
        .child(s::help(ui, t("Applies to the host's own message log, each time the hub opens. Messages saved before 0.3.0 have no date and are kept. Members' devices keep their own history; see Settings → Chat → History.")));
    let bitrate = host_slider(
        ui,
        fs,
        t("Highest share bitrate (Mbit/s)"),
        (1.0, 50.0, 0.5),
        |hs| f64::from(hs.screen_max_kbps) / 1000.0,
        |hs, v| hs.screen_max_kbps = (v * 1000.0) as u32,
        |v| format!("{v:.1}"),
    )
    .disabled(share_off);
    let sharing = s::section(ui, t("Screen sharing in this hub"))
        .child(host_toggle(ui, fs, t("Allow screen sharing"), |hs| hs.screenshare_enabled, |hs, v| hs.screenshare_enabled = v))
        .child(bitrate)
        .child(s::help(ui, t("Each share is held to this, whatever its sharer picks. It is relayed by this computer, so it counts against your upload.")));
    let policies = vec![(t("Optional").to_owned(), ScanPolicy::Optional), (t("Off").to_owned(), ScanPolicy::Off), (t("Requested").to_owned(), ScanPolicy::Requested)];
    let folder = fs.with(|m| freespeak_core::paths::DataDir::new(m.editing_host_dir.clone()).host_space().display().to_string());
    let invites = invites.child(host_toggle(ui, fs, t("Members can issue invites"), |hs| hs.members_can_invite, |hs, v| hs.members_can_invite = v));
    let voice = s::section(ui, t("Voice bitrate"))
        .child(host_slider(ui, fs, t("Voice bitrate"), (8_000.0, 64_000.0, 1000.0), |hs| f64::from(hs.voice_bitrate), |hs, v| hs.voice_bitrate = v.round() as u32, |v| format!("{v:.0}")));
    let online = s::section(ui, t("Online"))
        .child(host_toggle(ui, fs, t("Allow members to use online GIF search"), |hs| hs.gif_search_allowed, |hs, v| hs.gif_search_allowed = v))
        .child(host_toggle(ui, fs, t("Allow sender-fetched link previews"), |hs| hs.link_previews_allowed, |hs, v| hs.link_previews_allowed = v));
    let files = s::section(ui, t("Game files"))
        .child(host_toggle(ui, fs, t("Game file area (mods, maps, configs)"), |hs| hs.game_files_enabled, |hs, v| hs.game_files_enabled = v))
        .child(host_toggle(ui, fs, t("Members can publish game files"), |hs| hs.members_can_publish_game, |hs, v| hs.members_can_publish_game = v))
        .child(w::field(ui, t("Attachment scanning policy"), s::host_segmented(ui, fs, t("Attachment scanning policy"), policies, |hs| hs.scan_policy, |hs, v| hs.scan_policy = v)));
    let connections = s::section(ui, t("Log connections"))
        .child(s::host_text(ui, fs, t("Advertise address (optional)"), "", |hs| hs.advertise.clone(), |hs, v| hs.advertise = v, false))
        .child(host_toggle(ui, fs, t("Log connections"), |hs| hs.log_connections, |hs, v| hs.log_connections = v))
        .child(s::help(ui, t("Writes connections.log in the hub's folder: when each member connects and leaves, with their name and fingerprint. No addresses, no messages.")));
    let space = s::section(ui, t("The Host Space folder")).child(w::text(ui, folder).variant("code").selectable(true));
    w::column(ui).fill_width().gap(unit * 6.0).child(invites).child(voice).child(sharing).child(online).child(files).child(connections).child(space)
}

/// The space's theme (docs/design/themes.md): which, and how firmly members get it.
pub fn space_theme(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::host_settings::ThemePolicy;
    let rev = fs.revs.settings;
    let mut themes = vec![(t("None (members choose)").to_owned(), String::new())];
    themes.extend(crate::themes::all().iter().map(|i| (t(i.name).to_owned(), i.id.to_owned())));
    // The host's own themes: members fetch them from this computer.
    themes.extend(fs.with(|m| m.custom_themes.own()).iter().map(|e| (tf!("{} (yours, sent to members)", e.pkg.manifest.name), e.id.to_owned())));
    let policies = vec![(t("Optional").to_owned(), ThemePolicy::Optional), (t("Required").to_owned(), ThemePolicy::Required), (t("Off").to_owned(), ThemePolicy::Off)];
    let f = fs.clone();
    let none = move || {
        rev.get();
        f.with(|m| m.host_settings.theme.is_empty())
    };
    let f2 = fs.clone();
    let not_required = move || {
        rev.get();
        f2.with(|m| m.host_settings.theme.is_empty() || m.host_settings.theme_policy != ThemePolicy::Required)
    };
    let theme = s::section(ui, t("Theme of this hub"))
        .child(s::help(ui, t("A theme is a whole way of presenting the hub. Built-in themes are on every member's device already.")))
        .child(w::field(ui, t("Theme"), s::host_choice(ui, fs, t("Theme"), themes, |hs| hs.theme.clone(), |hs, v| hs.theme = v)))
        .child(w::field(ui, t("For members"), s::host_segmented(ui, fs, t("For members"), policies, |hs| hs.theme_policy, |hs, v| hs.theme_policy = v)).disabled(none))
        .child(s::help(ui, t("Optional: members see it and may use their own theme instead. Required: members see it and the theme switch is hidden in this hub. Accessibility settings always win, and FreeSpeak's own safety screens look the same in every theme.")))
        .child(host_toggle(ui, fs, t("Let members whose device cannot show it join with Traditional"), |hs| hs.theme_fallback, |hs, v| hs.theme_fallback = v).disabled(not_required))
        .child(s::help(ui, t("A theme of your own is sent to members over the hub's encrypted connection when they join; each member's FreeSpeak checks it and asks them first unless they allow themes hubs send. After you change it, send the new version with the button below.")))
        .child(w::button(ui, t("Send the latest version of my theme"), {
            let f = fs.clone();
            move || f.act(Model::persist_host)
        }).variant("quiet"))
        .child(room_art(ui, fs));
    w::column(ui).fill_width().gap(ui.theme().spacing.unit * 4.0)
        .child(theme).child(s::section(ui, t("Node colours")).child(node_colours(ui, fs)))
        .child(s::section(ui, t("Node backgrounds and sounds")).child(node_themes(ui, fs)))
}

fn node_themes(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::host_settings::{NodeTheme, NodeThemes};
    let mut fields = w::column(ui).fill_width().gap(ui.theme().spacing.unit * 2.0);
    for room in fs.with(|m| m.host_settings.rooms.clone()) {
        let id = room.id;
        let kind = if room.kind == freespeak_core::rooms::RoomKind::Voice { t("Voice") } else { t("Text") };
        let node = format!("{} · {kind}", room.name);
        fields = fields.child(w::heading(ui, 3, node.clone()));
        for background in [true, false] {
            let label = if background { t("Node background") } else { t("Node sound theme") };
            let (u, f) = (ui.clone(), fs.clone());
            let selector = w::column(ui);
            let copy = selector.clone();
            let title = format!("{node} · {label}");
            let f2 = f.clone();
            let has_file = Memo::new(move || {
                f2.revs.settings.get();
                f2.with(|m| m.host_settings.node_media.contains_key(&(id, background)))
            });
            let selector = selector.bind(move || {
                let present = has_file.get();
                let options = NodeTheme::ALL.into_iter().chain(present.then_some(NodeTheme::File)).filter(|theme| !background || *theme != NodeTheme::Default)
                    .map(|theme| (super::node_style::theme_label(theme).to_owned(), theme)).collect();
                let choice = s::host_choice(&u, &f, &title, options, move |hs| {
                    let theme = hs.node_themes.get(&id).copied().unwrap_or_default();
                    match (background, theme.background) {
                        (true, NodeTheme::Default) => NodeTheme::Off,
                        (true, preset) => preset,
                        (false, _) => theme.sound,
                    }
                }, move |hs, choice| {
                    if choice != NodeTheme::File { hs.node_media.remove(&(id, background)); }
                    let theme = hs.node_themes.entry(id).or_default();
                    if background {
                        theme.background = if choice == NodeTheme::Off { NodeTheme::Default } else { choice };
                    } else {
                        theme.sound = choice;
                    }
                    if *theme == NodeThemes::default() { hs.node_themes.remove(&id); }
                });
                copy.clear();
                let _ = copy.clone().child(choice);
            });
            let (f, dir, room_name, kind) = (fs.clone(), fs.with(|m| m.editing_host_dir.clone()), room.name.clone(), room.kind);
            let apply: super::node_media::Apply = std::rc::Rc::new(move |f, data| f.act(|m| {
                if m.editing_host_dir != dir || !m.host_settings.rooms.iter().any(|r| r.id == id && r.kind == kind && r.name == room_name) { return; }
                m.host_settings.node_media.insert((id, background), data.into());
                let themes = m.host_settings.node_themes.entry(id).or_default();
                if background { themes.background = NodeTheme::File; } else { themes.sound = NodeTheme::File; }
                m.persist_host();
            }));
            let pick = w::button(ui, super::node_media::choose_label(background), move || {
                super::node_media::choose(&f, background, true, apply.clone());
            });
            let (f, u) = (fs.clone(), ui.clone());
            let preview = show(ui, move || has_file.get(), move || {
                let f = f.clone();
                w::button(&u, t("Preview hub file"), move || {
                    let file = f.with(|m| m.host_settings.node_media.get(&(id, background)).cloned());
                    if let Some(file) = file { super::node_media::preview(&f, background, file.to_string(), true, None); }
                })
            }).el();
            fields = fields.child(w::field(ui, label, selector)).child(w::wrap(ui).gap(8.0).child(pick).child(preview));
        }
    }
    fields
}

fn node_colours(ui: &Ui, fs: &Fs) -> El {
    let mut fields = w::column(ui).fill_width().gap(ui.theme().spacing.unit * 2.0);
    let rooms = fs.with(|m| m.host_settings.rooms.clone());
    for room in rooms {
        let id = room.id;
        let kind = if room.kind == freespeak_core::rooms::RoomKind::Voice { t("Voice") } else { t("Text") };
        let label = format!("{} · {kind}", room.name);
        let mut options: Vec<_> = std::iter::once((t("Default").to_owned(), None))
            .chain(super::node_style::palette().map(|(label, c)| (label.to_owned(), Some(c)))).collect();
        if let Some(c) = fs.with(|m| m.host_settings.node_colours.get(&id).copied()) {
            if !options.iter().any(|(_, value)| *value == Some(c)) {
                options.push((format!("#{c:06x}"), Some(c)));
            }
        }
        let choice = s::host_choice(ui, fs, &label, options,
            move |hs| hs.node_colours.get(&id).copied(),
            move |hs, value| {
                if let Some(c) = value { hs.node_colours.insert(id, c); } else { hs.node_colours.remove(&id); }
            });
        fields = fields.child(w::field(ui, &label, choice));
    }
    fields
}

/// The Host tab.
pub fn tab(ui: &Ui, fs: &Fs, keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    let adv = keep.host_advanced;
    let nodes = vec![
        (NodeKind::Chat.as_str().to_owned(), NodeKind::Chat),
        (NodeKind::Speak.as_str().to_owned(), NodeKind::Speak),
        (NodeKind::Combined.as_str().to_owned(), NodeKind::Combined),
        (NodeKind::Game.as_str().to_owned(), NodeKind::Game),
    ];
    let node = s::section(ui, t("Host type"))
        .child(s::host_segmented(ui, fs, t("Host type"), nodes, |hs| hs.node, |hs, n| {
            hs.node = n;
            hs.game_files_enabled = n.allows_game_files() || hs.game_files_enabled;
        }))
        .child(s::host_text(ui, fs, t("Listen address"), "", |hs| hs.bind.clone(), |hs, v| hs.bind = v, false))
        .child(
            host_slider(
                ui,
                fs,
                t("Largest attachment"),
                (0.0, 4096.0, 1.0),
                |hs| (hs.max_attachment_bytes / (1024 * 1024)) as f64,
                |hs, v| hs.max_attachment_bytes = v.round() as u64 * 1024 * 1024,
                |v| format!("{v:.0} MiB"),
            ),
        )
        .child(s::help(ui, t("0 means no limit.")))
        .child(host_slider(
            ui,
            fs,
            t("Files kept for people who were away"),
            (0.0, 64.0, 1.0),
            |hs| (hs.kept_files_max_bytes / (1024 * 1024 * 1024)) as f64,
            |hs, v| hs.kept_files_max_bytes = v.round() as u64 * 1024 * 1024 * 1024,
            |v| format!("{v:.0} GiB"),
        ))
        .child(s::help(ui, t("In nodes that show older messages, the hub keeps files too, encrypted. Past this size the oldest go. 0 means no limit.")));
    let rooms = s::section(ui, t("Nodes"))
        .child(s::help(ui, t("A hub holds text nodes and voice nodes. The default General nodes cannot be deleted.")))
        .child(host_toggle(ui, fs, t("Members can create nodes"), |hs| hs.members_can_create_rooms, |hs, v| hs.members_can_create_rooms = v))
        .child(host_toggle(ui, fs, t("Members can rename and delete nodes"), |hs| hs.members_can_edit_rooms, |hs, v| hs.members_can_edit_rooms = v))
        .child(s::help(ui, t("Show older messages and files to everyone who can open the node:")))
        .child(histories(ui, fs));
    let rest = show(ui, move || adv.get() == 1, {
        let (u, f) = (ui.clone(), fs.clone());
        move || advanced_rest(&u, &f)
    })
    .fallback({
        let (u, f) = (ui.clone(), fs.clone());
        move || simple_rest(&u, &f)
    })
    .el();
    w::column(ui).fill_width().gap(unit * 6.0)
        .child(s::section(ui, t("Reaching this hub")).opened().child(reach(ui, fs)))
        .child(node).child(rooms).child(welcome_settings(ui, fs)).child(rest)
}

/// A switch for each text node: whether whoever can open it sees its past.
fn histories(ui: &Ui, fs: &Fs) -> El {
    let (f, rev) = (fs.clone(), fs.revs.settings);
    let items = Signal::new(Vec::<(u32, String)>::new());
    let _ = Effect::new(move || {
        rev.get();
        let now: Vec<_> = f.with(|m| m.host_settings.rooms.iter().filter(|r| r.kind == RoomKind::Text).map(|r| (r.id, r.name.clone())).collect());
        items.set_if_changed(now);
    });
    let (u, f) = (ui.clone(), fs.clone());
    let list = w::column(ui).fill_width().gap(ui.theme().spacing.unit * 2.0).semantics(
        remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("Show older messages and files to everyone who can open the node:").to_owned()),
    );
    w::for_each(&list, items, |r| r.clone(), move |(id, name)| {
        let id = *id;
        let on = s::model_value(&f, move |m| m.host_settings.room(id).is_some_and(|r| r.history), move |m, on| m.set_room_history(id, on));
        w::row(&u).fill_width().child(w::switch(&u, name.clone(), on))
    })
}

pub fn defaults(ui: &Ui, fs: &Fs, keep: Keep) -> El {
    w::column(ui).fill_width().gap(ui.theme().spacing.unit * 4.0)
        .child(w::heading(ui, 2, t("Default host settings")))
        .child(s::help(ui, t("New hubs start with these settings. Open a hub’s settings to change that hub.")))
        .child(tab(ui, fs, keep)).child(space_theme(ui, fs)).child(permissions(ui, fs, keep))
}

pub fn permissions(ui: &Ui, fs: &Fs, keep: Keep) -> El {
    w::column(ui).fill_width().child(roles_editor(ui, fs, keep)).child(override_editor(ui, fs, keep)).child(bans(ui, fs))

}

fn welcome_settings(ui: &Ui, fs: &Fs) -> El {
    let notes = s::host_text(ui, fs, t("Welcome note"), "", |hs| hs.welcome_note.clone(), |hs, note| hs.set_welcome_note(&note), true);
    let rev = fs.revs.settings;
    let f = fs.clone();
    let options = Memo::new(move || {
        rev.get();
        f.with(|m| {
            let hs = &m.host_settings;
            hs.rooms.iter().filter(|room| hs.can_recommend(room))
                .map(|room| (room.kind, room.name.clone(), room.id))
                .collect::<Vec<_>>()
        })
    });
    let pickers = w::column(ui).fill_width().gap(ui.theme().spacing.unit * 2.0);
    let (u, f, holder) = (ui.clone(), fs.clone(), pickers.clone());
    let pickers = pickers.bind(move || {
        let choices = options.get();
        untrack(|| {
            holder.clear();
            for (kind, label) in [(RoomKind::Text, t("Starting text node")), (RoomKind::Voice, t("Starting voice node"))] {
                let mut values = vec![(t("No recommendation").to_owned(), 0)];
                values.extend(choices.iter().filter(|(k, _, _)| *k == kind).map(|(_, name, id)| (name.clone(), *id)));
                let _ = holder.clone().child(s::host_choice(&u, &f, label, values, move |hs| {
                    hs.recommended_room(kind).map_or(0, |room| room.id)
                }, move |hs, id| match kind {
                    RoomKind::Text => hs.welcome_text_room = id,
                    RoomKind::Voice => hs.welcome_voice_room = id,
                }));
            }
        });
    });
    s::section(ui, t("Welcome to this hub"))
        .child(s::help(ui, t("The welcome note appears to every member on Home. Starting nodes must be open to every role.")))
        .child(notes)
        .child(pickers)
        .into()
}

/// Art the host gives each room in its own theme (the theme's `[room_art]`): a house for
/// this room, a lantern for that one. Shown only when the space's theme offers room art.
fn room_art(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let holder = w::column(ui).fill_width().gap(unit * 2.0);
    let (h2, u, f) = (holder.clone(), ui.clone(), fs.clone());
    holder.clone().bind(move || {
        rev.get();
        untrack(|| {
            h2.clear();
            let (kinds, rooms) = f.with(|m| {
                let kinds: Vec<(String, String)> = m
                    .custom_themes
                    .find(&m.host_settings.theme)
                    .map(|e| e.pkg.manifest.room_art.iter().map(|(id, name)| (name.clone(), id.clone())).collect())
                    .unwrap_or_default();
                let rooms: Vec<(u32, String)> = m.host_settings.rooms.iter().map(|r| (r.id, r.name.clone())).collect();
                (kinds, rooms)
            });
            if kinds.is_empty() {
                return;
            }
            let _ = h2.clone().child(w::heading(&u, 3, t("Art for each node")));
            for (id, name) in rooms {
                let mut options = vec![(t("The theme's choice").to_owned(), String::new())];
                options.extend(kinds.iter().cloned());
                let el = s::host_choice(
                    &u,
                    &f,
                    &name,
                    options,
                    move |hs| hs.theme_room_art.iter().find(|(r, _)| *r == id).map(|(_, a)| a.clone()).unwrap_or_default(),
                    move |hs, v| {
                        hs.theme_room_art.retain(|(r, _)| *r != id);
                        if !v.is_empty() {
                            hs.theme_room_art.push((id, v));
                        }
                    },
                );
                let _ = h2.clone().child(w::field(&u, &name, el));
            }
        });
    })
}
