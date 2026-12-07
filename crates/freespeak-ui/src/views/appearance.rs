//! Settings, Appearance: interface size, skins (and the skin editor), fonts, how text is drawn,
//! and the ring. The settings are the ones the egui interface kept, in the same file.

use freespeak_core::skins::{self, Color as SkinColor};
use remedy_ui::host::FileDialog;
use remedy_ui::layout::Align;
use remedy_ui::reactive::{untrack, Effect, Signal};
use remedy_ui::style::StylePatch;
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};
use std::path::{Path, PathBuf};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::Model;
use crate::settings as s;
use crate::tf;

/// Every font that ships with FreeSpeak: the key the settings keep, and its name.
const SHIPPED_FONTS: &[(&str, &str)] = &[
    crate::fonts::DEFAULT_UI,
    ("RemedySans", "Remedy Sans"),
    ("AhmiPrint", "AhmiPrint"),
    ("AhmiPixel", "Ahmi Pixel"),
    ("Inter", "Inter"),
    ("AtkinsonHyperlegible", "Atkinson Hyperlegible"),
    ("OpenDyslexic", "OpenDyslexic"),
    ("JetBrainsMono", "JetBrains Mono"),
];

/// The `.ttf` and `.otf` files in a `fonts` folder, each with the name shown for it. A file
/// whose name ends in `-Bold` pairs with the `-Regular` one beside it and is not listed alone.
pub fn user_fonts(dir: &Path) -> Vec<(String, String)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<String> = read
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| {
            let lower = n.to_ascii_lowercase();
            lower.ends_with(".ttf") || lower.ends_with(".otf")
        })
        .collect();
    files.sort_by_key(|n| n.to_ascii_lowercase());
    let stem = |n: &str| {
        n.rsplit_once('.')
            .map_or(n.to_owned(), |(s, _)| s.to_owned())
    };
    let mut out = Vec::new();
    for f in &files {
        let st = stem(f);
        if let Some(base) = st.strip_suffix("-Bold") {
            if files
                .iter()
                .any(|g| stem(g) == format!("{base}-Regular") || stem(g) == base)
            {
                continue;
            }
        }
        let name = st.strip_suffix("-Regular").unwrap_or(&st).to_owned();
        out.push((f.clone(), name));
    }
    out
}

/// One font picker: "From the skin", the shipped fonts, then the user's own.
fn font_choice(ui: &Ui, fs: &Fs, label: &str, mono: bool) -> El {
    let dir = fs.with(|m| m.data_dir.join("fonts"));
    let get = move |s: &freespeak_core::settings::Settings| {
        if mono {
            s.mono_font.clone()
        } else {
            s.ui_font.clone()
        }
    };
    let mut options = vec![(t("From the skin").to_owned(), String::new())];
    // The built-in skins' text font, which "From the skin" gives them too, is named the default.
    options.extend(SHIPPED_FONTS.iter().map(|(k, n)| {
        let name = if !mono && *k == crate::fonts::DEFAULT_UI.0 {
            tf!("{} (default)", n)
        } else {
            (*n).to_owned()
        };
        (name, (*k).to_owned())
    }));
    options.extend(
        user_fonts(&dir)
            .into_iter()
            .map(|(file, name)| (name, file)),
    );
    // A name the folder no longer has still shows, as it is written.
    let current = fs.with(|m| get(&m.settings));
    if !options.iter().any(|(_, v)| *v == current) {
        options.push((current.clone(), current));
    }
    w::field(
        ui,
        label,
        s::choice(ui, fs, label, options, get, move |s, v| {
            if mono {
                s.mono_font = v
            } else {
                s.ui_font = v
            }
        }),
    )
}

/// A sRGB color of the skin as the engine's.
fn engine_color(c: &SkinColor) -> remedy_ui::core::Color {
    remedy_ui::core::Color::rgba8(c.r, c.g, c.b, c.a)
}

