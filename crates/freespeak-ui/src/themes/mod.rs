//! Themes: whole ways of presenting a space (docs/design/themes.md). Each theme draws the
//! stage of a session — how the rooms, the people, the talk and the controls are shown and
//! reached — from [`crate::stage`], and nothing else. Screens a theme does not draw
//! (Settings, Home, first run, dialogs) are FreeSpeak's own, in the theme's look.
//!
//! Which theme is on screen ([`resolve`]): `--theme` for this run, else the space's theme
//! when its host set one (Required, or Optional and not set aside by this person), else
//! the person's own (Settings → Appearance → Theme). A theme that broke this run is set
//! aside for Traditional, and Ctrl+Shift+T is always the way back.

use std::collections::HashSet;

use freespeak_core::host_settings::{HostSettings, ThemePolicy};
use freespeak_core::settings::{HubTheme, Settings};
use remedy_ui::reactive::Memo;
use remedy_ui::style::Theme;
use remedy_ui::{El, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::{Model, Screen};

pub mod arcade;
pub mod campfire;
pub mod clean;
pub mod constellation;
pub mod harbor;
pub mod metro;
pub mod notebook;
pub mod palette;
pub mod radio;
pub mod river;
pub mod studio;
pub mod tabletop;
pub mod terrarium;
pub mod treehouse;
pub mod common;
pub mod custom;

/// The id of the interface FreeSpeak has always had.
pub const TRADITIONAL: &str = "traditional";

/// A built-in theme.
pub struct ThemeInfo {
    /// Stable id, stored in settings and sent in a space's policy.
    pub id: &'static str,
    /// Its name, translated by the caller.
    pub name: &'static str,
    /// One line on how it presents a space, translated by the caller.
    pub blurb: &'static str,
    /// Drawn in the person's skin (colours); otherwise in its own palette, until the person
    /// asks for theirs there too ([`palette`]).
    pub accepts_skins: bool,
    /// Its own tokens over the skin's: palette (when it keeps its own), corners, fonts,
    /// spacing. Contrast is checked by the theme tests.
    pub tune: fn(&mut Theme),
    /// It draws a narrow window (a phone) itself; otherwise narrow windows get
    /// Traditional's session in this theme's look.
    pub narrow: bool,
    /// The session's stage.
    pub stage: fn(&Ui, &Fs, &Window) -> El,
}

fn no_tune(_: &mut Theme) {}

fn traditional_stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    crate::views::session::screen(ui, fs, win)
}

/// Every built-in theme, Traditional first.
pub fn all() -> &'static [ThemeInfo] {
    static ALL: std::sync::OnceLock<Vec<ThemeInfo>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        vec![
            ThemeInfo {
                id: TRADITIONAL,
                name: "Traditional",
                blurb: "Nodes and people at the side, the ring over the chat, the voice bar below.",
                accepts_skins: true,
                tune: no_tune,
                narrow: true,
                stage: traditional_stage,
            },
            studio::info(),
            radio::info(),
            arcade::info(),
            metro::info(),
            notebook::info(),
            tabletop::info(),
            campfire::info(),
            treehouse::info(),
            harbor::info(),
            terrarium::info(),
            constellation::info(),
            river::info(),
            clean::info(),
        ]
    })
}

/// The built-in themes that are finished: they match their concept pictures and pass
/// the conformance checks (`tests/themes.rs`). A new built-in theme stays out of this
/// list as a draft until it does (docs/design/themes.md, "Finished themes").
pub const FINISHED: &[&str] = &[TRADITIONAL, "metro", "notebook", "treehouse", "terrarium", "arcade", "radio", "studio", "constellation", "campfire", "harbor", "river", "tabletop", clean::ID];

/// Whether the built-in theme `id` is finished (see [`FINISHED`]).
pub fn is_finished(id: &str) -> bool {
    FINISHED.contains(&id)
}

/// The most frames a second a theme's moving parts (voices, waves) are drawn at. They ask
/// for them with `cx.ambient_at`, never the display's every frame, which costs several times
/// as much and ignores Settings → Appearance → Animated backgrounds.
pub(crate) const MOVING_FPS: u32 = 15;

