#!/usr/bin/env python3
"""Fails unless a package ships the built-in themes' art folder whole.

usage: check-theme-assets.py <folder | package.apk/.zip> [prefix inside the package]

The folder (or the package's entries under the prefix) must hold every file of
crates/freespeak-ui/assets/themes, with the same size. Each installer runs it on
what it built (pack/README.md), so a package without the themes' art never ships.
"""
import os
import sys
import zipfile

SOURCE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "crates", "freespeak-ui", "assets", "themes")


def wanted():
    out = {}
    for root, _dirs, files in os.walk(SOURCE):
        for f in files:
            p = os.path.join(root, f)
            out[os.path.relpath(p, SOURCE).replace(os.sep, "/")] = os.path.getsize(p)
    return out


def shipped(where, prefix):
    if zipfile.is_zipfile(where):
        prefix = prefix.strip("/") + "/"
        with zipfile.ZipFile(where) as z:
            return {i.filename[len(prefix):]: i.file_size for i in z.infolist() if i.filename.startswith(prefix) and not i.is_dir()}
    out = {}
    for root, _dirs, files in os.walk(where):
        for f in files:
            p = os.path.join(root, f)
            out[os.path.relpath(p, where).replace(os.sep, "/")] = os.path.getsize(p)
    return out


def main():
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    want = wanted()
    if not want:
        print(f"no theme assets in {SOURCE}", file=sys.stderr)
        return 1
    if not os.path.exists(sys.argv[1]):
        print(f"missing: {sys.argv[1]} (the built-in themes' art is not in the package)", file=sys.stderr)
        return 1
    have = shipped(sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else "assets/themes")
    bad = [f"{p}: {'missing' if p not in have else f'{have[p]} bytes, not {n}'}" for p, n in sorted(want.items()) if have.get(p) != n]
    if bad:
        print(f"{sys.argv[1]} does not ship the built-in themes' art whole:", file=sys.stderr)
        for b in bad:
            print("  " + b, file=sys.stderr)
        return 1
    print(f"ok: {len(want)} theme asset files in {sys.argv[1]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
