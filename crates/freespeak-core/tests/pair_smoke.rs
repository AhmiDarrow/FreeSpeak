//! Pair-smoke and two-PC smoke in their own process.
//!
//! These used to live in the lib test binary, where they ran alongside the
//! heavy AEC suite. On a 2-core Windows runner that contention dropped
//! synthetic voice frames (11/20 or 16/20 vs a need of 18). The official
//! installer gate already runs `--pair-smoke` in a dedicated process.

use std::time::{Duration, SystemTime};

use freespeak_core::pair_smoke;

#[test]
fn pair_smoke_chat_file_voice() {
    let mut last = None;
    for attempt in 1..=3 {
        match pair_smoke::run_unique() {
            Ok((report, root)) => {
                let _ = std::fs::remove_dir_all(root);
                assert!(
                    report.starts_with("pair-smoke ok"),
                    "attempt {attempt}: {report}"
                );
                eprintln!("{report}");
                return;
            }
            Err(e) => {
                eprintln!("pair smoke attempt {attempt} failed: {e}");
                last = Some(e);
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    panic!("pair smoke: {last:?}");
}

#[test]
fn two_pc_host_join_friend_dm() {
    let root = std::env::temp_dir().join(format!(
        "freespeak-twopc-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    // `--data` may already hold someone's folders by these names: a smoke leaves them be.
    for d in ["alice", "bob", "host"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
        std::fs::write(root.join(d).join("keep.txt"), b"mine").unwrap();
    }
    let report = pair_smoke::run_two_pc(&root).expect("two-pc smoke");
    assert!(report.contains("friend_dm=2"), "{report}");
    for d in ["alice", "bob", "host"] {
        assert_eq!(std::fs::read(root.join(d).join("keep.txt")).unwrap(), b"mine");
    }
    assert!(root.join("two-pc-smoke.txt").is_file());
    let _ = std::fs::remove_dir_all(&root);
}
