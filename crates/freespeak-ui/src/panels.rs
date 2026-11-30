//! Device-local placement of chat and screen sharing, independent of the active theme.

use std::cell::RefCell;
use std::rc::Rc;

use freespeak_core::settings::{PanelDock, PanelPlacement, Settings};
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Axis, Direction, Length};
use remedy_ui::reactive::Memo;
use remedy_ui::widgets as w;
use remedy_ui::{show, App, El, Ui, Window, WindowSpec};

use crate::fs::Fs;
use crate::lang::t;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Chat,
    Share,
}

impl Panel {
    fn title(self) -> &'static str {
        match self {
            Self::Chat => t("Chat"),
            Self::Share => t("Screen sharing"),
        }
    }

    fn placement(self, settings: &Settings) -> PanelPlacement {
        match self {
            Self::Chat => settings.chat_panel,
            Self::Share => settings.share_panel,
        }
    }

    fn edit(self, fs: &Fs, change: impl FnOnce(&mut PanelPlacement)) {
        fs.act(|m| m.change_settings(|s| change(match self {
            Self::Chat => &mut s.chat_panel,
            Self::Share => &mut s.share_panel,
        })));
    }

    fn dock(self, fs: &Fs, side: PanelDock) {
        self.edit(fs, |place| {
            place.dock = side;
            place.floating = false;
        });
    }

    fn live(self, fs: &Fs) -> Memo<PanelPlacement> {
        let (rev, f) = (fs.revs.settings, fs.clone());
        Memo::new(move || {
            rev.get();
            f.with(|m| self.placement(&m.settings))
        })
    }

    fn uses_full_chat(m: &crate::model::Model) -> bool {
        m.settings.chat_panel.dock == PanelDock::Theme
            && m.session_ref().is_some_and(|s| s.compose.workspace.reader && !crate::home::is_shown(s))
            && crate::themes::current(m).id != crate::themes::TRADITIONAL
    }

    fn in_workspace(self, m: &crate::model::Model) -> PanelPlacement {
        let mut place = self.placement(&m.settings);
        if self == Self::Chat && Self::uses_full_chat(m) {
            place.dock = PanelDock::Right;
        }
        place
    }

    fn watch_workspace(self, fs: &Fs) -> Memo<PanelPlacement> {
        let f = fs.clone();
        Memo::new(move || {
            f.revs.settings.get();
            f.revs.screen.get();
            f.revs.rooms.get();
            f.revs.home.get();
            f.with(|m| self.in_workspace(m))
        })
    }

    pub(crate) fn inline(self, fs: &Fs) -> bool {
        fs.revs.settings.get();
        fs.revs.screen.get();
        fs.revs.rooms.get();
        fs.revs.home.get();
        let p = fs.with(|m| self.in_workspace(m));
        let can_float = crate::views::session::can_detach_nodes();
        p.dock == PanelDock::Theme && !(p.floating && can_float)
    }

    fn spec(self) -> WindowSpec {
        let (key, width, height) = match self {
            Self::Chat => ("chat-panel", 540.0, 660.0),
            Self::Share => ("sharing-panel", 790.0, 580.0),
        };
        WindowSpec::new(self.title()).size(width, height).min_size(320.0, 300.0).persist_geometry(key)
    }
}

/// Menu available both in the themed content and after the panel has been moved.
pub(crate) fn options(ui: &Ui, fs: &Fs, panel: Panel, compact: impl Fn() -> bool + 'static) -> El {
    let menu = |label, dock| {
        let f = fs.clone();
        w::MenuItem::new(label, move || panel.dock(&f, dock))
    };
    let f = fs.clone();
    let use_theme = fs.clone();
    let mut items = vec![
        menu(t("Move panel left"), PanelDock::Left),
        menu(t("Move panel right"), PanelDock::Right),
        w::MenuItem::new(t("Use theme layout"), move || use_theme.act(|m| {
            m.change_settings(|s| {
                let place = match panel { Panel::Chat => &mut s.chat_panel, Panel::Share => &mut s.share_panel };
                place.dock = PanelDock::Theme;
                place.floating = false;
            });
            if panel == Panel::Chat {
                crate::views::session::on_session(m, |s, _| s.compose.workspace.reader = false);
            }
        })),
    ];
    if crate::views::session::can_detach_nodes() {
        let is_floating = f.with(|m| panel.placement(&m.settings).floating);
        let title = if is_floating { t("Dock panel") } else { t("Pop out") };
        items.push(w::MenuItem::new(title, move || panel.edit(&f, |p| p.floating = !is_floating)));
    }
    if panel == Panel::Chat {
        if fs.with(|m| crate::themes::current(m).id != crate::themes::TRADITIONAL) {
            let f = fs.clone();
            items.push(w::MenuItem::new(t("Show the whole chat"), move || {
                f.act(|m| crate::views::session::on_session(m, |s, _| {
                    if crate::model::open_text_node(s, s.current_text_room) {
                        s.compose.workspace.reader = true;
                    }
                }));
            }));
        }
        items.push(crate::text_workspace::menu(fs));
    }
    let label = match panel {
        Panel::Chat => t("Chat panel options"),
        Panel::Share => t("Screen sharing panel options"),
    };
    let button = w::menu_button(ui, label, items).variant("quiet");
    for child in button.child_elements() {
        if child.info().is_some_and(|i| i.widget == "button_label") {
            let _ = child.hidden(true);
        }
    }
    w::tooltip(&button, label);
    let placement = panel.watch_workspace(fs);
    let arrow = |icon, action_label, side| {
        let f = fs.clone();
        w::icon_button(ui, icon, action_label, move || panel.dock(&f, side))
            .variant("quiet")
            .disabled(move || {
                let place = placement.get();
                place.dock == side && !place.floating
            })
    };
    let arrows = w::row(ui).align(Align::Center)
        .layout(|l| l.direction = Direction::Ltr)
        .child(arrow(w::Icon::ArrowLeft, t("Move panel left"), PanelDock::Left))
        .child(arrow(w::Icon::ArrowRight, t("Move panel right"), PanelDock::Right));
    let moves = arrows.clone();
    let arrows = arrows.bind(move || {
        let _ = moves.clone().hidden(compact());
    });
    w::row(ui).align(Align::Center)
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(panel.title()))
        .child(arrows)
        .child(button)
}

