//! The emoji and sticker picker: a popover by the emoji button (or by a message, for a
//! reaction), with search, categories to jump to, skin tones, recent picks, the built-in
//! stickers and the user's own. Glyphs are drawn only for the rows in view.

use freespeak_core::art::{self, Kind};
use freespeak_core::bots::MessageId;
use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::core::{Color, Insets};
use remedy_ui::layout::Align;
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::style::{States, StylePatch};
use remedy_ui::widgets as w;
use remedy_ui::{El, TextField, Ui};

use crate::emoji;
use crate::fs::Fs;
use crate::lang::t;
use crate::model::dirty;
use crate::tf;
use crate::views::chat::open_file_or;
use crate::views::session::on_session;

/// The skin tones' swatches, lightest to darkest after the default yellow.
const TONE_SWATCH: [(u8, u8, u8); 6] = [(255, 204, 51), (247, 215, 181), (235, 193, 153), (201, 150, 104), (156, 101, 64), (107, 69, 47)];

/// What a picked glyph is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum For {
    Text,
    Reaction(MessageId),
}

/// One row of the grid.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Head(String),
    /// Glyphs in the skin tone they are drawn in (a new tone draws them again).
    Glyphs(Vec<usize>, u8),
    Mine(Vec<usize>),
    Note(String),
}

fn title(category: &str) -> String {
    let known = match category {
        "business" => Some(t("Business")),
        "food" => Some(t("Food")),
        "gamer" => Some(t("Gamer")),
        "music" => Some(t("Music")),
        "nature" => Some(t("Nature")),
        "originals" => Some(t("Originals")),
        "people" => Some(t("People")),
        "science" => Some(t("Science")),
        "smileys" => Some(t("Smileys")),
        "streamer" => Some(t("Streamer")),
        "symbols" => Some(t("Symbols")),
        "tech" => Some(t("Tech")),
        _ => None,
    };
    if let Some(k) = known {
        return k.to_owned();
    }
    // A category only a member's sticker names: shown as written.
    let mut c = category.replace('_', " ");
    if let Some(first) = c.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    c
}

/// The picker for the message box, opened by `anchor` while `open` holds. A reaction
/// picked for a message (the model's `react_picker`) opens it too.
pub fn picker(ui: &Ui, fs: &Fs, anchor: &El, open: Signal<bool>, field: TextField) -> El {
    let compose = fs.revs.compose;
    let f1 = fs.clone();
    let react = Memo::new(move || {
        compose.get();
        f1.with(|m| m.react_picker)
    });
    let holder = ui.el("emoji_picker_holder");
    let current: std::rc::Rc<std::cell::RefCell<Option<El>>> = std::rc::Rc::default();
    let (u, f, a) = (ui.clone(), fs.clone(), anchor.clone());
    holder.bind(move || {
        let for_ = match react.get() {
            Some(id) => Some(For::Reaction(id)),
            None if open.get() => Some(For::Text),
            None => None,
        };
        if let Some(old) = current.borrow_mut().take() {
            old.remove();
        }
        if let Some(for_) = for_ {
            let content = remedy_ui::reactive::untrack(|| body(&u, &f, for_, open, field.clone()));
            // A press outside or Escape (wherever focus is in it) closes it; the button
            // and the message's reaction state follow.
            let f2 = f.clone();
            let pop = w::popover(&u, &a, content).on_removed(move || {
                match for_ {
                    For::Text => {
                        if open.get_untracked().unwrap_or(false) {
                            open.set(false);
                        }
                    }
                    For::Reaction(id) => {
                        if f2.with(|m| m.react_picker == Some(id)) {
                            f2.act_on(dirty::COMPOSE, |m| m.react_picker = None);
                        }
                    }
                }
            });
            *current.borrow_mut() = Some(pop);
        }
    })
}

fn close(fs: &Fs, open: Signal<bool>) {
    open.set(false);
    fs.act_on(dirty::COMPOSE, |m| m.react_picker = None);
}

