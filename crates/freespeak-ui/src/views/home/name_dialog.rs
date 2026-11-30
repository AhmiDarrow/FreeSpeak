use std::rc::Rc;

use freespeak_core::settings::valid_layout_name;
use remedy_ui::a11y::{Live, Role, Semantics};
use remedy_ui::reactive::Signal;
use remedy_ui::{widgets as w, Ui};

use crate::lang::t;

pub(super) fn open(ui: &Ui, title: &str, existing: Option<String>, commit: impl Fn(&str) -> Result<(), String> + 'static) {
    let unit = ui.theme().spacing.unit;
    let field = w::text_input(ui, t("Name")).select_all_on_focus();
    if let Some(name) = existing {
        field.set_value(&name);
    }
    let close = Signal::new(false);
    let error = Signal::new(String::new());
    let value = field.clone();
    let save = Rc::new(move || {
        let input = value.value();
        let name = input.trim();
        if !valid_layout_name(name) {
            error.set(t("Enter a name of 1 to 48 characters.").to_owned());
            return;
        }
        match commit(name) {
            Ok(()) => close.set(true),
            Err(why) => error.set(why),
        }
    });
    let submit = save.clone();
    let field = field.on_submit(move || submit());
    let content = w::column(ui).width(320.0).layout(crate::views::narrow_dialog).gap(unit * 2.0)
        .child(w::field(ui, t("Name"), field.el()))
        .child(w::text(ui, move || error.get()).variant("error")
            .semantics(move || Semantics::new(Role::Alert).label(error.get()).live(Live::Assertive)))
        .child(w::wrap(ui).gap(unit * 2.0)
            .child(w::button(ui, t("Save"), move || save()).variant("primary"))
            .child(w::button(ui, t("Cancel"), move || close.set(true))));
    let dialog = w::modal(ui, title.to_owned(), content, true);
    let _ = dialog.body().bind(move || {
        if close.get() {
            dialog.close();
        }
    });
}
