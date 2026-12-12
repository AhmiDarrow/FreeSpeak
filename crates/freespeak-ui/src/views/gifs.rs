//! The GIF library window: "My library" (the person's own GIFs and any pack the host has
//! curated, starred first) and "GIPHY" (search and trending, when it is on). A modal over
//! the window, like the window it replaces; Close and Escape put it away.

use std::path::PathBuf;
use std::rc::Rc;

use freespeak_core::art;
use freespeak_core::gifs::GifLibrary;
use freespeak_core::giphy::{Query, Route, MAX_QUERY_CHARS};
use freespeak_core::paths::DataDir;
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Position, AUTO};
use remedy_ui::paint::Image;
use remedy_ui::reactive::{Effect, Memo, Signal};
use remedy_ui::style::{States, StylePatch};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::fs::Fs;
use crate::giphy::{unavailable_text, Panel, Thumb};
use crate::lang::t;
use crate::model::Model;
use crate::tf;
use crate::views::chat::open_file;

/// A grid cell: 100 px square, its picture in 92.
const CELL: f32 = 100.0;
const PIC: f32 = 92.0;

/// One GIF in the library, as the grid lists it.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    name: String,
    path: PathBuf,
    from_host: bool,
    starred: bool,
}

impl Model {
    /// The library on this data directory: the person's GIFs and the host's pack.
    pub fn gif_library(&self) -> GifLibrary {
        let dir = DataDir::new(self.data_dir.clone());
        GifLibrary::new(dir.gifs(), dir.host_gifs())
    }

    /// Stars `name` (or takes the star off); a failure shows as the error line.
    pub fn gif_set_star(&mut self, name: &str, on: bool) {
        if let Err(e) = self.gif_library().set_favorite(name, on) {
            self.error = Some(crate::lang::error(&e));
        }
    }

    /// Removes `name` from the person's own library (a host pack is never touched).
    pub fn gif_remove(&mut self, name: &str) {
        if let Err(e) = self.gif_library().remove(name) {
            self.error = Some(crate::lang::error(&e));
        }
    }
}

/// The library's GIFs: starred first, then by name.
fn entries(fs: &Fs) -> Vec<Entry> {
    let lib = fs.with(Model::gif_library);
    let _ = lib.ensure();
    let favorites = lib.favorites();
    let mut list = lib.list().unwrap_or_default();
    list.sort_by_key(|e| (!favorites.contains(&e.name), e.name.to_lowercase()));
    list.into_iter()
        .map(|e| Entry { starred: favorites.contains(&e.name), name: e.name, path: e.path, from_host: e.from_host })
        .collect()
}

/// The GIF picker by `anchor` while `open` holds.
pub fn picker(ui: &Ui, fs: &Fs, anchor: &El, open: Signal<bool>) -> El {
    picker_with(ui, fs, anchor, open, false, false)
}

/// Like [`picker`], opening on the GIPHY tab when `online`; with `sample`, the GIPHY tab
/// shows made-up results and never contacts anything (the picture tour and the tests).
pub fn picker_with(ui: &Ui, fs: &Fs, _anchor: &El, open: Signal<bool>, online: bool, sample: bool) -> El {
    let holder = ui.el("gif_picker_holder");
    let (u, f) = (ui.clone(), fs.clone());
    holder.bind(move || {
        // On the window's overlay: closed when `open` turns off, and when the composer it
        // belongs to goes away (leaving the space), or it would stay open over what follows.
        if open.get() {
            let m = remedy_ui::reactive::untrack(|| window(&u, &f, open, online, sample));
            remedy_ui::reactive::on_cleanup(move || m.close());
        }
    })
}

