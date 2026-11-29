//! Protocol 3, phase 1: box keys, and signed names and avatars. What a
//! receiver believes is checked against the device key it pinned.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::members::{KeyPins, MemberBook, RosterEntry, RosterUpdate, SignedBoxKey};
use freespeak_core::protocol::{self, AppPayload};
use freespeak_core::seal::BoxKey;
use freespeak_core::{DeviceIdentity, NodeKind};

const SPACE: &[u8] = b"space-one";

fn entry(id: u32, key: &[u8], box_key: Option<SignedBoxKey>) -> RosterEntry {
    RosterEntry { id, public_key: key.to_vec(), pseudonym: format!("m{id}"), bot: false, host: id == 0, gone: false, box_key }
}

fn delta(entries: Vec<RosterEntry>) -> RosterUpdate {
    RosterUpdate { full: false, partial: false, entries }
}

/// A device that pinned the host (0) and Bob (3), and the book it keeps.
fn device(host: &DeviceIdentity, bob: &DeviceIdentity) -> (KeyPins, MemberBook) {
    let mut pins = KeyPins::default();
    let mut first = RosterUpdate { full: true, partial: false, entries: vec![entry(0, host.public_key(), None), entry(3, bob.public_key(), None)] };
    assert!(pins.check(&mut first, SPACE).is_empty());
    let mut book = MemberBook::default();
    book.apply(&first);
    (pins, book)
}

/// What a device believes of Bob's box key after the host sends `e`.
fn believed(pins: &mut KeyPins, book: &mut MemberBook, e: RosterEntry) -> Option<Vec<u8>> {
    let mut update = delta(vec![e]);
    for refused in pins.check(&mut update, SPACE) {
        book.mark_key_changed(refused.id);
    }
    book.apply(&update);
    book.sealable(3).map(<[u8]>::to_vec)
}

#[test]
fn a_box_key_is_believed_only_when_the_pinned_key_signed_it_for_this_hub_and_member() {
    let host = DeviceIdentity::generate(true, "host").unwrap();
    let bob = DeviceIdentity::generate(false, "bob").unwrap();
    let bk = BoxKey::generate().unwrap();
    let sign = |space: &[u8], id: u32, by: &DeviceIdentity| SignedBoxKey::sign(space, id, &bk.public, 1_700_000_000, |b| by.sign(b)).unwrap();

    let mut bad_sig = sign(SPACE, 3, &bob);
    bad_sig.signature[0] ^= 1;
    let mut moved_created = sign(SPACE, 3, &bob);
    moved_created.created += 1;
    for (why, key) in [
        ("a bad signature", bad_sig),
        ("a changed time", moved_created),
        ("signed for another hub", sign(b"space-two", 3, &bob)),
        ("signed for another member id", sign(SPACE, 4, &bob)),
        ("signed by the host, not the pinned key", sign(SPACE, 3, &host)),
    ] {
        let (mut pins, mut book) = device(&host, &bob);
        assert_eq!(believed(&mut pins, &mut book, entry(3, bob.public_key(), Some(key))), None, "{why} was believed");
        assert!(book.box_key(3).is_none(), "{why} was kept");
    }

    // Signed by Bob's pinned key for this hub and his id: believed, and kept through the wire.
    let (mut pins, mut book) = device(&host, &bob);
    let good = sign(SPACE, 3, &bob);
    let wire = RosterUpdate::decode_body(&delta(vec![entry(3, bob.public_key(), Some(good.clone()))]).encode_body()).unwrap();
    assert_eq!(wire.entries[0].box_key.as_ref(), Some(&good));
    assert_eq!(believed(&mut pins, &mut book, wire.entries[0].clone()), Some(bk.public.clone()));
    // The message a device announces it with decodes to the same key.
    match protocol::decode_app_payload(&protocol::encode_app_box_key(&good)).unwrap() {
        AppPayload::BoxKey(k) => assert!(k == good && k.verify(SPACE, 3, bob.public_key())),
        other => panic!("{other:?}"),
    }
    // A bad one later does not replace it.
    let other = BoxKey::generate().unwrap();
    let forged = SignedBoxKey::sign(SPACE, 3, &other.public, 1, |b| host.sign(b)).unwrap();
    assert_eq!(believed(&mut pins, &mut book, entry(3, bob.public_key(), Some(forged))), Some(bk.public.clone()));
}

#[test]
fn a_member_whose_key_the_host_changed_is_never_sealed_to() {
    let host = DeviceIdentity::generate(true, "host").unwrap();
    let bob = DeviceIdentity::generate(false, "bob").unwrap();
    let bk = BoxKey::generate().unwrap();
    let good = SignedBoxKey::sign(SPACE, 3, &bk.public, 1, |b| bob.sign(b)).unwrap();
    let (mut pins, mut book) = device(&host, &bob);
    assert!(believed(&mut pins, &mut book, entry(3, bob.public_key(), Some(good.clone()))).is_some());
    assert!(!book.key_changed(3));

    // The host gives Bob's id a key of its own, with a box key that key signed.
    let mine = BoxKey::generate().unwrap();
    let swapped = SignedBoxKey::sign(SPACE, 3, &mine.public, 2, |b| host.sign(b)).unwrap();
    assert_eq!(believed(&mut pins, &mut book, entry(3, host.public_key(), Some(swapped))), None, "sealed to a refused entry");
    assert!(book.key_changed(3), "the member does not show as key changed");
    assert_eq!(book.get(3).unwrap().signature_key, bob.public_key(), "the pinned key stays");

    // Not even Bob's own, properly signed entry is sealed to again this session, nor after a full roster.
    assert_eq!(believed(&mut pins, &mut book, entry(3, bob.public_key(), Some(good.clone()))), None);
    let mut full = RosterUpdate { full: true, partial: false, entries: vec![entry(0, host.public_key(), None), entry(3, bob.public_key(), Some(good))] };
    assert!(pins.check(&mut full, SPACE).is_empty());
    book.apply(&full);
    assert!(book.key_changed(3) && book.sealable(3).is_none());
}

