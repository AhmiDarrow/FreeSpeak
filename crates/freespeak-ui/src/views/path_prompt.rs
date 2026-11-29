//! Choosing a file: the system's open or save dialog, and where the system has none (a Linux
//! desktop without the file-chooser portal), a small dialog to type or paste a path, as the
//! egui window had.

use std::path::PathBuf;

use remedy_ui::host::FileDialog;
use remedy_ui::widgets as w;
use remedy_ui::Window;

use crate::fs::Fs;
use crate::lang::t;

/// Asks for a file with `dialog`, then runs `then` with the path chosen, or `otherwise` when
/// nothing was (cancelled, or the prompt closed).
pub fn ask_path(fs: &Fs, dialog: FileDialog, then: impl FnOnce(&Fs, PathBuf) + 'static, otherwise: impl FnOnce(&Fs) + 'static) {
    let Some(app) = fs.app() else {
        otherwise(fs);
        return;
    };
    let f = fs.clone();
    let title = dialog.title.clone();
    app.try_file_dialog(None, dialog, move |r| match r {
        Ok(paths) => match paths.into_iter().next() {
            Some(p) => then(&f, p),
            None => otherwise(&f),
        },
        Err(_) => prompt(&f, &title, then, otherwise),
    });
}

/// The dialog that takes a typed or pasted path.
fn prompt(fs: &Fs, title: &str, then: impl FnOnce(&Fs, PathBuf) + 'static, otherwise: impl FnOnce(&Fs) + 'static) {
    let Some(ui) = fs.app().and_then(|a| a.windows().first().and_then(Window::ui)) else {
        otherwise(fs);
        return;
    };
    let unit = ui.theme().spacing.unit;
    let field = w::text_input(&ui, t("Path")).placeholder(t("/path/to/file"));
    // One of OK and Cancel runs; whichever comes first takes the follow-up.
    type Then = Box<dyn FnOnce(&Fs, PathBuf)>;
    type Otherwise = Box<dyn FnOnce(&Fs)>;
    let next: std::rc::Rc<std::cell::RefCell<Option<(Then, Otherwise)>>> =
        std::rc::Rc::new(std::cell::RefCell::new(Some((Box::new(then), Box::new(otherwise)))));
    let modal: std::rc::Rc<std::cell::RefCell<Option<w::Modal>>> = std::rc::Rc::default();
    let ok = {
        let (f, fld, next, modal) = (fs.clone(), field.clone(), next.clone(), modal.clone());
        std::rc::Rc::new(move || {
            let typed = fld.value().trim().to_owned();
            if typed.is_empty() {
                return;
            }
            if let Some(m) = modal.borrow_mut().take() {
                m.close();
            }
            if let Some((then, _)) = next.borrow_mut().take() {
                then(&f, PathBuf::from(typed));
            }
        })
    };
    let cancel = {
        let (f, next, modal) = (fs.clone(), next.clone(), modal.clone());
        move || {
            if let Some(m) = modal.borrow_mut().take() {
                m.close();
            }
            if let Some((_, otherwise)) = next.borrow_mut().take() {
                otherwise(&f);
            }
        }
    };
    let o2 = ok.clone();
    let field = field.on_submit(move || o2());
    let content = w::column(&ui)
        .gap(unit * 3.0)
        .padding(remedy_ui::core::Insets::all(unit * 4.0))
        .child(w::heading(&ui, 2, title.to_owned()))
        .child(w::text(&ui, t("Type or paste a path. You can also drop a file onto the window.")).variant("muted"))
        .child(field.el().fill_width())
        .child(
            w::row(&ui)
                .gap(unit * 2.0)
                .child(w::button(&ui, t("OK"), move || ok()).variant("primary"))
                .child(w::button(&ui, t("Cancel"), cancel).variant("quiet")),
        );
    let m = w::modal(&ui, title.to_owned(), content, true);
    field.el().focus();
    *modal.borrow_mut() = Some(m);
}
