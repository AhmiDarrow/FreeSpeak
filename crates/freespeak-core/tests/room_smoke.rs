//! In-process stand-in for the four-platform room smoke.

use freespeak_core::room_smoke;

#[test]
fn local_two_client_room_smoke() {
    let root = std::env::temp_dir().join(format!(
        "freespeak-room-smoke-{}",
        std::process::id()
    ));
    let report = room_smoke::run_local_pair(&root).expect("node smoke");
    eprintln!("{report}");
    assert!(report.contains("room-smoke ok"), "{report}");
    let _ = std::fs::remove_dir_all(root);
}
