// Add to crates/freespeak-ui/src/views/appearance.rs.
// In tab(), after the Theme section:
        .child(sec(t("Animated backgrounds")).child(backgrounds_part(ui, fs)))

// Before theme_part():
/// Settings → Appearance → Animated backgrounds: how much a theme's scene moves, and when it
/// slows down or holds still. Reduce motion (Settings → Chat) still holds everything still.
fn backgrounds_part(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::settings::AnimatedBackgrounds as Ab;
    let unit = ui.theme().spacing.unit;
    let modes = vec![(t("Full").to_owned(), Ab::Full), (t("Light").to_owned(), Ab::Light), (t("Still").to_owned(), Ab::Still)];
    w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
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

