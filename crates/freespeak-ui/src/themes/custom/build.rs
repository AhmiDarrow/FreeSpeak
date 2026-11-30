//! A custom theme's checks and its session screen.
//!
//! [`check`] is what every package passes before it is offered, imported or used (and what
//! `freespeak theme check` runs): its screens parse and use only API 1, each draws FreeSpeak's
//! required controls in its markup (so they never depend on a script running), nothing hides
//! the trust strip or the way to change theme, and its scripts load in the sandbox.
//! [`stage`] builds the screen; a script that keeps failing sets the theme aside.

use std::rc::Rc;

use freespeak_core::theme_pkg::Package;
use remedy_ui::markup::{self, Markup, Widgets};
use remedy_ui::reactive::Signal;
use remedy_ui::script::serde_json::Map;
use remedy_ui::{El, Ui, Window};

use super::api::{self, Cx, LuaProps};
use super::{art::Art, lua, Entry};
use crate::fs::Fs;
use crate::lang::t;

/// A required control and FreeSpeak's own elements that give it. Only the elements count, not
/// a binding on some other element (a theme could bind `$mic_on` to a hidden column, or
/// label a switch to the open microphone "Mute"; red team, November 2026). The trust strip,
/// the theme switch and Leave are not on the list: FreeSpeak draws them itself, in its own
/// frame above every people's theme, where no theme can cover, move or hide them.
pub static REQUIRED: &[(&str, &[&str])] = &[
    ("the microphone", &["voice_bar", "mic_button"]),
    ("Deafen", &["voice_bar", "deafen_button"]),
    ("how the microphone turns on", &["voice_bar", "talk_mode"]),
    ("sharing", &["voice_bar", "share_controls"]),
    ("the message box", &["chat", "composer"]),
    ("the nodes", &["rooms", "tuner", "script"]),
    ("Settings", &["settings_button"]),
];

/// FreeSpeak's own parts a screen may place at most once each.
const ONCE: &[&str] = &["chat", "composer", "voice_bar", "mic_button", "deafen_button", "talk_mode", "hold_to_talk", "share_controls", "share_stage", "settings_button"];
/// Required parts may not be shown only sometimes, nor placed where a theme positions or
/// clips freely.
const FREE_PLACING: &[&str] = &["scene", "orbit", "path", "scroll"];
/// The most scripts one screen runs.
pub const MAX_SCRIPTS: usize = 8;
/// The most scripts one package holds, used or not.
pub const MAX_PACKAGE_SCRIPTS: usize = 32;

/// The scope a check is made against: every binding of API 1, with nothing live behind it.
fn check_scope() -> markup::Scope {
    use remedy_ui::markup::spec::Kind;
    let mut sc = markup::Scope::new();
    for (name, kind, _) in api::SIGNALS {
        sc = match kind {
            Kind::Text => sc.text(name, Signal::new(String::new())),
            Kind::Flag => sc.flag(name, Signal::new(false)),
            Kind::Number => sc.number(name, Signal::new(0.0)),
            Kind::Choice => sc.choice(name, Signal::new(0)),
            Kind::Items => sc.items(name, Signal::new(Vec::new())),
            _ => sc.level(name, Signal::new(None)),
        };
    }
    for (name, _) in api::COMMANDS {
        sc = sc.command(name, || {});
    }
    sc
}

/// The element specs of API 1 (builders filled in when a screen is really built).
#[allow(clippy::type_complexity)]
fn widgets(build: Option<Rc<dyn Fn(&Ui, &str, markup::Call) -> El>>) -> Widgets {
    let mut w = Widgets::new();
    for e in api::ELEMENTS {
        let b = build.clone();
        let name = e.name;
        w.register(name, e.params, e.children, move |ui, call| match &b {
            Some(f) => f(ui, name, call),
            None => remedy_ui::widgets::column(ui),
        });
    }
    w
}

fn uses(node: &markup::syntax::Node, hidden_above: bool, placed_above: bool, out: &mut Vec<String>, bad: &mut Option<String>) {
    let hides = hidden_above || node.arg("visible").is_some();
    let placed = placed_above || FREE_PLACING.contains(&node.name.as_str());
    let required = REQUIRED.iter().any(|(_, els)| els.contains(&node.name.as_str()));
    if required && (hides || placed) && bad.is_none() {
        *bad = Some(format!(
            "{}:{}: {} is required, so it cannot be shown only sometimes (visible:) or inside {}",
            node.at.line,
            node.at.col,
            node.name,
            FREE_PLACING.join(", ")
        ));
    }
    out.push(node.name.clone());
    for c in &node.children {
        uses(c, hides, placed, out, bad);
    }
}

