//! The first run: welcome, a name, a look, the microphone, then host, join or look around.
//! Hosting and joining from Home use its last two steps too.

use freespeak_core::voice::VoiceMode;
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::fs::{Fs, Overlay};
use crate::lang::t;
use crate::logic::{self, FirstStep};
use crate::model::{Model, Screen};
use crate::settings as s;
use crate::tf;

fn step_of(m: &Model) -> FirstStep {
    match &m.screen {
        Screen::FirstRun(fr) => fr.step,
        _ => FirstStep::Welcome,
    }
}

fn go(fs: &Fs, to: FirstStep) {
    fs.act(move |m| {
        let from = step_of(m);
        if from == FirstStep::Ready && matches!(to, FirstStep::Host | FirstStep::Join) {
            m.settings.onboarded = true;
        }
        if to != FirstStep::Name && to != FirstStep::Welcome {
            m.persist();
        }
        if let Screen::FirstRun(fr) = &mut m.screen {
            fr.step = to;
        }
    });
}

fn friends_of(m: &Model) -> bool {
    matches!(&m.screen, Screen::FirstRun(fr) if fr.friends)
}

/// Who the new hub is for: home network only (the default) or friends over the internet,
/// which asks first the way Host settings' switch does. Host settings can change it later.
fn reach_choice(ui: &Ui, fs: &Fs) -> El {
    let pick = Signal::new(usize::from(fs.with(friends_of)));
    crate::views::host::confirm_friends(
        fs,
        move || pick.get() == 1,
        move || {
            let _ = pick.try_set(0);
        },
        friends_of,
        |m, on| {
            if let Screen::FirstRun(fr) = &mut m.screen {
                fr.friends = on;
            }
        },
        |m| match &m.screen {
            Screen::FirstRun(fr) => fr.bind.trim().rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(freespeak_core::net::DEFAULT_PORT),
            _ => freespeak_core::net::DEFAULT_PORT,
        },
    );
    w::column(ui)
        .fill_width()
        .gap(ui.theme().spacing.unit)
        .child(w::radio_group(ui, t("Who is this hub for?"), &[t("Home network only"), t("Friends over the internet")], pick))
        .child(w::text(ui, t("Home network only suits family under one roof: nothing opens to the internet. Friends over the internet lets people elsewhere join with an invite. You can change this later in Host settings.")).variant("small"))
}

/// Leaves the first run for Home, marking it done.
fn finish(fs: &Fs) {
    fs.act(|m| {
        m.settings.onboarded = true;
        m.persist();
        m.screen = Screen::Home;
    });
}

/// The back key on the first run: what each step's Back button does. False on Welcome (and
/// off the first run), where nothing is before it.
pub fn step_back(fs: &Fs) -> bool {
    let Some(step) = fs.with(|m| matches!(m.screen, Screen::FirstRun(_)).then(|| step_of(m))) else { return false };
    match step {
        FirstStep::Welcome => return false,
        FirstStep::Name => go(fs, FirstStep::Welcome),
        FirstStep::Look => go(fs, FirstStep::Name),
        FirstStep::Voice => go(fs, FirstStep::Look),
        FirstStep::Ready => go(fs, FirstStep::Voice),
        FirstStep::Host | FirstStep::Join => finish(fs),
    }
    true
}

