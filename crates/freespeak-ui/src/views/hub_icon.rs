//! Custom hub artwork is prepared locally and distributed with the host policy.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use remedy_ui::core::Insets;
use remedy_ui::reactive::Memo;
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use freespeak_core::{avatar, Error, Result};

use crate::fs::{Fs, Overlay};
use crate::lang::t;

fn path(dir: &Path) -> PathBuf {
    dir.join("hub-icon.png")
}

pub(crate) fn cache(dir: &Path, icon: &[u8]) -> Result<()> {
    let file = path(dir);
    if icon.is_empty() {
        match std::fs::remove_file(file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::storage(e.to_string())),
        }
    } else {
        freespeak_core::storage::atomic_write(&file, icon).map_err(|e| Error::storage(e.to_string()))
    }
}

/// An icon if the hub has published one, otherwise its initials.
pub(crate) fn mark(ui: &Ui, fs: &Fs, id: [u8; 16], name: &str, size: f32) -> El {
    let (f, rev) = (fs.clone(), fs.revs.home);
    let icon = Memo::new(move || {
        rev.get();
        let file = f.with(|m| m.roster.space(&id).map(|hub| path(&hub.dir(&m.data_dir))))?;
        let meta = std::fs::metadata(&file).ok()?;
        Some((file, meta.modified().ok(), meta.len()))
    });
    let holder = w::row(ui).align(remedy_ui::layout::Align::Center);
    let (u, copy, initials) = (ui.clone(), holder.clone(), crate::views::initials(name));
    holder.bind(move || {
        let picture = icon.get();
        copy.clear();
        let mark = if let Some((file, ..)) = picture {
            remedy_ui::image::image(&u, remedy_ui::image::Source::File(file), "", remedy_ui::image::Fit::Cover)
                .width(size).height(size).variant("avatar").pass_through()
        } else {
            w::text(&u, initials.clone()).variant("rail-letters")
        };
        let _ = copy.clone().child(mark);
    })
}

fn read_icon(file: PathBuf) -> Result<Vec<u8>> {
    let f = std::fs::File::open(file).map_err(|e| Error::storage(e.to_string()))?;
    let mut bytes = Vec::new();
    f.take(avatar::MAX_SRC_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| Error::storage(e.to_string()))?;
    avatar::prepare_hub_icon(&bytes)
}

fn apply(fs: &Fs, id: [u8; 16], icon: Vec<u8>) {
    if fs.overlay.get_untracked().ok() != Some(Overlay::HubSettings(id)) {
        return;
    }
    fs.act(move |m| {
        let Some(dir) = m.roster.space(&id)
            .filter(|hub| hub.role == freespeak_core::roster::SpaceRole::Host)
            .map(|hub| hub.dir(&m.data_dir)) else { return };
        if m.editing_host_dir != dir {
            return;
        }
        m.host_settings.hub_icon = icon;
        m.persist_host();
        let host_file = freespeak_core::paths::DataDir::new(dir.clone()).host_settings();
        if let Ok(saved) = freespeak_core::host_settings::HostSettings::load(&host_file) {
            if let Err(e) = cache(&dir, &saved.hub_icon) {
                m.error = Some(crate::lang::error(&e));
            }
        }
    });
}

pub(crate) fn editor(ui: &Ui, fs: &Fs, id: [u8; 16], name: &str) -> El {
    let (choose, reset) = (fs.clone(), fs.clone());
    let choose = w::button(ui, t("Choose hub icon"), move || {
        let mut dialog = remedy_ui::host::FileDialog::default();
        dialog.title = t("Choose hub icon").into();
        dialog.filters = vec![(t("Picture").into(), ["png", "jpg", "jpeg", "webp"].map(String::from).to_vec())];
        super::path_prompt::ask_path(&choose, dialog, move |f, file| {
            let f2 = f.clone();
            if let Some(app) = f.app() {
                app.background(move || read_icon(file), move |result| match result {
                    Ok(icon) => apply(&f2, id, icon),
                    Err(e) => f2.act(|m| m.error = Some(crate::lang::error(&e))),
                });
            }
        }, |_| {});
    }).variant("primary");
    let unit = ui.theme().spacing.unit;
    w::card(ui).fill_width().gap(unit * 2.0).padding(Insets::all(unit * 3.0))
        .child(w::heading(ui, 3, t("Hub icon")))
        .child(mark(ui, fs, id, name, 52.0))
        .child(w::wrap(ui).gap(unit * 2.0).child(choose)
            .child(w::button(ui, t("Reset hub icon"), move || apply(&reset, id, Vec::new())).variant("quiet")))
}
