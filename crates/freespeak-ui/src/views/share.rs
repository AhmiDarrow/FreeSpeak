//! Screen sharing on screen: the controls in the voice bar, the column beside the room
//! (the share running from this device, and the form that starts one), the stage that
//! shows someone else's share as large as the room allows, and the share popped out into a
//! real window of its own.

use freespeak_core::screen::{StreamId, Target};
use freespeak_core::settings::{SHARE_STAGE_MAX_PERCENT, SHARE_STAGE_MIN_PERCENT};
use std::cell::Cell;

use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Insets, Rect};
use remedy_ui::input::{Buttons, Cursor, Key, PointerPhase};
use remedy_ui::paint::Brush;
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::style::States;
use remedy_ui::video::{video_surface, VideoFit};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui, Window, WindowSpec};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::{dirty, Live, Model, Screen};
use crate::share::{self as sh, height_label, name_of, window_label, HEIGHTS, MAX_SHARE_VOLUME, RATES};
use crate::tf;
use crate::views::session::{member_names, with_session};

/// What the share parts show, compared as a whole.
#[derive(Clone, Debug, PartialEq)]
struct ShareView {
    sharing: Option<Running>,
    dialog: bool,
    notice: Option<String>,
    /// (sharer, stream, name, open, popped, room or only to you, sound, paused, error, pictured)
    streams: Vec<Stream>,
    /// The shares that could be on the stage, with who shares each, and the one shown.
    stage: Vec<((u32, StreamId), String)>,
    staged: Option<(u32, StreamId)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Running {
    what: String,
    size: Option<(u32, u32)>,
    fps: u32,
    mbps10: u32,
    encoder: Option<(String, bool)>,
    sound: bool,
    paused: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Stream {
    key: (u32, StreamId),
    who: String,
    open: bool,
    popped: bool,
    to_me: bool,
    sound: bool,
    paused: bool,
    error: Option<String>,
    pictured: bool,
    size: (u16, u16),
    fps: u8,
    level: u32,
    muted: bool,
}

fn share_view(m: &Model) -> Option<ShareView> {
    let Screen::Session(s) = &m.screen else { return None };
    let names = member_names(m);
    let share = &s.share;
    let sharing = share.out.as_ref().map(|o| Running {
        what: o.what.clone(),
        size: o.running.as_ref().map(|r| (r.width, r.height)),
        fps: o.fps.round() as u32,
        mbps10: (o.kbps / 100.0).round() as u32,
        encoder: o.running.as_ref().map(|r| (r.encoder.clone(), r.on_card)),
        sound: o.sound.is_some(),
        paused: o.paused,
    });
    let mut streams: Vec<Stream> = share
        .streams
        .iter()
        .map(|(k, inc)| {
            let v = share.volumes.get(&k.0).copied().unwrap_or_default();
            Stream {
                key: *k,
                who: name_of(&names, k.0).to_owned(),
                open: inc.open,
                popped: inc.popped,
                to_me: matches!(inc.info.target, Target::Member(_)),
                sound: inc.info.sound,
                paused: inc.paused,
                error: inc.error.clone(),
                pictured: inc.pictured,
                size: (inc.info.width, inc.info.height),
                fps: inc.info.fps,
                level: (v.level * 100.0).round() as u32,
                muted: v.muted,
            }
        })
        .collect();
    streams.sort_by_key(|s| s.key);
    let keys = share.stage_keys();
    let staged = share.staged.filter(|k| keys.contains(k)).or_else(|| keys.first().copied());
    let stage = keys.iter().map(|k| (*k, name_of(&names, k.0).to_owned())).collect();
    Some(ShareView { sharing, dialog: share.dialog.is_some(), notice: share.notice.clone(), streams, stage, staged })
}

fn view(fs: &Fs) -> Memo<Option<ShareView>> {
    let (rev, members) = (fs.revs.share, fs.revs.members);
    let f = fs.clone();
    Memo::new(move || {
        rev.get();
        members.get();
        f.with(share_view)
    })
}

fn act_share(fs: &Fs, f: impl FnOnce(&mut sh::Share) + 'static) {
    fs.act_on(dirty::SHARE, move |m| {
        if let Screen::Session(s) = &mut m.screen {
            f(&mut s.share);
        }
    });
}

/// Share screen or Stop sharing, Watch for each closed share, and the latest notice.
pub fn bar_controls(ui: &Ui, fs: &Fs) -> El {
    sharing_controls(ui, fs, false)
}

pub(super) fn compact_bar_controls(ui: &Ui, fs: &Fs) -> El {
    sharing_controls(ui, fs, true)
}

fn sharing_controls(ui: &Ui, fs: &Fs, compact: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let v = view(fs);
    // Only what the bar shows: the picture rate and bitrate of a running share change every
    // second and must not rebuild (and drop the focus or a press on) these buttons.
    let shown = Memo::new(move || {
        v.with(|v| {
            v.as_ref().map(|v| {
                let unwatched: Vec<((u32, StreamId), String)> = v.streams.iter().filter(|s| !s.open).map(|s| (s.key, s.who.clone())).collect();
                (v.sharing.is_some(), v.dialog, unwatched, v.notice.clone())
            })
        })
    });
    let row = w::wrap(ui).gap(unit * 2.0).align(Align::Center);
    let holder = row.clone();
    let (u, f) = (ui.clone(), fs.clone());
    row.bind(move || {
        let Some((sharing, dialog, unwatched, notice)) = shown.get() else { return };
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            if freespeak_video::sharing_supported() {
                let f2 = f.clone();
                // Lit while sharing (pressing stops it), and while the form is open.
                let label = if sharing { t("Stop sharing") } else { t("Share screen") };
                let toggle = move || act_share(&f2, move |s| {
                    if sharing { s.stop(); }
                    else if dialog { s.close_panel(); }
                    else { s.open_panel(); }
                });
                let b = if compact {
                    let icon = if sharing { w::Icon::Stop } else { w::Icon::Monitor };
                    w::icon_button(&u, icon, label, toggle)
                        .variant(if sharing { "voice-alert" } else { "voice-control" })
                } else {
                    w::button(&u, label, toggle)
                };
                b.state(States::CHECKED, sharing || dialog);
                let _ = holder.clone().child(b);
            }
            if compact && !unwatched.is_empty() {
                let items = unwatched.into_iter().map(|(key, who)| {
                    let f = f.clone();
                    w::MenuItem::new(tf!("Watch {}", who), move || act_share(&f, move |sh| sh.watch(key)))
                }).collect();
                let _ = holder.clone().child(w::menu_button(&u, t("Screen sharing"), items).variant("voice-control"));
            } else {
                for (key, who) in unwatched {
                    let f3 = f.clone();
                    let _ = holder.clone().child(w::button(&u, tf!("Watch {}", who), move || act_share(&f3, move |sh| sh.watch(key))).variant("quiet"));
                }
            }
            if let Some(n) = &notice {
                let _ = holder.clone().child(w::text(&u, n.clone()).variant("small"));
            }
        });
    })
}

