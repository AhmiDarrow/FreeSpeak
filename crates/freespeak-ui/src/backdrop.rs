//! The Prism backdrop: one of RemedyUI's built-in effects (an aurora, flames, a nebula, silk,
//! clouds, an ocean, stars, rain on glass, lava, fireflies) or the person's own `.rfx` file,
//! drawn behind the whole app, with the interface's surfaces see-through over it.
//!
//! Settings → Appearance → Backdrop picks it and how much it may cost (Auto, High, Low, Off).
//! A person's own effects are `.rfx` files in the profile's `backdrops` folder (Settings →
//! Appearance → Custom effect… copies one there). They are compiled with the engine's
//! sandboxed limits for strangers' code, get the same quality tiers, Low variant and cost
//! budget as the built-in ones, and one that does not compile shows its error under the
//! picker and leaves the backdrop as it was; nothing a file holds can crash the app.
//! The engine draws it at a fraction of the window's pixels, at its own frame rate, in a layer
//! of its own (an effect frame never repaints the interface), and holds it while FreeSpeak is
//! minimized, hidden or in the background (with "Slow down while FreeSpeak is in the
//! background" on), and still under Reduce motion and Lightweight graphics.

use std::cell::RefCell;
use std::rc::Rc;

use freespeak_core::settings::{
    valid_backdrop_file, BackdropQuality as Q, PrismBackdrop, Settings, BACKDROP_FILE_MAX,
};
use remedy_ui::core::{Color, Insets};
use remedy_ui::effects::{
    backdrop, backdrop_from_source, library, Backdrop, BackdropQuality, Instance, Limits,
};
use remedy_ui::layout::{Length, Position};
use remedy_ui::style::{Style, Theme};
use remedy_ui::view::{El, Ui};

use crate::fs::Fs;
use crate::lang::t;

/// The custom theme token holding the opaque background the backdrop draws over.
const BASE: &str = "backdrop_base";

/// Tells the person why an effect they picked was not used (shown under the picker).
pub fn report(fs: &Fs, why: &str) {
    set_problem(fs, why.to_owned());
}

fn set_problem(fs: &Fs, why: String) {
    if remedy_ui::reactive::untrack(|| fs.backdrop_problem.get()) != why {
        fs.backdrop_problem.set(why);
    }
}

/// True when the settings draw a backdrop: a built-in effect, or the person's file (which may
/// still turn out not to compile; the layer then draws nothing and says why).
pub fn active(s: &Settings) -> bool {
    s.prism_backdrop.effect().is_some() || custom(s).is_some()
}

/// The file name of the person's own effect, when the settings choose it.
fn custom(s: &Settings) -> Option<&str> {
    (s.prism_backdrop == PrismBackdrop::Custom && valid_backdrop_file(&s.backdrop_custom))
        .then_some(s.backdrop_custom.as_str())
}

/// Reads and compiles the effect file at `path` with the engine's limits for code from
/// strangers: its source and why it can't be used, in words for the person.
pub fn load(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    let file =
        std::fs::File::open(path).map_err(|e| format!("{}: {e}", t("Could not read that file")))?;
    let mut bytes = Vec::new();
    // One byte over the limit tells a file that is too long from one that just fits.
    file.take(BACKDROP_FILE_MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", t("Could not read that file")))?;
    if bytes.len() as u64 > BACKDROP_FILE_MAX {
        return Err(t("Effect files are .rfx, up to 64 KB").to_owned());
    }
    let source =
        String::from_utf8(bytes).map_err(|_| t("Effect files are .rfx, up to 64 KB").to_owned())?;
    // Compiling here too (not only when drawing) means a bad file is refused with its reason
    // before it is kept or shown.
    remedy_ui::effects::Effect::compile_with(&source, &Limits::untrusted())
        .map(|_| source)
        .map_err(|e| format!("{}: {e}", t("This effect could not be used")))
}

/// Keeps the effect file the person picked in the profile's `backdrops` folder and returns its
/// name there, once it compiles.
pub fn import(dir: &std::path::Path, picked: &std::path::Path) -> Result<String, String> {
    let source = load(picked)?;
    let name = picked
        .file_name()
        .and_then(|n| freespeak_core::settings::backdrop_file_name(&n.to_string_lossy()))
        .ok_or_else(|| t("Effect files are .rfx, up to 64 KB").to_owned())?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", t("Could not read that file")))?;
    std::fs::write(dir.join(&name), source)
        .map_err(|e| format!("{}: {e}", t("Could not read that file")))?;
    Ok(name)
}

/// The effect files in the backdrops folder, by name (at most 64, those whose names this app
/// keeps).
pub fn files(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| valid_backdrop_file(n))
                .collect()
        })
        .unwrap_or_default();
    names.sort_unstable_by_key(|n| n.to_lowercase());
    names.truncate(64);
    names
}

