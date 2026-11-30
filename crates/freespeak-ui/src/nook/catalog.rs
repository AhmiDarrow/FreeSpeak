//! The residents shipped with the thirteen bundled themes.

pub(super) struct Resident {
    pub stride: f32,
    pub pace: f32,
    pub linger: f32,
    pub turn_secs: f32,
    pub character: &'static str,
    pub motion: &'static [u8],
    pub theme: &'static str,
    pub id: &'static str,
    pub name: &'static str,
    pub habitat: &'static str,
    pub game: &'static str,
    pub toys: [&'static str; 3],
    pub response: &'static str,
    pub gift: &'static str,
    pub backdrop: &'static [u8],
    pub thumb: &'static [u8],
    pub shared: std::sync::OnceLock<[std::sync::Arc<[u8]>; 3]>,
    pub clips: [&'static [u8]; 3],
}

macro_rules! resident {
    ($theme:literal, $id:literal, $name:literal, $habitat:literal, $game:literal, $toys:expr, $response:literal, $gift:literal, $character:literal, $stride:literal, $pace:literal, $linger:literal, $turn:literal) => {
        Resident {
            theme: $theme,
            character: $character,
            stride: $stride,
            pace: $pace,
            linger: $linger,
            turn_secs: $turn,
            motion: include_bytes!(concat!("../../assets/nook/", $id, "-motion.webp")),
            id: $id,
            name: $name,
            habitat: $habitat,
            game: $game,
            toys: $toys,
            response: $response,
            gift: $gift,
            backdrop: include_bytes!(concat!("../../assets/nook/", $id, "-habitat.webp")),
            thumb: include_bytes!(concat!("../../assets/nook/", $id, "-thumb.webp")),
            shared: std::sync::OnceLock::new(),
            clips: [
                include_bytes!(concat!("../../assets/nook/", $id, "-idle.webp")),
                include_bytes!(concat!("../../assets/nook/", $id, "-play.webp")),
                include_bytes!(concat!("../../assets/nook/", $id, "-sleep.webp")),
            ],
        }
    };
}

pub(super) static RESIDENTS: [Resident; 13] = [
    resident!(
        "traditional",
        "echo",
        "Echo",
        "Windowsill",
        "Tap a rhythm",
        ["Soft tap", "Double tap", "Long beat"],
        "Echo answers with one paw, then adds a beat of its own.",
        "a paw-print score",
        "Echo listens for a second beat. Its ears prick up before its tail swings around.", 34.0, 1.01, 1.3, 0.48
    ),
    resident!(
        "treehouse",
        "parcel",
        "Parcel",
        "Canopy mailbox",
        "Fold a paper plane",
        ["Glider", "Dart", "Looping wing"],
        "Parcel sails back with a pressed leaf folded into the wing.",
        "a copper beech leaf",
        "Parcel is always on an errand. It banks its wings into a turn and lets the mailbag catch up.", 68.0, 1.18, 0.72, 0.57
    ),
    resident!(
        "harbor",
        "wick",
        "Wick",
        "Lantern pier",
        "Ring the fog bell",
        ["One clear note", "Two short rings", "Slow peal"],
        "Wick follows the sound through the mist and nudges your hand.",
        "a brass bell charm",
        "Wick is a careful lookout. Even when it hurries, its lantern swings a beat behind its feet.", 26.0, 0.92, 1.48, 0.64
    ),
    resident!(
        "notebook",
        "smudge",
        "Smudge",
        "Notebook margin",
        "Start a doodle",
        ["Loop", "Zigzag", "Spiral"],
        "Smudge adds a pair of legs and proudly signs the page with a splat.",
        "a signed ink doodle",
        "Smudge follows the pen nib wherever it leads. A turn starts with a flourish and ends with a little splat.", 30.0, 1.05, 0.88, 0.44
    ),
    resident!(
        "studio",
        "fader",
        "Fader",
        "Mixing desk",
        "Make a beat",
        ["Kick", "Snare", "Hi-hat"],
        "Fader steps across the pads and holds the last note with a paw.",
        "a marked-up set list",
        "Fader keeps its own slow tempo. One paw marks the beat while its tail counts the turn.", 29.0, 0.87, 1.22, 0.62
    ),
    resident!(
        "arcade",
        "bonus",
        "Bonus",
        "Cabinet floor",
        "Bank a token",
        ["Left bumper", "Ramp", "Side rail"],
        "Bonus catches the token and shuffles sideways for an encore.",
        "a golden prize ticket",
        "Bonus likes an audience. It scuttles sideways, raises the token, then shuffles off again.", 20.0, 1.35, 0.74, 0.39
    ),
    resident!(
        "metro",
        "stub",
        "Stub",
        "Station platform",
        "Ride the line",
        ["Market Square", "Museum", "Terminus"],
        "Stub returns with a fresh station stamp under one wing.",
        "a punched day pass",
        "Stub runs to a timetable. It takes clipped steps and tips its folded wing at each change of direction.", 23.0, 1.16, 0.8, 0.4
    ),
    resident!(
        "terrarium",
        "dewey",
        "Dewey",
        "Fern jar",
        "Mist the glass",
        ["High leaf", "Glass wall", "Moss bed"],
        "Dewey stretches up and joins the droplets into a winding trail.",
        "a tiny fern cutting",
        "Dewey investigates one patch at a time. Its feelers scout the turn before its shell follows.", 47.0, 0.71, 1.72, 0.98
    ),
    resident!(
        "constellation",
        "lyra",
        "Lyra",
        "Star meadow",
        "Place a star",
        ["Horizon", "Crescent", "Zenith"],
        "Lyra leaps through the new star and leaves a silver arc behind.",
        "a pocket star chart",
        "Lyra chases gaps between the stars. Its hind legs gather for a long bound and its ears trail the landing.", 59.0, 1.21, 0.85, 0.54
    ),
    resident!(
        "radio",
        "hertz",
        "Hertz",
        "Tuning bench",
        "Find a station",
        ["Shortwave", "Night jazz", "Weather band"],
        "Hertz opens both wings as the dial settles on a clear signal.",
        "a station call card",
        "Hertz listens between signals. It hangs in the air, then banks on a sweep of its antennae and wings.", 43.0, 0.98, 1.61, 0.76
    ),
    resident!(
        "campfire",
        "cinder",
        "Cinder",
        "Ember ring",
        "Toast a marshmallow",
        ["Just warm", "Golden", "Charred edge"],
        "Cinder inspects both sticks and hands you the better marshmallow.",
        "a forked toasting stick",
        "Cinder guards the toast. Its feet hurry around a corner while its tail and toasting stick swing wide.", 24.0, 1.12, 1.36, 0.59
    ),
    resident!(
        "river",
        "riffle",
        "Riffle",
        "Reed bed",
        "Skip a stone",
        ["Green pebble", "Flat slate", "Milky quartz"],
        "Riffle dives after the last ripple and surfaces clutching a pebble.",
        "a river-smoothed stone",
        "Riffle keeps its favourite pebble close. It paddles in long strokes and rolls through the turn.", 52.0, 1.08, 1.03, 0.7
    ),
    resident!(
        "tabletop",
        "purl",
        "Purl",
        "Quest table",
        "Choose a quest",
        ["Cross the bridge", "Search the pantry", "Climb the keep"],
        "Purl rolls the die and marches forward with the button shield raised.",
        "a stitched quest badge",
        "Purl treats every crossing as a quest. It marches shield first and brings its sword around last.", 27.0, 1.04, 1.14, 0.52
    ),
];
