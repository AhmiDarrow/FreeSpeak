//! The guide: the list of pages (or what a search finds, with a snippet), the page with its
//! links between pages, Back, and Done. F1 opens and closes it; Ctrl+F searches.

use remedy_ui::core::Insets;
use remedy_ui::input::Key;
use remedy_ui::layout::{Align, Axis, Length};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use crate::fs::{Fs, Overlay};
use crate::help::{find, search, snippet, PAGES};
use crate::lang::t;
use crate::markdown::{self, Block};
use crate::tf;
use crate::views::rich::{self, Target};

/// The guide's screen.
pub fn screen(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    // The guide opens where it was left (its page and Back); a page asked for (Graphics
    // help, the first run's guide button) opens over it, with Back to where it was.
    let (topic, was, mut trail) = fs.act_on(0, |m| (m.help_topic.take(), m.help_page.clone(), m.help_back.clone()));
    let was = Some(was).filter(|s| find(s).is_some()).unwrap_or_else(|| PAGES[0].slug.to_owned());
    let start = match topic.filter(|s| find(s).is_some()) {
        Some(asked) if asked != was => {
            trail.push(was);
            asked
        }
        _ => was,
    };
    let page = Signal::new(start);
    let back: Signal<Vec<String>> = Signal::new(trail);
    let f_keep = fs.clone();
    let _ = remedy_ui::reactive::Effect::new(move || {
        let (p, b) = (page.get(), back.get());
        remedy_ui::reactive::untrack(|| {
            f_keep.act_on(0, move |m| {
                m.help_page = p;
                m.help_back = b;
            })
        });
    });
    let query = Signal::new(String::new());
    let go = move |slug: String| {
        let now = page.get_untracked().unwrap_or_default();
        if now != slug {
            back.update(|b| b.push(now));
            page.set(slug);
        }
    };
    let f1 = fs.clone();
    let done = w::icon_button(ui, w::Icon::Close, t("Done"), move || f1.overlay.set(Overlay::None)).variant("quiet");
    let search_box = w::search(ui, t("Search the guide"), move |q| query.set(q));
    let head = w::wrap(ui)
        .fill_width()
        .gap(unit * 2.0)
        .align(Align::Center)
        .child(w::heading(ui, 1, t("Help")).grow(1.0))
        .child(search_box.clone().width(220.0))
        .child(done);
    let hits = Memo::new(move || {
        let q = query.get();
        let q = q.trim().to_owned();
        search(&q).into_iter().map(|(p, _)| (p.slug.to_owned(), p.title().to_owned(), if q.is_empty() { None } else { snippet(p, &q) })).collect::<Vec<_>>()
    });
    let nav = w::column(ui).gap(unit * 0.5);
    let holder = nav.clone();
    let u = ui.clone();
    let nav = nav.bind(move || {
        let list = hits.get();
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            if list.is_empty() {
                let _ = holder.clone().child(w::text(&u, t("Nothing in the guide matches. Try fewer or other words.")).variant("small"));
            }
            for (slug, title, snip) in list {
                let s2 = slug.clone();
                let item = remedy_ui::nav::nav_item(&u, w::Icon::Note, title, move || page.get() == s2, None, {
                    let slug = slug.clone();
                    move || go(slug.clone())
                });
                let _ = holder.clone().child(item);
                if let Some(s) = snip {
                    let _ = holder.clone().child(w::text(&u, s).variant("small").padding(crate::views::ins(0.0, 0.0, unit, unit * 3.0)));
                }
            }
        });
    });
    let body = w::column(ui).fill_width().gap(unit * 2.0);
    let holder = body.clone();
    let (u, f) = (ui.clone(), fs.clone());
    let scroller = w::scroll(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let sc = scroller.clone();
    let body = body.bind(move || {
        let slug = page.get();
        let can_back = back.with(|b| !b.is_empty());
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            if can_back {
                let back_b = w::button(&u, t("← Back"), move || {
                    let mut prev = None;
                    back.update(|b| prev = b.pop());
                    if let Some(prev) = prev {
                        page.set(prev);
                    }
                })
                .variant("quiet");
                let _ = holder.clone().child(back_b);
            }
            let p = find(&slug).unwrap_or(&PAGES[0]);
            for el in render(&u, &f, p.body, go) {
                let _ = holder.clone().child(el);
            }
            sc.scroll_to(remedy_ui::core::Vec2::new(0.0, 0.0));
        });
    });
    let scroller = scroller.child(body.layout(|l| l.max_width = Length::Px(680.0)));
    let nav = w::scroll(ui).width(236.0).layout(|l| l.shrink = 0.0).child(nav);
    // Held to the window's height (as Settings is), so the page scrolls inside it rather than
    // running past the window's edge.
    let main = w::row(ui)
        .grow(1.0)
        .fill_width()
        .gap(unit * 5.0)
        .align(remedy_ui::layout::Align::Stretch)
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(nav.clone())
        .child(scroller);
    let (width, layout) = (fs.width, main.clone());
    let rail = crate::views::rail::width(fs);
    let main = main.bind(move || {
        let compact = width.get() - rail.get() < 600.0;
        let _ = layout.clone().layout(|l| {
            l.axis = if compact { Axis::Column } else { Axis::Row };
        });
        let _ = nav.clone().layout(|l| {
            l.width = if compact { Length::Percent(1.0) } else { Length::Px(236.0) };
            l.height = if compact { Length::Px(120.0) } else { Length::Auto };
        });
    });
    let s2 = search_box.clone();
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .gap(unit * 4.0)
        .padding(Insets::symmetric(unit * 5.0, unit * 5.0))
        .child(head)
        .child(main)
        .on_key({
            let f = fs.clone();
            move |e| {
                if !e.pressed {
                    return false;
                }
                if e.key == Key::Escape {
                    f.overlay.set(Overlay::None);
                    return true;
                }
                if e.key == Key::Character("f".into()) && e.modifiers.ctrl {
                    s2.focus();
                    return true;
                }
                false
            }
        })
}

