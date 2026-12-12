//! The Back up and Restore dialogs. The slow part (stretching the passphrase) runs on a
//! worker thread so the window keeps drawing. Mount [`dialogs`] once in the window; it opens
//! the dialog the model asks for (`backup_open`: `Some(true)` backs up, `Some(false)`
//! restores) and closes it when the model says none.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use freespeak_core::backup;
use remedy_ui::host::FileDialog;
use remedy_ui::layout::Align;
use remedy_ui::reactive::{untrack, Memo, Signal};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::Model;
use crate::tf;

impl Model {
    /// Starts a fresh copy of FreeSpeak to finish a restore, and closes this one.
    pub fn restart_after_restore(&mut self) {
        self.leave_session();
        crate::instance::release();
        // The same data folder this window has, as the updater's relaunch passes it.
        let started = crate::background::relaunch_exe()
            .and_then(|exe| std::process::Command::new(exe).arg("--data").arg(&self.data_dir).spawn().map(|_| ()));
        match started {
            Ok(()) => {
                crate::background::bridge().set_quitting();
                self.wants_quit = true;
                self.dirty |= crate::model::dirty::WINDOW;
            }
            Err(e) => {
                self.error = Some(tf!("FreeSpeak could not restart itself ({}). Close it and open it again to finish the restore.", e));
            }
        }
    }
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// `Documents/FreeSpeak-YYYY-MM-DD.<extension>`, today's date.
pub fn default_file() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = secs / 86_400;
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let dir = home().join("Documents");
    let dir = if dir.is_dir() { dir } else { home() };
    dir.join(format!("FreeSpeak-{y:04}-{m:02}-{d:02}.{}", backup::EXTENSION)).display().to_string()
}

/// The element that keeps the dialog in step with the model. Put it anywhere in the window.
pub fn dialogs(ui: &Ui, fs: &Fs) -> El {
    let rev = fs.revs.screen;
    let which = Memo::new({
        let f = fs.clone();
        move || {
            rev.get();
            f.with(|m| m.backup_open)
        }
    });
    let current: Rc<RefCell<Option<w::Modal>>> = Rc::default();
    let by_us = Rc::new(Cell::new(false));
    let (u, f) = (ui.clone(), fs.clone());
    ui.el("backup_dialogs").bind(move || {
        let want = which.get();
        by_us.set(true);
        if let Some(m) = current.borrow_mut().take() {
            m.close();
        }
        by_us.set(false);
        let shown = untrack(|| want.map(|backup| open(&u, &f, backup, by_us.clone())));
        *current.borrow_mut() = shown;
    })
}

fn open(ui: &Ui, fs: &Fs, is_backup: bool, by_us: Rc<Cell<bool>>) -> w::Modal {
    let unit = ui.theme().spacing.unit;
    let title = if is_backup { t("Back up your identity") } else { t("Restore from a backup") };
    // A restore already unpacked waits for a restart: the dialog starts there.
    let ready = Signal::new(!is_backup && fs.with(|m| backup::restore_pending(&m.data_dir)));
    let u = ui.clone();
    let form_fs = fs.clone();
    let ready_fs = fs.clone();
    let ready_ui = ui.clone();
    let body = show(ui, move || ready.get(), move || ready_view(&ready_ui, &ready_fs, ready))
        .fallback(move || form(&u, &form_fs, is_backup, ready))
        .el();
    let content = w::column(ui).gap(unit * 3.0).width(unit * 120.0).layout(crate::views::narrow_dialog).child(w::heading(ui, 2, title)).child(body);
    let m = w::modal(ui, title, content, true);
    let f = fs.clone();
    let _ = m.body().on_removed(move || {
        // Escape closed it: the model forgets it too.
        if !by_us.get() && f.with(|m| m.backup_open.is_some()) {
            f.act(|m| m.backup_open = None);
        }
    });
    m
}

fn close(fs: &Fs) {
    fs.act(|m| m.backup_open = None);
}

