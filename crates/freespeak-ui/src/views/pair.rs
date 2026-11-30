//! Sharing an invite with another device: a QR code a phone's camera opens in FreeSpeak, and
//! a silly code (ten words) a person types on a computer on the same Wi-Fi.

use std::cell::RefCell;
use std::rc::Rc;

use freespeak_core::pair_code::{OfferState, PairOffer, DEFAULT_TTL};
use freespeak_core::pair_web::{self, PageText, QrPage};
use freespeak_core::roster::FRIEND_INVITE_PREFIX;
use freespeak_core::{net, Invite};
use remedy_ui::extra::{qr_code, QrOptions};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::tf;

/// The QR code of `token` and the button that shows a silly code for it.
///
/// The QR holds a link to a page this device serves on its Wi-Fi ([`QrPage`]), not the invite
/// itself: many camera apps open only web links and send other text to a web search.
pub fn share(ui: &Ui, fs: &Fs, token: &str) -> El {
    let unit = ui.theme().spacing.unit;
    let advertise = Invite::parse_prefixed(token, FRIEND_INVITE_PREFIX).or_else(|_| Invite::parse(token)).map(|i| i.advertise).unwrap_or_default();
    let anywhere = net::reachable_from_outside(&advertise);
    w::column(ui)
        .fill_width()
        .gap(unit * 2.0)
        .child(reach_note(ui, fs, token, anywhere))
        .child(web_qr_part(ui, fs, token))
        .child(if anywhere { anywhere_qr(ui, token) } else { w::column(ui) })
        .child(code_part(ui, fs, token))
}

/// The invite to put on the Wi-Fi page: one that works once. A friend invite already does;
/// for a hub its host makes a new one for 15 minutes, never the reusable one, since the
/// page is plain http that others on the Wi-Fi can read.
fn one_time_invite(fs: &Fs, token: &str) -> freespeak_core::error::Result<String> {
    if !token.starts_with(freespeak_core::invite::INVITE_PREFIX) {
        return Ok(token.to_owned());
    }
    fs.with(|m| {
        crate::views::session::with_session(m, |s| match &s.live {
            crate::model::Live::Host(h) => Some(h.issue_invite(pair_web::ONE_TIME_TTL_SECS, 1).map(|i| i.to_string_token())),
            crate::model::Live::Client(_) => None,
        })
    })
    .unwrap_or_else(|| Err(freespeak_core::error::Error::invite("only an invite can be shown as a web link")))
}

/// "Show a QR code for a phone on this Wi-Fi": only once pressed, a page on this Wi-Fi with a
/// one-time invite ([`one_time_invite`]) and its QR code. The page stops when this part goes.
fn web_qr_part(ui: &Ui, fs: &Fs, token: &str) -> El {
    let unit = ui.theme().spacing.unit;
    let page: Rc<RefCell<Option<QrPage>>> = Rc::new(RefCell::new(None));
    let shown = Signal::new(None::<Result<String, String>>);
    let (p1, f1, tok) = (page.clone(), fs.clone(), token.to_owned());
    let start = Rc::new(move || {
        let text = PageText {
            heading: t("FreeSpeak invite").to_owned(),
            button: t("Open in FreeSpeak").to_owned(),
            hint: t("Or copy this invite into FreeSpeak:").to_owned(),
        };
        let started = one_time_invite(&f1, &tok).and_then(|inv| QrPage::start(&inv, &text, pair_web::DEFAULT_TTL));
        shown.set(Some(started.as_ref().map(|p| p.url().to_owned()).map_err(|e| crate::lang::error(e).to_string())));
        *p1.borrow_mut() = started.ok();
    });
    let (u, u2) = (ui.clone(), ui.clone());
    // Pressed once: the button gives way to the code (or why there is none).
    let body = remedy_ui::show(ui, move || shown.get().is_some(), move || match shown.get() {
        None => w::column(&u),
        Some(Ok(url)) => w::column(&u)
            .gap(unit * 2.0)
            .child(qr_code(
                &u,
                t("Invite as a QR code"),
                Signal::new(url),
                QrOptions::default().description(t("A QR code of this invite. A phone's camera opens it in FreeSpeak.").to_owned()),
            ))
            .child(w::text(&u, t("On a phone on the same Wi-Fi: point its camera at the code, open the link, then press Open in FreeSpeak.")).variant("muted"))
            .child(w::text(&u, t("This QR code works once, for 15 minutes.")).variant("muted")),
        Some(Err(why)) => w::text(&u, tf!("No QR code here: {}", why)).variant("muted"),
    })
    .fallback(move || {
        let s1 = start.clone();
        w::button(&u2, t("Show a QR code for a phone on this Wi-Fi"), move || s1()).variant("quiet")
    })
    .el();
    // The page answers only as long as this part shows.
    body.on_removed(move || drop(page.borrow_mut().take()))
}

