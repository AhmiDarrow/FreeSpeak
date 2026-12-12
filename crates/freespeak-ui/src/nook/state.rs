use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Memory {
    pub toys: [u32; 3],
    pub last: u64,
    pub nap: bool,
    pub note: String,
    pub snacks: u32,
    pub games: u32,
    pub fed_at: u64,
    pub exertion: u8,
    pub repertoire: super::tricks::Repertoire,
    pub outing: Option<super::outings::Outing>,
    pub postcards: Vec<super::outings::Card>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pose {
    Idle,
    Play,
    Sleep,
}

impl Memory {
    pub fn fatigue(&self, time: u64) -> u8 {
        let recovered = time.saturating_sub(self.last) / if self.nap { 30 } else { 120 };
        self.exertion.saturating_sub(recovered.min(100) as u8)
    }

    pub fn play(&mut self, time: u64) {
        self.exertion = self.fatigue(time).saturating_add(9).min(100);
        self.last = time;
        self.nap = false;
    }

    /// How the companion feels, in English: show it through `t`.
    pub fn mood(&self, time: u64) -> &'static str {
        if self.nap && time.saturating_sub(self.last) < 1800 {
            crate::tk!("Napping")
        } else if self.fatigue(time) > 65 {
            crate::tk!("Ready for a rest")
        } else if self.fed_at > 0 && time.saturating_sub(self.fed_at) < 900 {
            crate::tk!("Well fed")
        } else if self.rounds() >= 3 {
            crate::tk!("At home with you")
        } else {
            crate::tk!("Curious")
        }
    }

    pub fn pose(&self, time: u64, phase: u64) -> Pose {
        let age = time.saturating_sub(self.last);
        if self.nap && age < 1800 {
            return Pose::Sleep;
        }
        if self.last > 0 && age < 12 {
            return Pose::Play;
        }
        // A resident left to itself plays, watches its habitat and takes short naps.
        match (time / 10 + phase) % 60 {
            0..=6 => Pose::Sleep,
            18..=19 | 42..=44 => Pose::Play,
            _ => Pose::Idle,
        }
    }

    pub fn favorite(&self) -> Option<usize> {
        (0..3)
            .filter(|&i| self.toys[i] > 0)
            .max_by_key(|&i| (self.toys[i], 3 - i))
    }

    pub fn rounds(&self) -> u64 {
        self.toys.iter().map(|&n| u64::from(n)).sum()
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Book {
    pub memories: BTreeMap<String, Memory>,
    pub custom: BTreeMap<String, super::adopt::Custom>,
    pub pinned: Option<String>,
    pub theme_pets: BTreeMap<String, String>,
    pub guest: Option<String>,
    pub decor: usize,
    pub hidden_hub_mascots: std::collections::BTreeSet<[u8; 16]>,
}

impl Book {
    pub fn read(root: &Path) -> Result<Self, String> {
        match fs::read(root.join("nook.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| crate::tf!("Could not read the Nook journal: {}", e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn write(&self, root: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        freespeak_core::storage::atomic_write(&root.join("nook.json"), &bytes)
            .map_err(|e| e.to_string())
    }

    /// The mascot shown in `theme`, or "" for none: a built-in theme without its own
    /// resident (Clean) has no mascot until the person picks one.
    pub fn companion(&self, theme: &str) -> String {
        self.pinned
            .as_ref()
            .or_else(|| self.theme_pets.get(theme))
            .cloned()
            .unwrap_or_else(|| {
                let residents = &super::catalog::RESIDENTS;
                match residents.iter().find(|r| r.theme == theme) {
                    Some(r) => r.id.into(),
                    None if crate::themes::find(theme).is_some() => String::new(),
                    None => residents[0].id.into(),
                }
            })
    }
}

pub(super) fn custom_file(root: &Path, id: &str) -> Option<PathBuf> {
    (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| root.join("nook").join(id))
}
