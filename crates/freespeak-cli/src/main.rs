#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! FreeSpeak CLI and desktop GUI: `host`, `join`, `chat`, `voice`, or no args for the GUI.

fn main() {
    if let Err(e) = freespeak::entry() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
