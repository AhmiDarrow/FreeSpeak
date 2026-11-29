# Updates

FreeSpeak never updates itself without asking. You decide when to check and when to install.

## Check for an update

1. Open Settings → **About**.
2. Press **Check for updates**.
3. If a newer version is available, press **Install update**.

FreeSpeak downloads the update, checks it, and installs it. It shows its own progress bar ("Downloading…", then "Installing…"). On Windows no installer window opens.

When the update is done, FreeSpeak restarts by itself and puts you back in the same hub and voice node.

> Your settings, keys, hubs and friends are kept. An update never touches them.

## How FreeSpeak checks an update

Before installing anything, FreeSpeak makes sure the update really comes from the FreeSpeak developers:

- On Windows, the installer must be signed with FreeSpeak's own certificate. A file signed by anyone else is refused.
- Every release has a signed list of its files and their fingerprints. A file that does not match is refused.

If a check fails, nothing is installed.

## If FreeSpeak cannot see updates

The FreeSpeak project is private for now, so FreeSpeak may not be able to see new releases on its own. It will say so.

You can:

- Press **Open releases page**, download the new installer yourself, and run it, or
- Open **Advanced** under Updates and paste an **Update URL** or a **GitHub token** someone gave you, then press **Save**.

A saved token or URL is stored only on this device, encrypted. **Clear saved source** removes it.

## Installing by hand

You can always install a newer version yourself:

- **Windows**: run the new `FreeSpeakSetup.exe`.
- **Linux**: install the new AppImage or `.deb`.
- **macOS**: open the new `.dmg`.
- **Android**: install the new APK.

## Android

On Android, FreeSpeak downloads the new APK and opens Android's own installer.

> If you installed a test build of FreeSpeak 0.2.0 or older on Android, Android refuses to update it to an official release. Uninstall it once, then install the release.

## Windows and permission prompts

New Windows installs are per user and update without any prompt. An older install made "for all users" shows one Windows permission prompt (UAC) when it updates. To avoid that, uninstall it and install again for just yourself.

## Which version do I have?

Settings → About shows the version under the FreeSpeak name.