/// Parses `screens/<name>.rui` and checks it against API 1.
fn screen(pkg: &Package, name: &str) -> Result<Markup, String> {
    let file = format!("screens/{name}.rui");
    let text = pkg.text(&file).ok_or_else(|| format!("{file} is missing"))?;
    let m = Markup::parse(&file, text).map_err(|e| e.to_string())?;
    markup::check(&m, &check_scope(), &widgets(None)).map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    let mut bad = None;
    uses(&m.root, false, false, &mut found, &mut bad);
    if let Some(b) = bad {
        return Err(format!("{file}:{b}"));
    }
    for (what, els) in REQUIRED {
        if !els.iter().any(|e| found.iter().any(|f| f == e)) {
            return Err(crate::tf!("{}: a theme must show {} (with {})", file, t(what), els.join(", ")));
        }
    }
    for once in ONCE {
        if found.iter().filter(|f| f == once).count() > 1 {
            return Err(format!("{file}: {once} may be placed once"));
        }
    }
    if found.iter().filter(|f| *f == "script").count() > MAX_SCRIPTS {
        return Err(format!("{file}: at most {MAX_SCRIPTS} scripts on one screen"));
    }
    // Every script it names is in the package.
    let mut stack = vec![&m.root];
    while let Some(n) = stack.pop() {
        if n.name == "script" {
            if let Some(markup::syntax::Value::Str(src)) = n.arg("src").map(|a| &a.value) {
                if pkg.file(src).is_none() || !src.starts_with("scripts/") {
                    return Err(format!("{file}:{}:{}: no script {src} in the theme", n.at.line, n.at.col));
                }
            }
        }
        stack.extend(n.children.iter());
    }
    Ok(m)
}

/// Every check a package passes before it is offered or used.
pub fn check(pkg: &Package) -> Result<(), String> {
    // Checks run on the window thread: a package of hundreds of scripts is refused unread.
    if pkg.paths().filter(|p| p.starts_with("scripts/")).count() > MAX_PACKAGE_SCRIPTS {
        return Err(format!("a theme holds at most {MAX_PACKAGE_SCRIPTS} scripts"));
    }
    let mut paths = std::collections::BTreeSet::new();
    for s in &pkg.manifest.screens {
        let m = screen(pkg, s)?;
        let mut stack = vec![&m.root];
        while let Some(n) = stack.pop() {
            if let (true, Some(markup::syntax::Value::Str(src))) = (n.name == "script", n.arg("src").map(|a| &a.value)) {
                paths.insert(src.clone());
            }
            stack.extend(n.children.iter());
        }
    }
    // The scripts its screens run (no others ever run) load in the sandbox (their top level
    // runs, under the limits) and render once with an empty space.
    for p in paths {
        let e = lua::engine(Rc::new(|_| {}), Rc::new(api::offered_to_lua));
        let code = format!("--name: {p}\n{}", pkg.text(&p).unwrap_or(""));
        let mut wd = e.load(code.as_bytes(), remedy_ui::script::Limits::default()).map_err(|e| e.to_string())?;
        let empty = remedy_ui::script::serde_json::json!({ "rooms": [], "people": [], "me": null, "space": null, "reduced_motion": false, "narrow": false });
        wd.render(&Map::new(), &empty).map_err(|e| format!("{p}: {e}"))?;
    }
    Ok(())
}

/// How many times in a row a theme's scripts may fail before it is set aside.
pub const STRIKES: u32 = 3;

/// The theme's session screen (or its narrow one), built from its markup.
pub fn stage(ui: &Ui, fs: &Fs, win: &Window, entry: Rc<Entry>, narrow: bool) -> El {
    let name = if narrow && entry.pkg.manifest.screens.iter().any(|s| s == "narrow") { "narrow" } else { "session" };
    let m = match screen(&entry.pkg, name) {
        Ok(m) => m,
        Err(e) => {
            let (f, id) = (fs.clone(), entry.id);
            f.act(|m| crate::themes::set_aside(m, id, &e));
            return remedy_ui::widgets::column(ui);
        }
    };
    // Should this theme close FreeSpeak, the next launch shows Traditional instead of
    // starting it again.
    let (dir, id) = (fs.with(|m| m.data_dir.clone()), entry.id);
    super::starting(&dir, id);
    ui.after(super::START_GRACE, move || super::started(&dir, id));
    let art = entry.art.get_or_init(|| Rc::new(Art::new(entry.pkg.clone()))).clone();
    let cx = Cx::new(fs, win, Some(entry.clone()), art);
    let scope = api::scope(fs, &entry);
    let cx2 = cx.clone();
    #[allow(clippy::type_complexity)]
    let build: Rc<dyn Fn(&Ui, &str, markup::Call) -> El> = Rc::new(move |ui, name, mut call| {
        if name == "script" {
            let src = call.label("src").unwrap_or_default().to_owned();
            let label = call.label("label").unwrap_or_default().to_owned();
            return script(ui, &cx2, &src, &label);
        }
        let children = std::mem::take(&mut call.children);
        api::build(ui, &cx2, name, &call, children)
    });
    // A screen without the share stage still shows the form Share screen opens, in FreeSpeak's frame.
    let mut found = Vec::new();
    uses(&m.root, false, false, &mut found, &mut None);
    let framed = if found.iter().any(|f| f == "share_stage") { frame(ui, fs) } else { frame(ui, fs).child(crate::views::share::panel(ui, fs)) };
    match markup::build_markup(ui, &m, &scope, &widgets(Some(build))) {
        Ok(el) => framed.child(el.grow(1.0).fill_width()),
        Err(e) => {
            let (f, id, why) = (fs.clone(), entry.id, e.to_string());
            f.act(|m| crate::themes::set_aside(m, id, &why));
            remedy_ui::widgets::column(ui)
        }
    }
}