/// The restore is unpacked: restart to finish, later, or cancel.
fn ready_view(ui: &Ui, fs: &Fs, ready: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    let (f1, f2, f3) = (fs.clone(), fs.clone(), fs.clone());
    let now = w::button(ui, t("Restart now"), move || f1.act(Model::restart_after_restore)).variant("primary");
    let later = w::button(ui, t("Later"), move || close(&f2)).variant("quiet");
    w::tooltip(&later, t("The restore finishes the next time FreeSpeak starts."));
    let cancel = w::button(ui, t("Cancel the restore"), move || {
        f3.act(|m| {
            let _ = backup::cancel_restore(&m.data_dir);
            m.backup_open = None;
        });
        let _ = ready.try_update(|r| *r = false);
    })
    .variant("quiet");
    w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .child(w::text(ui, t("The backup is ready. FreeSpeak restarts to finish; your current data is kept in a folder beside it, named …before-restore.")))
        .child(w::wrap(ui).gap(unit * 2.0).child(now).child(later).child(cancel))
}

/// Asks for a backup file (to save, or to open), then puts its path in `field`.
fn browse(fs: &Fs, field: &remedy_ui::TextField, save: bool) {
    let mut d = FileDialog::default();
    d.title = if save { t("Save to") } else { t("Backup file") }.to_owned();
    d.save = save;
    d.filters = vec![(t("FreeSpeak backup").to_owned(), vec![backup::EXTENSION.to_owned()])];
    if save {
        d.file_name = Path::new(field.value().trim()).file_name().map(|n| n.to_string_lossy().into_owned());
    }
    let field = field.clone();
    crate::views::path_prompt::ask_path(fs, d, move |_, p| field.set_value(&p.display().to_string()), |_| {});
}