/// The column's width: 264 px, or 232 when the room beside it is under 620 px.
fn side_width(window: f32, rail: f32, nodes_docked: bool) -> f32 {
    let members = if window >= 720.0 && nodes_docked { if window - rail < 720.0 { 208.0 } else { 240.0 } } else { 0.0 };
    if window - rail - members < 620.0 { 232.0 } else { 264.0 }
}

/// The column beside the room while this device is setting up or sending a share.
/// The attached viewer has its own controls and can use the full conversation width.
pub fn side(ui: &Ui, fs: &Fs) -> El {
    let v = view(fs);
    let (u, f) = (ui.clone(), fs.clone());
    let f0 = fs.clone();
    let rev = fs.revs.share;
    let wanted = Memo::new(move || {
        rev.get();
        f0.with(|m| with_session(m, |s| s.share.dialog.is_some() || s.share.out.is_some()))
    });
    let width = fs.width;
    let rail = super::rail::width(fs);
    let nodes = super::Sidebar::Nodes.collapsed(fs);
    let detached = fs.nodes_detached;
    let position = fs.clone();
    show(ui, move || wanted.get() && crate::panels::Panel::Share.inline(&position), move || {
        let (voice, settings) = (f.revs.voice, f.revs.settings);
        let f4 = f.clone();
        let ring_on = Memo::new(move || {
            voice.get();
            settings.get();
            f4.with(|m| m.in_voice() && !m.settings.ring_hidden)
        });
        let (u4, f5) = (u.clone(), f.clone());
        let ring = show(&u, move || ring_on.get(), move || crate::views::voice::ring(&u4, &f5, true)).el();
        let side = w::column(&u)
            .layout(|l| {
                l.shrink = 0.0;
                l.min_height = Length::Px(0.0);
                l.height = Length::Percent(1.0);
            })
            .variant("share-side")
            .child(ring)
            .child(w::scroll(&u).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(setup(&u, &f, v)));
        let s2 = side.clone();
        side.bind(move || {
            let wd = side_width(width.get(), rail.get(), !nodes.get() && !detached.get());
            let _ = s2.clone().width(wd);
        })
    })
    .el()
}

/// Screen sharing controls and the active stage outside the theme.
pub(crate) fn workspace_panel(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let unit = ui.theme().spacing.unit;
    w::scroll(ui).fill_width().grow(1.0).layout(|l| l.min_height = Length::Px(0.0))
        .child(w::column(ui).fill_width().gap(unit)
            .child(w::column(ui).padding(Insets::all(unit * 2.0)).child(bar_controls(ui, fs)))
            .child(panel(ui, fs)).child(stage(ui, fs, win)))
}