/// Whether the theme on screen is Traditional's layout (its own, or Clean's look of it): the
/// whole chat is in its middle, with the ring over it.
pub(crate) fn traditional_layout(m: &Model) -> bool {
    matches!(current(m).id, TRADITIONAL | clean::ID)
}

/// The built-in theme `id`.
pub fn find(id: &str) -> Option<&'static ThemeInfo> {
    all().iter().find(|t| t.id == id)
}

/// Why this theme is on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The person's own choice (Settings, or `--theme`).
    Own,
    /// The space's theme. `required`: the host requires it.
    Space { required: bool },
    /// The space has a theme this person set aside (Optional).
    OwnInSpace,
    /// The theme wanted could not be used; Traditional instead.
    Fallback(String),
    /// The space requires a theme this device does not have, and the host does not
    /// let members in with Traditional.
    Blocked(String),
}

/// The theme to show, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub id: &'static str,
    pub why: Why,
    /// The space's theme when it has one (even when not shown).
    pub space_theme: Option<String>,
    /// The person may change the theme here (not under a Required space theme).
    pub can_switch: bool,
}

/// Which theme a session shows. `space` is the space's host fingerprint and policy, when
/// in one; `arg` is `--theme`; `set_aside` are themes that broke this run.
pub fn resolve(settings: &Settings, arg: Option<&str>, space: Option<(&str, &HostSettings)>, set_aside: &HashSet<String>) -> Resolved {
    resolve_with(settings, arg, space, set_aside, &|id| find(id).map(|t| t.id), &|_| None)
}

/// [`resolve`] with themes beyond the built-ins: `have` names the themes this device can
/// show (built-in, the person's own `custom:` ones, downloaded `sha:` ones), and `missing`
/// says why the space's theme is not here yet, and whether that is pending (being fetched:
/// joining never waits for it).
pub fn resolve_with(
    settings: &Settings,
    arg: Option<&str>,
    space: Option<(&str, &HostSettings)>,
    set_aside: &HashSet<String>,
    have: &dyn Fn(&str) -> Option<&'static str>,
    missing: &dyn Fn(&str) -> Option<(String, bool)>,
) -> Resolved {
    resolve_preferred(settings, arg, space, None, set_aside, have, missing)
}

fn resolve_preferred(
    settings: &Settings,
    arg: Option<&str>,
    space: Option<(&str, &HostSettings)>,
    personal: Option<&HubTheme>,
    set_aside: &HashSet<String>,
    have: &dyn Fn(&str) -> Option<&'static str>,
    missing: &dyn Fn(&str) -> Option<(String, bool)>,
) -> Resolved {
    let known = |id: &str| have(id);
    let usable = |id: &str| known(id).filter(|id| !set_aside.contains(*id));
    let own = arg.and_then(usable).or_else(|| usable(&settings.ui_theme)).unwrap_or(TRADITIONAL);
    let own_resolved = |why| Resolved { id: own, why, space_theme: None, can_switch: true };
    let Some((host_fp, policy)) = space else { return own_resolved(Why::Own) };
    let suggestion = policy.theme.trim();
    let has_theme = !suggestion.is_empty() && policy.theme_policy != ThemePolicy::Off;
    let required = has_theme && policy.theme_policy == ThemePolicy::Required;
    // Only a custom theme paired with its package hash can be named by hub policy.
    let space_theme = has_theme.then(|| custom::space_key(policy).unwrap_or_else(|| {
        if suggestion.starts_with("sha:") || suggestion.starts_with("custom:") {
            format!("unknown:{suggestion}")
        } else {
            suggestion.to_owned()
        }
    }));
    if let Some(a) = arg.and_then(usable) {
        return Resolved { id: a, why: Why::Own, space_theme, can_switch: true };
    }
    if !required {
        let local = match personal {
            Some(HubTheme::Theme(id)) if !id.starts_with("sha:") => usable(id),
            Some(HubTheme::Default) => Some(own),
            None if has_theme && settings.own_theme_in.iter().any(|f| f == host_fp) => Some(own),
            _ => None,
        };
        if let Some(id) = local {
            return Resolved { id, why: Why::OwnInSpace, space_theme, can_switch: true };
        }
    }
    let Some(st) = space_theme.as_deref() else { return own_resolved(Why::Own) };
    match usable(st) {
        Some(id) => Resolved { id, why: Why::Space { required }, space_theme, can_switch: !required },
        None => {
            let (why, pending) = if set_aside.contains(st) {
                (t("The hub's theme stopped working on this device; FreeSpeak shows Traditional until it is chosen again.").to_owned(), false)
            } else if let Some(m) = missing(st) {
                m
            } else {
                (t("This hub uses a theme this version of FreeSpeak does not have.").to_owned(), false)
            };
            if required && !policy.theme_fallback && !pending {
                Resolved { id: TRADITIONAL, why: Why::Blocked(why), space_theme, can_switch: false }
            } else if required {
                Resolved { id: TRADITIONAL, why: Why::Fallback(why), space_theme, can_switch: false }
            } else {
                Resolved { id: own, why: Why::Fallback(why), space_theme, can_switch: true }
            }
        }
    }
}

