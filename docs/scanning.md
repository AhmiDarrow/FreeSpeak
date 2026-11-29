# Optional attachment scanning

FreeSpeak can scan inbound file attachments with ClamAV. Scanning is **off by
default**. When a user turns it on in Settings, the recipient scans the file
on this device after MLS decryption and before the file is opened or saved.

## What FreeSpeak will not do

- It does not link `libclamav` into the FreeSpeak binary. The scanner is always
  a separate process (`clamscan` or `clamdscan`).
- It does not upload the file, a hash of the file, or any other content. There
  is no cloud lookup.
- It does not bundle ClamAV in the installer (size and licensing stay with the
  user). You install a scanner yourself if you want this feature.
- It does not run `freshclam` (signature updates) on its own. That is a
  user-initiated network contact to ClamAV mirrors, and the Settings UI labels
  it as such. A mirror and an HTTP proxy can be set, or signatures can be
  imported offline.

## Installing a scanner

On Debian or Ubuntu:

```bash
sudo apt install clamav clamav-freshclam
```

On Fedora: `sudo dnf install clamd`. On Windows, install [ClamAV for
Windows](https://www.clamav.net/downloads) or ClamWin, or unpack the official
package so `clamscan.exe` is on your `PATH`.

FreeSpeak looks for a scanner in this order:

1. The `FREESPEAK_CLAMSCAN` environment variable
2. The path set in Settings
3. `clamscan` / `clamdscan` on `PATH`
4. Common Windows install locations under `Program Files` and `Program Files (x86)`

If no scanner is found, the attachment is marked **not scanned** and the user
can still save it. A missing scanner is not an error that blocks the chat.

## What you will see

Each attachment shows one of: **clean**, **flagged**, **not scanned**, or
**scan error**. In Settings you choose whether a flagged file is blocked or
only warned about. FreeSpeak's own tests use a fake scanner and a harmless
marker string, never the EICAR test file, so they do not set off real-time
antivirus (such as Windows Defender) on developer or CI machines. To check a
real ClamAV setup by hand, send yourself the EICAR test file.

## Signature updates

`freshclam` talks to ClamAV's (or your) mirrors on the network. Run it from
your package manager, from a command you start yourself, or from the Settings
action once you have confirmed you want that network contact. Offline,
copy a signature database onto the machine and point ClamAV at it; FreeSpeak
does not fetch signatures itself.