/// The share running from this device, and the form that starts one while it is open.
fn setup(ui: &Ui, fs: &Fs, v: Memo<Option<ShareView>>) -> El {
    let unit = ui.theme().spacing.unit;
    let col = w::column(ui).fill_width().gap(unit * 2.0).padding(Insets::all(unit * 3.5));
    let holder = col.clone();
    let (u2, f2) = (ui.clone(), fs.clone());
    // Rebuilt when what is shared changes, not with each second's rate (that line follows
    // on its own).
    let running = Memo::new(move || v.with(|v| v.as_ref().and_then(|v| v.sharing.clone()).map(|r| Running { fps: 0, mbps10: 0, ..r })));
    let col = col.bind(move || {
        let running = running.get();
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            if let Some(r) = running {
                for el in running_els(&u2, &f2, &r, v) {
                    let _ = holder.clone().child(el);
                }
            }
        });
    });
    let (u3, f3) = (ui.clone(), fs.clone());
    let form = show(ui, move || v.with(|v| v.as_ref().is_some_and(|v| v.dialog)), move || form(&u3, &f3)).el();
    let mut panel = w::column(ui).fill_width();
    if remedy_ui::reactive::untrack(|| crate::panels::Panel::Share.inline(fs)) {
        let (u, f) = (ui.clone(), fs.clone());
        let options = show(ui, move || v.with(|v| v.as_ref().is_some_and(|v| v.staged.is_none() && (v.dialog || v.sharing.is_some()))), move || {
            w::row(&u).padding(Insets::all(unit * 2.0)).child(crate::panels::options(&u, &f, crate::panels::Panel::Share, || false))
        }).el();
        panel = panel.child(options);
    }
    let (u4, f4) = (ui.clone(), fs.clone());
    let preview = show(ui, move || v.with(|v| v.as_ref().is_some_and(|v| v.sharing.is_some())), move || {
        local_preview(&u4, &f4)
    }).el();
    panel.child(col).child(preview).child(form)
}

/// [`setup`] for a theme to place over its room (themes have no share column): shown while
/// the form is open or a share runs from here.
pub fn panel(ui: &Ui, fs: &Fs) -> El {
    let v = view(fs);
    let (u, f) = (ui.clone(), fs.clone());
    show(ui, move || v.with(|v| v.as_ref().is_some_and(|v| v.dialog || v.sharing.is_some())), move || {
        w::scroll(&u).fill_width().layout(|l| l.max_height = Length::Px(360.0)).variant("share-side").child(setup(&u, &f, v))
    })
    .el()
}

fn running_els(ui: &Ui, fs: &Fs, r: &Running, v: Memo<Option<ShareView>>) -> Vec<El> {
    let mut out = vec![w::text(ui, t("You are sharing")).variant("caption")];
    match r.size {
        Some((wd, ht)) => {
            out.push(w::text(ui, r.what.clone()).variant("small").nowrap());
            out.push(w::heading(ui, 2, format!("{wd}\u{00d7}{ht}")));
            out.push(
                w::text(ui, move || {
                    let (fps, mbps10) = v.with(|v| v.as_ref().and_then(|v| v.sharing.as_ref()).map_or((0, 0), |r| (r.fps, r.mbps10)));
                    tf!("{} pictures a second \u{00b7} {} Mbit/s", fps, format!("{:.1}", f64::from(mbps10) / 10.0))
                })
                .variant("small"),
            );
            if let Some((enc, card)) = &r.encoder {
                let by = if *card { String::new() } else { t(" on the processor").to_owned() };
                out.push(w::text(ui, tf!("Encoded by {}{}", enc, by)).variant("small"));
            }
            if r.sound {
                out.push(w::text(ui, t("Your computer's sound is shared, without FreeSpeak's own.")).variant("small"));
            }
            if r.paused {
                out.push(w::text(ui, t("The window is minimized. Sharing is paused until you restore it.")).variant("warn"));
            }
        }
        None => out.push(w::text(ui, t("Starting")).variant("small")),
    }
    let f = fs.clone();
    out.push(w::button(ui, t("Stop sharing"), move || act_share(&f, sh::Share::stop)).variant("quiet").fill_width());
    out
}

fn local_preview(ui: &Ui, fs: &Fs) -> El {
    let rev = fs.revs.share;
    let f = fs.clone();
    let opened = Memo::new(move || {
        rev.get();
        f.with(|m| with_session(m, |s| s.share.out.as_ref().is_some_and(|out| out.preview_open)))
    });
    let f = fs.clone();
    let toggle = w::button(ui, move || {
        if opened.get() { t("Hide my preview") } else { t("Preview my share") }.to_owned()
    }, move || act_share(&f, |s| {
        if let Some(out) = &mut s.out {
            out.preview_open = !out.preview_open;
            if !out.preview_open {
                if let Ok(mut sink) = out.preview.lock() {
                    *sink = None;
                }
            }
        }
    })).variant("quiet");
    let (u, f) = (ui.clone(), fs.clone());
    let video = show(ui, move || opened.get(), move || {
        let (surface, sink) = video_surface(&u, t("Preview of your shared screen"), VideoFit::Contain);
        f.with(|m| with_session(m, |s| {
            if let Some(out) = &s.share.out {
                if let Ok(mut preview) = out.preview.lock() {
                    *preview = Some(sink);
                }
            }
        }));
        surface.fill_width().height(150.0).clip()
    }).el();
    let unit = ui.theme().spacing.unit;
    w::column(ui).fill_width().gap(unit)
        .padding(Insets::symmetric(unit * 2.0, unit * 3.5))
        .child(toggle).child(video)
}