fn body(ui: &Ui, fs: &Fs, for_: For, open: Signal<bool>, field: TextField) -> El {
    let unit = ui.theme().spacing.unit;
    let data = fs.with(|m| m.data_dir.join("stickers"));
    fs.act_on(0, |m| m.art.ensure_loaded(&data));
    let tab = Signal::new(0usize);
    let query = Signal::new(String::new());
    let settings = fs.revs.settings;
    let f1 = fs.clone();
    let tone = Memo::new(move || {
        settings.get();
        f1.with(|m| m.settings.emoji_tone)
    });
    let mine_rev = Signal::new(0u64);
    let f2 = fs.clone();
    let rows = Memo::new(move || {
        let kind = if tab.get() == 1 { Kind::Sticker } else { Kind::Emoji };
        let q = query.get().trim().to_lowercase();
        mine_rev.get();
        // Recents live in the settings too.
        settings.get();
        let tone_now = tone.get();
        let lib = art::builtin();
        let per = if kind == Kind::Sticker { 4 } else { 10 };
        let chunk = |v: Vec<usize>, out: &mut Vec<Row>, mine: bool| {
            for c in v.chunks(per) {
                out.push(if mine { Row::Mine(c.to_vec()) } else { Row::Glyphs(c.to_vec(), tone_now) });
            }
        };
        let mut out = Vec::new();
        if q.is_empty() {
            if kind == Kind::Emoji {
                let recent: Vec<usize> = f2.with(|m| {
                    m.settings.emoji_recent.iter().filter_map(|n| lib.index_of(n)).filter(|i| lib.get(*i).map(|g| g.kind) == Some(Kind::Emoji)).collect()
                });
                if !recent.is_empty() {
                    out.push(Row::Head(t("Recent").to_owned()));
                    chunk(recent, &mut out, false);
                }
            }
            for cat in lib.categories(kind) {
                out.push(Row::Head(title(cat)));
                let items: Vec<usize> = lib.glyphs().iter().enumerate().filter(|(_, g)| g.kind == kind && g.category == cat).map(|(i, _)| i).collect();
                chunk(items, &mut out, false);
            }
        } else {
            let hits = lib.search(kind, &q);
            let no_mine = f2.with(|m| m.art.mine.is_empty());
            if hits.is_empty() && (kind == Kind::Emoji || no_mine) {
                out.push(Row::Note(t("Nothing matches.").to_owned()));
            }
            chunk(hits, &mut out, false);
        }
        if kind == Kind::Sticker {
            out.push(Row::Head(t("My stickers").to_owned()));
            let mine: Vec<usize> = f2.with(|m| m.art.mine.iter().enumerate().filter(|(_, s)| q.is_empty() || s.name.contains(&q)).map(|(i, _)| i).collect());
            if f2.with(|m| m.art.mine.is_empty()) {
                out.push(Row::Note(t("Stickers are small text files (.fsa). Import one, or right-click a sticker someone sent to keep it. See docs/emoji.md to draw your own.").to_owned()));
            }
            chunk(mine, &mut out, true);
        }
        out
    });
    let items: Signal<Vec<Row>> = Signal::new(Vec::new());
    let _ = remedy_ui::reactive::Effect::new(move || items.set(rows.get()));
    let f3 = fs.clone();
    let field2 = field.clone();
    let grid = w::virtual_list(ui, t("Emoji"), items, 40.0, move |_, row| {
        let u = field2.el().ui().clone();
        grid_row(&u, &f3, row, for_, tab, tone, open, field2.clone(), mine_rev)
    })
    .grow(1.0)
    .fill_width();
    let search = w::search(ui, t("Search"), move |q| query.set(q));
    let mut head = w::row(ui).fill_width().gap(unit * 2.0).align(Align::Center);
    if for_ == For::Text {
        head = head.child(w::segmented(ui, t("Emoji and stickers"), &[t("Emoji"), t("Stickers")], tab));
    }
    head = head.child(search.clone().grow(1.0));
    let lib = art::builtin();
    // Categories and skin tones wrap onto more lines in a narrow window.
    let mut cats = w::wrap(ui).gap(2.0).align(Align::Center).layout(|l| l.min_width = remedy_ui::layout::Length::Px(0.0));
    for cat in lib.categories(Kind::Emoji) {
        let first = lib.glyphs().iter().position(|g| g.kind == Kind::Emoji && g.category == cat);
        let Some(img) = first.and_then(|i| fs.act_on(0, |m| m.art.glyph(i, 0, 20.0, 2.0))) else { continue };
        let label = title(cat);
        let (grid2, rows2, cat_title) = (grid.clone(), rows, label.clone());
        let b = w::row(ui)
            .padding(Insets::all(3.0))
            .focusable(true)
            .variant("icon-button")
            .child(w::image(ui, img, String::new()).width(20.0).height(20.0))
            .on_click(move || {
                query.set(String::new());
                // Jump to the category's header: rows above it are about 40 px each.
                let at = rows2.with(|r| r.iter().position(|x| *x == Row::Head(cat_title.clone()))).unwrap_or(0);
                grid2.scroll_to(remedy_ui::core::Vec2::new(0.0, at as f32 * 40.0));
            })
            .semantics(Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(label.clone()));
        w::tooltip(&b, label);
        cats = cats.child(b);
    }
    let mut tones = w::row(ui).gap(unit).align(Align::Center).semantics(Semantics::new(Role::Group).label(t("Skin tone").to_owned()));
    for (step, (r, g, b)) in TONE_SWATCH.iter().enumerate() {
        let f = fs.clone();
        // A 15 px swatch in a 24 px target (the smallest a pointer or finger should have to
        // hit); the chosen tone is ringed.
        let swatch = ui.el("tone_swatch").width(15.0).height(15.0).style(StylePatch::default().background(Color::rgba8(*r, *g, *b, 255)).radius(7.5));
        let dot = ui
            .el("tone")
            .row()
            .align(Align::Center)
            .justify(remedy_ui::layout::Justify::Center)
            .width(24.0)
            .height(24.0)
            .focusable(true)
            .child(swatch)
            .on_click(move || f.act(move |m| m.change_settings(|s| s.emoji_tone = step as u8)));
        let d2 = dot.clone();
        let dot = dot
            .bind(move || d2.state(States::SELECTED, tone.get() as usize == step))
            .semantics(move || Semantics::new(Role::Radio).action(remedy_ui::a11y::Action::Click).label(tf!("Skin tone {}", step + 1)).checked(tone.get() as usize == step));
        w::tooltip(&dot, t("Skin tone"));
        tones = tones.child(dot);
    }
    let emoji_bar = crate::settings::hide_when(w::wrap(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(cats.grow(1.0)).child(tones), move || tab.get() != 0);
    let (u2, f4) = (ui.clone(), fs.clone());
    let sticker_bar = remedy_ui::show(ui, move || tab.get() == 1, move || {
        let (f5, f6) = (f4.clone(), f4.clone());
        w::row(&u2)
            .gap(unit * 2.0)
            .child(
                w::button(&u2, t("Import…"), move || {
                    let filters = vec![(t("Stickers").to_owned(), vec!["fsa".to_owned()])];
                    let (f7, folder_rev) = (f5.clone(), mine_rev);
                    open_file_or(&f5, t("Import…"), filters, move |f, p| {
                        f.act(move |m| match m.art.import(&p) {
                            Ok(name) => m.status = Some(tf!("Added :{}: to your stickers.", name)),
                            Err(e) => m.error = Some(e),
                        });
                        mine_rev.update(|v| *v += 1);
                    }, move |_| {
                        // No file came back: say where the sticker files go instead.
                        f7.act(|m| {
                            let folder = m.data_dir.join("stickers");
                            let _ = std::fs::create_dir_all(&folder);
                            m.status = Some(tf!("Put .fsa sticker files in {}", folder.display()));
                        });
                        folder_rev.update(|v| *v += 1);
                    });
                })
                .variant("quiet"),
            )
            .child(
                w::button(&u2, t("Open folder"), move || {
                    f6.act(|m| {
                        let folder = m.data_dir.join("stickers");
                        let _ = std::fs::create_dir_all(&folder);
                        m.art.load_mine(&folder);
                        m.status = Some(tf!("Your stickers live in {}", folder.display()));
                    });
                    mine_rev.update(|v| *v += 1);
                })
                .variant("quiet"),
            )
    })
    .el();
    let heading = if for_ == For::Text { t("Emoji and stickers") } else { t("Add a reaction") };
    let f7 = fs.clone();
    // 404 px where the window has it, narrower in a narrow one (the popover keeps inside it).
    let panel = w::column(ui)
        .width(404.0)
        .layout(|l| {
            l.max_width = remedy_ui::layout::Length::Percent(1.0);
            l.min_width = remedy_ui::layout::Length::Px(0.0);
        })
        .height(430.0)
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 3.0))
        .semantics(Semantics::new(Role::Dialog).label(heading.to_owned()))
        .child(w::text(ui, heading).variant("strong"))
        .child(head)
        .child(emoji_bar)
        .child(grid)
        .child(sticker_bar)
        .on_key(move |e| {
            if e.pressed && e.key == remedy_ui::input::Key::Escape {
                close(&f7, open);
                return true;
            }
            false
        });
    search.focus();
    panel
}