fn mix(a: &SkinColor, b: &SkinColor, t: f32) -> SkinColor {
    let f = |x: u8, y: u8| {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    SkinColor::rgb(f(a.r, b.r), f(a.g, b.g), f(a.b, b.b))
}

/// The color a skin token has when the skin leaves it out. `line` and `rail` are worked out
/// from the others; the editor shows what is in use.
fn fallback_color(skin: &skins::Skin, key: &str) -> SkinColor {
    let get = |k: &str, d: SkinColor| skin.color(k, d);
    let bg = get("bg", SkinColor::rgb(20, 20, 20));
    let card = get("card", bg.clone());
    let text = get("text", SkinColor::rgb(230, 230, 230));
    let light = u16::from(bg.r) + u16::from(bg.g) + u16::from(bg.b) > 3 * 140;
    match key {
        "line" => mix(&card, &text, if light { 0.18 } else { 0.14 }),
        "rail" => mix(
            &bg,
            &SkinColor::rgb(0, 0, 0),
            if light { 0.07 } else { 0.32 },
        ),
        _ => SkinColor::rgb(0, 0, 0),
    }
}

/// The colors of the skin being edited.
const COLOR_KEYS: [&str; 12] = [
    "bg", "panel", "card", "text", "muted", "accent", "danger", "warn", "ok", "speaking", "line",
    "rail",
];

fn color_row(ui: &Ui, fs: &Fs, key: &'static str) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let now = |m: &Model| m.skin.color(key, fallback_color(&m.skin, key));
    let f0 = fs.clone();
    let swatch = ui
        .el("swatch")
        .width(20.0)
        .height(20.0)
        .layout(|l| l.shrink = 0.0)
        .style(move || {
            rev.get();
            StylePatch::default()
                .background(engine_color(&f0.with(now)))
                .radius(3.0)
                .border(ui_line())
                .border_width(1.0)
        });
    let field = w::text_input(ui, key.to_owned()).placeholder("#RRGGBB");
    field.set_value(&fs.with(now).to_hex());
    let (f1, fld) = (fs.clone(), field.clone());
    let field = field.on_change(move || {
        if let Ok(c) = SkinColor::parse(&fld.value()) {
            f1.act(move |m| {
                m.skin.colors.insert(key.to_owned(), c);
            });
        }
    });
    let _ = field.el().width(unit * 28.0);
    // Another skin chosen, or the file reloaded: show its color, unless the box already says it.
    let (f2, fld) = (fs.clone(), field.clone());
    let _ = Effect::new(move || {
        rev.get();
        let cur = f2.with(now);
        untrack(|| {
            // Never under the person's hands: a half-typed color stays while the box has focus.
            if !fld.el().is_focused() && SkinColor::parse(&fld.value()).ok().as_ref() != Some(&cur)
            {
                fld.set_value(&cur.to_hex());
            }
        });
    });
    w::row(ui)
        .gap(unit * 2.0)
        .align(Align::Center)
        .width(unit * 54.0)
        .child(swatch)
        .child(
            w::text(ui, key.to_owned())
                .variant("small")
                .width(unit * 16.0)
                .layout(|l| l.shrink = 0.0),
        )
        .child(field.el())
}

/// A neutral edge for the swatches.
fn ui_line() -> remedy_ui::core::Color {
    remedy_ui::core::Color::rgba8(128, 128, 128, 160)
}

/// The skin editor: twelve colors, the ring's sizes, and where the skin goes.
fn editor(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let editing = s::live_text(ui, fs, |m| {
        tf!(
            "Editing “{}” — changes apply immediately in this window.",
            m.skin.name
        )
    })
    .variant("small");
    let colors = w::wrap(ui).fill_width().gap(unit * 2.0).semantics(
        remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group)
            .label(t("Editor / preview").to_owned()),
    );
    for key in COLOR_KEYS {
        let _ = colors.clone().child(color_row(ui, fs, key));
    }
    let mut ring = w::column(ui).fill_width().gap(unit * 2.0);
    for (key, label, fallback) in [
        ("height", t("Height"), 300u16),
        ("seat", t("Seat size"), 56),
        ("rounding", t("Seat rounding"), 16),
    ] {
        let Some((lo, hi)) = skins::ring_range(key) else {
            continue;
        };
        let sig = s::model_value(
            fs,
            move |m| f64::from(m.skin.ring(key, fallback)),
            move |m, v| {
                m.skin.ring.insert(key.to_owned(), v.round() as u16);
            },
        );
        ring = ring.child(s::value_slider(
            ui,
            label,
            sig,
            f64::from(lo),
            f64::from(hi),
            1.0,
            |v| format!("{v:.0}"),
        ));
    }
    let (f1, f2, f3) = (fs.clone(), fs.clone(), fs.clone());
    let save = w::button(ui, t("Save to skins folder"), move || {
        f1.act(Model::save_skin_to_folder)
    })
    .variant("quiet");
    let export = w::button(ui, t("Export…"), move || export_skin(&f2)).variant("quiet");
    let import = w::button(ui, t("Import…"), move || {
        crate::views::chat::open_file(
            &f3,
            t("Import skin"),
            vec![(t("Skin").to_owned(), vec!["fskin".to_owned()])],
            |f, p| f.act(move |m| m.import_skin(&p)),
        );
    })
    .variant("quiet");
    w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .child(editing)
        .child(colors)
        .child(ring)
        .child(
            w::wrap(ui)
                .gap(unit * 2.0)
                .child(save)
                .child(export)
                .child(import),
        )
}

/// Asks where to write the skin being edited, then writes it.
fn export_skin(fs: &Fs) {
    let mut d = FileDialog::default();
    d.title = t("Export skin").to_owned();
    d.save = true;
    d.file_name = Some(fs.with(|m| format!("{}.fskin", skin_file_stem(&m.skin.name))));
    d.filters = vec![(t("Skin").to_owned(), vec!["fskin".to_owned()])];
    crate::views::path_prompt::ask_path(
        fs,
        d,
        |f, p| {
            f.act(move |m| match skins::save_file(&p, &m.skin) {
                Ok(()) => m.status = Some(tf!("Exported {}", p.display())),
                Err(e) => m.error = Some(crate::lang::error(&e)),
            });
        },
        |_| {},
    );
}