fn form(ui: &Ui, fs: &Fs, is_backup: bool, ready: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    let busy = Signal::new(false);
    let problem = Signal::new(None::<String>);
    let understood = Signal::new(false);
    let (n1, n2, path_len) = (Signal::new(0usize), Signal::new(0usize), Signal::new(0usize));

    let blurb = if is_backup {
        t("Saves your device keys, settings, friends and hubs to one encrypted file, so you can move to a new computer. Message history and received files are not included.")
    } else {
        t("Replaces this device's identity with the one in the backup. Use it on a new computer, and stop using the old one: the same identity on two computers at once is not supported.")
    };
    let path_label = if is_backup { t("Save to") } else { t("Backup file") };
    let path = w::text_input(ui, path_label).placeholder(tf!("…/FreeSpeak.{}", backup::EXTENSION));
    if is_backup {
        path.set_value(&default_file());
    }
    path_len.set(path.value().trim().len());
    // Typing and Browse… both change the path; Browse sets it without an on_change.
    let p2 = path.clone();
    path.observe_text(move || path_len.set(p2.value().trim().len()));
    let (f0, p3) = (fs.clone(), path.clone());
    let browse_btn = w::button(ui, t("Browse…"), move || browse(&f0, &p3, is_backup)).variant("quiet").disabled(move || busy.get());
    let path_row = w::row(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(path.el().grow(1.0)).child(browse_btn);

    let pass = w::secret_input(ui, t("Passphrase"));
    let pass = pass.clone().on_change({
        let p = pass.clone();
        move || n1.set(p.len())
    });
    let pass_again = w::secret_input(ui, t("Passphrase again"));
    let pass_again = pass_again.clone().on_change({
        let p = pass_again.clone();
        move || n2.set(p.len())
    });

    let mut col = w::column(ui).fill_width().gap(unit * 3.0).child(w::text(ui, blurb).variant("muted")).child(w::field(ui, path_label, path_row.disabled(move || busy.get())));
    col = col.child(w::field(ui, t("Passphrase"), pass.el().disabled(move || busy.get())));
    if is_backup {
        col = col
            .child(w::field(ui, t("Passphrase again"), pass_again.el().disabled(move || busy.get())))
            .child(s_help(ui, tf!("At least {} characters. A few unrelated words are easy to remember and hard to guess. Nobody can recover it for you.", backup::MIN_PASSPHRASE)))
            .child(w::check(ui, t("I understand: anyone with this file and its passphrase can be me."), understood));
    }
    let say = w::text(ui, move || {
        if is_backup {
            let (a, b) = (n1.get(), n2.get());
            if a > 0 && a < backup::MIN_PASSPHRASE {
                return tf!("Use at least {} characters.", backup::MIN_PASSPHRASE);
            }
            if b > 0 && a != b {
                return t("The two passphrases differ.").to_owned();
            }
        }
        problem.get().unwrap_or_default()
    })
    .variant("error");
    col = col.child(say);

    let start = {
        let (f, path, pass, pass_again) = (fs.clone(), path.clone(), pass.clone(), pass_again.clone());
        Rc::new(move || {
            let Some(app) = f.app() else { return };
            let mut file = PathBuf::from(path.value().trim().trim_matches('"'));
            if is_backup && file.extension().is_none() {
                file.set_extension(backup::EXTENSION);
                path.set_value(&file.display().to_string());
            }
            let first = pass.take_secret();
            let second = if is_backup { pass_again.take_secret().expose().to_owned() } else { String::new() };
            n1.set(0);
            n2.set(0);
            if is_backup && first.expose() != second {
                problem.set(Some(t("The two passphrases differ.").to_owned()));
                return;
            }
            let secret = first.expose().to_owned();
            problem.set(None);
            busy.set(true);
            let dir = f.with(|m| m.data_dir.clone());
            let shown = file.display().to_string();
            let f2 = f.clone();
            let _ = app.background(
                move || {
                    let r = if is_backup { backup::create(&dir, &file, &secret) } else { backup::stage_restore(&dir, &file, &secret) };
                    r.map_err(|e| crate::lang::error(&e))
                },
                move |res| {
                    let _ = busy.try_update(|b| *b = false);
                    match res {
                        Ok(sum) if is_backup => f2.act(move |m| {
                            m.backup_open = None;
                            m.status = Some(tf!("Backup saved to {} ({} files). Keep it and its passphrase somewhere safe.", shown, sum.files));
                        }),
                        Ok(_) => {
                            let _ = ready.try_update(|r| *r = true);
                        }
                        Err(e) => {
                            let _ = problem.try_update(|p| *p = Some(e));
                        }
                    }
                },
            );
        })
    };
    let can_go = move || {
        let pass_ok = if is_backup { n1.get() >= backup::MIN_PASSPHRASE && n1.get() == n2.get() && understood.get() } else { n1.get() > 0 };
        path_len.get() > 0 && pass_ok && !busy.get()
    };
    let go = {
        let s = start.clone();
        w::button(ui, if is_backup { t("Save backup") } else { t("Restore") }, move || s()).variant("primary").disabled(move || !can_go())
    };
    let f = fs.clone();
    let cancel = w::button(ui, t("Cancel"), move || close(&f)).variant("quiet").disabled(move || busy.get());
    let working = show(ui, move || busy.get(), {
        let u = ui.clone();
        move || w::row(&u).gap(unit * 2.0).align(Align::Center).child(w::spinner(&u, t("Working… this takes a few seconds."))).child(s_help(&u, t("Working… this takes a few seconds.")))
    })
    .el();
    // Enter in the last box goes ahead, when it can.
    let (s2, last) = (start, if is_backup { pass_again.clone() } else { pass.clone() });
    let _ = last.on_submit(move || {
        if can_go() {
            s2();
        }
    });
    col.child(w::row(ui).gap(unit * 2.0).align(Align::Center).child(go).child(cancel).child(working))
}

fn s_help(ui: &Ui, text: impl Into<String>) -> El {
    w::text(ui, text.into()).variant("small")
}