fn window(ui: &Ui, fs: &Fs, open: Signal<bool>, online: bool, sample: bool) -> w::Modal {
    let unit = ui.theme().spacing.unit;
    // The window opens on the tab it was left on (GIPHY when asked for it).
    let tab = Signal::new(if online { 1 } else { fs.with(|m| m.gif_tab) });
    let f_tab = fs.clone();
    let _ = Effect::new(move || {
        let now = tab.get();
        remedy_ui::reactive::untrack(|| f_tab.act_on(0, |m| m.gif_tab = now));
    });
    let panel = Panel::new();
    // A GIPHY download still running is not sent once the person has gone back to the
    // library or closed the window.
    let p4 = panel.clone();
    let _ = Effect::new(move || {
        if tab.get() != 1 {
            p4.cancel_send();
        }
    });
    let lib_rev = Signal::new(0u64);
    // Each tab is built when it is entered (an element that has been taken out of the
    // window is not put back).
    let (u1, f1) = (ui.clone(), fs.clone());
    let library_shown = show(ui, move || tab.get() == 0, move || library_tab(&u1, &f1, open, lib_rev)).el();
    let (u2, f2, p2) = (ui.clone(), fs.clone(), panel.clone());
    let giphy_shown = show(ui, move || tab.get() == 1, move || giphy_tab(&u2, &f2, &p2, open, tab, sample)).el();
    let f1 = fs.clone();
    let footer = {
        let mut row = w::row(ui).gap(unit * 2.0);
        let f2 = f1.clone();
        let import = show(ui, move || tab.get() == 0, {
            let u = ui.clone();
            move || {
                let f3 = f2.clone();
                w::button(&u, t("Import…"), move || {
                    // The same title the fallback prompt carries.
                    open_file(&f3, t("Add a GIF to your library"), Vec::new(), move |f, p| {
                        f.act(move |m| m.import_gif_path(&p));
                        lib_rev.update(|v| *v += 1);
                    });
                })
            }
        })
        .el();
        row = row.child(import);
        row.child(w::button(ui, t("Close"), move || open.set(false)).variant("quiet"))
    };
    let panel_el = w::column(ui)
        .width(452.0)
        .height(430.0)
        .layout(crate::views::narrow_dialog)
        .gap(unit * 2.0)
        .child(w::heading(ui, 2, t("GIF library")))
        .child(w::segmented(ui, t("GIF library"), &[t("My library"), t("GIPHY")], tab))
        .child(library_shown)
        .child(giphy_shown)
        .child(footer);
    let m = w::modal(ui, t("GIF library"), panel_el, true);
    let p3 = panel.clone();
    // Escape closed it (or the owner did): the flag follows, and nothing in flight is kept.
    let _ = m.body().on_removed(move || {
        p3.close();
        if open.get_untracked().unwrap_or(false) {
            open.set(false);
        }
    });
    m
}

// ---------------------------------------------------------------------------------------
// My library
// ---------------------------------------------------------------------------------------

fn library_tab(ui: &Ui, fs: &Fs, open: Signal<bool>, lib_rev: Signal<u64>) -> El {
    let unit = ui.theme().spacing.unit;
    let query = Signal::new(String::new());
    let f1 = fs.clone();
    // The folders are read when the library changes; typing only filters what was read.
    let all = Memo::new(move || {
        lib_rev.get();
        entries(&f1)
    });
    let list = Memo::new(move || {
        let q = query.get().trim().to_lowercase();
        let mut found = all.get();
        if !q.is_empty() {
            found.retain(|e| e.name.to_lowercase().contains(&q));
        }
        found
    });
    let items: Signal<Vec<Entry>> = Signal::new(Vec::new());
    let _ = Effect::new(move || items.set(list.get()));
    let help = w::text(
        ui,
        t("Your library and any pack the host has curated. Nothing here leaves this device until you send it. Online search stays off unless you enable it in Advanced settings."),
    )
    .variant("muted");
    let search = w::search(ui, t("Search your GIFs"), move |q| query.set(q));
    let empty = show(ui, move || list.with(Vec::is_empty) && query.with(|q| q.trim().is_empty()), {
        let u = ui.clone();
        move || w::text(&u, t("No GIFs yet. Import a file, or drag one into the chat."))
    })
    .el();
    let (u, f2) = (ui.clone(), fs.clone());
    let grid = w::wrap(ui).gap(6.0);
    let grid = w::for_each(&grid, items, |e: &Entry| (e.name.clone(), e.starred, e.from_host), move |e| cell(&u, &f2, e, open, lib_rev));
    w::column(ui)
        .fill_width()
        .grow(1.0)
        .gap(unit * 2.0)
        .child(help)
        .child(search)
        .child(empty)
        .child(w::scroll(ui).child(grid))
}