/// The form that starts a share: who sees it, what to show, sound, picture, encoder.
fn form(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let Some((gpus, to, own, system_picker)) = fs.with(|m| {
        with_session(m, |s| s.share.dialog.as_ref().map(|d| (d.gpus.clone(), d.to, s.own_leaf, d.system_picker)))
    }) else {
        return w::column(ui);
    };
    let names = fs.with(member_names);
    let others: Vec<(u32, String)> = names.into_iter().filter(|m| m.0 != own).collect();
    let mut col = w::column(ui).fill_width().gap(unit * 2.0).child(w::heading(ui, 3, t("Share your screen")));
    // Who sees it.
    let who = Signal::new(usize::from(to.is_some()));
    let f1 = fs.clone();
    let first_other = others.first().map(|o| o.0);
    let _ = remedy_ui::reactive::Effect::new(move || {
        let one = who.get() == 1;
        remedy_ui::reactive::untrack(|| act_share(&f1, move |s| {
            if let Some(d) = &mut s.dialog {
                d.to = if one { d.to.or(first_other) } else { None };
            }
        }));
    });
    // With nobody else here, "One person" is shown but cannot be taken, and says why.
    let unavailable: Vec<(usize, String)> = if others.is_empty() { vec![(1, t("Nobody else is here.").to_owned())] } else { Vec::new() };
    let seg = w::segmented_unavailable(ui, t("Who sees it"), &[t("This node"), t("One person")], who, &unavailable);
    col = col.child(w::field(ui, t("Who sees it"), seg));
    if !others.is_empty() {
        let pick = Signal::new(to.and_then(|to| others.iter().position(|o| o.0 == to)).unwrap_or(0));
        let ids: Vec<u32> = others.iter().map(|o| o.0).collect();
        let f2 = fs.clone();
        let _ = remedy_ui::reactive::Effect::new(move || {
            let i = pick.get();
            let id = ids.get(i).copied();
            remedy_ui::reactive::untrack(|| act_share(&f2, move |s| {
                if let Some(d) = &mut s.dialog {
                    if d.to.is_some() {
                        d.to = id;
                    }
                }
            }));
        });
        let u = ui.clone();
        let names: Vec<String> = others.iter().map(|o| o.1.clone()).collect();
        col = col.child(show(ui, move || who.get() == 1, move || w::select(&u, t("One person"), names.clone(), pick)).el());
    }
    col = col.child(w::divider(ui, false));
    // What to show: one of the screens, or one window.
    let mut screens: Vec<(String, String, String)> = Vec::new();
    for g in &gpus {
        for d in &g.displays {
            screens.push((tf!("Screen {}", screens.len() + 1), d.name.clone(), tf!("{}\u{00d7}{} on {}", d.width, d.height, g.name)));
        }
    }
    let windows_ok = !system_picker && freespeak_video::window_sharing_supported();
    // The screen picked (by place in the list) and the window picked (by id); a window wins.
    let scr = Signal::new(0usize);
    let win_id: Signal<Option<u64>> = Signal::new(None);
    let displays: Vec<String> = screens.iter().map(|s| s.1.clone()).collect();
    let f3 = fs.clone();
    let _ = remedy_ui::reactive::Effect::new(move || {
        let window = win_id.get();
        let display = if window.is_some() { None } else { displays.get(scr.get()).cloned() };
        remedy_ui::reactive::untrack(|| act_share(&f3, move |s| {
            if let Some(d) = &mut s.dialog {
                d.display = display;
                d.window = window;
            }
        }));
    });
    let mut picks = w::wrap(ui).gap(unit * 2.0);
    for (i, (label, _, about)) in screens.iter().enumerate() {
        let b = w::button(ui, label.clone(), move || {
            scr.set(i);
            win_id.set(None);
        })
        .variant(move || if win_id.get().is_none() && scr.get() == i { "primary" } else { "quiet" });
        w::tooltip(&b, about.clone());
        picks = picks.child(b);
    }
    if system_picker {
        // The desktop's own dialog (Wayland's portal) chooses, when sharing starts.
        col = col.child(w::field(ui, t("What to show"), w::text(ui, t("When you start, your desktop asks which screen or window to share.")).variant("small")));
    } else {
        col = col.child(w::field(ui, t("What to show"), picks));
    }
    if windows_ok {
        // The windows list is read again when Refresh is pressed.
        let again = Signal::new(0u32);
        let holder = ui.el("share_windows").row().fill_width().gap(unit * 2.0).align(Align::Center);
        let (h2, u2, f4) = (holder.clone(), ui.clone(), fs.clone());
        col = col.child(holder.bind(move || {
            again.get();
            remedy_ui::reactive::untrack(|| {
                h2.clear();
                let windows = f4.with(|m| with_session(m, |s| s.share.dialog.as_ref().map(|d| d.windows.clone()))).unwrap_or_default();
                // The first entry is the prompt itself: nothing picked.
                let mut names = vec![t("One window\u{2026}").to_owned()];
                if windows.is_empty() {
                    names.push(t("No other program has a window open.").to_owned());
                }
                names.extend(windows.iter().map(|w| if w.minimized { tf!("{} (minimized)", window_label(w)) } else { window_label(w) }));
                let ids: Vec<Option<u64>> = std::iter::once(None).chain(windows.is_empty().then_some(None)).chain(windows.iter().map(|w| Some(w.id))).collect();
                let at = win_id.get_untracked().ok().flatten().and_then(|id| ids.iter().position(|i| *i == Some(id))).unwrap_or(0);
                let pick = Signal::new(at);
                let ids2 = ids.clone();
                let _ = remedy_ui::reactive::Effect::new(move || {
                    let chosen = ids2.get(pick.get()).copied().flatten();
                    remedy_ui::reactive::untrack(|| win_id.set(chosen));
                });
                let _ = h2.clone().child(w::select(&u2, t("One window\u{2026}"), names, pick).grow(1.0));
                let f5 = f4.clone();
                let refresh = w::button(&u2, t("Refresh"), move || {
                    act_share(&f5, |s| {
                        if let Some(d) = &mut s.dialog {
                            d.windows = freespeak_video::list_windows();
                            if d.window.is_some_and(|id| !d.windows.iter().any(|w| w.id == id)) {
                                d.window = None;
                            }
                        }
                    });
                    if win_id.get_untracked().ok().flatten().is_some_and(|id| !f5.with(|m| with_session(m, |s| s.share.dialog.as_ref().is_some_and(|d| d.windows.iter().any(|w| w.id == id))))) {
                        win_id.set(None);
                    }
                    again.update(|n| *n += 1);
                })
                .variant("quiet");
                w::tooltip(&refresh, t("Look for windows again."));
                let _ = h2.clone().child(refresh);
            });
        }));
        let u3 = ui.clone();
        col = col.child(
            show(ui, move || win_id.get().is_some(), move || {
                // Windows (the system) draws a border around a shared window; X11 does not.
                let words = if cfg!(windows) {
                    t("Only that window is sent, never what is in front of it. Windows may mark it with a border while it is shared.")
                } else {
                    t("Only that window is sent, never what is in front of it.")
                };
                w::text(&u3, words).variant("small")
            })
            .el(),
        );
    }
    col = col.child(w::divider(ui, false));
    let sound = Signal::new(false);
    let f5 = fs.clone();
    let _ = remedy_ui::reactive::Effect::new(move || {
        let on = sound.get();
        remedy_ui::reactive::untrack(|| act_share(&f5, move |s| {
            if let Some(d) = &mut s.dialog {
                d.sound = on;
            }
        }));
    });
    let sw = w::switch(ui, t("Share sound"), sound);
    w::tooltip(&sw, t("Also send what this computer plays (a video, a game, music). FreeSpeak's own sound, the voices you hear, is left out."));
    col = col.child(sw);
    let mut heights: Vec<(String, u32)> = HEIGHTS.iter().map(|(h, l)| (height_label(l).to_owned(), *h)).collect();
    // A height set another way (an old settings file) is shown, not dropped.
    let current = fs.with(|m| m.settings.share_height);
    if !HEIGHTS.iter().any(|h| h.0 == current) {
        heights.push((t("Custom").to_owned(), current));
    }
    let mut rates: Vec<(String, u32)> = RATES.iter().map(|r| (tf!("{} fps", r), *r)).collect();
    // A rate set another way (an old settings file) is shown, not dropped, as heights are.
    let fps_now = fs.with(|m| m.settings.share_fps);
    if !RATES.contains(&fps_now) {
        rates.push((tf!("{} fps", fps_now), fps_now));
    }
    col = col.child(w::field(
        ui,
        t("Picture"),
        w::row(ui)
            .gap(unit * 2.0)
            .child(crate::settings::choice(ui, fs, t("Picture"), heights, |s| s.share_height, |s, v| s.share_height = v).grow(1.0))
            .child(crate::settings::choice(ui, fs, t("Frame rate"), rates, |s| s.share_fps, |s, v| s.share_fps = v).grow(1.0)),
    ));
    // A choice of graphics card only where there are cards to choose.
    if !gpus.is_empty() {
        col = col.child(w::field(ui, t("Encode on"), crate::settings::encoder_choice(ui, fs, &gpus, t("Processor"))));
    }
    col = col
        .child(w::text(ui, t("Encrypted on this device for the people it is shared with. The host passes it on and cannot see it.")).variant("small"));
    let (f6, f7) = (fs.clone(), fs.clone());
    let start = w::button(ui, t("Start sharing"), move || {
        f6.act(|m| {
            let settings = m.settings.clone();
            let limit = m.session_policy().map(|p| p.screen_max_kbps).unwrap_or_else(|| freespeak_core::host_settings::HostSettings::default().screen_max_kbps);
            if let Screen::Session(s) = &mut m.screen {
                let sender = match &s.live {
                    Live::Host(h) => h.screen_sender(),
                    Live::Client(c) => c.screen_sender(),
                };
                s.share.start(&settings, limit, sender);
            }
        });
    })
    .variant("primary");
    let cancel = w::button(ui, t("Cancel"), move || act_share(&f7, sh::Share::close_panel)).variant("quiet");
    col.child(w::wrap(ui).gap(unit * 2.0).child(start).child(cancel))
}

