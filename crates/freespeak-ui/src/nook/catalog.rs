//! The residents shipped with the thirteen bundled themes.
//! Their words are English keys: show them through `t`.
use crate::tk;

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
    ($theme:literal, $id:literal, $name:literal, $habitat:expr, $game:expr, $toys:expr, $response:expr, $gift:expr, $character:expr, $stride:literal, $pace:literal, $linger:literal, $turn:literal) => {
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
        tk!("Windowsill"),
        tk!("Tap a rhythm"),
        [tk!("Soft tap"), tk!("Double tap"), tk!("Long beat")],
        tk!("Echo answers with one paw, then adds a beat of its own."),
        tk!("a paw-print score"),
        tk!("Echo listens for a second beat. Its ears prick up before its tail swings around."), 34.0, 1.01, 1.3, 0.48
    ),
    resident!(
        "treehouse",
        "parcel",
        "Parcel",
        tk!("Canopy mailbox"),
        tk!("Fold a paper plane"),
        [tk!("Glider"), tk!("Dart"), tk!("Looping wing")],
        tk!("Parcel sails back with a pressed leaf folded into the wing."),
        tk!("a copper beech leaf"),
        tk!("Parcel is always on an errand. It banks its wings into a turn and lets the mailbag catch up."), 68.0, 1.18, 0.72, 0.57
    ),
    resident!(
        "harbor",
        "wick",
        "Wick",
        tk!("Lantern pier"),
        tk!("Ring the fog bell"),
        [tk!("One clear note"), tk!("Two short rings"), tk!("Slow peal")],
        tk!("Wick follows the sound through the mist and nudges your hand."),
        tk!("a brass bell charm"),
        tk!("Wick is a careful lookout. Even when it hurries, its lantern swings a beat behind its feet."), 26.0, 0.92, 1.48, 0.64
    ),
    resident!(
        "notebook",
        "smudge",
        "Smudge",
        tk!("Notebook margin"),
        tk!("Start a doodle"),
        [tk!("Loop"), tk!("Zigzag"), tk!("Spiral")],
        tk!("Smudge adds a pair of legs and proudly signs the page with a splat."),
        tk!("a signed ink doodle"),
        tk!("Smudge follows the pen nib wherever it leads. A turn starts with a flourish and ends with a little splat."), 30.0, 1.05, 0.88, 0.44
    ),
    resident!(
        "studio",
        "fader",
        "Fader",
        tk!("Mixing desk"),
        tk!("Make a beat"),
        [tk!("Kick"), tk!("Snare"), tk!("Hi-hat")],
        tk!("Fader steps across the pads and holds the last note with a paw."),
        tk!("a marked-up set list"),
        tk!("Fader keeps its own slow tempo. One paw marks the beat while its tail counts the turn."), 29.0, 0.87, 1.22, 0.62
    ),
    resident!(
        "arcade",
        "bonus",
        "Bonus",
        tk!("Cabinet floor"),
        tk!("Bank a token"),
        [tk!("Left bumper"), tk!("Ramp"), tk!("Side rail")],
        tk!("Bonus catches the token and shuffles sideways for an encore."),
        tk!("a golden prize ticket"),
        tk!("Bonus likes an audience. It scuttles sideways, raises the token, then shuffles off again."), 20.0, 1.35, 0.74, 0.39
    ),
    resident!(
        "metro",
        "stub",
        "Stub",
        tk!("Station platform"),
        tk!("Ride the line"),
        [tk!("Market Square"), tk!("Museum"), tk!("Terminus")],
        tk!("Stub returns with a fresh station stamp under one wing."),
        tk!("a punched day pass"),
        tk!("Stub runs to a timetable. It takes clipped steps and tips its folded wing at each change of direction."), 23.0, 1.16, 0.8, 0.4
    ),
    resident!(
        "terrarium",
        "dewey",
        "Dewey",
        tk!("Fern jar"),
        tk!("Mist the glass"),
        [tk!("High leaf"), tk!("Glass wall"), tk!("Moss bed")],
        tk!("Dewey stretches up and joins the droplets into a winding trail."),
        tk!("a tiny fern cutting"),
        tk!("Dewey investigates one patch at a time. Its feelers scout the turn before its shell follows."), 47.0, 0.71, 1.72, 0.98
    ),
    resident!(
        "constellation",
        "lyra",
        "Lyra",
        tk!("Star meadow"),
        tk!("Place a star"),
        [tk!("Horizon"), tk!("Crescent"), tk!("Zenith")],
        tk!("Lyra leaps through the new star and leaves a silver arc behind."),
        tk!("a pocket star chart"),
        tk!("Lyra chases gaps between the stars. Its hind legs gather for a long bound and its ears trail the landing."), 59.0, 1.21, 0.85, 0.54
    ),
    resident!(
        "radio",
        "hertz",
        "Hertz",
        tk!("Tuning bench"),
        tk!("Find a station"),
        [tk!("Shortwave"), tk!("Night jazz"), tk!("Weather band")],
        tk!("Hertz opens both wings as the dial settles on a clear signal."),
        tk!("a station call card"),
        tk!("Hertz listens between signals. It hangs in the air, then banks on a sweep of its antennae and wings."), 43.0, 0.98, 1.61, 0.76
    ),
    resident!(
        "campfire",
        "cinder",
        "Cinder",
        tk!("Ember ring"),
        tk!("Toast a marshmallow"),
        [tk!("Just warm"), tk!("Golden"), tk!("Charred edge")],
        tk!("Cinder inspects both sticks and hands you the better marshmallow."),
        tk!("a forked toasting stick"),
        tk!("Cinder guards the toast. Its feet hurry around a corner while its tail and toasting stick swing wide."), 24.0, 1.12, 1.36, 0.59
    ),
    resident!(
        "river",
        "riffle",
        "Riffle",
        tk!("Reed bed"),
        tk!("Skip a stone"),
        [tk!("Green pebble"), tk!("Flat slate"), tk!("Milky quartz")],
        tk!("Riffle dives after the last ripple and surfaces clutching a pebble."),
        tk!("a river-smoothed stone"),
        tk!("Riffle keeps its favourite pebble close. It paddles in long strokes and rolls through the turn."), 52.0, 1.08, 1.03, 0.7
    ),
    resident!(
        "tabletop",
        "purl",
        "Purl",
        tk!("Quest table"),
        tk!("Choose a quest"),
        [tk!("Cross the bridge"), tk!("Search the pantry"), tk!("Climb the keep")],
        tk!("Purl rolls the die and marches forward with the button shield raised."),
        tk!("a stitched quest badge"),
        tk!("Purl treats every crossing as a quest. It marches shield first and brings its sword around last."), 27.0, 1.04, 1.14, 0.52
    ),
];
