FreeSpeak test build: Prism backdrops (animated backgrounds)
==========================================================

This is a TEST build, not a release. It is not signed, not installed, and does not
update itself into anything: the release updater only offers published releases, and
this build is FreeSpeak 0.7.1 with animated backdrops added.

How to try it
  1. Unzip this folder anywhere.
  2. Double-click "FreeSpeak test (own profile).cmd" to try it with a separate test
     profile (its own identity and settings, kept in the "test-profile" folder here),
     or FreeSpeak.exe to open it with your normal FreeSpeak profile.
     Windows may warn that the app is unrecognised (it is unsigned): More info -> Run anyway.

Switching backgrounds
  Settings -> Appearance -> Animated backgrounds:
    Backdrop:          None, Aurora, Flames, Nebula, Silk, Clouds, Ocean, Starfield, Rain,
                       Lava, Fireflies, and your own effects (Aurora is on by default)
    Backdrop quality:  Auto, High, Low, Off
      Auto = High with a graphics card, Low on battery or a software renderer,
             a still picture without a graphics card.
  Your own backdrop: "Custom effect..." loads an .rfx file (see RemedyUI docs/effects/
  backdrops.md). A copy is kept in the "backdrops" folder of the profile, and every .rfx
  in that folder is listed in the Backdrop picker. Files are checked and run in the
  engine's sandbox; one that does not compile shows its error under the picker.
  The backdrop holds still while FreeSpeak is minimized or in the background (with
  "Slow down while FreeSpeak is in the background" on), and under Reduce motion.
