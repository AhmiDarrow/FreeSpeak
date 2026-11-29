//! Settings, About: the version, updates (check, install, where they come from), the licence,
//! and the crypto choices that cannot be changed.

use freespeak_core::update;
use remedy_ui::layout::Align;
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::style::{ensure_contrast, StylePatch, CONTRAST_AA};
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
    let dir = fs.with(|m| m.data_dir.clone());
    let f = fs.clone();
    let _ = app.background(
        move || update::check_for_update(&dir, update::app_version()).map(|r| r.map(|r| r.tag)).map_err(|e| e.to_string()),
        move |res| {
            f.act(move |m| match res {
                Ok(Some(tag)) => m.status = Some(tf!("Version {} is available (you have {}). Use Install update to apply it.", tag, update::app_version())),
                Ok(None) => m.status = Some(tf!("FreeSpeak {} is up to date.", update::app_version())),
                Err(e) => m.error = Some(tf!("update check failed: {}", crate::lang::error(&e))),
            });
        },
    );
}

/// The Install update button, or the bar while it downloads.
fn install(ui: &Ui, fs: &Fs) -> El {
    let rev = fs.revs.settings;
    let holder = w::row(ui).gap(ui.theme().spacing.unit * 2.0).align(Align::Center);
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
        s::when(ui, move || state.with(|s| s.is_none()), move || {
            let f = f.clone();
            w::button(&u, t("Install update"), move || f.act(Model::start_update_job)).variant("quiet")
        })
    };
    let bar = {
        let u = ui.clone();
        s::when(ui, move || state.with(|s| s.is_some()), move || w::progress(&u, move || state.with(|s| s.as_ref().map(|s| s.0.clone())).unwrap_or_default(), frac).width(320.0))
    };
    holder.child(button).child(bar)
}

