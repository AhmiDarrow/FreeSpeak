# macOS signing and notarization

CI ships an **ad-hoc-signed** `FreeSpeak.app` inside `FreeSpeak-universal.dmg`
(or a host-architecture `.dmg` if the other slice could not be built).
Ad-hoc signing does **not** require a paid Apple Developer account, and
this project will not buy one.

## What a user sees today

On a fresh Mac, opening the ad-hoc-signed app typically shows Gatekeeper's
"FreeSpeak can't be opened because Apple cannot check it for malicious
software" (or "unidentified developer") dialog. The user can still run it:

1. Open System Settings → Privacy & Security, and click **Open Anyway**
   after the first blocked launch, or
2. Right-click the app, choose Open, and confirm.

That is a clean-enough install for testers, but it is not a silent
double-click install.

## What a notarized, clean install needs

Do not purchase this from the bot. For Gatekeeper to accept
FreeSpeak without the workaround above, the maintainer needs:

1. Enrollment in the **Apple Developer Program** (paid, currently USD 99
   per year, enrolled at [developer.apple.com](https://developer.apple.com)
   under the team that should own the signing identity).
2. A **Developer ID Application** certificate issued to that team,
   plus the matching private key in the CI macOS keychain (or a
   `.p12` stored as a GitHub Actions secret).
3. An **App Store Connect API key** (issuer, key id, `.p8`) so CI can
   call `xcrun notarytool submit`.
4. CI changes to:
   - `codesign --sign "Developer ID Application: …" --options runtime
     --timestamp --entitlements pack/macos/FreeSpeak.entitlements`
     (Hardened Runtime is required for notarization).
   - `xcrun notarytool submit FreeSpeak-universal.dmg --wait` with the
     API key.
   - `xcrun stapler staple FreeSpeak-universal.dmg` (and the `.app`
     if it is shipped separately).
5. Possibly a **Developer ID Installer** certificate only if we later
   switch from a `.dmg` to a signed `.pkg`.

The existing entitlements already request microphone and client/server
network access. Hardened Runtime may also need
`com.apple.security.cs.allow-unsigned-executable-memory` or
`com.apple.security.cs.disable-library-validation` if a JIT or unsigned
plugin is later introduced; do not add those unless a notarized build
actually fails without them.

The release manifest includes the uploaded macOS DMG when present. FreeSpeak updates the app bundle it is running from.

The signed update manifest (ed25519) is independent of Apple signing.
Notarization does not replace `update-manifest.json`; both are needed
for a polished Mac update: Apple signature + staple on the `.dmg`, and
our manifest for the in-app updater.
