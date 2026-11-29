# Windows packaging

This folder builds the one-click FreeSpeak installer.

- `freespeak.iss` — Inno Setup script. New AppId, Start Menu and optional
  desktop shortcuts, uninstaller, and private-profile firewall rules for
  TCP and UDP port 7420, plus TCP on any port for the built-in relay (7430 unless
  changed in Host settings), all for the installed FreeSpeak.exe only. There is no autostart task and no Run-key entry.
- The installer and the executable use the app icon in `branding/icon/`
  (`freespeak.ico`; see the README there). Shortcuts show the executable's.
- `FreeSpeak.cer` — public Authenticode certificate (Code Signing EKU).
  The matching PFX and password live only in the repository secrets
  `WINDOWS_CERT_PFX_BASE64` and `WINDOWS_CERT_PASSWORD`. They are used only
  on `main` and `v*` tags, never on `pull_request` jobs. The workflow imports
  the PFX into the CurrentUser store (key not exportable), `sign-file.ps1`
  signs by thumbprint (`FREESPEAK_SIGN_THUMBPRINT`, no password on the command
  line), and the certificate is removed right after the last signature.
- Every package ships the built-in themes' art, `crates/freespeak-ui/assets/themes`,
  where the program looks for it: `assets\themes` beside `FreeSpeak.exe` (the `.iss`
  takes it from the source tree, so ISCC fails without it), `usr/share/freespeak/assets/themes`
  in the `.deb` and AppImage, `Contents/Resources/assets/themes` in the macOS app, and the
  APK's `assets/themes` (unpacked into the app's folder at start). `check-theme-assets.py`
  fails a build or install check whose copy is missing or incomplete.
- `sign-file.ps1`, `ci-defender.ps1`, `ci-smoke.ps1` — used by
  `.github/workflows/windows-installer.yml`.

The certificate is self-signed and is not a purchased Authenticode cert.
Windows may still show SmartScreen on a first download until the publisher
builds reputation. It is a different certificate from any other Ahmi
software; do not reuse another product's private key.