#[allow(clippy::too_many_arguments)]
fn grid_row(ui: &Ui, fs: &Fs, row: &Row, for_: For, tab: Signal<usize>, tone: Memo<u8>, open: Signal<bool>, field: TextField, mine_rev: Signal<u64>) -> El {
    let unit = ui.theme().spacing.unit;
    let sticker = tab.get_untracked().unwrap_or(0) == 1;
    let (size, pad) = if sticker { (82.0, 5.0) } else { (30.0, 4.0) };
    match row {
        Row::Head(h) => w::text(ui, h.clone()).variant("caption").padding(crate::views::ins(unit * 2.0, 0.0, unit, 0.0)),
        Row::Note(n) => w::text(ui, n.clone()).variant("muted"),
        Row::Glyphs(items, _) => {
            let lib = art::builtin();
            let mut r = w::row(ui).gap(2.0);
            let tone_now = tone.get_untracked().unwrap_or(0);
            for &i in items {
                let Some(g) = lib.get(i) else { continue };
                let name = g.shortcode();
                let Some(img) = fs.act_on(0, |m| m.art.glyph(i, tone_now, size, 2.0)) else { continue };
                let (f, fld) = (fs.clone(), field.clone());
                let cell = w::row(ui)
                    .padding(Insets::all(pad))
                    .focusable(true)
                    .variant("icon-button")
                    .child(w::image(ui, img, String::new()).width(size).height(size))
                    .on_click(move || pick_glyph(&f, i, for_, open, &fld))
                    .semantics(Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(name.clone()));
                w::tooltip(&cell, name);
                r = r.child(cell);
            }
            r
        }
        Row::Mine(items) => {
            let mut r = w::row(ui).gap(2.0);
            for &at in items {
                let Some((img, name)) = fs.act_on(0, |m| m.art.mine_image(at, size, 2.0).zip(m.art.mine.get(at).map(|s| s.name.clone()))) else { continue };
                let f = fs.clone();
                let cell = w::row(ui)
                    .padding(Insets::all(pad))
                    .focusable(true)
                    .variant("icon-button")
                    .child(w::image(ui, img, String::new()).width(size).height(size))
                    .on_click(move || {
                        f.act(move |m| {
                            if let Some(source) = m.art.mine.get(at).map(|s| s.source.clone()) {
                                m.send_sticker_source(&source);
                            }
                        });
                        close(&f, open);
                    })
                    .semantics(Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(format!(":{name}:")));
                let (f2, n2) = (fs.clone(), name.clone());
                w::context_menu(&cell, move || {
                    let (f, n) = (f2.clone(), n2.clone());
                    vec![w::MenuItem::new(t("Remove from my stickers"), move || {
                        let n = n.clone();
                        f.act(move |m| m.art.remove_mine(&n));
                        mine_rev.update(|v| *v += 1);
                    })
                    .danger()]
                });
                w::tooltip(&cell, format!(":{name}:"));
                r = r.child(cell);
            }
            r
        }
    }
}