/// The space the session is in: its host's fingerprint and its policy (the host's own
/// settings on the device hosting it).
pub fn space_of(m: &Model) -> Option<(String, HostSettings)> {
    let Screen::Session(s) = &m.screen else { return None };
    if s.is_dm {
        return None;
    }
    let policy = m.session_policy()?.clone();
    Some((s.host_fp.clone(), policy))
}

/// The active hub, if its policy lets the personal picker change its appearance.
pub(crate) fn personal_theme_hub(m: &Model) -> Option<([u8; 16], String)> {
    let (fp, policy) = space_of(m)?;
    if policy.theme_policy == ThemePolicy::Required && !policy.theme.trim().is_empty() {
        return None;
    }
    Some((m.session_ref()?.roster_id?, fp))
}

/// The theme on screen for the model now.
pub fn current(m: &Model) -> Resolved {
    let space = space_of(m);
    // A space's package shows only with this person's say for this space (or as the host's own).
    let have = |id: &str| {
        find(id).map(|t| t.id).or_else(|| {
            let ok = id.strip_prefix("sha:").is_none_or(|sha| m.space_theme_ok.as_deref() == Some(sha));
            m.custom_themes.find(id).filter(|_| ok).map(|e| e.id)
        })
    };
    let missing = |id: &str| if id.starts_with("sha:") { custom::download::why_missing(m) } else { None };
    let personal = m.session_ref().and_then(|s| s.roster_id).and_then(|id| m.settings.hub_themes.get(&id));
    resolve_preferred(
        &m.settings, m.theme_arg.as_deref(), space.as_ref().map(|(f, p)| (f.as_str(), p)),
        personal, &m.themes_set_aside, &have, &missing,
    )
}

/// The theme's own tokens over the skin's theme, for the app's theme. A custom theme that
/// keeps its own palette brings it in `skin.fskin`, and its font family.
pub fn tune(m: &Model, theme: &mut Theme) {
    let id = current(m).id;
    crate::sounds::set_theme(m.custom_themes.find(id).map(|e| e.pkg.clone()));
    if let Some(info) = find(id) {
        let wanted = theme.colors.clone();
        palette::set(None);
        (info.tune)(theme);
        if !info.accepts_skins && !m.settings.theme_colors {
            palette::set(Some((&theme.colors, &wanted)));
            // Again, for the colours only this theme has, now in the person's palette.
            (info.tune)(theme);
            let tuned = std::mem::replace(&mut theme.colors, wanted);
            for (name, c) in tuned.custom {
                theme.colors.custom.entry(name).or_insert(c);
            }
        }
    } else if let Some(e) = m.custom_themes.find(id) {
        palette::set(None);
        let man = &e.pkg.manifest;
        if !man.accepts_skins && m.settings.theme_colors {
            if let Some(skin) = e.pkg.text("skin.fskin").and_then(|s| freespeak_core::skins::parse(s).ok()) {
                let colors = crate::skin::theme(&skin).0.colors;
                if readable(&colors) {
                    theme.colors = colors;
                }
            }
        }
    }
}