/// The engine's quality for the settings' (Lightweight graphics: a still picture).
pub fn quality(s: &Settings) -> BackdropQuality {
    if s.lightweight_graphics {
        return BackdropQuality::Off;
    }
    match s.backdrop_quality {
        Q::Auto => BackdropQuality::Auto,
        Q::High => BackdropQuality::High,
        Q::Low => BackdropQuality::Low,
        Q::Off => BackdropQuality::Off,
    }
}

/// Makes the theme's surfaces see-through over a backdrop: the window's background mostly
/// (the backdrop shows), panels and cards a little (text stays easy to read). The opaque
/// background is kept as a token for what the backdrop draws over.
pub fn tune(theme: &mut Theme, s: &Settings) {
    let c = &mut theme.colors;
    let base = c.bg.with_alpha(1.0);
    c.custom.insert(BASE.into(), base);
    if !active(s) {
        return;
    }
    // Bright pictures (a fire's white core, a nebula's stars) get a deeper veil so text over
    // the chat stays calm; soft ones show more.
    let veil = match s.prism_backdrop {
        PrismBackdrop::Flames => 0.56,
        PrismBackdrop::Nebula => 0.46,
        PrismBackdrop::Lava => 0.5,
        PrismBackdrop::Rain => 0.42,
        // Anyone's own picture may be bright: a deeper veil keeps the chat calm.
        PrismBackdrop::Custom => 0.5,
        _ => 0.34,
    };
    c.bg = base.with_alpha(veil);
    c.panel = c.panel.with_alpha(0.74);
    c.card = c.card.with_alpha(0.82);
}

fn fill(el: El) -> El {
    el.layout(|l| {
        l.position = Position::Absolute;
        l.inset = Insets::ZERO;
        l.width = Length::Percent(1.0);
        l.height = Length::Percent(1.0);
    })
    .pass_through()
}

/// What the layer shows now: the built-in or the person's file (with its folder's name for
/// it), so a change of either rebuilds it.
#[derive(Clone, PartialEq)]
struct Shown(PrismBackdrop, String);