/// The first run's screen.
pub fn screen(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.screen;
    let fs1 = fs.clone();
    let step = Memo::new(move || {
        rev.get();
        fs1.with(step_of)
    });
    // Where you are in setting up: one bar per guided step, the ones done lit, and the step's
    // number in words beside them.
    let at = Memo::new(move || {
        let st = step.get();
        FirstStep::GUIDED.iter().position(|s| *s == st)
    });
    let mut bars = w::row(ui).gap(unit).align(Align::Center);
    for i in 0..FirstStep::GUIDED.len() {
        let bar = ui.el("step_bar").width(28.0).height(4.0).layout(|l| l.shrink = 0.0);
        let b2 = bar.clone();
        bars = bars.child(bar.bind(move || {
            let lit = at.get().is_some_and(|a| i <= a);
            b2.state(remedy_ui::style::States::CHECKED, lit);
        }));
    }
    let words = w::text(ui, move || at.get().map(|a| tf!("Step {} of {}", a + 1, FirstStep::GUIDED.len())).unwrap_or_default()).variant("small");
    let progress = s::hide_when(bars.child(ui_gap(ui)).child(words), move || at.get().is_none());
    let title = w::heading(ui, 1, move || step.get().title().to_owned());
    let page = w::column(ui)
        .fill_width()
        .gap(unit * 4.0)
        .padding(Insets::symmetric(unit * 10.0, unit * 4.0))
        // A column of 280 to 480 px, as before.
        .layout(|l| {
            l.max_width = Length::Px(480.0 + 8.0 * 4.0);
            l.min_width = Length::Px(280.0);
        })
        .child(progress)
        .child(title);
    let steps = [
        FirstStep::Welcome,
        FirstStep::Name,
        FirstStep::Look,
        FirstStep::Voice,
        FirstStep::Ready,
        FirstStep::Host,
        FirstStep::Join,
    ];
    for st in steps {
        let (u, f) = (ui.clone(), fs.clone());
        let part = show(ui, move || step.get() == st, move || body(&u, &f, st)).el();
        let _ = page.clone().child(part);
    }
    let page = page.layout(|l| l.min_width = Length::Px(0.0)).grow(1.0);
    w::scroll(ui)
        .grow(1.0)
        .fill_width()
        .child(w::row(ui).fill_width().layout(|l| l.min_width = Length::Px(0.0)).justify(remedy_ui::layout::Justify::Center).child(page))
}

fn ui_gap(ui: &Ui) -> El {
    ui.el("gap").width(ui.theme().spacing.unit)
}

fn row(ui: &Ui) -> El {
    w::wrap(ui).gap(ui.theme().spacing.unit * 2.0).align(Align::Center)
}

fn back(ui: &Ui, fs: &Fs, to: FirstStep) -> El {
    let f = fs.clone();
    w::button(ui, t("Back"), move || go(&f, to)).variant("quiet")
}

fn next(ui: &Ui, fs: &Fs, label: &str, to: FirstStep) -> El {
    let f = fs.clone();
    w::button(ui, label.to_owned(), move || go(&f, to)).variant("primary")
}