/// A local skin ID that can be used as a single path component.
fn skin_file_stem(name: &str) -> String {
    let stem: String = name
        .trim()
        .chars()
        .take(60)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let stem = stem.trim_matches('-');
    if stem.is_empty() {
        "custom".to_owned()
    } else {
        stem.to_owned()
    }
}

fn is_builtin_skin(id: &str) -> bool {
    skins::builtin_ids()
        .iter()
        .any(|builtin| builtin.eq_ignore_ascii_case(id))
}

fn install_skin(
    dir: &Path,
    stem: &str,
    source: Option<&Path>,
    skin: &mut skins::Skin,
) -> freespeak_core::Result<(String, PathBuf)> {
    std::fs::create_dir_all(dir)?;
    let source = source.and_then(|path| path.canonicalize().ok());
    let stem = skin_file_stem(stem);
    // Windows device names are reserved even when given a file extension.
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|suffix| suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit())
        });
    let start = if reserved { 2 } else { 1 };

    for number in start.. {
        let id = if number == 1 {
            stem.clone()
        } else {
            format!("{stem}-{number}")
        };
        let path = dir.join(format!("{id}.fskin"));
        if is_builtin_skin(&id) {
            continue;
        }
        if let Ok(existing) = path.canonicalize() {
            if source.as_ref() == Some(&existing) {
                return Ok((id, path));
            }
            continue;
        }

        // Reserve a separate directory for each skin's sidecars before publishing the skin.
        // Different skins can use the same original filenames.
        let asset_folder = format!("{id}-assets");
        let asset_dir = dir.join(&asset_folder);
        match std::fs::create_dir(&asset_dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
        if path.symlink_metadata().is_ok() {
            let _ = std::fs::remove_dir(&asset_dir);
            continue;
        }

        let mut written = Vec::new();
        let result = (|| -> freespeak_core::Result<()> {
            for (index, (key, name)) in skin.asset_names.iter_mut().enumerate() {
                // The skin parser validates the asset extensions.
                let ext = Path::new(name)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or_default();
                let filename = format!("{index}.{ext}");
                *name = format!("{asset_folder}/{filename}");
                if let Some(bytes) = skin.assets.get(key) {
                    let asset_path = asset_dir.join(filename);
                    written.push(asset_path.clone());
                    freespeak_core::storage::atomic_write(&asset_path, bytes)?;
                }
            }
            skins::save_file(&path, skin)
        })();
        if result.is_err() && !path.exists() {
            for asset in written {
                let _ = std::fs::remove_file(asset);
            }
            let _ = std::fs::remove_dir(&asset_dir);
        } else if skin.asset_names.is_empty() {
            let _ = std::fs::remove_dir(&asset_dir);
        }
        result?;
        return Ok((id, path));
    }
    unreachable!("skin IDs use an increasing suffix")
}