/// Whether `token` works off this home network, said before anyone tries.
fn reach_note(ui: &Ui, fs: &Fs, token: &str, anywhere: bool) -> El {
    if anywhere {
        return w::text(ui, t("This invite works from anywhere: send it with Share invite or Copy invite, or show the code for a phone on another network below.")).variant("muted");
    }
    // A hub its host opened to friends over the internet, with no way in yet: say so.
    let wanted = token.starts_with(freespeak_core::invite::INVITE_PREFIX) && fs.with(|m| m.session_policy().is_some_and(|p| p.relay_here));
    if !wanted {
        return w::text(ui, t("This invite works on this home network only.")).variant("muted");
    }
    w::text(ui, t("Friends over the internet is on, but people outside your network can't reach this hub yet. Host settings, Reaching this hub, says why. Open the invite again once it can."))
        .variant("small")
        .style(remedy_ui::style::StylePatch::default().foreground(ui.theme().colors.warn))
}

/// A QR code of the invite itself, for a phone on another network: the web link above
/// opens only on this home network. Shown on request, with what to watch for: a camera
/// app that does not know FreeSpeak may offer to search the web for it.
fn anywhere_qr(ui: &Ui, token: &str) -> El {
    let unit = ui.theme().spacing.unit;
    let open = Signal::new(false);
    let tok = token.to_owned();
    let u = ui.clone();
    let body = remedy_ui::show(ui, move || open.get(), move || {
        w::column(&u)
            .gap(unit * 2.0)
            .child(qr_code(
                &u,
                t("Invite as a QR code for a phone anywhere"),
                Signal::new(tok.clone()),
                QrOptions::default().description(t("A QR code holding this invite. FreeSpeak on a phone opens it from any network.").to_owned()),
            ))
            .child(w::text(&u, t("On a phone with FreeSpeak, on any network: point its camera at the code and open it in FreeSpeak. If the camera offers to search the web for it instead, don't: send the invite with Share invite. No FreeSpeak on the phone yet? Install it first, then scan again.")).variant("muted"))
    })
    .el();
    w::column(ui)
        .gap(unit * 2.0)
        .child(w::button(ui, t("Show a code for a phone on another network"), move || open.set(!open.get())).variant("quiet"))
        .child(body)
}

/// "Show a code to type": starts a code for `token` and shows its words and how it stands.
/// The code closes when this part goes away.
fn code_part(ui: &Ui, fs: &Fs, token: &str) -> El {
    let unit = ui.theme().spacing.unit;
    let offer: Rc<RefCell<Option<PairOffer>>> = Rc::new(RefCell::new(None));
    let started = Signal::new(None::<Result<String, String>>);
    let holder = w::column(ui).fill_width().gap(unit * 2.0);
    let tick = crate::settings::ticker(fs, &holder, 1000);
    let (o1, tok) = (offer.clone(), token.to_owned());
    let start = move || {
        let r = PairOffer::start(&tok, DEFAULT_TTL);
        let shown = r.as_ref().map(|o| o.words().to_owned()).map_err(|e| crate::lang::error(e).to_string());
        *o1.borrow_mut() = r.ok();
        started.set(Some(shown));
    };
    let start = Rc::new(start);
    // Built again only when the code or how it stands changes, not every tick: a rebuild
    // would drop a selection in the words and the focus on a button.
    let o2 = offer.clone();
    let now = Memo::new(move || {
        tick.get();
        (started.get(), o2.borrow().as_ref().map(PairOffer::state))
    });
    let u = ui.clone();
    let body = holder.clone().bind(move || {
        let (shown, state) = now.get();
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            match shown {
                None => {
                    let s1 = start.clone();
                    let button = w::button(&u, t("Show a code to type on a computer"), move || s1()).variant("quiet");
                    w::tooltip(&button, t("Ten words to type in Join or Add friend on a computer on the same Wi-Fi."));
                    let _ = holder.clone().child(button);
                }
                Some(Err(why)) => {
                    let s2 = start.clone();
                    let _ = holder
                        .clone()
                        .child(w::text(&u, tf!("No code could be made: {}", why)).variant("muted"))
                        .child(w::button(&u, t("Try again"), move || s2()).variant("quiet"));
                }
                Some(Ok(words)) => {
                    let note = match state.clone().unwrap_or(OfferState::Cancelled) {
                        OfferState::Waiting => t("Type these words in Join or Add friend on a computer on the same Wi-Fi. They work once, for 10 minutes."),
                        OfferState::Taken => t("The other device has the invite. This code is used up."),
                        OfferState::TooManyTries => t("Too many wrong tries, so this code was closed. Make a new one."),
                        OfferState::Expired => t("This code ran out of time. Make a new one."),
                        OfferState::Cancelled => t("This code was closed."),
                    };
                    let live = state == Some(OfferState::Waiting);
                    let big = w::text(&u, words).variant("code").selectable(true).fill_width();
                    let col = holder.clone().child(if live { big } else { big.style(remedy_ui::style::StylePatch::default().opacity(0.4)) });
                    let col = col.child(w::text(&u, note).variant("muted"));
                    if !live {
                        let s2 = start.clone();
                        let _ = col.child(w::button(&u, t("New code"), move || s2()).variant("quiet"));
                    }
                }
            }
        });
    });
    // The code lives as long as this part: closing the dialog closes it.
    body.on_removed(move || {
        if let Some(o) = offer.borrow_mut().take() {
            o.cancel();
        }
    })
}