/// The star's picture, dimmed when the GIF is not starred.
fn star_image(fs: &Fs, starred: bool) -> Option<Image> {
    let img = fs.act_on(0, |m| art::builtin().index_of("star").and_then(|i| m.art.glyph(i, 0, 16.0, 2.0)))?;
    if starred {
        return Some(img);
    }
    // Premultiplied: scaling every channel scales the opacity.
    let dim: Vec<u8> = img.pixels.iter().map(|c| ((u32::from(*c) * 90) / 255) as u8).collect();
    Some(Image::new(img.width, img.height, dim.into()))
}

fn cell(ui: &Ui, fs: &Fs, e: &Entry, open: Signal<bool>, lib_rev: Signal<u64>) -> El {
    let animate = fs.with(|m| m.settings.animate_gifs && !m.settings.reduced_motion);
    let label = if e.from_host { tf!("{} (host pack)", e.name) } else { e.name.clone() };
    let src = remedy_ui::image::Source::File(e.path.clone());
    let pic = if animate {
        remedy_ui::anim::animated(ui, src, String::new(), remedy_ui::image::Fit::Contain)
    } else {
        remedy_ui::image::image(ui, src, String::new(), remedy_ui::image::Fit::Contain)
    }
    .width(PIC)
    .height(PIC);
    let (f, path) = (fs.clone(), e.path.clone());
    let button = w::column(ui)
        .width(CELL)
        .height(CELL)
        .align(Align::Center)
        .padding(Insets::all((CELL - PIC) / 2.0))
        .focusable(true)
        .variant("icon-button")
        .child(pic)
        .on_click(move || {
            let p = path.clone();
            f.act(move |m| m.send_path(&p));
            open.set(false);
        })
        .semantics(Semantics::new(Role::Button).action(Action::Click).label(label.clone()));
    w::tooltip(&button, label);
    if !e.from_host {
        let (f2, name) = (fs.clone(), e.name.clone());
        w::context_menu(&button, move || {
            let (f, n) = (f2.clone(), name.clone());
            vec![w::MenuItem::new(t("Remove from my library"), move || {
                let n = n.clone();
                f.act(move |m| m.gif_remove(&n));
                lib_rev.update(|v| *v += 1);
            })
            .danger()]
        });
    }
    // The star sits in the cell's top-right corner, a button of its own.
    let star_label = if e.starred { t("Remove star") } else { t("Star") };
    // Named with the GIF, since every cell has one; 24 px, the smallest target to press.
    let star_name = if e.starred { tf!("Remove the star from {}", e.name) } else { tf!("Star {}", e.name) };
    let (f3, name, on) = (fs.clone(), e.name.clone(), !e.starred);
    let mut star = w::row(ui)
        .width(24.0)
        .height(24.0)
        .align(Align::Center)
        .focusable(true)
        .on_click(move || {
            let n = name.clone();
            f3.act(move |m| m.gif_set_star(&n, on));
            lib_rev.update(|v| *v += 1);
        })
        .semantics(Semantics::new(Role::Button).action(Action::Click).label(star_name));
    star = match star_image(fs, e.starred) {
        Some(img) => star.child(w::image(ui, img, String::new()).width(16.0).height(16.0)),
        None => star.child(w::text(ui, "\u{2605}")),
    };
    w::tooltip(&star, star_label);
    // A starred GIF always shows its star; the others show it while the pointer is on the
    // cell or the star has focus.
    let near = Signal::new(false);
    let starred = e.starred;
    let s2 = star.clone();
    let star = star.on_focus_change(move |on| near.set(on)).bind(move || {
        let seen = starred || near.get();
        let _ = s2.clone().style(StylePatch::new().opacity(if seen { 1.0 } else { 0.0 }));
    });
    let star = star.layout(|l| {
        l.position = Position::Absolute;
        l.inset = Insets { top: 2.0, end: 2.0, bottom: AUTO, start: AUTO };
    });
    let mut holder = ui.el("gif_cell").width(CELL).height(CELL);
    holder = holder.layout(|l| l.position = Position::Relative).on_hover(move |on| near.set(on));
    holder.child(button).child(star)
}