/// The theme on screen has colours of its own, so [`Settings::theme_colors`] matters.
pub fn has_own_colors(m: &Model) -> bool {
    let id = current(m).id;
    match find(id) {
        Some(info) => !info.accepts_skins,
        None => m.custom_themes.find(id).is_some_and(|e| !e.pkg.manifest.accepts_skins),
    }
}

/// A people's theme's own palette is used only when FreeSpeak's own parts stay readable in it:
/// the trust strip, the safety number and the required controls are drawn in these colours,
/// and a palette with text the colour of the background would hide them (adversarial pass,
/// November 2026). Otherwise the person's skin stays. WCAG 2: 4.5:1 for text, 3:1 for the
/// rest (button labels on the accent included, as FreeSpeak's own palettes have them).
pub fn readable(c: &remedy_ui::style::ColorRoles) -> bool {
    let solid = [c.bg, c.panel, c.card, c.text, c.muted, c.accent, c.on_accent].iter().all(|x| x.a >= 0.99);
    let at_least = |fg: remedy_ui::core::Color, bgs: &[remedy_ui::core::Color], r: f32| bgs.iter().all(|b| fg.contrast(*b) >= r);
    let grounds = [c.bg, c.panel, c.card];
    solid
        && at_least(c.text, &grounds, 4.5)
        && at_least(c.muted, &grounds, 3.0)
        && at_least(c.on_accent, &[c.accent], 3.0)
        && at_least(c.accent, &[c.bg, c.panel], 3.0)
        && [c.ok, c.warn, c.danger].iter().all(|x| x.a >= 0.99 && at_least(*x, &[c.bg, c.panel], 3.0))
}

/// The session's screen in the theme on screen: rebuilt when the theme changes, and
/// Traditional's on a narrow window when the theme does not draw one.
pub fn session_screen(ui: &Ui, workspace: &Fs, win: &Window) -> El {
    let stage = crate::panels::stage_space(workspace);
    let fs = &stage;
    let (screen, settings, rooms, f) = (fs.revs.screen, fs.revs.settings, fs.revs.rooms, fs.clone());
    let width = fs.width;
    let pick = Memo::new(move || {
        screen.get();
        settings.get();
        rooms.get();
        let r = f.with(current);
        let narrow = width.get() < 720.0;
        let narrow_ok = find(r.id).map(|i| i.narrow).or_else(|| f.with(|m| m.custom_themes.find(r.id).map(|e| e.pkg.manifest.screens.iter().any(|s| s == "narrow"))));
        let id = if narrow && narrow_ok != Some(true) { TRADITIONAL } else { r.id };
        // A custom theme is built again when its package changes (live reload).
        let sha = f.with(|m| m.custom_themes.find(id).map(|e| e.pkg.sha_hex()));
        // Built-ins resize their own layout; keep the stage, focus and scroll state alive.
        let custom_narrow = narrow && sha.is_some();
        let asking = !matches!(r.why, Why::OwnInSpace)
            && f.with(|m| m.theme_dl.as_ref().is_some_and(|d| d.state == custom::download::State::Asking));
        // Another session (the rail switches in one step) is built afresh: its safety
        // number, its Invite button.
        let session = f.with(|m| m.session_ref().and_then(|s| s.roster_id));
        // Scenes hold colours from when they were built: built again in a new palette.
        let colors = f.with(|m| {
            let _ = crate::app::theme_for(m);
            palette::salt()
        });
        (id, matches!(r.why, Why::Blocked(_)), custom_narrow, sha, asking, (session, colors))
    });
    let body = remedy_ui::widgets::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = remedy_ui::layout::Length::Px(0.0));
    let holder = body.clone();
    let (u, f2, w) = (ui.clone(), fs.clone(), win.clone());
    let _ = body.clone().bind(move || {
        let (id, blocked, narrow, _, asking, _) = pick.get();
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            let el = if blocked {
                common::blocked(&u, &f2)
            } else if id == TRADITIONAL || id == clean::ID {
                // Their own layout has Home in its sidebar.
                traditional_stage(&u, &f2, &w)
            } else {
                let (stage_ui, stage_fs, stage_window) = (u.clone(), f2.clone(), w.clone());
                crate::views::home_board::with_themed_stage(&u, &f2, move || {
                    if let Some(e) = stage_fs.with(|m| m.custom_themes.find(id).cloned()) {
                        custom::build::stage(&stage_ui, &stage_fs, &stage_window, e, narrow)
                    } else {
                        let info = find(id).unwrap_or(&all()[0]);
                        (info.stage)(&stage_ui, &stage_fs, &stage_window)
                    }
                })
            };
            if asking {
                let _ = holder.clone().child(common::theme_ask(&u, &f2));
            }
            let _ = holder.clone().child(el.grow(1.0));
        });
    });
    let panels = crate::panels::workspace(ui, workspace, win, body);
    let panels = crate::views::share::watch_form(ui, workspace, win, panels);
    crate::nook::roaming::workspace(ui, workspace, panels)
}

