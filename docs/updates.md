# FreeSpeak updates

FreeSpeak checks for updates on the public GitHub Releases page. Public releases require no
GitHub account or token. You choose when to install an update, and you can also download and
install the package yourself. Linux AppImage updates require curl on the host.

## What is accepted

A Windows installer is accepted only when these checks pass:

1. The release tag is a newer `major.minor.patch` than the running app.
2. `SHA256SUMS.txt` is present on the release and lists `FreeSpeakSetup.exe`.
3. The downloaded file's SHA-256 matches that listing.
4. The file is Authenticode-signed, and the signer certificate's SHA-1
   thumbprint equals the pinned value in `pack/FreeSpeak.cer.fingerprints`
   (also `freespeak_core::update::CERT_THUMBPRINT`).

The publisher pin is the whole trust decision. A valid signature from any
other certificate is rejected. A hash mismatch is rejected even if the
thumbprint matches.

Self-signed FreeSpeak builds often come back from `WinVerifyTrust` as
`NotTrusted` (the cert is not in the machine store yet). That status is
accepted when, and only when, the thumbprint matches. An empty thumbprint
is never accepted — that was the Hearth v0.3.4 bug, caused by ctypes
defaulting pointer-sized Win32 arguments and return values to 32-bit
`c_int` on x64. FreeSpeak talks to `crypt32` and `wintrust` through typed
Rust FFI (`extern "system"`), so pointers are the width of the process.

## How to use it

- FreeSpeak looks for a newer version once a day while it runs, and says so when there is
  one. It asks only the GitHub releases page, downloads nothing, and can be turned off in
  Settings → About → **Check for updates automatically**.
- In the app, open Settings → About → **Check for updates**. Choose **Install update**
  to verify and apply a newer package. On Android, confirm the update in the system
  installer. Android may ask you to allow installs from FreeSpeak first.
- From a desktop terminal, run `freespeak --check-update` or `freespeak --apply-update`
  (`FreeSpeak.exe` on Windows).
- To inspect a Windows installer, run `FreeSpeak.exe --verify-authenticode PATH`.
- Shipping builds check the official FreeSpeak GitHub releases and offer **Install update** when a verified package is available for the device.

Checks are skipped when `FREESPEAK_NO_UPDATE` is set to `1`, `true`, `yes`, or `on`.

## Environment

| Variable | Purpose |
| --- | --- |
| `FREESPEAK_RELEASES_URL` | Fixture feed for builds compiled with `ci-hooks`. Shipping builds use the official GitHub repository. |
| `FREESPEAK_NO_UPDATE` | Disable checks. |
| `FREESPEAK_UPDATE_SKIP_OPEN` | Verify and stage the installer without launching it. |
| `FREESPEAK_UPDATE_ALLOW_UNSIGNED` | Test helper: skip Authenticode after a SHA-256 match. Never set this in production. |
| `FREESPEAK_VERSION_OVERRIDE` | Compile-time version stamp used to build the N+1 installer in CI. |

The Windows installer job builds the shipping version, then a
throwaway stamped N+1, installs N, points `FREESPEAK_RELEASES_URL` at a
local listener, runs `--apply-update` from a *copy* of the N executable
so Inno Setup can replace Program Files, verifies the publisher
thumbprint with typed Win32 APIs, and relaunches the installed N+1
binary (`--version` and `--smoke`).

## What is not in this path

- There is no silent install: the daily check only tells you. You choose
  **Install update** (or `--apply-update`).
- Source builds have no package to apply. Linux packages do update, through
  the signed manifest below: a `.deb` is installed with `dpkg -i` (asking
  through `pkexec`, or `sudo`), and an AppImage or plain binary is replaced
  in place.


## Cross-platform signed manifest (v0.2+)

Linux, macOS, and Android clients do not use Authenticode. Official
releases also include `update-manifest.json` and a detached
`update-manifest.json.sig`. The payload is the exact UTF-8 body of the
JSON file. The signature is ed25519 over that body, written as lowercase
hex. The public key is compiled in as
`freespeak_core::update_manifest::UPDATE_PUBKEY_HEX`.

The manifest lists each platform package by `os`, `arch`, file `name`,
`sha256`, and `size`. Download URLs are not signed (GitHub CDN URLs can
change); the client looks the file up by name on the same GitHub release.
A macOS `arch` of `universal` satisfies both `x86_64` and `aarch64`.

Windows v0.2 clients verify the manifest when it is present, then still
require the pinned Authenticode thumbprint on `FreeSpeakSetup.exe`. A
Windows v0.1.4 client ignores the manifest and keeps its existing
SHA-256 + Authenticode checks, so it can update to v0.2.0 as long as
`FreeSpeakSetup.exe` and `SHA256SUMS.txt` stay on the release.

CI and local tests may set `FREESPEAK_UPDATE_ALLOW_PUB_OVERRIDE=1` and
`FREESPEAK_UPDATE_PUB_HEX` to use an ephemeral key. That override is off
in production. `FREESPEAK_UPDATE_SKIP_OPEN=1` still skips launching the
installer.

Sign a manifest (private key never in the repo):

```
freespeak --sign-update-manifest dist/update-manifest.json --key /path/to/update-key.sk
```

Or set `FREESPEAK_UPDATE_SK` in GitHub Actions to the hex secret material
and run `pack/sign-update-manifest.sh`, which passes it with
`--key-env FREESPEAK_UPDATE_SK` so the key never appears on a command line.

## In-app updates on Windows

Clicking **Install update** never opens an installer window:

1. FreeSpeak downloads and verifies the update on a background thread and
   shows only its own progress bar (download %, then "Installing…").
2. It saves a small resume file (`update-resume.txt` in the data dir: open
   hub, voice node, mute/deafen, hidden-in-tray), starts Setup with
   `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RELAUNCH=1`
   detached, and closes itself.
3. Setup installs hidden and starts FreeSpeak with `--wait-instance`, which
   reads the resume file once and rejoins the same hub and voice node.

Settings, identity and MLS keys, hubs, friends, roles, and bot configs
live in the data dir, outside the install dir; Setup never touches them.

New installs are per-user (`%LOCALAPPDATA%\Programs\FreeSpeak`, no UAC), so
their updates never prompt. `/ALLUSERS` (or the Setup dialog) still gives
an all-users install with the Private-profile firewall rules. An existing
all-users install (every v0.1.x install) keeps that mode when updated, so
Windows shows one UAC prompt for it; uninstall it and install per-user to
avoid that.

The Windows update E2E (`pack/ci-e2e-update.ps1`, phase 2) runs this exact
path and fails on any window that is not FreeSpeak's own, on a missing
relaunch, on the wrong installed version, or on any change in user data.
