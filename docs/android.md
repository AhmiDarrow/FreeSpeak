# Android client

The Android build is an APK (`FreeSpeak-<version>.apk`) produced by
`pack/android/build.sh`. The native library is `libfreespeak.so`, compiled
with `cargo-ndk` for `arm64-v8a` (devices) and `x86_64` (the CI emulator).
The UI is RemedyUI on `android-activity` / winit, in RemedyUI's activity
(`dev.remedyui.android.RemedyActivity`, a `NativeActivity` that also hears
notification presses). It draws with the GPU through wgpu (Vulkan) and falls back to its own CPU renderer.
Audio uses cpal's AAudio host (the same 48 kHz mono 20 ms path as desktop).

## Connected out of sight, voice and notifications

Everything here is RemedyUI's; FreeSpeak has no Java or JNI of its own for it
(`crates/freespeak-ui/src/background.rs`):

- When a call starts, `platform_voice_foreground(true)` starts RemedyUI
  foreground work (`App::start_foreground`, microphone and media playback),
  so capture and playback go on while FreeSpeak is out of sight. It runs as
  the bridge's `dev.remedyui.android.Foreground` service. Its notification
  shows the tray's tip (FreeSpeak, the node, muted, deafened) and has Mute
  mic, Deafen and Quit FreeSpeak buttons (`App::on_notification`, which call
  the background bridge's `toggle_mute`, `toggle_deafen` and `quit`); pressing
  it brings FreeSpeak forward. It follows the call's state, and leaving the
  call stops it (`App::stop_foreground`). Android refuses microphone work
  while a permission prompt has the app paused, so a refused start is tried
  again every half second, 24 times.
- In a hub with no call, the same service runs as `dataSync` work instead, so the
  connection stays and messages arrive while FreeSpeak is out of sight. That kind has no
  microphone: Android gives FreeSpeak the microphone only from joining voice to leaving it.
  **Settings → General → Stay connected in the background** turns it off. FreeSpeak targets
  Android 14 (SDK 34) because Android 15 stops `dataSync` after six hours a day for apps
  that target it.
- New messages while FreeSpeak is out of sight are `App::notify`
  notifications, as on the desktop. The desktop's "still running in the
  tray" notice is not shown: Android has no tray.
- The notifications' status bar icon is the launcher icon's monochrome layer
  (see `branding/icon/README.md`).

On the desktop, `platform_voice_foreground` does nothing: desktop apps keep
running anyway, and the tray shows the call.

## Permissions

The manifest declares `INTERNET`, `ACCESS_NETWORK_STATE`, `RECORD_AUDIO`,
`MODIFY_AUDIO_SETTINGS`, `FOREGROUND_SERVICE`,
`FOREGROUND_SERVICE_MICROPHONE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`,
`FOREGROUND_SERVICE_DATA_SYNC`,
`POST_NOTIFICATIONS`, `REQUEST_INSTALL_PACKAGES` and `WAKE_LOCK`. Once the
window is open FreeSpeak asks for the microphone and then for notifications
with `App::request_permission`; Android shows no prompt for what is already
granted.

## Packaging

`pack/android/build.sh` builds the APK:

1. `cargo ndk` builds `libfreespeak.so` for each ABI.
2. Gradle (`pack/android/`) builds the APK with FreeSpeak's own Java (only
   the update installer, `UpdateInstaller`, and AndroidX's `FileProvider`),
   the manifest, the launcher icons and the native libraries.
3. The RemedyUI Android bridge's Java, which the manifest's activity,
   notification alias and foreground service are, ships compiled in the
   bridge crate as `dex/classes.dex`. `build.sh` finds the bridge FreeSpeak
   builds with through `cargo metadata` (`FREESPEAK_BRIDGE_DEX` overrides it)
   and `pack/android/bridge-dex.py` adds it as the APK's next `classesN.dex`
   (Android 8 and later load every one), dropping Gradle's signature.
4. `zipalign`, then `apksigner` with Gradle's debug key, as before.

The manifest's activity, `dev.remedyui.android.NotificationOpen` alias and
`dev.remedyui.android.Foreground` service are the ones `cargo remedy
package --target android` declares; keep them in step with RemedyUI's
`crates/cargo-remedy/src/platforms.rs` (`android_manifest`).

`cargo remedy package --target android` is not used: it builds one ABI,
writes its own manifest from `remedy.toml` and has no way to carry
FreeSpeak's update installer, AndroidX `FileProvider` and its paths, two
ABIs or the adaptive launcher icon.

## In-app update

The client verifies `update-manifest.json` (ed25519) and downloads the APK,
then starts the system installer intent via `UpdateInstaller` and a
`FileProvider`. A later official build must be signed with the same
keystore or Android will refuse the upgrade.

### Signing and the version code

Every build, on any branch, signs the APK with a debug key. Those packages
are for testing. The package people install is signed with FreeSpeak's
release key by the release job ("Sign release manifest", run from `main`
only), with `pack/android/sign-release.sh`, before the update manifest records
its hash. No job that builds branch code holds the release key.

The release job reads three repository secrets:

- `FREESPEAK_ANDROID_KEYSTORE_BASE64`: the keystore file, base64-encoded.
- `FREESPEAK_ANDROID_KEYSTORE_PASSWORD`: its password (also the key's).
- `FREESPEAK_ANDROID_KEY_ALIAS`: the key's name (default `freespeak`).

Without them the release job stops instead of publishing a debug-signed
APK. Keep a copy of the keystore and its password somewhere safe outside
GitHub: if they are lost, no later release can update an installed app.

A phone that has a debug-signed build (0.2.0 and earlier test packages)
cannot update to a release-signed one; Android refuses a different
signature. Uninstall it once and install the release.

The release key was made on 2026-11-16 and is valid until 2056. Its
certificate, which every release APK carries, has the SHA-256 fingerprint

    70:00:A9:D3:9A:39:D3:E5:E3:B1:C6:AD:32:93:BA:99:F3:FB:C3:A3:FD:DE:A4:54:E7:AA:D1:F8:0C:BA:58:3E

`apksigner verify --print-certs FreeSpeak-<version>.apk` shows it.
The signing step requires exactly one APK signer matching this fingerprint.
If the release certificate changes deliberately, update this fingerprint and
the pin in `pack/android/sign-release.sh` as part of that change.

The signing job installs Build Tools 35.0.0 in a fresh SDK directory using
the SHA-256-pinned Google command-line tools archive.

The version code comes from the version: `major * 10000 + minor * 100 +
patch` (0.2.0 is 200), so every release is higher than the one before.

## CI smoke

The Linux Android job installs the APK on an emulator and starts
`dev.remedyui.android.RemedyActivity` with `--es freespeak_cmd --pair-smoke`. The native side
writes the result to `last-cmd.txt` under the app files dir, which CI
pulls with `adb`.

The test variant (`FREESPEAK_CARGO_FEATURES=ci-hooks pack/android/build.sh`) also reads
`--es freespeak_releases_url http://...` and `--es freespeak_update_pub_hex <key>`, which
point the in-app update at a local releases server whose `update-manifest.json` is signed
with a test key (`freespeak --gen-update-key`, `freespeak --sign-update-manifest`). That
runs the whole Android update, from the check to the package installer, without a
published release. The APK people install reads neither.