/// FreeSpeak's own frame around a people's theme: the trust strip (encryption, the safety
/// number and its panel, the theme switch and Invite) and Leave, drawn by FreeSpeak above
/// the theme's area, so no theme can cover, move, restyle or hide them.
fn frame(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    remedy_ui::widgets::column(ui).grow(1.0).fill_width().child(crate::stage::trust_strip(ui, fs)).child(
        remedy_ui::widgets::row(ui)
            .fill_width()
            .gap(unit * 2.0)
            .justify(remedy_ui::layout::Justify::End)
            .child(crate::themes::common::leave_button(ui, fs)),
    )
}

/// A script's elements, mounted where the screen puts them. Its `stage.*` calls become the
/// stage's commands; three failures in a row set the theme aside.
fn script(ui: &Ui, cx: &Cx, src: &str, label: &str) -> El {
    let Some(entry) = cx.entry.clone() else { return remedy_ui::widgets::column(ui) };
    let Some(code) = entry.pkg.text(src) else { return remedy_ui::widgets::column(ui) };
    let fs = cx.fs.clone();
    let sink: Rc<dyn Fn(lua::Call)> = Rc::new(move |c| run(&fs, c));
    let engine = lua::engine(sink, Rc::new(api::offered_to_lua));
    let id = entry.id;
    let fs2 = cx.fs.clone();
    let strike = Rc::new(move |why: String| {
        fs2.act(|m| {
            let n = m.theme_strikes.entry(id.to_owned()).or_insert(0);
            *n += 1;
            if *n >= STRIKES {
                crate::themes::set_aside(m, id, &why);
            }
        });
    });
    let code = format!("--name: {src}\n{code}");
    let widget = match engine.load(code.as_bytes(), remedy_ui::script::Limits::default()) {
        Ok(w) => Rc::new(std::cell::RefCell::new(w)),
        Err(e) => {
            strike(format!("{src}: {e}"));
            return remedy_ui::widgets::column(ui);
        }
    };
    let host_memo = api::host_data(cx);
    let host = Signal::new(remedy_ui::reactive::untrack(|| host_memo.get()));
    let _ = remedy_ui::reactive::Effect::new(move || host.set(host_memo.get()));
    let (cx2, s2, src2) = (cx.clone(), strike.clone(), src.to_owned());
    let hooks = remedy_ui::board::ScriptHooks::new(|_| {}, move |_, e| s2(format!("{src2}: {e}")))
        .picture({
            let art = cx.art.clone();
            move |ui, src| art.picture(ui, src, "")
        })
        .element(move |ui, mut el| {
            // Strikes are not cleared by a good render: a script that fails every other time
            // still reaches three (red team, November 2026). Choosing the theme again clears them.
            let children = std::mem::take(&mut el.children);
            let kind = el.kind.clone();
            api::build(ui, &cx2, &kind, &LuaProps(&el), children)
        });
    let el = remedy_ui::board::mount_script(ui, widget, Map::new(), host, hooks);
    if label.is_empty() {
        el
    } else {
        el.semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(label.to_owned()))
    }
}

/// Carries out what a script's handler asked for (only ever after the person's press).
fn run(fs: &Fs, c: lua::Call) {
    use crate::stage as sg;
    match c {
        // A script's press joins voice muted: what the person says is theirs to start.
        lua::Call::Enter(id) => {
            if let Some(r) = fs.with(sg::rooms_of).into_iter().find(|r| r.id == id) {
                if r.voice {
                    sg::mute(fs);
                }
                sg::enter(fs, &r);
            }
        }
        lua::Call::JoinVoice(id) => {
            sg::mute(fs);
            sg::join_voice(fs, id);
        }
        lua::Call::OpenText(id) => sg::open_text(fs, id),
        lua::Call::Mute => sg::mute(fs),
        lua::Call::ToggleDeafen => sg::toggle_deafen(fs),
        lua::Call::SetVolume(leaf, v) => sg::set_volume(fs, leaf, v),
        lua::Call::OpenSettings => sg::open_settings(fs),
        lua::Call::OpenThemePicker => sg::open_theme_picker(fs),
        lua::Call::Leave => sg::leave(fs),
    }
}