impl Model {
    /// Writes the skin being edited into the skins folder and switches to it.
    pub fn save_skin_to_folder(&mut self) {
        let dir = freespeak_core::paths::DataDir::new(self.data_dir.clone()).skins();
        let id = &self.settings.skin;
        let path = dir.join(format!("{id}.fskin"));
        let mut skin = self.skin.clone();
        let saved = if !is_builtin_skin(id) && *id == skin_file_stem(id) && path.is_file() {
            skins::save_file(&path, &skin).map(|()| (id.clone(), path))
        } else {
            let name = skin.name.clone();
            install_skin(&dir, &name, None, &mut skin)
        };
        match saved {
            Ok((id, path)) => {
                self.set_installed_skin(id, path, skin);
                self.status = Some(t("Skin saved. Editing the file will reload it live.").into());
            }
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
    }

    /// Installs a skin and its local assets, then uses it.
    pub fn import_skin(&mut self, path: &Path) {
        let dir = freespeak_core::paths::DataDir::new(self.data_dir.clone()).skins();
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("custom");
        let imported = skins::load_file(path).and_then(|mut skin| {
            install_skin(&dir, stem, Some(path), &mut skin).map(|(id, path)| (id, path, skin))
        });
        match imported {
            Ok((id, path, skin)) => {
                self.set_installed_skin(id, path, skin);
                self.status = Some(t("Skin imported.").into());
            }
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
    }

    fn set_installed_skin(&mut self, id: String, path: PathBuf, skin: skins::Skin) {
        self.settings.skin = id;
        self.skin = skin;
        self.skin_watcher = Some(skins::SkinWatcher::new(path));
        self.persist();
    }
}

/// The Appearance tab.
pub fn tab(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let kinds = vec![
        (t("Like Windows").to_owned(), "auto".to_owned()),
        (t("Subpixel").to_owned(), "subpixel".to_owned()),
        (t("Grayscale").to_owned(), "grayscale".to_owned()),
    ];
    let fonts = w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .child(font_choice(ui, fs, t("Text"), false))
        .child(font_choice(ui, fs, t("Numbers and fingerprints"), true))
        .child(s::help(ui, t("To add your own, put .ttf or .otf files in the fonts folder of the data directory.")))
        .child(s::toggle_about(
            ui,
            fs,
            t("Sharp text"),
            t("Fits each letter to the screen's pixels, as Windows does, using the font's own hinting. Off draws letters exactly as designed, softer."),
            |s| s.sharp_text,
            |s, v| s.sharp_text = v,
        ))
        .child(w::field(ui, t("Text rendering"), s::segmented(ui, fs, t("Text rendering"), kinds, |s| s.text_rendering.clone(), |s, v| s.text_rendering = v)))
        .child(s::help(ui, t("Subpixel text uses the red, green and blue stripes of each pixel for three times the detail across, like ClearType. Like Windows follows your ClearType setting. Grayscale suits screens that are rotated or not striped.")));
    // The ring is shown unless hidden; the switch says it the other way round.
    let show_ring = s::setting(fs, |s| !s.ring_hidden, |s, v| s.ring_hidden = !v);
    let (settings, rooms, f1, f2, u) = (
        fs.revs.settings,
        fs.revs.rooms,
        fs.clone(),
        fs.clone(),
        ui.clone(),
    );
    let own_colors = remedy_ui::show(
        ui,
        move || {
            settings.get();
            rooms.get();
            f1.with(crate::themes::has_own_colors)
        },
        move || {
            s::toggle(
                &u,
                &f2,
                t("Use the theme's own colors"),
                |s| s.theme_colors,
                |s, v| s.theme_colors = v,
            )
        },
    )
    .el();
    let skin_part = w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .child(s::help(ui, t("Any colors work with any theme. Pick one here and it stays as you change themes.")))
        .child(own_colors)
        .child(s::help(ui, t("Skins are plain-text .fskin files. Nothing in a skin is executed. See docs/skins.md.")))
        .child(s::skin_tiles(ui, fs));
    let sec = |title: &str| s::section(ui, title);
    // Only Traditional's layout draws the ring, so its switch shows only there.
    let (settings, rooms, f1, u) = (fs.revs.settings, fs.revs.rooms, fs.clone(), ui.clone());
    let ring = remedy_ui::show(
        ui,
        move || {
            settings.get();
            rooms.get();
            f1.with(crate::themes::traditional_layout)
        },
        move || {
            s::section(&u, t("The ring"))
                .child(w::row(&u).fill_width().child(w::switch(
                    &u,
                    t("Show the ring of people while I am in a voice node"),
                    show_ring,
                )))
                .into()
        },
    )
    .el();
    let page = w::column(ui).fill_width().gap(unit * 6.0);
    // Open on arrival: the Theme button in every theme lands here.
    let theme = sec(t("Theme")).opened().child(theme_part(ui, fs));
    // A phone shows one theme to a row, screens of them: below those nobody finds the colors.
    let page = if cfg!(target_os = "android") {
        page.child(sec(t("Colors")).child(skin_part)).child(theme)
    } else {
        page.child(theme)
            .child(sec(t("Colors")).opened().child(skin_part))
    };
    page.child(sec(t("Animated backgrounds")).child(backgrounds_part(ui, fs)))
        .child(
            sec(t("Interface size"))
                .child(s::zoom_choice(ui, fs))
                .child(s::toggle(
                    ui,
                    fs,
                    t("Stronger contrast"),
                    |s| s.stronger_contrast,
                    |s, v| s.stronger_contrast = v,
                ))
                .child(s::toggle(
                    ui,
                    fs,
                    t("Reduce motion (hold animations on the first frame)"),
                    |s| s.reduced_motion,
                    |s, v| s.reduced_motion = v,
                )),
        )
        .child(s::toggle_about(
            ui,
            fs,
            t("Lightweight graphics"),
            t("Stops ambient motion and removes decorative gradients and shadows."),
            |s| s.lightweight_graphics,
            |s, v| s.lightweight_graphics = v,
        ))
        .child(
            sec(t("Panel layout"))
                .child(s::toggle(
                    ui,
                    fs,
                    t("Navigation rail on the right"),
                    |s| s.navigation_right,
                    |s, v| s.navigation_right = v,
                ))
                .child(s::toggle(
                    ui,
                    fs,
                    t("Node sidebar on the right"),
                    |s| s.nodes_right,
                    |s, v| s.nodes_right = v,
                ))
                .child(s::toggle(
                    ui,
                    fs,
                    t("Screen sharing panel on the left"),
                    |s| s.share_panel.dock == freespeak_core::settings::PanelDock::Left,
                    |s, v| {
                        s.share_panel.floating = false;
                        s.share_panel.dock = if v {
                            freespeak_core::settings::PanelDock::Left
                        } else {
                            freespeak_core::settings::PanelDock::Theme
                        };
                    },
                ))
                .child(s::slider_setting(
                    ui,
                    fs,
                    t("Docked chat width"),
                    (260.0, 640.0, 10.0),
                    |s| f64::from(s.chat_dock_width),
                    |s, v| s.chat_dock_width = v.round() as u16,
                    |v| format!("{v:.0} px"),
                ))
                .child(s::slider_setting(
                    ui,
                    fs,
                    t("Stacked chat height"),
                    (25.0, 60.0, 1.0),
                    |s| f64::from(s.chat_stack_percent),
                    |s, v| s.chat_stack_percent = v.round() as u8,
                    |v| format!("{v:.0}%"),
                ))
                .child(super::workspaces::settings(ui, fs)),
        )
        .child(sec(t("Fonts")).child(fonts))
        .child(ring)
        .child(sec(t("Editor / preview")).child(editor(ui, fs)))
}

/// The backdrop picker: the built-in effects, the person's own effect files (the profile's
/// `backdrops` folder), and Custom effect… to add one. Rebuilt when a file is added (the
/// drop-down's signals live in this bind's scope, so the bind must not re-run and leave the
/// old button in place: choosing a backdrop used to bump the settings rev, dispose those
/// signals, and leave the button unable to open its menu).
fn backdrop_picker(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::settings::PrismBackdrop as Pb;
    let unit = ui.theme().spacing.unit;
    let holder = w::column(ui).fill_width().gap(unit * 2.0);
    let (h2, u, f) = (holder.clone(), ui.clone(), fs.clone());
    // Bumped when a file is imported; choosing a backdrop does not bump it.
    let files_rev = Signal::new(0u64);
    let holder = holder.bind(move || {
        files_rev.get();
        untrack(|| {
            let (dir, chosen) = f.with(|m| {
                (freespeak_core::paths::DataDir::new(m.data_dir.clone()).backdrops(), m.settings.backdrop_custom.clone())
            });
            let mut files = crate::backdrop::files(&dir);
            if !chosen.is_empty() && !files.contains(&chosen) && freespeak_core::settings::valid_backdrop_file(&chosen) {
                files.push(chosen);
            }
            h2.clear();
            let mut options: Vec<(String, (Pb, String))> = vec![
                (t("None").to_owned(), (Pb::None, String::new())),
                (t("Aurora").to_owned(), (Pb::Aurora, String::new())),
                (t("Flames").to_owned(), (Pb::Flames, String::new())),
                (t("Nebula").to_owned(), (Pb::Nebula, String::new())),
                (t("Silk").to_owned(), (Pb::Silk, String::new())),
                (t("Clouds").to_owned(), (Pb::Clouds, String::new())),
                (t("Ocean").to_owned(), (Pb::Ocean, String::new())),
                (t("Starfield").to_owned(), (Pb::Starfield, String::new())),
                (t("Rain").to_owned(), (Pb::Rain, String::new())),
                (t("Lava").to_owned(), (Pb::Lava, String::new())),
                (t("Fireflies").to_owned(), (Pb::Fireflies, String::new())),
            ];
            for name in files {
                options.push((name.trim_end_matches(".rfx").to_owned(), (Pb::Custom, name)));
            }
            let picker = s::choice(
                &u,
                &f,
                t("Backdrop"),
                options,
                |s| (s.prism_backdrop, if s.prism_backdrop == Pb::Custom { s.backdrop_custom.clone() } else { String::new() }),
                |s, (b, name)| {
                    s.prism_backdrop = b;
                    if b == Pb::Custom {
                        s.backdrop_custom = name;
                    }
                },
            );
            let (f2, tick) = (f.clone(), files_rev);
            let add = w::button(&u, t("Custom effect…"), move || {
                crate::views::chat::open_file(&f2, t("Choose a backdrop effect"), vec![(t("Effect file").to_owned(), vec!["rfx".to_owned()])], move |f, p| {
                    let dir = f.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).backdrops());
                    match crate::backdrop::import(&dir, &p) {
                        Ok(name) => {
                            tick.update(|n| *n += 1);
                            f.act(move |m| {
                                m.change_settings(|s| {
                                    s.prism_backdrop = Pb::Custom;
                                    s.backdrop_custom = name;
                                })
                            });
                        }
                        Err(why) => crate::backdrop::report(&f, &format!("{}: {why}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
                    }
                });
            })
            .variant("quiet");
            let problem = w::column(&u).fill_width();
            let (p2, u2, f3) = (problem.clone(), u.clone(), f.clone());
            let problem = problem.bind(move || {
                let why = f3.backdrop_problem.get();
                untrack(|| {
                    p2.clear();
                    if !why.is_empty() {
                        let _ = p2.clone().child(w::text(&u2, why).variant("error"));
                    }
                });
            });
            let _ = h2
                .clone()
                .child(w::field(&u, t("Backdrop"), picker))
                .child(add)
                .child(problem)
                .child(s::help(&u, t("Add your own as an .rfx file: it is checked and run in a sandbox, and a copy is kept in the backdrops folder of your profile.")));
        });
    });
    holder
}

/// Settings → Appearance → Animated backgrounds: how much a theme's scene moves, and when it
/// slows down or holds still. Reduce motion (Settings → Chat) still holds everything still.
fn backgrounds_part(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::settings::AnimatedBackgrounds as Ab;
    let unit = ui.theme().spacing.unit;
    let modes = vec![
        (t("Full").to_owned(), Ab::Full),
        (t("Light").to_owned(), Ab::Light),
        (t("Still").to_owned(), Ab::Still),
    ];
    use freespeak_core::settings::BackdropQuality as Bq;
    let qualities = vec![
        (t("Auto").to_owned(), Bq::Auto),
        (t("High").to_owned(), Bq::High),
        (t("Low").to_owned(), Bq::Low),
        (t("Off").to_owned(), Bq::Off),
    ];
    w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .child(backdrop_picker(ui, fs))
        .child(w::field(ui, t("Backdrop quality"), s::segmented(ui, fs, t("Backdrop quality"), qualities, |s| s.backdrop_quality, |s, v| s.backdrop_quality = v)))
        .child(s::help(ui, t("A living picture behind the whole app, drawn by the graphics card at a fraction of the window's size and blended smoothly up to it. Auto picks High on a dedicated graphics card, a little less on a built-in one, Low on battery, and a still picture without a graphics card. It slows down while you are away. Off shows it as a picture.")))
        .child(w::field(ui, t("Animated backgrounds"), s::segmented(ui, fs, t("Animated backgrounds"), modes, |s| s.animated_backgrounds, |s, v| s.animated_backgrounds = v)))
        .child(s::help(ui, t("Full moves the scene smoothly. Light moves it less often, with fewer effects. Still shows it as a picture. Nothing moves while FreeSpeak is minimized or hidden, or when Reduce motion is on.")))
        .child(s::toggle_about(
            ui,
            fs,
            t("Slow down while FreeSpeak is in the background"),
            t("When another window has the focus, the scene moves at a few frames a second."),
            |s| s.backgrounds_slow_unfocused,
            |s, v| s.backgrounds_slow_unfocused = v,
        ))
        .child(s::toggle_about(
            ui,
            fs,
            t("Still on battery"),
            t("Holds the scene still while the computer runs on battery or saves power. Off, it only slows down then."),
            |s| s.backgrounds_still_on_battery,
            |s, v| s.backgrounds_still_on_battery = v,
        ))
}

/// Settings → Appearance → Theme: every built-in theme as a tile, the space's own theme
/// when there is one, and what to do with themes a space sends.
fn theme_part(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let rooms = fs.revs.rooms;
    let tiles = w::wrap(ui).gap(unit * 2.0).semantics(
        remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group)
            .label(t("Default theme").to_owned()),
    );
    for info in crate::themes::all() {
        let _ = tiles.clone().child(theme_tile(ui, fs, info));
    }
    let people_part = people_themes(ui, fs);
    // The hub theme and its policy.
    let f1 = fs.clone();
    let space = remedy_ui::reactive::Memo::new(move || {
        rev.get();
        rooms.get();
        f1.with(|m| {
            let r = crate::themes::current(m);
            let (_, policy) = crate::themes::space_of(m)?;
            let id = r.space_theme?;
            let name = crate::themes::find(&id)
                .map(|i| t(i.name).to_owned())
                .or_else(|| {
                    (!policy.theme_name.is_empty())
                        .then(|| tf!("{} by {}", policy.theme_name, policy.theme_author))
                })
                .unwrap_or(id);
            Some((name, policy.theme_policy, r.why))
        })
    });
    let notice = w::column(ui).fill_width().gap(unit * 2.0);
    let (u, children) = (ui.clone(), notice.clone());
    let space_part = notice.bind(move || {
        let detail = space.get();
        untrack(|| {
            children.clear();
            let Some((name, policy, why)) = detail else { return };
            if let crate::themes::Why::Fallback(reason) | crate::themes::Why::Blocked(reason) = why {
                let _ = children.clone().child(s::help(&u, &reason));
            }
            let text = if policy == freespeak_core::host_settings::ThemePolicy::Required {
                tf!("This hub's host requires the {} theme here. Your choice below applies everywhere else.", name)
            } else {
                tf!("This hub suggests the {} theme.", name)
            };
            let _ = children.clone().child(s::help(&u, &text));
        });
    });
    let downloads = vec![
        (t("Ask first").to_owned(), "ask".to_owned()),
        (t("Allow").to_owned(), "allow".to_owned()),
        (t("Never").to_owned(), "never".to_owned()),
    ];
    w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .child(s::help(ui, t("A theme is a whole way of presenting a hub: where the nodes are, how people and talk are shown, and how you reach the controls. Ctrl+Shift+T goes back to Traditional, except in a hub whose host requires its theme.")))
        .child(space_part)
        .child(personal_theme_picker(ui, fs))
        .child(w::heading(ui, 3, t("Default theme")))
        .child(tiles)
        .child(people_part)
        .child(w::field(ui, t("Themes a hub sends"), s::segmented(ui, fs, t("Themes a hub sends"), downloads, |s| s.downloaded_themes.clone(), |s, v| s.downloaded_themes = v)))
        .child(s::help(ui, t("Built-in themes are never downloaded. A theme sent by a hub runs in a sandbox and can never change what the safety number, invites or permission prompts say.")))
}

fn personal_theme_picker(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::settings::HubTheme;

    let (f, rev) = (fs.clone(), fs.revs);
    let choices = remedy_ui::reactive::Memo::new(move || {
        rev.screen.get();
        rev.rooms.get();
        rev.settings.get();
        f.with(|m| {
            let (hub, fp) = crate::themes::personal_theme_hub(m)?;
            let mut options = vec![
                (
                    t("Follow the hub or my default").to_owned(),
                    HubTheme::Follow,
                ),
                (
                    t("Use my own theme in this hub").to_owned(),
                    HubTheme::Default,
                ),
            ];
            options.extend(
                crate::themes::all()
                    .iter()
                    .map(|info| (t(info.name).to_owned(), HubTheme::Theme(info.id.to_owned()))),
            );
            options.extend(m.custom_themes.own().iter().map(|entry| {
                (
                    entry.pkg.manifest.name.clone(),
                    HubTheme::Theme(entry.id.to_owned()),
                )
            }));
            if let Some(choice @ HubTheme::Theme(id)) = m.settings.hub_themes.get(&hub) {
                if !options.iter().any(|(_, value)| value == choice) {
                    options.push((tf!("Unavailable theme: {}", id), choice.clone()));
                }
            }
            Some((hub, fp, options))
        })
    });
    let holder = w::column(ui).fill_width();
    let (out, u, f) = (holder.clone(), ui.clone(), fs.clone());
    holder.bind(move || {
        let choices = choices.get();
        untrack(|| {
            out.clear();
            let Some((hub, fp, choices)) = choices else {
                return;
            };
            let (names, values) = choices.into_iter().unzip();
            let index = s::index_value(
                &f,
                values,
                move |m| {
                    m.settings.hub_themes.get(&hub).cloned().unwrap_or_else(|| {
                        if m.settings.own_theme_in.contains(&fp) {
                            HubTheme::Default
                        } else {
                            HubTheme::Follow
                        }
                    })
                },
                move |m, choice| {
                    if crate::themes::personal_theme_hub(m).is_none_or(|(active, _)| active != hub)
                    {
                        return;
                    }
                    if let HubTheme::Theme(id) = &choice {
                        if crate::themes::find(id).is_none()
                            && !m.custom_themes.own().iter().any(|theme| theme.id == id)
                        {
                            return;
                        }
                        m.themes_set_aside.remove(id);
                        m.theme_strikes.remove(id);
                    }
                    m.change_settings(|settings| {
                        settings.hub_themes.insert(hub, choice);
                    });
                },
            );
            let label = t("Theme for this hub");
            let _ = out
                .clone()
                .child(w::field(&u, label, w::select(&u, label, names, index)));
        });
    })
}

/// Themes people made (docs/themes.md): the person's own, each marked as someone else's
/// with its author, version and hash; those that did not load, with where and why; Import and
/// the themes folder. Rebuilt when the folder changes.
fn people_themes(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let holder = w::column(ui).fill_width().gap(unit * 2.0);
    let (h2, u, f) = (holder.clone(), ui.clone(), fs.clone());
    let holder = holder.bind(move || {
        rev.get();
        untrack(|| {
            h2.clear();
            let (own, broken, folder) = f.with(|m| {
                (m.custom_themes.own(), m.custom_themes.broken.clone(), freespeak_core::paths::DataDir::new(m.data_dir.clone()).themes())
            });
            let tiles = w::wrap(&u).gap(unit * 2.0).semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("Themes people made").to_owned()));
            for e in own {
                let _ = tiles.clone().child(custom_tile(&u, &f, e));
            }
            let mut col = w::column(&u).fill_width().gap(unit * 2.0).child(w::heading(&u, 3, t("Themes people made"))).child(tiles);
            for (path, why) in broken {
                col = col.child(s::help(&u, &tf!("{} did not load: {}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), why)));
            }
            let (f1, f2) = (f.clone(), f.clone());
            let import = w::button(&u, t("Import…"), move || {
                crate::views::chat::open_file(&f1, t("Import theme"), vec![(t("Theme").to_owned(), vec!["fstheme".to_owned()])], |f, p| {
                    f.act(move |m| match crate::themes::custom::import(&m.data_dir, &p) {
                        Ok(id) => {
                            m.custom_themes = crate::themes::custom::Registry::scan(&m.data_dir);
                            m.status = Some(tf!("Imported the theme {}.", id.trim_start_matches("custom:")));
                        }
                        Err(e) => m.error = Some(e),
                    })
                });
            })
            .variant("quiet");
            let open = w::button(&u, t("Open the themes folder"), move || {
                f2.act(|m| {
                    let folder = freespeak_core::paths::DataDir::new(m.data_dir.clone()).themes();
                    let _ = std::fs::create_dir_all(&folder);
                    m.status = Some(tf!("Your themes live in {}. Saving a file there shows the change.", folder.display()));
                });
            })
            .variant("quiet");
            col = col
                .child(w::wrap(&u).gap(unit * 2.0).child(import).child(open))
                .child(w::text(&u, folder.display().to_string()).variant("code").selectable(true))
                .child(s::help(&u, t("A theme people made is screens, a sandboxed Lua script and art. It decides how FreeSpeak looks and is reached, never what the safety number, invites or permission prompts say. See docs/themes.md.")));
            let _ = h2.clone().child(col);
        });
    });
    holder
}

fn custom_tile(ui: &Ui, fs: &Fs, e: std::rc::Rc<crate::themes::custom::Entry>) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let (f1, f2) = (fs.clone(), fs.clone());
    let id = e.id;
    let m = &e.pkg.manifest;
    let sha = e.pkg.sha_hex();
    let tile = w::card(ui)
        .gap(unit)
        .padding(remedy_ui::core::Insets::all(unit * 2.0))
        .width(220.0)
        .focusable(true)
        .child(w::text(ui, m.name.clone()).nowrap())
        .child(
            w::text(
                ui,
                if m.author.is_empty() {
                    t("Made by someone else").to_owned()
                } else {
                    tf!("Made by {}", m.author)
                },
            )
            .variant("small"),
        )
        .child(w::text(ui, m.description.clone()).variant("small"))
        .child(
            w::text(
                ui,
                tf!(
                    "Version {} · {} · SHA-256 {}…",
                    m.version,
                    crate::logic::file_size(e.pkg.size()),
                    &sha[..12]
                ),
            )
            .variant("small"),
        )
        .on_click(move || {
            f1.act(move |m| {
                m.themes_set_aside.remove(id);
                m.theme_strikes.remove(id);
                m.change_settings(|s| s.ui_theme = id.to_owned());
            })
        });
    let t2 = tile.clone();
    let tile = tile.bind(move || {
        rev.get();
        let on = f2.with(|m| m.settings.ui_theme == id);
        t2.state(remedy_ui::style::States::SELECTED, on);
    });
    let label = tf!(
        "{} (made by {})",
        m.name,
        if m.author.is_empty() {
            t("someone else").to_owned()
        } else {
            m.author.clone()
        }
    );
    let f3 = fs.clone();
    tile.semantics(move || {
        rev.get();
        let on = f3.with(|m| m.settings.ui_theme == id);
        remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Radio)
            .action(remedy_ui::a11y::Action::Click)
            .label(label.clone())
            .checked(on)
    })
}

