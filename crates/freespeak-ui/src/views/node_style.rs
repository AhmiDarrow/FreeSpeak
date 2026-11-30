use remedy_ui::core::Color;
use freespeak_core::host_settings::NodeTheme;
use remedy_ui::reactive::Memo;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::Model;
use crate::text_workspace::{change_node, node_preference, NodeColour, NodePreference};

pub(super) fn palette() -> [(&'static str, u32); 4] {
    [(t("Ocean"), 0x398bc8), (t("Forest"), 0x389664), (t("Plum"), 0xa469b6), (t("Amber"), 0xce902f)]
}

pub(super) fn theme_label(theme: NodeTheme) -> &'static str {
    match theme {
        NodeTheme::Default => t("Default"),
        NodeTheme::Off => t("Off"),
        NodeTheme::Tidepool => t("Tidepool"),
        NodeTheme::Observatory => t("Observatory"),
        NodeTheme::Workshop => t("Workshop"),
        NodeTheme::File => t("Custom file"),
    }
}

pub(super) fn colour(m: &Model, id: u32) -> Option<Color> {
    let s = m.session_ref()?;
    let rgb = match node_preference(s, id).map_or(NodeColour::Hub, |p| p.colour) {
        NodeColour::Hub => *s.space_policy.as_ref().or_else(|| m.session_policy())?.node_colours.get(&id)?,
        NodeColour::Rgb(rgb) => rgb,
        NodeColour::Skin => return None,
    };
    Some(Color::rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}

/// A small accent beside the node name, leaving the skin in charge of text contrast.
pub(super) fn stripe(ui: &Ui, fs: &Fs, room: impl Fn(&Model) -> Option<u32> + 'static) -> El {
    let (f, rev) = (fs.clone(), fs.revs.rooms);
    let tint = Memo::new(move || {
        rev.get();
        f.with(|m| colour(m, room(m)?))
    });
    let u = ui.clone();
    show(ui, move || tint.get().is_some(), move || {
        let bar = u.el("node-accent").width(4.0).height(18.0).pass_through();
        let copy = bar.clone();
        bar.bind(move || {
            if let Some(c) = tint.get() {
                let _ = copy.clone().style(remedy_ui::style::StylePatch::new().background(c).radius(2.0));
            }
        })
    }).el()
}

pub(crate) fn options(fs: &Fs, id: u32) -> Vec<w::MenuItem> {
    let Some((dir, name, kind, pref)) = fs.with(|m| {
        let s = m.session_ref()?;
        let room = s.rooms.room(id)?;
        Some((s.session_dir.clone(), room.name.clone(), room.kind, node_preference(s, id).cloned()))
    }) else { return vec![] };
    let apply = move |f: &Fs, update: &dyn Fn(&mut NodePreference)| {
        f.act(|m| super::session::on_session(m, |s, err| {
            if s.session_dir == dir && s.rooms.room(id).is_some_and(|r| r.name == name && r.kind == kind) {
                if let Err(e) = change_node(s, id, update) {
                    *err = Some(crate::lang::error(&e));
                }
            }
        }));
    };
    let colour = pref.as_ref().map_or(NodeColour::Hub, |p| p.colour);
    let colours = [(t("Use hub colour"), NodeColour::Hub), (t("Use skin colour"), NodeColour::Skin)]
        .into_iter().chain(palette().map(|(label, c)| (label, NodeColour::Rgb(c))))
        .map(|(label, choice)| {
            let (f, apply) = (fs.clone(), apply.clone());
            w::MenuItem::radio(label, choice == colour, move || apply(&f, &|p| p.colour = choice))
        }).collect();
    let themes = |background: bool| {
        let selected = pref.as_ref().and_then(|p| if background { p.background.as_deref() } else { p.sound.as_deref() });
        let personal = pref.as_ref().and_then(|p| if background { p.image_file.as_deref() } else { p.chime_file.as_deref() });
        let mut items: Vec<_> = std::iter::once((t("Follow hub setting"), None)).chain(NodeTheme::ALL.into_iter()
            .chain(personal.map(|_| NodeTheme::File))
            .filter(|t| !background || *t != NodeTheme::Default)
            .map(|t| (theme_label(t), Some(t.id())))).map(|(label, choice)| {
            let (f, apply) = (fs.clone(), apply.clone());
            w::MenuItem::radio(label, selected == choice, move || apply(&f, &|p| {
                let target = if background { &mut p.background } else { &mut p.sound };
                *target = choice.map(str::to_owned);
            }))
        }).collect();
        let (f, change) = (fs.clone(), apply.clone());
        items.push(w::MenuItem::new(super::node_media::choose_label(background), move || {
            let change = change.clone();
            super::node_media::choose(&f, background, false, std::rc::Rc::new(move |f, file| {
                change(f, &|p| {
                    let target = if background { &mut p.background } else { &mut p.sound };
                    *target = Some(NodeTheme::File.id().to_owned());
                    let stored = if background { &mut p.image_file } else { &mut p.chime_file };
                    *stored = Some(file.clone());
                });
            }));
        }));
        let hub = fs.with(|m| m.session_ref()?.space_policy.as_ref()?.node_media.get(&(id, background)).cloned());
        for (label, file) in [(t("Preview hub file"), hub.as_deref()), (t("Preview my file"), personal)] {
            if let Some(file) = file {
                let (f, file) = (fs.clone(), file.to_owned());
                items.push(w::MenuItem::new(label, move || super::node_media::preview(&f, background, file.clone(), false, None)));
            }
        }
        if personal.is_some() {
            let (f, apply) = (fs.clone(), apply.clone());
            items.push(w::MenuItem::new(t("Remove my file"), move || apply(&f, &|p| {
                let (stored, choice) = if background { (&mut p.image_file, &mut p.background) } else { (&mut p.chime_file, &mut p.sound) };
                *stored = None;
                if choice.as_deref() == Some("file") { *choice = None; }
            })));
        }
        items
    };
    let volume = pref.as_ref().map_or(100, |p| p.volume);
    let sounds = [100, 40, 0].map(|choice| {
        let (f, apply) = (fs.clone(), apply.clone());
        w::MenuItem::radio(format!("{choice}%"), choice == volume, move || apply(&f, &|p| p.volume = choice))
    });
    let mut options = vec![
        w::MenuItem::submenu(t("Colour on this device"), colours),
        w::MenuItem::submenu(t("Node background"), themes(true)),
        w::MenuItem::submenu(t("Node sound theme"), themes(false)),
        w::MenuItem::submenu(t("Node chime volume"), sounds.to_vec()),
    ];
    if kind == freespeak_core::rooms::RoomKind::Text {
        let pinned = pref.as_ref().is_some_and(|p| p.pinned);
        let label = if pinned { t("Unpin this text node") } else { t("Pin this text node") };
        let f = fs.clone();
        options.insert(0, w::MenuItem::new(label, move || apply(&f, &|p| p.pinned = !pinned)));
    }
    options
}

pub(super) fn background(fs: &Fs, voice: bool) -> Memo<(NodeTheme, Option<remedy_ui::paint::Image>)> {
    let f = fs.clone();
    let choice = Memo::new(move || {
        f.revs.rooms.get();
        f.revs.settings.get();
        if voice { f.revs.voice.get(); }
        f.with(|m| {
            let Some(s) = m.session_ref().filter(|s| !s.is_dm && !m.settings.stronger_contrast) else { return (NodeTheme::Off, None) };
            let room = if voice { s.voice_room() } else { Some(s.current_text_room) };
            let Some(id) = room else { return (NodeTheme::Off, None) };
            let theme = crate::text_workspace::node_themes(s, id).background;
            let file = (theme == NodeTheme::File).then(|| crate::text_workspace::node_file(s, id, true)).flatten().map(str::to_owned);
            (theme, file)
        })
    });
    Memo::new(move || {
        let (theme, file) = choice.get();
        (theme, file.as_deref().and_then(super::node_media::backdrop))
    })
}

/// Fixed geometry in local coordinates. A thin wash and a sparse pattern leave room for text.
pub(super) fn paint_background(cx: &mut remedy_ui::view::PaintCx<'_>, (theme, image): (NodeTheme, Option<remedy_ui::paint::Image>)) {
    use remedy_ui::core::{Point, Rect};
    use remedy_ui::paint::{Brush, Item, Path, Stroke};
    if let Some(image) = image {
        let (w, h) = (cx.size.width, cx.size.height);
        let scale = (w / image.width as f32).min(h / image.height as f32);
        let (iw, ih) = (image.width as f32 * scale, image.height as f32 * scale);
        cx.list.push(Item::Image { image, rect: Rect::new((w-iw)/2.0, (h-ih)/2.0, (w+iw)/2.0, (h+ih)/2.0),
            radii: remedy_ui::core::CornerRadii::ZERO, sampling: remedy_ui::paint::Sampling::Linear });
        return;
    }
    let ink = match theme {
        NodeTheme::Tidepool => Color::rgb8(55, 166, 157),
        NodeTheme::Observatory => Color::rgb8(147, 130, 211),
        NodeTheme::Workshop => Color::rgb8(204, 141, 66),
        _ => return,
    };
    let (w, h) = (cx.size.width, cx.size.height);
    cx.list.fill_rect(Rect::new(0.0, 0.0, w, h), Brush::Solid(ink.with_alpha(0.09)));
    let mut lines = Path::new();
    for iy in 0..(h / 48.0).ceil() as usize {
        let y = iy as f32 * 48.0 + 11.0;
        for ix in 0..(w / 80.0).ceil() as usize {
            let x = ix as f32 * 80.0 + (iy % 2) as f32 * 22.0;
            match theme {
                NodeTheme::Tidepool => {
                    for step in 0..=16 {
                        let p = Point::new(x + step as f32 * 5.0, y + (step as f32 * std::f32::consts::TAU / 16.0).sin() * 4.0);
                        if step == 0 { lines.move_to(p); } else { lines.line_to(p); }
                    }
                }
                NodeTheme::Observatory => {
                    let x = x + ((ix * 17 + iy * 31) % 39) as f32;
                    let y = y + ((ix * 7 + iy * 13) % 24) as f32;
                    lines.move_to(Point::new(x - 2.0, y));
                    lines.line_to(Point::new(x + 2.0, y));
                    lines.move_to(Point::new(x, y - 3.0));
                    lines.line_to(Point::new(x, y + 3.0));
                }
                NodeTheme::Workshop => {
                    lines.move_to(Point::new(x + 10.0, y));
                    lines.line_to(Point::new(x, y));
                    lines.line_to(Point::new(x, y + 10.0));
                }
                _ => unreachable!(),
            }
        }
    }
    cx.list.push(Item::StrokePath { path: lines, stroke: Stroke::new(1.0), brush: Brush::Solid(ink.with_alpha(0.23)) });
}