/// A page's blocks as elements. Guide links call `go`; web links open in the browser.
pub fn render(ui: &Ui, fs: &Fs, body: &str, go: impl Fn(String) + Clone + 'static) -> Vec<El> {
    let unit = ui.theme().spacing.unit;
    let look = rich::Look::of(&ui.theme());
    let mut out = Vec::new();
    for block in markdown::blocks(body) {
        match block {
            Block::Heading(level, text) => out.push(w::heading(ui, level.clamp(1, 3), markdown::plain(&text))),
            Block::Para(text) => out.push(line(ui, fs, &text, &look, None, go.clone())),
            Block::Bullet(text) => out.push(line(ui, fs, &text, &look, Some("•".into()), go.clone())),
            Block::Numbered(n, text) => out.push(line(ui, fs, &text, &look, Some(format!("{n}.")), go.clone())),
            Block::Code(text) => out.push(w::card(ui).fill_width().padding(Insets::all(unit * 3.0)).child(w::text(ui, text).variant("code").selectable(true))),
            Block::Note(text) => out.push(
                w::card(ui).fill_width().variant("accent").padding(Insets::all(unit * 3.0)).child(line(ui, fs, &text, &look, None, go.clone())),
            ),
        }
    }
    out
}

fn line(ui: &Ui, fs: &Fs, text: &str, look: &rich::Look, marker: Option<String>, go: impl Fn(String) + 'static) -> El {
    let unit = ui.theme().spacing.unit;
    let (rt, targets) = rich::paragraph(text, true, look, &[]);
    let f = fs.clone();
    let hints = targets.clone();
    let words = ui.el("paragraph").text(rt).selectable(true).grow(1.0).on_link(move |id| match targets.get(id as usize) {
        Some(Target::Page(p)) => {
            if let Some(page) = find(p) {
                go(page.slug.to_owned());
            }
        }
        // The guide is FreeSpeak's own: its links open as written.
        Some(Target::Web(url) | Target::Named(url, _)) => {
            if let Some(app) = f.app() {
                let f2 = f.clone();
                app.open_url(url.clone(), move |r| {
                    if let Err(e) = r {
                        f2.act(|m| m.error = Some(tf!("Could not open the link: {}", e)));
                    }
                });
            }
        }
        _ => {}
    });
    // A web link says where it goes; a link to a page the guide does not have says so.
    for (n, link) in words.link_elements().into_iter().enumerate() {
        match hints.get(n) {
            Some(Target::Web(url) | Target::Named(url, _)) => w::tooltip(&link, url.clone()),
            Some(Target::Page(p)) if find(p).is_none() => w::tooltip(&link, tf!("No page named {}", p)),
            _ => {}
        }
    }
    match marker {
        Some(m) => w::row(ui).fill_width().gap(unit * 2.0).align(Align::Start).child(w::text(ui, m).variant("muted").width(18.0)).child(words),
        None => words,
    }
}