/// The share with `key`, as the views compare it.
fn stream_memo(fs: &Fs, key: (u32, StreamId)) -> Memo<Option<Stream>> {
    let v = view(fs);
    Memo::new(move || v.with(|v| v.as_ref().and_then(|v| v.streams.iter().find(|s| s.key == key).cloned())))
}

/// The stage over the chat while a share is watched beside the ring.
pub fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let v = view(fs);
    let key = Memo::new(move || v.with(|v| v.as_ref().and_then(|v| v.staged)));
    let (u, f, win) = (ui.clone(), fs.clone(), win.clone());
    let holder = ui.el("stage_holder").fill_width();
    let h2 = holder.clone();
    holder.bind(move || {
        let k = key.get();
        remedy_ui::reactive::untrack(|| {
            h2.clear();
            if let Some(k) = k {
                let _ = h2.clone().child(stage_for(&u, &f, &win, k, stream_memo(&f, k), false));
            }
        });
    })
}

/// How loud one sharer's sound plays here: a toggle that mutes it and, while it plays, a level.
fn volume_controls(ui: &Ui, fs: &Fs, info: Memo<Option<Stream>>, sharer: u32, width: Signal<f32>) -> El {
    let unit = ui.theme().spacing.unit;
    let (level, muted) = info.with(|s| s.as_ref().map_or((100, false), |s| (s.level, s.muted)));
    let vol = Signal::new(f64::from(level) / 100.0);
    let sound = Signal::new(!muted);
    let f = fs.clone();
    let _ = remedy_ui::reactive::Effect::new(move || {
        let (v, on) = (vol.get() as f32, sound.get());
        remedy_ui::reactive::untrack(|| act_share(&f, move |s| s.set_volume(sharer, v, !on)));
    });
    let toggle = w::toggle_button(ui, move || if sound.get() { t("Sound").to_owned() } else { t("Sound off").to_owned() }, sound).variant("quiet");
    w::tooltip(&toggle, t("The sound of this share. Click to mute or unmute it on this device."));
    let how_loud = t("How loud this share's sound plays on this device.");
    let slider = w::slider(ui, how_loud, vol, 0.0, f64::from(MAX_SHARE_VOLUME), 0.05).width(120.0);
    w::tooltip(&slider, how_loud);
    // Kept and hidden rather than rebuilt: a shown-again slider is the same one.
    let level = crate::settings::hide_when(slider, move || !(sound.get() && width.get() >= 560.0));
    w::row(ui).gap(unit * 2.0).align(Align::Center).child(toggle).child(level)
}