pub(crate) fn only_inline(ui: &Ui, fs: &Fs, panel: Panel, build: impl Fn() -> El + 'static) -> El {
    let f = fs.clone();
    show(ui, move || panel.inline(&f), build).el().layout(|l| {
        l.min_width = Length::Px(0.0);
        l.min_height = Length::Px(0.0);
    })
}

fn content(ui: &Ui, fs: &Fs, win: &Window, panel: Panel) -> El {
    let unit = ui.theme().spacing.unit;
    let mut header = w::wrap(ui).fill_width().gap(unit).align(Align::Center)
        .padding(Insets::symmetric(unit, unit * 2.0))
        .child(w::heading(ui, 3, panel.title()).grow(1.0));
    if panel == Panel::Share {
        header = header.child(options(ui, fs, panel, || false));
    }
    let body = match panel {
        Panel::Chat => crate::views::chat::chat(ui, fs),
        Panel::Share => crate::views::share::workspace_panel(ui, fs, win),
    };
    w::column(ui).variant("sidebar").fill_width().grow(1.0)
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(header).child(body.grow(1.0))
}

const STACK_WIDTH: f32 = 980.0;
const DOCK_WIDTH: f32 = 300.0;

fn is_docked(p: PanelPlacement, side: PanelDock) -> bool {
    p.dock == side && !(p.floating && crate::views::session::can_detach_nodes())
}

fn watch_full_chat(fs: &Fs) -> Memo<bool> {
    let f = fs.clone();
    Memo::new(move || {
        f.revs.settings.get();
        f.revs.rooms.get();
        f.revs.home.get();
        f.revs.screen.get();
        f.with(|m| {
            Panel::uses_full_chat(m)
                && !(m.settings.chat_panel.floating && crate::views::session::can_detach_nodes())
        })
    })
}

fn stack_fraction(side: PanelDock, full_chat: bool, share: PanelPlacement) -> f32 {
    // Keep the transcript visible above its composer in the automatic reading layout.
    if side == PanelDock::Right && full_chat {
        if is_docked(share, PanelDock::Left) { 0.50 } else { 0.68 }
    } else {
        0.34
    }
}

#[cfg(test)]
#[test]
fn chat_size_accounts_for_shared_and_opposite_docks() {
    let left = PanelPlacement { dock: PanelDock::Left, floating: false };
    let right = PanelPlacement { dock: PanelDock::Right, floating: false };
    assert_eq!(dock_sizes(980.0, left, right, (640, 60)), [360.0, 300.0]);
    assert_eq!(dock_sizes(980.0, left, left, (640, 60)), [640.0, 0.0]);
    let [share, chat] = dock_sizes(420.0, right, left, (640, 60));
    assert!((chat + share - 0.75).abs() < 0.001);
    assert_eq!(dock_sizes(420.0, right, right, (640, 60)), [0.0, 0.6]);
}

/// Width in layout pixels, or a fraction of window height when the docks stack.
fn dock_sizes(width: f32, chat: PanelPlacement, share: PanelPlacement, preferred: (u16, u8)) -> [f32; 2] {
    let narrow = width < STACK_WIDTH;
    let docked = |p: PanelPlacement| p.dock != PanelDock::Theme
        && !(p.floating && crate::views::session::can_detach_nodes());
    let share_size = if narrow { 0.34 } else { DOCK_WIDTH };
    let opposite = if docked(share) && share.dock != chat.dock { share_size } else { 0.0 };
    // Leave the theme at least 320 layout pixels, or a quarter of the stacked window.
    let chat_size = if narrow { (f32::from(preferred.1) / 100.0).min(0.75 - opposite) }
        else { f32::from(preferred.0).min(width - 320.0 - opposite) };
    [PanelDock::Left, PanelDock::Right].map(|side| {
        if docked(chat) && chat.dock == side { chat_size }
        else if docked(share) && share.dock == side { share_size }
        else { 0.0 }
    })
}