fn theme_tile(ui: &Ui, fs: &Fs, info: &'static crate::themes::ThemeInfo) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    // Its look: the skin in use, then the theme's own tokens.
    let mut theme = fs.with(crate::app::theme_for);
    crate::themes::palette::own(|| (info.tune)(&mut theme));
    let swatch = |c: remedy_ui::core::Color| {
        ui.el("swatch")
            .width(14.0)
            .height(14.0)
            .style(StylePatch::default().background(c).radius(7.0))
    };
    let colors = w::row(ui)
        .gap(unit)
        .child(swatch(theme.colors.bg))
        .child(swatch(theme.colors.panel))
        .child(swatch(theme.colors.accent))
        .child(swatch(theme.colors.text));
    let (f1, f2) = (fs.clone(), fs.clone());
    let id = info.id;
    // The tile wears the theme's colours, so its words take the theme's text and muted
    // colours too (the app's would sit on another theme's panel), kept readable on it.
    let bg = theme.colors.panel;
    let text = remedy_ui::style::ensure_contrast(theme.colors.text, bg, 4.5);
    let muted = remedy_ui::style::ensure_contrast(theme.colors.muted, bg, 4.5);
    let tile = w::card(ui)
        .gap(unit)
        .padding(remedy_ui::core::Insets::all(unit * 2.0))
        .width(200.0)
        .focusable(true)
        .style(StylePatch::default().background(bg).foreground(text))
        .child(
            w::text(ui, t(info.name).to_owned())
                .nowrap()
                .style(StylePatch::default().foreground(text)),
        )
        .child(colors)
        .child(
            w::text(ui, t(info.blurb).to_owned())
                .variant("small")
                .style(StylePatch::default().foreground(muted)),
        )
        .on_click(move || {
            f1.act(move |m| {
                m.themes_set_aside.remove(id);
                m.change_settings(|s| s.ui_theme = id.to_owned());
            })
        });
    let t2 = tile.clone();
    let tile = tile.bind(move || {
        rev.get();
        let on = f2.with(|m| m.settings.ui_theme == id);
        t2.state(remedy_ui::style::States::SELECTED, on);
    });
    let label = t(info.name).to_owned();
    let f3 = fs.clone();
    tile.semantics(move || {
        rev.get();
        let on = f3.with(|m| m.settings.ui_theme == id);
        remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Radio)
            .action(remedy_ui::a11y::Action::Click)
            .label(label.clone())
            .checked(on)
    })
}