// ---------------------------------------------------------------------------------------
// GIPHY
// ---------------------------------------------------------------------------------------

fn giphy_tab(ui: &Ui, fs: &Fs, panel: &Panel, open: Signal<bool>, tab: Signal<usize>, sample: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let (ready, rating) = fs.with(|m| (m.giphy_route(), m.settings.gif_search_rating.clone()));
    let note = w::text(
        ui,
        t("Results come from GIPHY. Your search words and IP address go to GIPHY; the GIF you pick is downloaded here and sent encrypted, so the people you send it to never contact GIPHY."),
    )
    .variant("muted");
    let col = w::column(ui).fill_width().grow(1.0).gap(unit * 2.0).child(note);
    let route = match ready {
        Ok(route) => route,
        Err(why) if !sample => {
            let f = fs.clone();
            return col.child(w::text(ui, unavailable_text(why))).child(
                w::button(ui, t("Open settings"), move || {
                    f.act(|m| m.settings_tab = Some(crate::logic::SettingsTab::Chat));
                    f.overlay.set(crate::fs::Overlay::Settings);
                    open.set(false);
                })
                .variant("primary"),
            );
        }
        Err(_) => Route { proxy: None },
    };

    // What a search or "More results" does: nothing at all in the sample.
    let start: Rc<dyn Fn(Query, u32)> = {
        let (f, p, route, rating) = (fs.clone(), panel.clone(), route.clone(), rating);
        Rc::new(move |q, offset| {
            if sample {
                return;
            }
            let Some(app) = f.app() else { return };
            p.search(&app, route.clone(), q, rating.clone(), offset);
        })
    };

    let query = w::text_input(ui, t("Search GIPHY")).placeholder(t("Search GIPHY"));
    let q2 = query.clone();
    let query = query.on_change(move || {
        // GIPHY's limit on the search words.
        let v = q2.value();
        if v.chars().count() > MAX_QUERY_CHARS {
            q2.set_value(&v.chars().take(MAX_QUERY_CHARS).collect::<String>());
        }
    });
    if sample {
        query.set_value(&panel.show_sample());
    }
    let go_search = {
        let (q, s) = (query.clone(), start.clone());
        Rc::new(move || {
            let words = q.value().trim().to_string();
            if !words.is_empty() {
                s(Query::Search(words), 0);
            }
        })
    };
    let g2 = go_search.clone();
    let query = query.on_submit(move || g2());
    let g3 = go_search;
    let search_button = w::button(ui, t("Search"), move || g3()).variant("primary");
    let shown = panel.shown();
    let trending_on = Memo::new(move || shown.get() == Some(Query::Trending));
    let s2 = start.clone();
    let trending = w::button(ui, t("Trending"), move || s2(Query::Trending, 0));
    let t2 = trending.clone();
    let trending = trending
        .bind(move || {
            let v = trending_on.get();
            t2.state(States::CHECKED, v);
            t2.state(States::SELECTED, v);
        })
        .semantics(move || Semantics::new(Role::Button).label(t("Trending")).checked(trending_on.get()).action(Action::Click));
    let bar = w::row(ui)
        .fill_width()
        .gap(unit * 2.0)
        .align(Align::Center)
        .child(query.el().grow(1.0))
        .child(search_button)
        .child(trending);

    let error = panel.error();
    let u = ui.clone();
    let error_line = show(ui, move || error.with(Option::is_some), move || w::text(&u, move || error.get().unwrap_or_default()).variant("error")).el();
    let sending = panel.sending();
    let u = ui.clone();
    let sending_line = show(ui, move || sending.get(), move || {
        w::row(&u)
            .gap(unit * 2.0)
            .align(Align::Center)
            .child(w::spinner(&u, t("Downloading the GIF to send it…")))
            .child(w::text(&u, t("Downloading the GIF to send it…")).variant("muted"))
    })
    .el();

    // The grid and what follows it.
    let items = panel.items();
    let (loading, next) = (panel.loading(), panel.next_offset());
    let none_found = Memo::new(move || !loading.get() && shown.with(Option::is_some) && items.with(Vec::is_empty) && error.with(Option::is_none));
    let more = Memo::new(move || !loading.get() && !none_found.get() && shown.with(Option::is_some) && next.with(Option::is_some));
    let (u, f, p, r, s3) = (ui.clone(), fs.clone(), panel.clone(), route, start.clone());
    let grid = w::for_each(&w::wrap(ui).gap(unit * 2.0), items, |it| it.key, move |it| result_cell(&u, &f, &p, &r, it, open));
    let u1 = ui.clone();
    let spin = show(ui, move || loading.get(), move || w::spinner(&u1, t("Search GIPHY"))).el();
    let u2 = ui.clone();
    let nothing = show(ui, move || none_found.get(), move || w::text(&u2, t("No GIFs found.")).variant("muted")).el();
    let u3 = ui.clone();
    let more_el = show(ui, move || more.get(), move || {
        let (s, shown, next) = (s3.clone(), shown, next);
        w::button(&u3, t("More results"), move || {
            if let (Ok(Some(n)), Ok(Some(q))) = (next.get_untracked(), shown.get_untracked()) {
                s(q, n);
            }
        })
        .variant("quiet")
    })
    .el();
    let scroll = w::scroll(ui).gap(unit * 2.0).child(grid).child(spin).child(nothing).child(more_el);

    // Opening the tab shows what is trending, once.
    if !sample {
        let (p, s) = (panel.clone(), start);
        let _ = Effect::new(move || {
            if tab.get() == 1 && p.wants_trending() {
                s(Query::Trending, 0);
            }
        });
    }

    // GIPHY's terms ask for this attribution wherever its results show.
    let powered = w::row(ui).fill_width().child(w::spacer(ui)).child(w::text(ui, t("Powered by GIPHY")).variant("strong"));
    col.child(bar).child(error_line).child(sending_line).child(scroll).child(powered)
}

