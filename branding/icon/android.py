"""Makes FreeSpeak's Android launcher icons from the app icon in this folder.

    python3 branding/icon/android.py

The launcher shows just the speech bubble, with nothing behind it. Writes into
pack/android/app/src/main/res/:

- mipmap-<density>/ic_launcher.png: the icon as on the desktop, on a clear background, for
  launchers without adaptive icons (48 dp: 48, 72, 96, 144 and 192 px).
- mipmap-<density>/ic_launcher_foreground.png: the bubble on a clear 108 dp layer, as large as
  fits inside the 66 dp circle in the middle that every launcher mask (circle, squircle,
  teardrop, house...) keeps, so no mask clips it.
- mipmap-<density>/ic_launcher_monochrome.png: the same bubble as a white silhouette, for
  themed icons (Android 13+) and the status bar's notification icon.
- drawable/ic_launcher_background.xml: a clear background layer (no tile).
- mipmap-anydpi-v26/ic_launcher.xml: the adaptive icon of those three layers.

Run icons.py first if the master changed. Needs Pillow.
"""

from pathlib import Path

from icons import adaptive_scale, icon, master, placed, silhouette

HERE = Path(__file__).resolve().parent
RES = HERE.parent.parent / "pack" / "android" / "app" / "src" / "main" / "res"
DENSITIES = {"mdpi": 1.0, "hdpi": 1.5, "xhdpi": 2.0, "xxhdpi": 3.0, "xxxhdpi": 4.0}


def main():
    src = master()
    for name, d in DENSITIES.items():
        out = RES / f"mipmap-{name}"
        out.mkdir(parents=True, exist_ok=True)
        icon(src, round(48 * d)).save(out / "ic_launcher.png", optimize=True)
        layer = round(108 * d)
        front = placed(src, adaptive_scale(src, layer), layer)
        front.save(out / "ic_launcher_foreground.png", optimize=True)
        silhouette(front).save(out / "ic_launcher_monochrome.png", optimize=True)

    (RES / "drawable").mkdir(parents=True, exist_ok=True)
    (RES / "drawable" / "ic_launcher_background.xml").write_text(
        '<?xml version="1.0" encoding="utf-8"?>\n'
        "<!-- Clear: the launcher shows the bubble alone. Made by branding/icon/android.py. -->\n"
        '<shape xmlns:android="http://schemas.android.com/apk/res/android" android:shape="rectangle">\n'
        '    <solid android:color="#00000000" />\n'
        "</shape>\n",
        newline="\n",
    )
    (RES / "mipmap-anydpi-v26").mkdir(parents=True, exist_ok=True)
    (RES / "mipmap-anydpi-v26" / "ic_launcher.xml").write_text(
        '<?xml version="1.0" encoding="utf-8"?>\n'
        "<!-- FreeSpeak's adaptive launcher icon: made by branding/icon/android.py. -->\n"
        '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
        '    <background android:drawable="@drawable/ic_launcher_background" />\n'
        '    <foreground android:drawable="@mipmap/ic_launcher_foreground" />\n'
        '    <monochrome android:drawable="@mipmap/ic_launcher_monochrome" />\n'
        "</adaptive-icon>\n",
        newline="\n",
    )


if __name__ == "__main__":
    main()