#[test]
fn a_name_or_avatar_the_host_changed_or_replayed_from_another_member_is_refused() {
    let alice = DeviceIdentity::generate(false, "alice").unwrap();
    let host = DeviceIdentity::generate(true, "host").unwrap();
    let png = freespeak_core::avatar::default_png("ABCD").unwrap();
    for unsigned in [protocol::encode_app_display_name("Alice").unwrap(), protocol::encode_app_avatar(&png).unwrap()] {
        let signed = protocol::sign_profile(unsigned.clone(), SPACE, 2, |b| alice.sign(b)).unwrap();
        let sig = |p: &[u8]| match protocol::decode_app_payload(p) {
            Ok(AppPayload::DisplayName { signature, .. } | AppPayload::Avatar { signature, .. }) => signature,
            other => panic!("{other:?}"),
        };
        let ok = |p: &[u8], sender: u32| protocol::profile_signed_by(SPACE, sender, p, &sig(p), alice.public_key());
        assert!(ok(&signed, 2), "alice's own was refused");
        assert!(protocol::decode_app_payload(&unsigned).is_err(), "an unsigned one was read");

        // The host changes a byte of the body and keeps alice's signature.
        let mut changed = signed.clone();
        changed[20] ^= 1;
        assert!(protocol::decode_app_payload(&changed).is_err() || !ok(&changed, 2), "a changed body passed");
        // The host relays alice's as someone else's, or as hers in another hub.
        assert!(!ok(&signed, 3), "a replay from another member passed");
        assert!(!protocol::profile_signed_by(b"space-two", 2, &signed, &sig(&signed), alice.public_key()));
        // The host signs one of its own in alice's name.
        let forged = protocol::sign_profile(unsigned, SPACE, 2, |b| host.sign(b)).unwrap();
        assert!(!ok(&forged, 2), "the host's own signature passed as alice's");
    }
}

#[test]
fn the_safety_number_changes_when_a_box_key_changes() {
    let host = DeviceIdentity::generate(true, "host").unwrap();
    let bob = DeviceIdentity::generate(false, "bob").unwrap();
    let (mut pins, mut book) = device(&host, &bob);
    let without = book.safety_number(SPACE).unwrap();
    let mut numbers = vec![without];
    for created in [1, 2] {
        let bk = BoxKey::generate().unwrap();
        let k = SignedBoxKey::sign(SPACE, 3, &bk.public, created, |b| bob.sign(b)).unwrap();
        believed(&mut pins, &mut book, entry(3, bob.public_key(), Some(k))).unwrap();
        let n = book.safety_number(SPACE).unwrap();
        assert!(!numbers.contains(&n), "a new box key left the safety number as it was");
        numbers.push(n);
    }
}

/// Over a real host: each device announces its box key at sign-in, the host
/// serves it to everyone, and every device ends up with the same safety number.
#[test]
fn box_keys_reach_everyone_and_the_safety_numbers_agree() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("freespeak-e2e-keys-{nanos}"));
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    let token = host.issue_invite(3600, 8).unwrap().to_string_token();
    for who in ["alice", "bob"] {
        client::join(root.join(who), &token, Some(who.into())).unwrap();
    }
    let (alice, _) = client::chat(root.join("alice")).unwrap();
    let (bob, _) = client::chat(root.join("bob")).unwrap();
    // What everyone should end up with: each device's own box key, as kept in its folder.
    let h = host.snapshot().unwrap();
    let boxes: Vec<Vec<u8>> = ["host", "alice", "bob"].iter().map(|d| BoxKey::load_or_create(&root.join(d).join("box-key.bin")).unwrap().0.public).collect();
    let leaf_of = |d: usize| [h.leaf, alice.snapshot().unwrap().leaf, bob.snapshot().unwrap().leaf][d];
    let keys: Vec<(u32, Vec<u8>, &[u8])> = (0..3).map(|d| (leaf_of(d), h.members.iter().find(|m| m.leaf == leaf_of(d)).unwrap().signature_key.clone(), boxes[d].as_slice())).collect();
    let keys: Vec<(u32, &[u8], &[u8])> = keys.iter().map(|(id, k, b)| (*id, k.as_slice(), *b)).collect();
    let number = freespeak_core::safety_number(&h.group_id, &keys).unwrap();
    let start = Instant::now();
    loop {
        let (a, b, h) = (alice.snapshot().unwrap(), bob.snapshot().unwrap(), host.snapshot().unwrap());
        if [&a.safety_number, &b.safety_number, &h.safety_number].iter().all(|n| **n == number) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "the safety numbers never covered everyone's box key");
        std::thread::sleep(Duration::from_millis(50));
    }
    alice.shutdown();
    bob.shutdown();
    host.shutdown();

    // The host kept them: after a restart, everyone signs in to the same number.
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    assert_eq!(host.snapshot().unwrap().safety_number, number, "the host lost its members' box keys");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