/// A share's picture with who shares it and the ways to put it elsewhere. `window` is true
/// in its own window.
fn stage_for(ui: &Ui, fs: &Fs, win: &Window, key: (u32, StreamId), info: Memo<Option<Stream>>, window: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let (surface, sink) = video_surface(ui, t("Shared screen"), VideoFit::Contain);
    fs.act_on(0, move |m| {
        if let Screen::Session(s) = &mut m.screen {
            if let Some(inc) = s.share.streams.get_mut(&key) {
                inc.sinks.push(sink);
            }
        }
    });
    // Who is sharing; with several shares to pick from, one button for each sharer.
    let v = view(fs);
    let (f0, u0) = (fs.clone(), ui.clone());
    let who = w::wrap(ui).gap(unit * 2.0).align(Align::Center).grow(1.0);
    let who2 = who.clone();
    let stage_keys = Memo::new(move || v.with(|v| v.as_ref().map(|v| (v.stage.clone(), v.staged)).unwrap_or_default()));
    let who = who.bind(move || {
        let (keys, on) = stage_keys.get();
        remedy_ui::reactive::untrack(|| {
            who2.clear();
            if !window && keys.len() > 1 {
                for (k, name) in keys {
                    let f = f0.clone();
                    let b = w::button(&u0, name, move || act_share(&f, move |s| s.staged = Some(k))).variant(if Some(k) == on { "primary" } else { "quiet" });
                    let _ = who2.clone().child(b);
                }
            } else {
                let name = w::text(&u0, move || info.with(|s| s.as_ref().map_or_else(String::new, |s| s.who.clone()))).variant("strong").nowrap();
                let _ = who2.clone().child(name);
            }
        });
    });
    // To whom, and the size and rate the sharer announced.
    let to = w::text(ui, move || {
        info.with(|s| match s {
            Some(s) if s.to_me => t("only to you").to_owned(),
            Some(_) => t("to the node").to_owned(),
            None => String::new(),
        })
    })
    .variant("small");
    w::tooltip(&to, t("Who this share is sent to."));
    let size = w::text(ui, move || {
        info.with(|s| s.as_ref().map_or_else(String::new, |s| tf!("{}\u{00d7}{} \u{00b7} {} fps", s.size.0, s.size.1, s.fps)))
    })
    .variant("small");
    w::tooltip(&size, t("The picture size and rate the sharer announced."));
    let status = Memo::new(move || {
        info.with(|s| {
            s.as_ref().map_or_else(String::new, |s| {
                if let Some(e) = &s.error {
                    e.clone()
                } else if s.paused {
                    t("Paused: the shared window is minimized").to_owned()
                } else if !s.pictured {
                    (if window { t("Waiting for the first picture\u{2026}") } else { t("Waiting for the first picture") }).to_owned()
                } else {
                    String::new()
                }
            })
        })
    });
    let note = crate::settings::hide_when(
        w::text(ui, move || status.get()).variant("small"),
        move || status.with(String::is_empty),
    );
    // On a narrow stage the words give way to the buttons: who it is sent to below 470 px,
    // the sound level below 560, the size below 600.
    let stage_w = Signal::new(1000.0f32);
    let to = crate::settings::hide_when(to, move || stage_w.get() < 470.0);
    let size = crate::settings::hide_when(size, move || stage_w.get() < 600.0);
    let mut bar = w::wrap(ui).fill_width().gap(unit).align(Align::Center).child(who).child(to).child(size);
    let sharer = key.0;
    if info.with(|s| s.as_ref().is_some_and(|s| s.sound)) {
        bar = bar.child(volume_controls(ui, fs, info, sharer, stage_w));
    }
    let f1 = fs.clone();
    if window {
        bar = bar.child(
            w::button(ui, t("Back beside the ring"), move || {
                act_share(&f1, move |s| {
                    if let Some(inc) = s.streams.get_mut(&key) {
                        inc.popped = false;
                    }
                });
            })
            .variant("quiet"),
        );
    } else {
        let (f2, f3) = (fs.clone(), fs.clone());
        let pop = w::button(ui, t("Pop out"), move || pop_out(&f2, key, false)).variant("quiet");
        w::tooltip(&pop, t("Show this share in a window of its own."));
        let stop = w::button(ui, t("Stop watching"), move || {
            act_share(&f3, move |s| {
                if let Some(inc) = s.streams.get_mut(&key) {
                    inc.open = false;
                }
            });
        })
        .variant("quiet");
        w::tooltip(&stop, t("Stops decoding on this device. Watch brings it back."));
        let (f, main) = (fs.clone(), win.clone());
        let full = w::button(ui, t("Full screen"), move || {
            if crate::views::session::can_detach_nodes() {
                pop_out(&f, key, true);
            } else {
                main.set_fullscreen(!main.is_fullscreen());
            }
        }).variant("quiet");
        bar = bar.child(pop).child(full).child(stop);
        if remedy_ui::reactive::untrack(|| crate::panels::Panel::Share.inline(fs)) {
            bar = bar.child(crate::panels::options(ui, fs, crate::panels::Panel::Share, || false));
        }
    }
    if window {
        let win = win.clone();
        bar = bar.child(w::button(ui, t("Full screen"), move || win.set_fullscreen(!win.is_fullscreen())).variant("quiet"));
    }
    let line = ui.theme().derive().line;
    let header = w::column(ui).fill_width().gap(unit).padding(Insets::all(unit * 2.0))
        .child(w::heading(ui, 3, t("Shared screen")))
        .child(bar).child(note);
    let mut col = w::column(ui)
        .fill_width()
        .gap(0.0)
        .variant("stage")
        .layout(|l| l.shrink = 0.0)
        .style(remedy_ui::style::StylePatch::new().border(line).border_width(1.0).radius(ui.theme().radii.medium))
        .clip()
        .child(header)
        .child(w::divider(ui, false))
        .on_resize(move |s| {
            if (stage_w.get_untracked().unwrap_or(0.0) - s.width).abs() > 0.5 {
                stage_w.set(s.width);
            }
        });
    let surface = surface.fill_width().clip();
    if window {
        return col.child(surface.grow(1.0)).grow(1.0);
    }

    // Reserve space below the picture for the conversation even at the largest size.
    let percent = fs.share_stage_percent;
    let (height, room) = (fs.height, fs.room_height);
    let available = Memo::new(move || height.get().min(room.get()).max(1.0));
    let picture = surface.clone();
    let surface = surface.bind(move || {
        let space = available.get();
        let max = (space - 330.0).max(88.0);
        let h = (space * percent.get() / 100.0).clamp(88.0, max);
        let _ = picture.clone().height(h).layout(|l| l.shrink = 0.0);
    });
    col = col.child(surface).child(resize_stage(ui, fs, available));
    col
}