/// Where updates come from: a URL and a token, kept sealed on this device.
fn source(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let stored = fs.with(|m| update::load_stored_source(&m.data_dir)).unwrap_or_default();
    let url = w::text_input(ui, t("Update URL (optional)")).placeholder(t("https://… or leave blank for GitHub"));
    url.set_value(&stored.releases_url.unwrap_or_default());
    let token = std::cell::RefCell::new(None::<remedy_ui::TextField>);
    let token = std::rc::Rc::new(token);
    let make = |hint: &'static str, slot: std::rc::Rc<std::cell::RefCell<Option<remedy_ui::TextField>>>, u: Ui| {
        move || {
            let field = w::secret_input(&u, t("GitHub token (optional, repo scope)")).placeholder(hint);
            *slot.borrow_mut() = Some(field.clone());
            field.el()
        }
    };
    let (rev, f0) = (fs.revs.settings, fs.clone());
    let saved = Memo::new(move || {
        rev.get();
        f0.with(|m| m.update_token_saved)
    });
    let token_el = remedy_ui::show(
        ui,
        move || saved.get(),
        make(t("Token saved on this device. Paste a new one to replace it."), token.clone(), ui.clone()),
    )
    .fallback(make(t("Paste a token so Check for updates can see private Releases"), token.clone(), ui.clone()))
    .el();

    let (f1, u1, t1) = (fs.clone(), url.clone(), token.clone());
    let save = w::button(ui, t("Save"), move || {
        let typed_url = u1.value().trim().to_owned();
        let typed_token = t1.borrow().as_ref().map(|k| k.take_secret().expose().trim().to_owned()).unwrap_or_default();
        f1.act(move |m| {
            // A saved source that cannot be read now is not written over (its token would
            // be lost); the reason shows instead.
            let mut stored = match update::load_stored_source(&m.data_dir) {
                Ok(s) => s,
                Err(e) => {
                    m.error = Some(tf!("could not save update source: {}", crate::lang::error(&e)));
                    return;
                }
            };
            stored.releases_url = if typed_url.is_empty() { None } else { Some(typed_url) };
            let new_token = !typed_token.is_empty();
            if new_token {
                stored.github_token = Some(typed_token);
            } else if !m.update_token_saved {
                stored.github_token = None;
            }
            match update::save_stored_source(&m.data_dir, &stored) {
                Ok(()) => {
                    if new_token {
                        m.update_token_saved = true;
                    }
                    m.status = Some(t("Update source saved on this device.").into());
                }
                Err(e) => m.error = Some(tf!("could not save update source: {}", crate::lang::error(&e))),
            }
        });
    })
    .variant("primary");
    let (f2, u2, t2) = (fs.clone(), url.clone(), token);
    let clear = w::button(ui, t("Clear saved source"), move || {
        if let Some(k) = t2.borrow().as_ref() {
            let _ = k.take_secret();
        }
        u2.set_value("");
        f2.act(|m| match update::clear_stored_source(&m.data_dir) {
            Ok(()) => {
                m.update_token_saved = false;
                m.status = Some(t("Cleared the saved update source.").into());
            }
            Err(e) => m.error = Some(crate::lang::error(&e)),
        });
    })
    .variant("quiet");
    w::card(ui)
        .fill_width()
        .gap(unit * 3.0)
        .padding(remedy_ui::core::Insets::all(unit * 3.0))
        .child(s::help(ui, t("Stored on this device only, encrypted with your local identity. Never compiled into the app.")))
        .child(w::field(ui, t("Update URL (optional)"), url.el()))
        .child(w::field(ui, t("GitHub token (optional, repo scope)"), token_el))
        .child(w::wrap(ui).gap(unit * 2.0).child(save).child(clear))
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

    // A private releases feed needs a token: say so in place of the usual line.
    let (rev, f0) = (fs.revs.settings, fs.clone());
    let needs = Memo::new(move || {
        rev.get();
        f0.with(|m| update::UpdateSource::resolve(Some(&m.data_dir)).needs_private_access())
    });
    let hint = s::when(ui, move || needs.get(), {
        let u = ui.clone();
        move || {
            // The skin's warning colour, made readable (4.5:1) on the page and on a card: a
            // light skin's yellow is too pale to read as text as it is.
            let c = u.theme().colors.clone();
            let on_page = ensure_contrast(c.warn, c.bg, CONTRAST_AA);
            let warn = if on_page.contrast(c.card) >= CONTRAST_AA { on_page } else { ensure_contrast(on_page, c.card, CONTRAST_AA) };
            w::text(&u, private_releases_hint()).variant("small").style(StylePatch::default().foreground(warn))
        }
    });
    let plain = s::when(ui, move || !needs.get(), {
        let u = ui.clone();
        move || s::help(&u, t("Only a build signed with the pinned FreeSpeak certificate is installed."))
    });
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
        .child(hint)
        .child(plain)
        .child(w::wrap(ui).gap(unit * 2.0).align(Align::Center).child(check).child(install(ui, fs)).child(releases));

    let toggle = w::button(ui, move || if adv.get() { t("Hide Advanced").to_owned() } else { t("Advanced").to_owned() }, move || adv.update(|a| *a = !*a)).variant("quiet");
    let advanced = s::when(ui, move || adv.get(), {
        let (u, f) = (ui.clone(), fs.clone());
        move || w::column(&u).fill_width().gap(unit * 6.0).child(source(&u, &f)).child(crypto(&u))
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

/// The core's hint for an unreadable private repository, in the app's language: what to
/// install is this platform's file.
fn private_releases_hint() -> &'static str {
    #[cfg(target_os = "android")]
    let hint = t("This repository is private. Add a token or an update URL in Settings > About (Advanced), or open the releases page and install the FreeSpeak APK yourself.");
    #[cfg(all(unix, not(target_os = "android")))]
    let hint = t("This repository is private. Add a token or an update URL in Settings > About (Advanced), or open the releases page and install the AppImage or the .deb yourself.");
    #[cfg(not(unix))]
    let hint = t("This repository is private. Add a token or an update URL in Settings > About (Advanced), or open the releases page and install FreeSpeakSetup.exe yourself.");
    hint
}