/// A built-in glyph was picked: a reaction, a sticker sent at once, or emoji into the box.
fn pick_glyph(fs: &Fs, index: usize, for_: For, open: Signal<bool>, field: &TextField) {
    let Some(glyph) = art::builtin().get(index) else { return };
    match for_ {
        For::Reaction(id) => {
            fs.act(move |m| {
                let tone = m.settings.emoji_tone;
                emoji::note_recent(&mut m.settings.emoji_recent, &glyph.name);
                m.persist();
                m.react_add(id, emoji::wire_token(index, tone));
            });
            close(fs, open);
        }
        For::Text if glyph.kind == Kind::Sticker => {
            fs.act(move |m| m.send_text(&glyph.shortcode()));
            close(fs, open);
        }
        For::Text => {
            let code = glyph.shortcode();
            let now = field.value();
            // At the caret, over any selection. shortcut: a caret at the very start reads as
            // "none known" (fields without a plain editor report 0..0) and adds at the end.
            let sel = field.selection();
            let ok = sel.end <= now.len() && now.is_char_boundary(sel.start) && now.is_char_boundary(sel.end) && sel != (0..0);
            let sel = if ok { sel } else { now.len()..now.len() };
            let next = format!("{}{code}{}", &now[..sel.start], &now[sel.end..]);
            field.set_value(&next);
            let at = sel.start + code.len();
            let _ = field.set_selection(at..at);
            fs.act(move |m| {
                emoji::note_recent(&mut m.settings.emoji_recent, &glyph.name);
                m.persist();
                on_session(m, |s, _| s.draft = next);
            });

        }
    }
}