/// [`check`], remembered by package hash (a rescan of the themes folder after one file
/// changed does not run every other theme's scripts again).
pub fn check_cached(pkg: &Package) -> Result<(), String> {
    thread_local! {
        static CHECKED: std::cell::RefCell<std::collections::HashMap<[u8; 32], Result<(), String>>> = Default::default();
    }
    if let Some(r) = CHECKED.with(|c| c.borrow().get(&pkg.sha256()).cloned()) {
        return r;
    }
    let r = check(pkg);
    CHECKED.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= 256 {
            c.clear();
        }
        c.insert(pkg.sha256(), r.clone());
    });
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn pkg(screen: &str) -> Package {
        let mut f = BTreeMap::new();
        f.insert("theme.toml".to_owned(), b"id = \"t\"\nname = \"T\"\napi = 1\n".to_vec());
        f.insert("screens/session.rui".to_owned(), screen.as_bytes().to_vec());
        f.insert("scripts/s.lua".to_owned(), b"return { view = function() return ui.text { 'x' } end }".to_vec());
        Package::from_files(f).unwrap()
    }

    const OK: &str = "column { rooms() chat() voice_bar() settings_button() }";

    #[test]
    fn a_screen_with_freespeaks_controls_passes() {
        check(&pkg(OK)).unwrap();
    }

    /// Red team (November 2026): each way around the required controls, refused.
    #[test]
    fn red_team_required_controls_cannot_be_faked_hidden_or_buried() {
        let cases = [
            // A binding is not a control: $mic_on on a hidden column, !leave on anything.
            ("column { rooms() chat() column(visible: $mic_on) {} share_controls() talk_mode() deafen_button() settings_button() }", "microphone"),
            // Required parts shown only sometimes, or inside a scene that places and clips freely.
            ("column { rooms() chat() column(visible: $in_voice) { voice_bar() } settings_button() }", "only sometimes"),
            ("column { rooms() chat() scene(label: \"x\", design: \"10x10\", places: \"-9000,-9000\") { voice_bar() } settings_button() }", "inside"),
            ("column { rooms() chat() scroll { settings_button() } voice_bar() }", "inside"),
            // Twice the same part.
            ("column { rooms() chat() chat() voice_bar() settings_button() }", "once"),
        ];
        for (screen, why) in cases {
            let e = check(&pkg(screen)).unwrap_err();
            assert!(e.contains(why), "{screen}: {e}");
        }
        let many: String = (0..=MAX_SCRIPTS).map(|_| "script(src: \"scripts/s.lua\") ").collect();
        let e = check(&pkg(&format!("column {{ {many} rooms() chat() voice_bar() settings_button() }}"))).unwrap_err();
        assert!(e.contains("scripts"), "{e}");
    }

    #[test]
    fn the_check_runs_only_used_scripts_on_a_time_limit_and_refuses_hoards() {
        const SLOW: &[u8] = b"local n = 0 while true do n = n + #string.rep('x', 1 << 20) end";
        let with = |extra: &[(String, &[u8])], screen: &str| {
            let mut f = BTreeMap::new();
            f.insert("theme.toml".to_owned(), b"id = \"t\"\nname = \"T\"\napi = 1\n".to_vec());
            f.insert("screens/session.rui".to_owned(), screen.as_bytes().to_vec());
            for (p, b) in extra {
                f.insert(p.clone(), b.to_vec());
            }
            Package::from_files(f).unwrap()
        };
        // A script no screen names never runs.
        check(&with(&[("scripts/slow.lua".into(), SLOW)], OK)).unwrap();
        // One a screen names is stopped at its top level, quickly.
        let start = std::time::Instant::now();
        let used = "column { script(src: \"scripts/slow.lua\") rooms() chat() voice_bar() settings_button() }";
        assert!(check(&with(&[("scripts/slow.lua".into(), SLOW)], used)).is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
        // Hundreds of scripts are refused unread.
        let many: Vec<(String, &[u8])> = (0..=MAX_PACKAGE_SCRIPTS).map(|i| (format!("scripts/{i}.lua"), SLOW)).collect();
        assert!(check(&with(&many, OK)).unwrap_err().contains("at most"));
    }

    #[test]
    fn red_team_scripts_cannot_place_trusted_parts_or_the_frame() {
        assert!(!api::offered_to_lua("voice_bar") && !api::offered_to_lua("chat") && !api::offered_to_lua("script"));
        assert!(api::offered_to_lua("scene") && api::offered_to_lua("room"));
        assert!(api::element("trust_strip").is_none() && api::element("theme_button").is_none(), "FreeSpeak's frame draws them");
    }
}
