use super::*;
use image::{codecs::webp::WebPDecoder, AnimationDecoder};
use std::io::Cursor;

#[test]
fn every_bundled_theme_has_three_distinct_looping_animations() {
    // Clean ships without a mascot; the person can still pick one for it.
    assert_eq!(Book::default().companion(crate::themes::clean::ID), "");
    let mut book = Book::default();
    book.theme_pets.insert(crate::themes::clean::ID.into(), "echo".into());
    assert_eq!(book.companion(crate::themes::clean::ID), "echo");
    assert_eq!(RESIDENTS.len(), crate::themes::all().len() - 1);
    for theme in crate::themes::all().iter().filter(|t| t.id != crate::themes::clean::ID) {
        let r = RESIDENTS.iter().find(|r| r.theme == theme.id).unwrap();
        assert_eq!(Book::default().companion(theme.id), r.id);
        for clip in r.clips {
            let mut frames = WebPDecoder::new(Cursor::new(clip)).unwrap().into_frames();
            let first = frames.next().unwrap().unwrap().into_buffer();
            let second = frames.next().unwrap().unwrap().into_buffer();
            assert_eq!(first.dimensions(), (320, 320));
            assert_ne!(first, second, "{} has motion", r.name);
            // WebP combines adjacent identical pixel-art frames into one longer frame.
            let count = frames.try_fold(2, |count, frame| frame.map(|_| count + 1)).unwrap();
            assert!((15..=16).contains(&count), "{}: {count}", r.name);
        }
        assert_ne!(r.clips[0], r.clips[1]);
        assert_ne!(r.clips[1], r.clips[2]);
    }
}

#[test]
fn play_rest_and_preferences_survive_reopening() {
    let mut m = Memory::default();
    for _ in 0..10 {
        m.play(100);
    }
    assert_eq!(m.mood(105), "Ready for a rest");
    m.nap = true;
    assert_eq!(m.pose(101, 0), Pose::Sleep);
    assert!(m.fatigue(100 + 1800) < m.fatigue(100));
    assert_ne!(m.mood(1901), "Napping");
    m.toys = [1, 4, 3];
    let copy: Memory = serde_json::from_slice(&serde_json::to_vec(&m).unwrap()).unwrap();
    assert_eq!(copy.favorite(), Some(1));
}

#[test]
fn adopt_animated_art_vector_pack_and_pixel_sheet() {
    let dir = std::env::temp_dir().join(format!("fs-nook-adopt-{}", std::process::id()));
    let root = dir.join("home");
    std::fs::create_dir_all(dir.join("art")).unwrap();
    let animated = dir.join("otter.webp");
    std::fs::write(&animated, RESIDENTS[11].clips[0]).unwrap();
    let (id, pet) = adopt::import(&root, &animated).unwrap();
    assert_eq!(
        std::fs::read(state::custom_file(&root, &pet.clips[1]).unwrap()).unwrap(),
        RESIDENTS[11].clips[0]
    );
    let mut book = Book::default();
    book.custom.insert(id.clone(), pet);
    book.pinned = Some(id.clone());
    book.write(&root).unwrap();
    assert_eq!(Book::read(&root).unwrap().companion("arcade"), id);
    let vector = dir.join("pebble.fsa");
    std::fs::write(&vector, "sticker pebble\n fill #ffaa33\n circle 32 34 22\n").unwrap();
    let manifest = dir.join("pebble.nook");
    std::fs::write(
        &manifest,
        r#"{"name":"Pebble","habitat":"Cove","idle":"pebble.fsa","play":"otter.webp","backdrop":"pebble.fsa","discoveries":["The tide left a green marble."]}"#,
    )
    .unwrap();
    let (_, pet) = adopt::import(&root, &manifest).unwrap();
    assert_eq!(pet.backdrop.as_ref(), Some(&pet.clips[0]));
    assert_eq!(pet.discoveries, ["The tide left a green marble."]);
    assert_eq!(pet.clips[0], pet.clips[2]);
    assert_ne!(pet.clips[0], pet.clips[1]);
    std::fs::write(
        &manifest,
        r#"{"name":"Pebble","habitat":"Cove","idle":"../outside.webp"}"#,
    )
    .unwrap();
    assert!(adopt::import(&root, &manifest).is_err());
    let file = dir.join("tiny.sheet");
    let png = freespeak_core::avatar::encode_png(&[255, 0, 0, 255, 0, 255, 0, 255], 2, 1).unwrap();
    std::fs::write(dir.join("art/tiny.png"), png).unwrap();
    std::fs::write(
        &file,
        "image = art/tiny.png\ncell = 1x1\nstate idle = 0,1 @ 5",
    )
    .unwrap();
    let (_, pet) = adopt::import(&root, &file).unwrap();
    let bytes = std::fs::read(state::custom_file(&root, &pet.clips[0]).unwrap()).unwrap();
    let frames = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
        .unwrap()
        .into_frames()
        .count();
    assert_eq!(frames, 2);
    std::fs::remove_dir_all(dir).unwrap();
}