/// Resize the attached picture without remounting its video surface.
fn resize_stage(ui: &Ui, fs: &Fs, available: Memo<f32>) -> El {
    const MIN: f32 = SHARE_STAGE_MIN_PERCENT as f32;
    const MAX: f32 = SHARE_STAGE_MAX_PERCENT as f32;
    let value = fs.share_stage_percent;
    let f = fs.clone();
    let commit = std::rc::Rc::new(move |percent: f32| {
        let percent = percent.round().clamp(MIN, MAX);
        value.set_if_changed(percent);
        f.act_on(0, |m| m.change_settings(|s| s.share_stage_percent = percent as u8));
    });
    let drag = Cell::new(None::<(f32, f32)>);
    let (pointer_commit, key_commit) = (commit.clone(), commit.clone());
    let label = t("Resize shared screen");
    let grip = ui.el("slider").fill_width().height(20.0).focusable(true).cursor(Cursor::RowResize)
        .layout(|l| l.shrink = 0.0)
        .paint(|cx| {
            let w = cx.size.width;
            let theme = cx.theme.derive();
            let hot = [States::HOVER, States::FOCUS_VISIBLE, States::PRESSED].into_iter().any(|state| cx.states.contains(state));
            let grip = if hot { cx.theme.colors.accent } else { theme.muted };
            cx.list.fill_rect(Rect::new(0.0, 0.0, w, cx.size.height), Brush::Solid(cx.theme.colors.panel));
            cx.list.fill_rect(Rect::new(0.0, 0.0, w, 1.0), Brush::Solid(theme.line));
            let x = w / 2.0;
            cx.list.fill_rect(Rect::new(x - 17.0, 7.0, x + 17.0, 9.0), Brush::Solid(grip));
            cx.list.fill_rect(Rect::new(x - 17.0, 12.0, x + 17.0, 14.0), Brush::Solid(grip));
        })
        .semantics(move || Semantics::new(Role::Slider).label(label)
            .numeric(f64::from(value.get()), f64::from(MIN), f64::from(MAX))
            .action(Action::Increment).action(Action::Decrement))
        .on_pointer(move |event| match event.phase {
            PointerPhase::Down if event.buttons.contains(Buttons::PRIMARY) => {
                drag.set(Some((event.position.y, value.get())));
                true
            }
            PointerPhase::Move if drag.get().is_some() => {
                if let Some((start_y, start)) = drag.get() {
                    let change = (event.position.y - start_y) * 100.0 / available.get();
                    value.set_if_changed((start + change).clamp(MIN, MAX));
                }
                true
            }
            PointerPhase::Up if drag.take().is_some() => {
                pointer_commit(value.get());
                true
            }
            PointerPhase::Cancel => {
                if let Some((_, start)) = drag.take() {
                    value.set_if_changed(start);
                }
                false
            }
            _ => false,
        })
        .on_key(move |event| {
            if !event.pressed {
                return false;
            }
            let percent = match event.key {
                Key::ArrowUp => value.get() - 5.0,
                Key::ArrowDown => value.get() + 5.0,
                Key::Home => MIN,
                Key::End => MAX,
                _ => return false,
            };
            key_commit(percent);
            true
        })
        .on_accessibility_action(move |action| {
            let change = match action {
                Action::Increment => 5.0,
                Action::Decrement => -5.0,
                _ => return false,
            };
            commit(value.get() + change);
            true
        });
    w::tooltip(&grip, t("Drag to resize, or focus this handle and use Up and Down."));
    grip
}

