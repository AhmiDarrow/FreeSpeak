"""The RemedyUI Android bridge's dex in FreeSpeak's APK (used by build.sh).

    cargo metadata --format-version 1 ... | python3 bridge-dex.py locate
        Prints the bridge's dex/classes.dex: from remedy-ui-platform (RemedyUI 1.1) or
        remedy-ui-bridge-android (before), a path, git or crates.io dependency alike.

    python3 bridge-dex.py add IN.apk DEX OUT.apk
        Writes IN.apk with DEX as its next classesN.dex (Android 8+ loads every one) and
        without its old signature, for zipalign and apksigner.
"""

import json
import os
import re
import sys
import zipfile

DEX = re.compile(r"classes\d*\.dex")
SIGNATURE = re.compile(r"META-INF/(MANIFEST\.MF|[^/]+\.(SF|RSA|DSA|EC))")


# Where each RemedyUI release keeps the bridge's dex, under the crate's folder: inside
# remedy-ui-platform since RemedyUI 1.1, its own crate before.
HOMES = {
    "remedy-ui-platform": ("bridge-android", "dex", "classes.dex"),
    "remedy-ui-bridge-android": ("dex", "classes.dex"),
}


def locate():
    meta = json.load(sys.stdin)
    for pkg in meta.get("packages", []):
        home = HOMES.get(pkg.get("name"))
        if home:
            dex = os.path.join(os.path.dirname(pkg["manifest_path"]), *home)
            if not os.path.isfile(dex):
                sys.exit(f"{dex} is missing")
            print(dex)
            return
    sys.exit("FreeSpeak does not build with RemedyUI's Android bridge (remedy-ui-platform)")


def add(src, dex, out):
    with zipfile.ZipFile(src) as zin, zipfile.ZipFile(out, "w") as zout:
        count = sum(1 for n in zin.namelist() if DEX.fullmatch(n))
        if count == 0:
            sys.exit(f"{src} has no classes.dex")
        for info in zin.infolist():
            if SIGNATURE.fullmatch(info.filename):
                continue
            # The entry's own compression: resources.arsc and the like stay stored.
            zout.writestr(info, zin.read(info.filename))
        zout.write(dex, f"classes{count + 1}.dex", compress_type=zipfile.ZIP_DEFLATED)
    print(f"added the RemedyUI bridge as classes{count + 1}.dex")


if __name__ == "__main__":
    if sys.argv[1:2] == ["locate"]:
        locate()
    elif sys.argv[1:2] == ["add"] and len(sys.argv) == 5:
        add(*sys.argv[2:])
    else:
        sys.exit(__doc__)
