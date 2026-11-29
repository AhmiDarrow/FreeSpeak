#!/usr/bin/env python3
"""Write update-manifest.json from os/arch/kind/path entries."""
import json, hashlib, os, sys

def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

def main():
    if len(sys.argv) < 8 or (len(sys.argv) - 4) % 4 != 0:
        sys.stderr.write(
            "usage: write-update-manifest.py OUT VERSION TAG OS ARCH KIND PATH [OS ARCH KIND PATH]...\n"
        )
        return 2
    out, version, tag = sys.argv[1], sys.argv[2], sys.argv[3]
    assets = []
    args = sys.argv[4:]
    for i in range(0, len(args), 4):
        os_name, arch, kind, path = args[i : i + 4]
        assets.append(
            {
                "os": os_name,
                "arch": arch,
                "kind": kind,
                "name": os.path.basename(path),
                "sha256": sha256(path),
                "size": os.path.getsize(path),
            }
        )
    body = {
        "name": "FreeSpeak",
        "version": version,
        "tag": tag,
        "assets": assets,
    }
    # Stable-ish pretty JSON matching the Rust encoder closely enough to parse;
    # the signature covers whatever bytes we write here.
    text = json.dumps(body, indent=2) + "\n"
    os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
    with open(out, "w", encoding="utf-8") as f:
        f.write(text)
    print(out)
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