/// The backdrop layer: the first child of the window's root, following the settings.
pub fn layer(ui: &Ui, fs: &Fs) -> El {
    let holder = fill(ui.el("backdrop"));
    let shown: Rc<RefCell<Option<(Shown, Backdrop, El)>>> = Rc::new(RefCell::new(None));
    let (fs2, ui2, h2) = (fs.clone(), ui.clone(), holder.clone());
    let settings = fs.revs.settings;
    holder.bind(move || {
        settings.get();
        let (which, name, q, base, dir) = fs2.with(|m| {
            let mut t = crate::app::theme_for(m);
            let base = t
                .colors
                .custom
                .remove(BASE)
                .unwrap_or(Color::rgb8(12, 18, 15));
            let name = custom(&m.settings).unwrap_or_default().to_owned();
            let dir = freespeak_core::paths::DataDir::new(m.data_dir.clone()).backdrops();
            (
                m.settings.prism_backdrop,
                name,
                quality(&m.settings),
                base,
                dir,
            )
        });
        let want = Shown(which, name.clone());
        let on = which.effect().is_some() || !name.is_empty();
        let _ =
            h2.clone()
                .style(Style::new().background(if on { base } else { Color::TRANSPARENT }));
        let mut cur = shown.borrow_mut();
        if let Some((was, b, _)) = cur.as_ref() {
            if *was == want {
                if b.quality() != q {
                    b.set_quality(q);
                }
                return;
            }
        }
        if let Some((_, _, el)) = cur.take() {
            el.remove();
        }
        let built = if let Some(effect) = which.effect().and_then(library) {
            set_problem(&fs2, String::new());
            Some(backdrop(&ui2, Instance::new(effect), q))
        } else if !name.is_empty() {
            // The person's file: read again whenever it is chosen. A failure draws nothing and
            // says why; it never reaches the engine uncompiled.
            match load(&dir.join(&name)).and_then(|src| {
                backdrop_from_source(&ui2, &src, &Limits::untrusted(), q)
                    .map_err(|e| format!("{}: {e}", t("This effect could not be used")))
            }) {
                Ok(b) => {
                    set_problem(&fs2, String::new());
                    Some(b)
                }
                Err(why) => {
                    set_problem(&fs2, format!("{name}: {why}"));
                    None
                }
            }
        } else {
            set_problem(&fs2, String::new());
            None
        };
        let Some((el, b)) = built else { return };
        let _ = h2.clone().child(el.clone());
        *cur = Some((want, b, el));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("fs-backdrop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("temp dir");
        d
    }

    const GOOD: &str =
        "effect dusk { fps 20; scale 0.4; pass p { out = vec4(vec3(fbm(uv * 3.0, 5)), 1.0); } }";

    #[test]
    fn a_good_effect_file_is_kept_and_listed() {
        let (src, keep) = (dir("src-good"), dir("keep-good").join("backdrops"));
        let picked = src.join("My dusk?.rfx");
        std::fs::write(&picked, GOOD).expect("write");
        let name = import(&keep, &picked).expect("imports");
        assert_eq!(name, "My dusk_.rfx");
        assert_eq!(files(&keep), vec![name.clone()]);
        assert_eq!(
            std::fs::read_to_string(keep.join(&name)).as_deref().ok(),
            Some(GOOD)
        );
        assert!(load(&keep.join(&name)).is_ok());
    }

    #[test]
    fn a_file_that_cannot_be_used_is_an_error_and_is_not_kept() {
        let (src, keep) = (dir("src-bad"), dir("keep-bad").join("backdrops"));
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("empty.rfx", Vec::new()),
            ("typo.rfx", b"effect x { pass p { out = nope(1.0); } }".to_vec()),
            ("binary.rfx", vec![0xff, 0xfe, 0x00, 0x80]),
            ("huge.rfx", vec![b'x'; 70_000]),
            ("loops.rfx", b"effect x { pass p { var a = 0.0; for i in 0..100000 { a += sin(a + i); } out = vec4(a); } }".to_vec()),
        ];
        for (file, bytes) in cases {
            let picked = src.join(file);
            std::fs::write(&picked, bytes).expect("write");
            let why = import(&keep, &picked).expect_err(file);
            assert!(!why.is_empty(), "{file} says why");
            assert!(files(&keep).is_empty(), "{file} was not kept");
        }
        // A file that is not there is an error too, not a crash.
        assert!(import(&keep, &src.join("missing.rfx")).is_err());
        assert!(load(&src.join("missing.rfx")).is_err());
    }

    #[test]
    fn only_names_this_app_keeps_are_listed() {
        let keep = dir("keep-names");
        for n in [
            "ok.rfx",
            "Sea 2.rfx",
            "notes.txt",
            ".hidden.rfx",
            "a..b.rfx",
        ] {
            std::fs::write(keep.join(n), GOOD).expect("write");
        }
        assert_eq!(
            files(&keep),
            vec!["ok.rfx".to_owned(), "Sea 2.rfx".to_owned()]
        );
        assert!(files(&keep.join("nowhere")).is_empty());
    }

    #[test]
    fn the_settings_choose_a_custom_effect_only_by_a_valid_name() {
        let mut s = Settings {
            prism_backdrop: PrismBackdrop::Custom,
            ..Settings::default()
        };
        assert!(!active(&s), "Custom with no file draws nothing");
        s.backdrop_custom = "dusk.rfx".into();
        assert!(active(&s));
        s.backdrop_custom = "../dusk.rfx".into();
        assert!(!active(&s), "no way out of the folder");
        s.prism_backdrop = PrismBackdrop::Ocean;
        assert!(active(&s));
    }
}
