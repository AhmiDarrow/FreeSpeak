//! The fonts FreeSpeak shows text in: the ones it ships (as the egui window did), a person's
//! own from the `fonts` folder of the data directory (Settings → Appearance → Fonts), and the
//! font a language file brings for its script. Settings keep a shipped font by its key
//! (`Inter`) and a person's by its file name (`Lexend-Regular.ttf`), as before.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use remedy_ui::text::FontFile;
use remedy_ui::{AppConfig, Ui};

macro_rules! font_file {
    ($name:literal) => {
        include_bytes!(concat!("../../../third_party/fonts/", $name)) as &'static [u8]
    };
}

/// The fonts FreeSpeak ships: (settings key, regular, bold).
pub const SHIPPED: &[(&str, &[u8], &[u8])] = &[
    ("RemedySans", font_file!("RemedySans-Regular.ttf"), font_file!("RemedySans-Bold.ttf")),
    ("AhmiPrint", font_file!("AhmiPrint-Regular.ttf"), font_file!("AhmiPrint-Bold.ttf")),
    ("AhmiPixel", font_file!("AhmiPixel-Regular.ttf"), font_file!("AhmiPixel-Bold.ttf")),
    ("Inter", font_file!("Inter-Regular.ttf"), font_file!("Inter-Bold.ttf")),
    ("AtkinsonHyperlegible", font_file!("AtkinsonHyperlegible-Regular.ttf"), font_file!("AtkinsonHyperlegible-Bold.ttf")),
    ("OpenDyslexic", font_file!("OpenDyslexic-Regular.otf"), font_file!("OpenDyslexic-Bold.otf")),
    ("JetBrainsMono", font_file!("JetBrainsMono-Regular.ttf"), font_file!("JetBrainsMono-Bold.ttf")),
];

/// A font file a person added is read only up to this size; a larger one is left out.
const USER_FONT_MAX: u64 = 32 * 1024 * 1024;

thread_local! {
    /// Family names by font: a shipped font's key, a person's file name, or `lang:<code>`.
    static FAMILIES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// The default interface font: Remedy Sans UI, which RemedyUI itself carries
/// (`remedy-ui-fonts`), with its Light to Bold faces.
pub const DEFAULT_UI: (&str, &str) = ("RemedySansUI", "Remedy Sans UI");

/// `config` with every shipped font added, each family known by its key.
pub fn ship(mut config: AppConfig) -> AppConfig {
    FAMILIES.with(|m| m.borrow_mut().insert(DEFAULT_UI.0.to_owned(), DEFAULT_UI.1.to_owned()));
    for (key, regular, bold) in SHIPPED {
        for (i, bytes) in [*regular, *bold].into_iter().enumerate() {
            if let Ok(file) = FontFile::new(bytes) {
                if i == 0 {
                    if let Some(f) = file.families().first() {
                        FAMILIES.with(|m| m.borrow_mut().insert((*key).to_owned(), f.clone()));
                    }
                }
                config = config.font(file);
            }
        }
    }
    config
}

/// The family of a font the settings name (a shipped key or a file in `fonts`), once it is
/// known; `None` for "from the skin" or one not loaded (yet).
pub fn family_of(choice: &str) -> Option<String> {
    if choice.trim().is_empty() {
        return None;
    }
    FAMILIES.with(|m| m.borrow().get(choice).cloned())
}

/// The family of the language font in use, once loaded.
pub fn language_family() -> Option<String> {
    FAMILIES.with(|m| m.borrow().get("lang").cloned())
}

/// Loads into `ui` what the settings and the language ask for and are not loaded yet: the
/// person's chosen files (with the `-Bold` file beside one) and the language's font. True
/// when something new was added, so the theme should be made again.
pub fn load(ui: &Ui, data_dir: &Path, ui_font: &str, mono_font: &str) -> bool {
    let mut added = false;
    for choice in [ui_font, mono_font] {
        if choice.trim().is_empty() || family_of(choice).is_some() {
            continue;
        }
        let dir = data_dir.join("fonts");
        let path = dir.join(choice);
        // Only a plain file name inside the fonts folder.
        if Path::new(choice).file_name().and_then(|n| n.to_str()) != Some(choice) {
            continue;
        }
        let Some(bytes) = read_small(&path) else { continue };
        let Ok(names) = ui.add_font(bytes) else { continue };
        if let Some(f) = names.first() {
            FAMILIES.with(|m| m.borrow_mut().insert(choice.to_owned(), f.clone()));
            added = true;
        }
        if let Some((stem, ext)) = choice.rsplit_once('.') {
            let base = stem.strip_suffix("-Regular").unwrap_or(stem);
            if let Some(bold) = read_small(&dir.join(format!("{base}-Bold.{ext}"))) {
                let _ = ui.add_font(bold);
            }
        }
    }
    if let Some(bytes) = crate::lang::font() {
        let key = format!("lang:{:p}", bytes.as_ptr());
        if FAMILIES.with(|m| !m.borrow().contains_key(&key)) {
            if let Ok(names) = ui.add_font(bytes.to_vec()) {
                FAMILIES.with(|m| {
                    let mut m = m.borrow_mut();
                    m.insert(key, String::new());
                    if let Some(f) = names.first() {
                        m.insert("lang".to_owned(), f.clone());
                    }
                });
                added = true;
            }
        }
    }
    added
}

fn read_small(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > USER_FONT_MAX {
        return None;
    }
    std::fs::read(path).ok()
}

/// The theme's families with the person's choice first and the language's font as a
/// fallback for its script.
pub fn apply(theme: &mut remedy_ui::style::Theme, ui_font: &str, mono_font: &str) {
    if let Some(f) = family_of(ui_font) {
        theme.font_families.retain(|x| *x != f);
        theme.font_families.insert(0, f);
    }
    if let Some(f) = family_of(mono_font) {
        theme.mono_families.retain(|x| *x != f);
        theme.mono_families.insert(0, f);
    }
    if let Some(f) = language_family() {
        if !theme.font_families.contains(&f) {
            let at = theme.font_families.len().min(1);
            theme.font_families.insert(at, f);
        }
    }
}