fn pop_out(fs: &Fs, key: (u32, StreamId), fullscreen: bool) {
    let Some(app) = fs.app() else { return };
    // Its own view of this share: the stage's moves on to the next share once this one is popped.
    let info = stream_memo(fs, key);
    let who = info.with(|s| s.as_ref().map(|s| (s.who.clone(), s.to_me))).unwrap_or_default();
    act_share(fs, move |s| {
        if let Some(inc) = s.streams.get_mut(&key) {
            inc.popped = true;
        }
    });
    let title = if who.1 { tf!("{}'s screen (only to you)", who.0) } else { tf!("{}'s screen", who.0) };
    let (f1, f2) = (fs.clone(), fs.clone());
    let spec = WindowSpec::new(title).size(720.0, 440.0).min_size(320.0, 200.0).persist_geometry("screen-share");
    let win = app.open(spec, move |ui, win| {
        let content = stage_for(ui, &f1, win, key, info, true);
        ui.root().child(content.grow(1.0));
        // Back beside the ring (or the share ended): close this window.
        let w2 = win.clone();
        let _ = ui.root().bind(move || {
            let gone = info.with(|s| s.as_ref().is_none_or(|s| !s.popped || !s.open));
            if gone {
                w2.close();
            }
        });
    });
    if fullscreen {
        win.set_fullscreen(true);
    }
    // Closing the window stops watching (Watch brings it back); "Back beside the ring"
    // has already put it back before the window closes.
    win.on_closed(move || {
        act_share(&f2, move |s| {
            if let Some(inc) = s.streams.get_mut(&key) {
                if inc.popped {
                    inc.popped = false;
                    inc.open = false;
                }
            }
        });
    });
}