/// Ctrl+Shift+T: back to Traditional. Under a Required space theme only a theme that
/// broke is left; otherwise the band says the host requires it.
pub fn way_back(m: &mut Model) {
    let r = current(m);
    if r.id == TRADITIONAL {
        return;
    }
    if !r.can_switch && r.id.starts_with("sha:") {
        // A theme a space sent is never a trap: the way back sets it aside for this run, and
        // the space shows Traditional (or says why, when its host does not allow that).
        set_aside(m, r.id, t("you went back to Traditional"));
        return;
    }
    if !r.can_switch {
        m.status = Some(t("This hub's host requires its theme. Leave the hub to use your own.").to_owned());
        return;
    }
    if m.theme_arg.is_some() {
        m.theme_arg = Some(TRADITIONAL.into());
    }
    if let Some((hub, _)) = personal_theme_hub(m) {
        if m.settings.hub_themes.contains_key(&hub) {
            m.change_settings(|s| { s.hub_themes.insert(hub, HubTheme::Theme(TRADITIONAL.into())); });
            return;
        }
    }
    match (r.why, space_of(m)) {
        (Why::Space { .. }, Some((fp, _))) => m.change_settings(|s| {
            if !s.own_theme_in.contains(&fp) {
                s.own_theme_in.push(fp);
            }
            s.ui_theme = TRADITIONAL.into();
        }),
        _ => m.change_settings(|s| s.ui_theme = TRADITIONAL.into()),
    }
}

