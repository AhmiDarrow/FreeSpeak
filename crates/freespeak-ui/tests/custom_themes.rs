//! A space's own theme, from host to member (docs/design/themes.md §7), on two devices:
//! the host picks the example theme from its themes folder as Required; a member who allows
//! themes spaces send joins, sees Traditional at first (joining never waits), fetches the
//! package over the space's encrypted connection, and then shows it. A member who said Never
//! keeps Traditional and is told why, and Ask first waits for the member's answer.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use freespeak_core::host_settings::ThemePolicy;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{Model, Screen};
use freespeak_ui::themes::{self, custom, Why};

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-ct-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\n").expect("settings");
    Temp(dir)
}

fn launch(dir: &Path, invite: Option<String>) -> GuiLaunch {
    GuiLaunch { data_dir: dir.to_path_buf(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), auto_join: invite.is_some(), invite, start_minimized: false, theme: None }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

fn until(models: &mut [&mut Model], secs: u64, mut done: impl FnMut(&Model) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        for m in models.iter_mut() {
            m.tick();
        }
        if done(models.last().unwrap()) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    false
}

fn in_session(m: &Model) -> bool {
    matches!(m.screen, Screen::Session(_))
}

#[test]
fn a_member_fetches_and_shows_the_hosts_own_theme() {
    let (host_dir, member_dir, never_dir) = (temp("host"), temp("member"), temp("never"));
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/themes/lantern");
    copy_dir(&example, &host_dir.0.join("themes/lantern"));

    let mut host = Model::new(launch(&host_dir.0, None));
    assert!(host.custom_themes.find("custom:lantern").is_some(), "{:?}", host.custom_themes.broken);
    host.host_settings.bind = "127.0.0.1:0".into();
    host.start_host();
    assert!(until(&mut [&mut host], 20, in_session), "the hub started");
    host.host_settings.theme = "custom:lantern".into();
    host.host_settings.theme_policy = ThemePolicy::Required;
    host.persist_host();
    let sha = host.host_settings.theme_sha256.clone();
    assert_eq!(sha.len(), 64, "the host announces the package's hash");
    host.tick();
    assert_eq!(themes::current(&host).id, format!("sha:{sha}"), "the host sees what members see");

    let invite = match &host.screen {
        Screen::Session(s) => match &s.live {
            freespeak_ui::model::Live::Host(h) => h.issue_invite(3600, 4).unwrap().to_string_token(),
            _ => unreachable!(),
        },
        _ => unreachable!(),
    };

    // A member who allows themes spaces send.
    std::fs::write(member_dir.0.join("settings.txt"), "onboarded=yes\ndownloaded_themes=allow\n").unwrap();
    let mut member = Model::new(launch(&member_dir.0, Some(invite.clone())));
    assert!(until(&mut [&mut host, &mut member], 30, in_session), "the member joined");
    // Joining did not wait: until the package is here, Traditional, with why.
    let early = themes::current(&member);
    assert!(early.id == themes::TRADITIONAL || early.id == format!("sha:{sha}"), "{early:?}");
    let want = format!("sha:{sha}");
    assert!(until(&mut [&mut host, &mut member], 60, |m| themes::current(m).id == want), "the member shows the host's theme: {:?} {:?}", themes::current(&member), member.theme_dl);
    let r = themes::current(&member);
    assert_eq!((r.why, r.can_switch), (Why::Space { required: true }, false));
    assert!(custom::cached_path(&member_dir.0, &sha).is_file(), "kept by its hash");

    // A member who said Never keeps Traditional, and is told why; with the host's fallback on
    // they are let in.
    std::fs::write(never_dir.0.join("settings.txt"), "onboarded=yes\ndownloaded_themes=never\n").unwrap();
    let mut never = Model::new(launch(&never_dir.0, Some(invite)));
    assert!(until(&mut [&mut host, &mut never], 30, |m| in_session(m) && crate_policy(m)), "joined with the policy");
    let r = themes::current(&never);
    assert_eq!(r.id, themes::TRADITIONAL);
    assert!(matches!(&r.why, Why::Fallback(w) if w.contains("never")), "{:?}", r.why);
    assert!(!custom::cached_path(&never_dir.0, &sha).exists(), "nothing was fetched");

    member.leave_session();
    never.leave_session();
    host.leave_session();
}

fn crate_policy(m: &Model) -> bool {
    themes::space_of(m).is_some_and(|(_, p)| !p.theme_sha256.is_empty()) && m.theme_dl.is_some()
}
