//! Settings, About: the version, updates (check, install, where they come from), the licence,
//! and the crypto choices that cannot be changed.

use freespeak_core::update;
use remedy_ui::layout::Align;
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::style::StylePatch;
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::logic::ABOUT_SIGN_OFF;
use crate::model::Model;
use crate::settings::{self as s, Keep};
use crate::tf;

/// Looks for a newer version on a worker thread and says what it found in the bands.
fn check_for_updates(fs: &Fs) {
    let Some(app) = fs.app() else { return };
    let generation = fs.act(Model::invalidate_update_check);
    let dir = fs.with(|m| m.data_dir.clone());
    let f = fs.clone();
    let _ = app.background(
        move || update::check_for_update(&dir, update::app_version()).map(|r| r.map(|r| r.release.tag)).map_err(|e| e.to_string()),
        move |res| {
            f.act(move |m| {
                if generation != m.update_check_generation { return; }
                m.update_available = matches!(&res, Ok(Some(_)));
                match res {
                    Ok(Some(tag)) => m.status = Some(tf!("Version {} is available (you have {}). Use Install update to apply it.", tag, update::app_version())),
                    Ok(None) => m.status = Some(tf!("FreeSpeak {} is up to date.", update::app_version())),
                    Err(e) => m.error = Some(tf!("update check failed: {}", crate::lang::error(&e))),
                }
            });
        },
    );
}

/// The Install update button, or the bar while it downloads.
fn install(ui: &Ui, fs: &Fs) -> El {
    let rev = fs.revs.settings;
    let holder = w::row(ui).gap(ui.theme().spacing.unit * 2.0).align(Align::Center).layout(super::narrow_dialog);
    let tick = s::ticker(fs, &holder, 300);
    let f0 = fs.clone();
    let state = Memo::new(move || {
        rev.get();
        tick.get();
        f0.with(|m| m.update_job.is_some()).then(|| crate::logic::update_progress_label(&update::update_progress()))
    });
    let frac = Signal::new(None::<f32>);
    let _ = Effect::new(move || {
        let now = state.get().and_then(|s| s.1);
        if untrack(|| frac.get()) != now {
            frac.set(now);
        }
    });
    let f1 = fs.clone();
    let button = {
        let (u, f) = (ui.clone(), f1);
        let availability = f.clone();
        s::when(ui, move || {
            rev.get();
            state.with(|s| s.is_none()) && availability.with(|m| m.update_available)
        }, move || {
            let f = f.clone();
            w::button(&u, t("Install update"), move || f.act(Model::start_update_job)).variant("quiet")
        })
    };
    let bar = {
        let u = ui.clone();
        s::when(ui, move || state.with(|s| s.is_some()), move || w::progress(&u, move || state.with(|s| s.as_ref().map(|s| s.0.clone())).unwrap_or_default(), frac).width(320.0).layout(super::narrow_dialog))
    };
    holder.child(button).child(bar)
}

/// The crypto choices FreeSpeak does not let anyone change.
fn crypto(ui: &Ui) -> El {
    let unit = ui.theme().spacing.unit;
    let mut list = w::column(ui).fill_width().gap(unit * 4.0);
    for inv in freespeak_core::CRYPTO_INVARIANTS {
        list = list.child(
            w::column(ui)
                .fill_width()
                .gap(unit)
                .child(w::text(ui, inv.name.to_owned()).variant("strong"))
                .child(w::text(ui, inv.value.to_owned()).variant("code").selectable(true))
                .child(s::help(ui, inv.explanation)),
        );
    }
    s::section(ui, t("Crypto safety (read-only)")).opened().child(s::help(ui, t("These cannot be changed. A weaker choice would be a downgrade."))).child(list).into()
}

/// The About tab.
pub fn tab(ui: &Ui, fs: &Fs, keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    let adv = keep.about_advanced;
    // A narrow page wraps the version under the name instead of squeezing either.
    let mut head = w::wrap(ui).gap(unit * 3.0).align(Align::Center);
    // The app icon: the 128 px drawing at 64 points, pixel-sharp at every display scale.
    if let Some(pic) = crate::icon::picture(128) {
        head = head.child(w::pixel_image(ui, pic, t("FreeSpeak icon")).width(64.0).height(64.0).layout(|l| l.shrink = 0.0));
    }
    let head = head
        .child(w::heading(ui, 2, t("FreeSpeak")))
        .child(w::text(ui, tf!("Version  {}", update::app_version())).variant("code"));
    let rule = ui.el("sign_off_rule").width(3.0).height(22.0).layout(|l| l.shrink = 0.0).style(StylePatch::default().background(ui.theme().colors.accent));
    let sign_off = w::row(ui).gap(unit * 2.0).align(Align::Center).child(rule).child(w::heading(ui, 3, ABOUT_SIGN_OFF));

    let (f1, f2) = (fs.clone(), fs.clone());
    let check = w::button(ui, t("Check for updates"), move || check_for_updates(&f1)).variant("primary");
    let releases = w::button(ui, t("Open releases page"), move || {
        f2.act(|m| {
            if let Err(e) = update::open_releases_page() {
                m.error = Some(crate::lang::error(&e));
            }
        })
    })
    .variant("quiet");
    let updates = s::section(ui, t("Updates")).opened()
        .child(s::help(ui, t("Only signed FreeSpeak updates are installed.")))
        .child(s::toggle_about(
            ui,
            fs,
            t("Check for updates automatically"),
            t("Asks FreeSpeak's releases page on GitHub once a day. Nothing is downloaded or installed until you choose to."),
            |s| s.check_updates,
            |s, v| s.check_updates = v,
        ))
        .child(w::wrap(ui).gap(unit * 2.0).align(Align::Center).child(check).child(install(ui, fs)).child(releases));

    let toggle = w::button(ui, move || if adv.get() { t("Hide Advanced").to_owned() } else { t("Advanced").to_owned() }, move || adv.update(|a| *a = !*a)).variant("quiet");
    let advanced = s::when(ui, move || adv.get(), {
        let u = ui.clone();
        move || crypto(&u)
    });
    w::column(ui)
        .fill_width()
        .gap(unit * 4.0)
        .child(head)
        .child(w::text(ui, t("A private hub for chat and voice, on a machine you control. No account, no official service, no telemetry.")))
        .child(sign_off)
        .child(s::help(ui, t("AGPL-3.0-or-later. Device keys are generated locally. Chat, voice, names, avatars, and files are end-to-end encrypted.")))
        .child(updates)
        .child(w::row(ui).child(toggle))
        .child(advanced)
}