/// A theme failed: set it aside for this run and say so.
pub fn set_aside(m: &mut Model, id: &str, why: &str) {
    if id != TRADITIONAL {
        m.themes_set_aside.insert(id.to_owned());
        m.dirty |= crate::model::dirty::ALL;
        m.status = Some(crate::tf!("The {} theme stopped working ({}); FreeSpeak shows Traditional.", id, why));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(theme: &str, p: ThemePolicy, fallback: bool) -> HostSettings {
        HostSettings { theme: theme.into(), theme_policy: p, theme_fallback: fallback, ..HostSettings::default() }
    }

    /// Adversarial pass: a people's theme cannot bring a palette that hides FreeSpeak's own
    /// parts (text the colour of the panel, see-through text, an unreadable accent).
    #[test]
    fn red_team_a_palette_that_hides_the_trust_strip_is_not_used() {
        let good = remedy_ui::style::Theme::dark_forest().colors;
        assert!(readable(&good), "FreeSpeak's own palette is readable");
        let mut same = good.clone();
        same.text = same.panel;
        assert!(!readable(&same), "text the colour of the panel");
        let mut clear = good.clone();
        clear.text.a = 0.0;
        assert!(!readable(&clear), "see-through text");
        let mut faint = good.clone();
        faint.muted = faint.bg;
        assert!(!readable(&faint), "muted text the colour of the background");
        let mut accent = good.clone();
        accent.on_accent = accent.accent;
        assert!(!readable(&accent), "a button's label the colour of the button");
        // The example theme's own palette passes.
        let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/themes/lantern");
        let pkg = freespeak_core::theme_pkg::Package::from_dir(&example).unwrap();
        if let Some(skin) = pkg.text("skin.fskin").and_then(|s| freespeak_core::skins::parse(s).ok()) {
            assert!(readable(&crate::skin::theme(&skin).0.colors), "the lantern example's palette");
        }
    }

    #[test]
    fn ids_are_unique_and_traditional_comes_first() {
        let ids: HashSet<_> = all().iter().map(|t| t.id).collect();
        assert_eq!(ids.len(), all().len());
        assert_eq!(all()[0].id, TRADITIONAL);
        assert_eq!(all().len(), 14);
    }

    #[test]
    fn own_choice_outside_spaces_and_unknown_falls_back() {
        let mut s = Settings::default();
        let none = HashSet::new();
        assert_eq!(resolve(&s, None, None, &none).id, TRADITIONAL);
        s.ui_theme = "studio".into();
        assert_eq!(resolve(&s, None, None, &none).id, "studio");
        s.ui_theme = "no-such-theme".into();
        assert_eq!(resolve(&s, None, None, &none).id, TRADITIONAL);
        assert_eq!(resolve(&s, Some("radio"), None, &none).id, "radio");
    }

    #[test]
    fn space_policies() {
        let mut s = Settings { ui_theme: "studio".into(), ..Default::default() };
        let none = HashSet::new();
        let off = policy("campfire", ThemePolicy::Off, true);
        assert_eq!(resolve(&s, None, Some(("h", &off)), &none).id, "studio");
        let opt = policy("campfire", ThemePolicy::Optional, true);
        let r = resolve(&s, None, Some(("h", &opt)), &none);
        assert_eq!((r.id, r.can_switch), ("campfire", true));
        s.own_theme_in.push("h".into());
        let r = resolve(&s, None, Some(("h", &opt)), &none);
        assert_eq!((r.id, r.why), ("studio", Why::OwnInSpace));
        let req = policy("campfire", ThemePolicy::Required, true);
        let r = resolve(&s, None, Some(("h", &req)), &none);
        assert_eq!((r.id, r.can_switch), ("campfire", false), "setting aside does not beat Required");
        // --theme is always the way back for the run.
        assert_eq!(resolve(&s, Some("traditional"), Some(("h", &req)), &none).id, TRADITIONAL);
    }

    #[test]
    fn personal_hub_themes_follow_policy_and_fall_back_when_unavailable() {
        let mut settings = Settings { ui_theme: "studio".into(), ..Settings::default() };
        settings.own_theme_in.push("host".into());
        let optional = policy("campfire", ThemePolicy::Optional, true);
        let required = policy("campfire", ThemePolicy::Required, true);
        let off = policy("campfire", ThemePolicy::Off, true);
        let local = HubTheme::Theme("treehouse".into());
        let missing = HubTheme::Theme("custom:removed".into());
        let none = HashSet::new();
        let broken = HashSet::from(["treehouse".to_owned()]);
        let resolve = |policy, pref, aside: &HashSet<String>, arg| {
            resolve_preferred(&settings, arg, Some(("host", policy)), Some(pref), aside, &|id| find(id).map(|i| i.id), &|_| None).id
        };
        assert_eq!(resolve(&optional, &local, &none, None), "treehouse");
        assert_eq!(resolve(&off, &local, &none, None), "treehouse");
        assert_eq!(resolve(&required, &local, &none, None), "campfire");
        assert_eq!(resolve(&optional, &local, &none, Some("radio")), "radio");
        assert_eq!(resolve(&optional, &HubTheme::Follow, &none, None), "campfire");
        assert_eq!(resolve(&optional, &HubTheme::Default, &none, None), "studio");
        assert_eq!(resolve(&optional, &missing, &none, None), "campfire");
        assert_eq!(resolve(&optional, &local, &broken, None), "campfire");
    }

    #[test]
    fn unknown_or_broken_space_themes() {
        let s = Settings::default();
        let none = HashSet::new();
        let req = policy("from-the-future", ThemePolicy::Required, true);
        assert!(matches!(resolve(&s, None, Some(("h", &req)), &none).why, Why::Fallback(_)));
        let strict = policy("from-the-future", ThemePolicy::Required, false);
        assert!(matches!(resolve(&s, None, Some(("h", &strict)), &none).why, Why::Blocked(_)));
        let broken: HashSet<String> = ["campfire".to_string()].into();
        let req = policy("campfire", ThemePolicy::Required, true);
        let r = resolve(&s, None, Some(("h", &req)), &broken);
        assert_eq!(r.id, TRADITIONAL);
    }
}

#[cfg(test)]
mod custom_tests {
    use super::*;

    fn custom_policy(p: ThemePolicy, fallback: bool) -> HostSettings {
        HostSettings { theme: "custom:camp".into(), theme_sha256: "ab".repeat(32), theme_size: 10, theme_policy: p, theme_fallback: fallback, ..HostSettings::default() }
    }

    fn have(id: &str) -> Option<&'static str> {
        find(id).map(|t| t.id).or_else(|| ["custom:mine", "sha:ab"].iter().find(|x| id.starts_with(*x)).map(|_| custom::intern(id)))
    }

    #[test]
    fn own_custom_themes_resolve_like_built_ins() {
        let none = HashSet::new();
        let s = Settings { ui_theme: "custom:mine".into(), ..Settings::default() };
        assert_eq!(resolve_with(&s, None, None, &none, &have, &|_| None).id, "custom:mine");
        let gone = Settings { ui_theme: "custom:gone".into(), ..Settings::default() };
        assert_eq!(resolve_with(&gone, None, None, &none, &have, &|_| None).id, TRADITIONAL, "a deleted theme falls back");
        let aside: HashSet<String> = ["custom:mine".to_string()].into();
        assert_eq!(resolve_with(&s, None, None, &aside, &have, &|_| None).id, TRADITIONAL, "a broken one is set aside");
        // Built-in resolve knows nothing of custom ids.
        assert_eq!(resolve(&s, None, None, &none).id, TRADITIONAL);
    }

    #[test]
    fn a_space_custom_theme_is_known_by_its_hash() {
        let none = HashSet::new();
        let s = Settings::default();
        let req = custom_policy(ThemePolicy::Required, false);
        let r = resolve_with(&s, None, Some(("h", &req)), &none, &have, &|_| None);
        assert_eq!((r.id, r.can_switch), (custom::intern(&format!("sha:{}", "ab".repeat(32))), false));
        // Not here yet and being fetched: joining never waits, even with no fallback.
        let nothing = |_: &str| None;
        let pending = |_: &str| Some(("getting it".to_owned(), true));
        let r = resolve_with(&s, None, Some(("h", &req)), &none, &nothing, &pending);
        assert_eq!(r.id, TRADITIONAL);
        assert!(matches!(r.why, Why::Fallback(_)) && !r.can_switch);
        // Refused (Never) under Required without fallback: blocked, with the reason.
        let refused = |_: &str| Some(("you chose never".to_owned(), false));
        assert!(matches!(resolve_with(&s, None, Some(("h", &req)), &none, &nothing, &refused).why, Why::Blocked(w) if w.contains("never")));
        // Optional: the person's own theme, with the reason.
        let opt = custom_policy(ThemePolicy::Optional, true);
        let own = Settings { ui_theme: "studio".into(), ..Settings::default() };
        let built_in = |id: &str| find(id).map(|t| t.id);
        let r = resolve_with(&own, None, Some(("h", &opt)), &none, &built_in, &refused);
        assert_eq!((r.id, r.can_switch), ("studio", true));
        // A policy naming a custom theme without a valid hash is just unknown.
        let bad = HostSettings { theme_sha256: String::new(), ..custom_policy(ThemePolicy::Required, true) };
        assert!(matches!(resolve_with(&s, None, Some(("h", &bad)), &none, &have, &|_| None).why, Why::Fallback(_)));
    }
}
