//! Desktop GUI. No arguments (or `freespeak gui`) opens the window, drawn by RemedyUI
//! (`freespeak-ui`).

use freespeak_ui::{lang, logic, model};

pub fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut launch = logic::parse_gui_args(args);
    // `--shot-tour --out <dir>`: the picture tour, on a data folder of its own (never the
    // person's), removed when it ends.
    let tour = if launch.shot_tour {
        let (l, work) = freespeak_ui::tour::prepare(&launch.shot_out)?;
        launch = l;
        Some(work)
    } else {
        None
    };
    // Before the single-instance wait, so a relaunch records its own argv
    // even if it blocks until the previous process exits.
    logic::write_e2e_argv(&launch.data_dir, args);
    if launch.smoke && std::env::var("FREESPEAK_GUI").ok().as_deref() == Some("none") {
        let msg = model::smoke_logic(&launch.data_dir)?;
        println!("{msg}");
        return Ok(());
    }
    #[cfg(not(target_os = "android"))]
    if !launch.smoke && !launch.shot_tour && !allow_multiple() {
        use freespeak_core::single_instance::{acquire, Acquired};
        // The running window looks for handed-over arguments on its own timer, so a later
        // launch reaches it while it is hidden in the tray too.
        match acquire(&launch.data_dir, args, None) {
            Ok(Acquired::Forwarded) => {
                println!("FreeSpeak is already running; brought it to the front.");
                return Ok(());
            }
            Ok(Acquired::Primary(p)) => {
                *freespeak_ui::instance::PRIMARY.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
            }
            // Another FreeSpeak holds this data folder but did not answer: a
            // second one on the same folder would overwrite its keys and state.
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                let msg = format!("FreeSpeak is already running on this data folder but did not answer ({e}). Close it and try again.");
                #[cfg(windows)]
                crate::windows_console::error_box("FreeSpeak", &msg);
                return Err(msg.into());
            }
            Err(e) => {
                // The lock itself could not be set up, so no other instance is
                // known to be running; open without hand-off.
                eprintln!("single-instance check skipped: {e}");
            }
        }
    }
    // Update folders from earlier updates (the staged installer) are no longer needed.
    std::thread::spawn(freespeak_core::update::remove_stale_stage_dirs);
    // A restore chosen in the last run is moved in before anything opens
    // the data folder.
    match freespeak_core::backup::finish_pending_restore(&launch.data_dir) {
        Ok(Some(old)) => {
            #[cfg(windows)]
            if let Some(primary) = freespeak_ui::instance::PRIMARY.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                if let Err(err) = primary.republish_endpoint() {
                    eprintln!("single-instance endpoint could not be republished after restore: {err}");
                }
            }
            model::note_startup(lang::tf_restore_done(&old));
        }
        Ok(None) => {}
        Err(e) => model::note_startup(format!("{} {}", lang::t("The restore could not be finished:"), lang::error(&e))),
    }
    // Settings → General: the diagnostic log file, and how long this
    // device keeps chat history.
    if let Ok(prefs) = logic::load_or_init_settings(&launch.data_dir) {
        if prefs.log_to_file && !launch.smoke {
            let _ = freespeak_core::log::send_diagnostics_to(&launch.data_dir.join("logs").join("freespeak.log"));
        }
        freespeak_core::log::prune_tree(&launch.data_dir, prefs.history_days);
    }
    // A panic in the window (a graphics driver failing deep inside the renderer, say) becomes
    // an error too, so FreeSpeak never just vanishes with exit 101.
    let ran = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| freespeak_ui::app::run_with(launch.clone(), tour.as_ref()))) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(freespeak_ui::tf!("FreeSpeak could not open a window. Neither the graphics card nor the processor could draw it ({})", e)),
        Err(payload) => Err(freespeak_ui::tf!("FreeSpeak stopped unexpectedly ({})", panic_message(payload.as_ref()))),
    };
    match ran {
        Ok(()) => Ok(()),
        // A smoke run on a machine with no display still checks the logic.
        Err(e) if launch.smoke && !launch.shot_tour => {
            eprintln!("gui window smoke skipped: {e}");
            println!("{}", model::smoke_logic(&launch.data_dir)?);
            Ok(())
        }
        Err(msg) => {
            let log = launch.data_dir.join("last-launch-error.txt");
            let _ = std::fs::create_dir_all(&launch.data_dir);
            let _ = std::fs::write(&log, &msg);
            #[cfg(windows)]
            crate::windows_console::error_box("FreeSpeak", &format!("{msg}\n\n{}\n{}", lang::t("A log was written to:"), log.display()));
            Err(msg.into())
        }
    }
}

/// The text a panic carried.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "no message".to_owned()
    }
}

/// Set to skip the one-window check (tests that need two windows on purpose). Read only in
/// a test build: two FreeSpeaks on one data folder overwrite each other's keys and state.
#[cfg(not(target_os = "android"))]
pub const NO_SINGLE_INSTANCE_ENV: &str = "FREESPEAK_ALLOW_MULTIPLE";

#[cfg(not(target_os = "android"))]
fn allow_multiple() -> bool {
    freespeak_core::update::CI_HOOKS && std::env::var_os(NO_SINGLE_INSTANCE_ENV).is_some()
}