fn result_cell(ui: &Ui, fs: &Fs, panel: &Panel, route: &Route, it: &crate::giphy::Item, open: Signal<bool>) -> El {
    let thumb = it.thumb;
    let label = if it.gif.title.is_empty() { t("Send this GIF").to_owned() } else { it.gif.title.clone() };
    let (u1, u2) = (ui.clone(), ui.clone());
    let pic = show(ui, move || thumb.with(|t| matches!(t, Thumb::Ready(_))), move || match thumb.get_untracked() {
        Ok(Thumb::Ready(img)) => w::image(&u1, img, String::new()).width(PIC).height(PIC),
        _ => u1.el("gif_thumb_gone"),
    })
    .el();
    let spin = show(ui, move || thumb.with(|t| *t == Thumb::Loading), move || w::spinner(&u2, String::new())).el();
    let (f, p, r, gif) = (fs.clone(), panel.clone(), route.clone(), it.gif.clone());
    let cell = w::column(ui)
        .width(CELL)
        .height(CELL)
        .align(Align::Center)
        .justify(remedy_ui::layout::Justify::Center)
        .focusable(true)
        .variant("icon-button")
        .child(pic)
        .child(spin)
        .on_click(move || {
            if p.sending().get_untracked().unwrap_or(false) {
                return;
            }
            let Some(app) = f.app() else { return };
            let f2 = f.clone();
            p.send(&app, r.clone(), gif.clone(), move |name, bytes| {
                f2.act(move |m| m.send_bytes(&name, &bytes));
                open.set(false);
            });
        })
        .semantics(Semantics::new(Role::Button).action(Action::Click).label(label.clone()));
    w::tooltip(&cell, label);
    cell
}