fn body(ui: &Ui, fs: &Fs, step: FirstStep) -> El {
    let unit = ui.theme().spacing.unit;
    let col = w::column(ui).fill_width().gap(unit * 3.0);
    let muted = |s: &str| w::text(ui, s.to_owned()).variant("muted");
    match step {
        FirstStep::Welcome => {
            let (f1, f2, f3) = (fs.clone(), fs.clone(), fs.clone());
            col.child(muted(t("A private hub for chat and voice, running on a machine you control. No account. No company in the middle.")))
                .child(muted(t("Setting up takes about a minute: pick a name, a look and your microphone. You can change all of it later in Settings.")))
                .child(w::field(ui, t("Language"), s::language_choice(ui, fs)))
                .child(
                    row(ui)
                        .child(w::button(ui, t("Get started"), move || go(&f1, FirstStep::Name)).variant("primary"))
                        .child({
                            let b = w::button(ui, t("Skip setup"), move || finish(&f2)).variant("quiet");
                            w::tooltip(&b, t("Keep the generated name and the default look and devices."));
                            b
                        }),
                )
                .child(w::link(ui, t("Moving from another computer? Restore a backup"), move || {
                    f3.act(|m| m.backup_open = Some(false));
                }))
        }
        FirstStep::Name => {
            let rev = fs.revs.settings;
            let f1 = fs.clone();
            let name = w::heading(ui, 2, move || {
                rev.get();
                f1.with(|m| m.settings.display_name.clone())
            });
            let own = w::text_input(ui, t("Or type your own"));
            let own = own.placeholder(t("A name you choose"));
            // It starts with the generated name, as before (Continue keeps it as the name
            // chosen); Reroll empties it.
            own.set_value(&fs.with(|m| match &m.screen {
                Screen::FirstRun(fr) => fr.name_draft.clone(),
                _ => String::new(),
            }));
            let (f_draft, typed_now) = (fs.clone(), own.clone());
            let own = own.on_change(move || {
                let v = typed_now.value();
                f_draft.act_on(0, move |m| {
                    if let Screen::FirstRun(fr) = &mut m.screen {
                        fr.name_draft = v;
                    }
                });
            });
            let (f2, typed) = (fs.clone(), own.clone());
            let reroll = w::button(ui, t("Reroll"), move || {
                // A new generated name replaces anything typed.
                typed.set_value("");
                f2.act(|m| match logic::reroll(&mut m.settings, true) {
                    Ok(n) => {
                        if let Screen::FirstRun(fr) = &mut m.screen {
                            fr.name_draft.clear();
                        }
                        m.status = Some(tf!("New name: {}", n));
                        m.persist();
                    }
                    Err(e) => m.error = Some(crate::lang::error(&e)),
                });
            })
            .variant("quiet");
            let (f3, field) = (fs.clone(), own.clone());
            let cont = std::rc::Rc::new(move || {
                let draft = field.value();
                f3.act(move |m| {
                    if !draft.trim().is_empty() {
                        if let Err(e) = logic::set_custom_name(&mut m.settings, &draft) {
                            m.error = Some(crate::lang::error(&e));
                            return;
                        }
                        m.persist();
                    }
                    if let Screen::FirstRun(fr) = &mut m.screen {
                        fr.step = FirstStep::Look;
                    }
                });
            });
            let c2 = cont.clone();
            let own = own.on_submit(move || c2());
            col.child(muted(t("This is how you appear in a hub. It is generated on this device and is not taken from your computer's name. You can reroll it, or type your own.")))
                .child(row(ui).child(name).child(reroll))
                .child(w::field(ui, t("Or type your own"), own.el().fill_width()))
                .child(w::text(ui, t("Your picture is drawn from your key. You can pick a photo of your own later in Settings → General.")).variant("small"))
                .child(row(ui).child(back(ui, fs, FirstStep::Welcome)).child(w::button(ui, t("Continue"), move || cont()).variant("primary")))
        }
        FirstStep::Look => col
            .child(muted(t("Pick a skin and a size that are comfortable to read. Everything changes as you click.")))
            .child(w::field(ui, t("Colors"), s::skin_tiles(ui, fs)))
            .child(w::field(ui, t("Interface size"), s::zoom_choice(ui, fs)))
            .child(row(ui).child(back(ui, fs, FirstStep::Name)).child(next(ui, fs, t("Continue"), FirstStep::Voice))),
        FirstStep::Voice => {
            let rev = fs.revs.settings;
            let f1 = fs.clone();
            let help = w::text(ui, move || {
                rev.get();
                match f1.with(|m| m.settings.voice_mode) {
                    VoiceMode::Vad => t("Your microphone sends while you speak and stays quiet otherwise. Best for most people."),
                    VoiceMode::Ptt => t("Hold a key to talk. Space while FreeSpeak has focus; you can set a key that works in games in Settings → General."),
                    VoiceMode::Open => t("Your microphone always sends while you are in a voice node. Use with headphones."),
                }
                .to_owned()
            })
            .variant("small");
            col.child(muted(t("Choose the microphone and speakers to use for voice nodes, and how your microphone turns on.")))
                .child(w::field(ui, t("Microphone"), s::device_choice(ui, fs, true)))
                .child(w::field(ui, t("Speaker"), s::device_choice(ui, fs, false)))
                .child(s::mic_test(ui, fs))
                .child(w::field(ui, t("Talk by"), s::voice_mode_choice(ui, fs)))
                .child(help)
                .child(row(ui).child(back(ui, fs, FirstStep::Look)).child(next(ui, fs, t("Continue"), FirstStep::Ready)))
        }
        FirstStep::Ready => {
            let name = fs.with(|m| m.settings.display_name.clone());
            let choices = [
                (t("Host a hub"), t("Run a hub here and invite friends. Your computer relays the encrypted chat and voice, so it must be on while people use it."), 0),
                (t("Join with an invite"), t("Paste a freespeak-invite: link from a host. You will see a fingerprint to compare with them."), 1),
                (t("Look around first"), t("Go to Home. You can host, join or add a friend from there at any time."), 2),
            ];
            let mut list = w::column(ui).fill_width().gap(unit * 2.0);
            for (label, hint, which) in choices {
                let f = fs.clone();
                let card = w::card(ui)
                    .fill_width()
                    .gap(unit)
                    .padding(Insets::symmetric(unit * 3.0, unit * 4.0))
                    .focusable(true)
                    .child(w::text(ui, label.to_owned()).variant("strong"))
                    .child(w::text(ui, hint.to_owned()).variant("muted"))
                    .on_click(move || match which {
                        0 => go(&f, FirstStep::Host),
                        1 => go(&f, FirstStep::Join),
                        _ => finish(&f),
                    })
                    .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Button).action(remedy_ui::a11y::Action::Click).label(label.to_owned()));
                list = list.child(card);
            }
            let f = fs.clone();
            col.child(muted(&tf!("You are {}. To talk with people, either host a hub on this computer or join one with an invite someone sent you.", name)))
                .child(list)
                .child(
                    row(ui)
                        .child(back(ui, fs, FirstStep::Voice))
                        .child(w::button(ui, t("Open the guide (F1)"), move || {
                            f.act(|m| m.help_topic = Some("getting-started".into()));
                            f.overlay.set(Overlay::Help);
                        })
                        .variant("quiet")),
                )
        }
        FirstStep::Host => {
            let bind = w::text_input(ui, t("Listen address"));
            bind.set_value(&fs.with(|m| match &m.screen {
                Screen::FirstRun(fr) => fr.bind.clone(),
                _ => logic::bind_default(),
            }));
            let (f1, f2, fld) = (fs.clone(), fs.clone(), bind.clone());
            let bind = bind.on_change(move || {
                let v = fld.value();
                f1.act_on(0, move |m| {
                    if let Screen::FirstRun(fr) = &mut m.screen {
                        fr.bind = v;
                    }
                });
            });
            // Enter in the address creates the hub, as Create hub does.
            let f_enter = fs.clone();
            let bind = bind.on_submit(move || f_enter.act(Model::start_host));
            col.child(muted(t("The host relays encrypted chat and voice. Peers do not see one another's addresses. You can leave the port at its default.")))
                .child(w::field(ui, t("Listen address"), bind.el().fill_width()))
                .child(reach_choice(ui, fs))
                .child(w::text(ui, t("0.0.0.0:7420 accepts people from your network and, if your router allows it, the internet. FreeSpeak asks your router to open the port and shows whether it worked.")).variant("small"))
                .child(
                    row(ui)
                        .child(w::button(ui, t("Back"), move || finish(&f2)).variant("quiet"))
                        .child(w::button(ui, t("Create hub"), {
                            let f = fs.clone();
                            move || f.act(Model::start_host)
                        })
                        .variant("primary")),
                )
        }
        FirstStep::Join => {
            let field = w::text_area(ui, t("Invite"));
            let field = field.placeholder(t("freespeak-invite:…"));
            field.set_value(&fs.with(|m| match &m.screen {
                Screen::FirstRun(fr) => fr.invite_draft.clone(),
                _ => String::new(),
            }));
            let draft = remedy_ui::reactive::Signal::new(field.value());
            let fld = field.clone();
            let f1 = fs.clone();
            let field = field.on_change(move || {
                let v = fld.value();
                draft.set(v.clone());
                f1.act_on(0, move |m| {
                    if let Screen::FirstRun(fr) = &mut m.screen {
                        fr.invite_draft = v;
                    }
                });
            });
            let ok = move || draft.with(|d| d.trim().starts_with("freespeak-invite:"));
            let u = ui.clone();
            let hint = show(ui, move || !ok() && draft.with(|d| !d.trim().is_empty()), move || {
                w::text(&u, t("An invite starts with freespeak-invite: — check that the whole text was copied.")).variant("small")
            })
            .el();
            let (f2, f3) = (fs.clone(), fs.clone());
            col.child(muted(t("Paste the invite you received. You will be asked to compare the host fingerprint out of band.")))
                .child(field.el().fill_width().height(110.0))
                .child(hint)
                .child(
                    row(ui)
                        .child(w::button(ui, t("Back"), move || finish(&f2)).variant("quiet"))
                        .child(w::button(ui, t("Join"), move || f3.act(Model::start_join)).variant("primary").disabled(move || !ok())),
                )
        }
    }
}