fn workspace_sizes(fs: &Fs) -> Memo<[f32; 2]> {
    let chat = Panel::Chat.watch_workspace(fs);
    let share = Panel::Share.watch_workspace(fs);
    let f = fs.clone();
    let full = watch_full_chat(fs);
    Memo::new(move || {
        f.revs.settings.get();
        let preferred = f.with(|m| (m.settings.chat_dock_width, m.settings.chat_stack_percent));
        let mut sizes = dock_sizes(f.width.get(), chat.get(), share.get(), preferred);
        if f.width.get() < STACK_WIDTH && full.get() && is_docked(chat.get(), PanelDock::Right) { sizes[1] = stack_fraction(PanelDock::Right, true, share.get()); }
        sizes
    })
}

/// The theme's responsive layout uses the area left beside the panels.
pub(crate) fn stage_space(fs: &Fs) -> Fs {
    let mut stage = fs.clone();
    stage.width = remedy_ui::reactive::Signal::new(1080.0);
    stage.height = remedy_ui::reactive::Signal::new(760.0);
    let (w, h) = (stage.width, stage.height);
    let f = fs.clone();
    let sizes = workspace_sizes(fs);
    let _ = remedy_ui::reactive::Effect::new(move || {
        let (width, height) = (f.width.get(), f.height.get());
        let used = sizes.get().iter().sum::<f32>();
        let narrow = width < STACK_WIDTH;
        w.set_if_changed(if narrow { width } else { width - used });
        h.set_if_changed(if narrow { height * (1.0 - used) } else { height });
    });
    stage
}

/// Put the moved panels outside the stage, so custom themes keep their own layout.
pub(crate) fn workspace(ui: &Ui, fs: &Fs, win: &Window, stage: El) -> El {
    let sizes = workspace_sizes(fs);
    let column = |dock| {
        let one = |panel: Panel| {
            let p = panel.watch_workspace(fs);
            let (u, f, window) = (ui.clone(), fs.clone(), win.clone());
            show(ui, move || {
                let p = p.get();
                is_docked(p, dock)
            }, move || content(&u, &f, &window, panel)).el().grow(1.0)
                .layout(|l| l.min_height = Length::Px(0.0))
        };
        let col = w::column(ui).child(one(Panel::Share)).child(one(Panel::Chat));
        let small = fs.width;
        let copy = col.clone();
        col.bind(move || {
            let narrow = small.get() < STACK_WIDTH;
            let size = sizes.get()[usize::from(dock == PanelDock::Right)];
            let _ = copy.clone().hidden(size == 0.0).layout(|l| {
                l.width = if narrow { Length::Percent(1.0) } else { Length::Px(size) };
                l.height = if narrow { Length::Percent(size) } else { Length::Auto };
                l.min_height = Length::Px(0.0);
                l.shrink = 0.0;
            });
        })
    };
    let left = column(PanelDock::Left);
    let right = column(PanelDock::Right);
    let row = w::row(ui).grow(1.0).fill_width().align(Align::Stretch)
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(left).child(stage.grow(1.0).layout(|l| l.min_width = Length::Px(0.0))).child(right);
    let (copy, width, settings) = (row.clone(), fs.width, fs.revs.settings);
    row.bind(move || {
        settings.get();
        let narrow = width.get() < STACK_WIDTH && sizes.get() != [0.0; 2];
        let _ = copy.clone().layout(|l| {
            l.axis = if narrow { Axis::Column } else { Axis::Row };
            l.reverse = !narrow && crate::lang::is_rtl();
        });
    })
}

/// Remember the floating mode in Settings and the native window's size and position in RemedyUI.
pub(crate) fn follow_windows(app: &App, fs: &Fs, main: &Window, ui: &Ui) {
    if !crate::views::session::can_detach_nodes() {
        return;
    }
    for panel in [Panel::Chat, Panel::Share] {
        let (app, f, screen) = (app.clone(), fs.clone(), fs.revs.screen);
        let placement = panel.live(fs);
        let window = Rc::new(RefCell::new(None::<Window>));
        let close = window.clone();
        main.on_closed(move || {
            if let Some(win) = close.borrow_mut().take() {
                win.close();
            }
        });
        let _ = ui.root().bind(move || {
            screen.get();
            if !placement.get().floating || !f.with(|m| m.session_ref().is_some()) {
                if let Some(win) = window.borrow_mut().take() {
                    win.close();
                }
                return;
            }
            if window.borrow().is_some() {
                return;
            }
            let f2 = f.clone();
            let win = app.open(panel.spec(), move |ui, win| {
                let root = ui.root().child(content(ui, &f2, win, panel));
                if panel == Panel::Chat {
                    crate::text_workspace::bind_shortcuts(&root, &f2);
                }
                crate::tooltips::enable(ui);
            });
            let (current, closed, f2) = (Rc::downgrade(&window), win.clone(), f.clone());
            win.on_closed(move || {
                if current.upgrade().is_some_and(|w| w.borrow().as_ref() == Some(&closed)) {
                    panel.edit(&f2, |p| p.floating = false);
                }
            });
            *window.borrow_mut() = Some(win);
        });
    }
}
